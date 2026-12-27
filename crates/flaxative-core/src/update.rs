//! The updater as the store sees it (Text chat 71, update §4): the settings, the status
//! machine, when to check, when to download and when to install.
//!
//! No I/O: the runtime (Text chat 74) fetches the channel's manifest, downloads and installs
//! when the store asks with [`Effect::Update`](crate::Effect::Update), and reports back with
//! [`CoreEvent::Update`](crate::CoreEvent::Update). It also tells the store once, at start,
//! what this build is and whether it can replace itself ([`UpdateEvent::Started`]).
//!
//! Rules (update §4.3–4.6):
//!
//! - A build without a release version (a development build) never checks:
//!   [`DisabledReason::DevBuild`]. One without a platform key checks nothing either.
//! - The first check runs [`FIRST_CHECK_DELAY`] after `Started`, then every
//!   [`CHECK_INTERVAL`]. A background check that fails is logged, never shown, and retried
//!   after [`BACKOFF_START`], doubling up to [`CHECK_INTERVAL`]. A manual check never backs
//!   off.
//! - Newer means a strictly greater [`ReleaseVersion`] whose commit is not the build's.
//!   Switching channel therefore never offers an older release.
//! - A newer release downloads in the background only when `automatic` is on and the build
//!   can replace itself ([`InstallCapability::Restart`]); otherwise the button offers it.
//!   Three verification failures of one version stop its background downloads.
//! - The button installs and restarts at once, except during a voice call or a stream of
//!   the user's own, where it asks first ([`UpdateState::confirm_restart`]). Quitting with a
//!   verified update installs it, without restarting, when `automatic` is on.
//! - What gets installed is the newest release published (#740). The checks go on while an
//!   update waits or downloads. A running download is never replaced: a newer release seen
//!   meanwhile is looked at again once it ends. A newer release downloads in the background
//!   and replaces the waiting one ([`UpdateState::staged`]) once verified; the runtime is then
//!   told which one to keep ([`UpdateCommand::Keep`]). The button and the in-call "Restart"
//!   check the feed again first and download and install a newer release (the user can stop
//!   that download and install the waiting one); when that check or download fails, the
//!   waiting update is installed. Quitting installs the waiting update at once, or waits a
//!   bounded time for a newer download already running. [`UpdateCommand::Apply`] names the
//!   version: the runtime installs exactly that one or fails.

use std::collections::BTreeMap;
use std::time::Duration;

use fluxer_proto::update::{
    Asset, AssetKind, ChangelogVersion, Channel, MAX_CHANGELOG_ISSUE, Manifest, PlatformKey,
    ReleaseVersion,
};
use url::Url;

use crate::effect::{Effect, Effects};
use crate::event::{CoreEvent, PersistResult, UserAction};
use crate::ids::TimerId;

/// How long after [`UpdateEvent::Started`] the first check runs.
pub const FIRST_CHECK_DELAY: Duration = Duration::from_secs(10);
/// How often the feed is checked.
pub const CHECK_INTERVAL: Duration = Duration::from_secs(2 * 60 * 60);
/// The first retry after a failed background check; each further failure doubles it, up to
/// [`CHECK_INTERVAL`].
pub const BACKOFF_START: Duration = Duration::from_secs(15 * 60);
/// Verification failures of one version after which it is no longer downloaded in the
/// background.
pub const MAX_VERIFY_FAILURES: u32 = 3;

/// Where a changelog line's issue number links to: the client's public issue tracker (Forgejo
/// sends an issue number that is a pull request on to the pull request).
pub const ISSUE_URL_BASE: &str = "https://git.forked.io/charles/fluxer-native/issues/";

/// The page of issue (or pull request) `number`, built here from the number alone: changelog
/// text from the network never names a URL. `None` outside 1 ..= `MAX_CHANGELOG_ISSUE`.
#[must_use]
pub fn issue_url(number: u32) -> Option<Url> {
    (1..=MAX_CHANGELOG_ISSUE)
        .contains(&number)
        .then(|| Url::parse(&format!("{ISSUE_URL_BASE}{number}")).ok())
        .flatten()
}

/// The `[update]` table of the local settings (update §4.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UpdateSettings {
    /// The channel to follow; `None` follows the build's own ([`BuildInfo::channel`]).
    pub channel: Option<Channel>,
    /// "Install updates automatically when quitting": newer releases download in the
    /// background and install when the app quits. Off, they download and install only when
    /// the user clicks the button.
    pub automatic: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            channel: None,
            automatic: true,
        }
    }
}

/// What this build is, as the runtime knows it from its baked-in variables.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildInfo {
    /// The release version; `None` in a development build.
    pub version: Option<ReleaseVersion>,
    /// The build's default channel.
    pub channel: Channel,
    /// `GIT_SHA` (12 hex digits).
    pub commit: String,
    /// The manifest key of this platform; `None` where no release is built.
    pub platform: Option<PlatformKey>,
}

/// Whether the running app can replace itself (update §4.2, `InstallMode`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallCapability {
    /// In-place update and relaunch.
    Restart,
    /// The update can only be downloaded for the user to install.
    Manual(ManualReason),
}

/// The spec's name for [`InstallCapability`].
pub type InstallMode = InstallCapability;

/// Why an update cannot be installed in place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManualReason {
    /// The AppImage's folder is not writable.
    ReadOnlyLocation,
    /// Linux, not started from an AppImage.
    NotAnAppImage,
    /// Windows, not installed by the Setup.exe (a portable exe), or an asset of a kind this
    /// install cannot take: install once with the installer.
    PackageFormatChanged,
    /// The release says this build is too old to update in place.
    BelowMinimumVersion,
    /// The release's asset is of a kind this client does not know.
    UnknownKind,
    /// Nothing on this platform can install the asset in place.
    Unsupported,
}

/// Why the updater does nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisabledReason {
    /// No release version: "This is a development build. It does not update itself."
    DevBuild,
    /// No release is built for this platform.
    NoPlatform,
    /// Aurora has not configured its own release feed.
    NoFeed,
}

/// What was going on when an [`UpdateError`] happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdatePhase {
    Check,
    Download,
    Apply,
}

/// A release the feed offers, with the asset for this platform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfferedRelease {
    pub version: ReleaseVersion,
    pub channel: Channel,
    pub commit: String,
    pub notes_url: Option<Url>,
    pub asset: Asset,
}

/// A failure the runtime reports, in plain words. Never carries a URL, a path or a token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateError {
    /// The feed could not be fetched or read.
    Feed(String),
    /// The download failed.
    Download(String),
    /// The download's size or SHA-256 did not match the manifest; the file is deleted.
    Verify,
    /// Installing failed.
    Apply(String),
    /// Another copy of the app holds the update lock: this one leaves updating to it and
    /// shows nothing.
    Busy,
}

/// Where the updater is (update §4.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateStatus {
    Disabled(DisabledReason),
    Idle {
        last_checked_ms: Option<u64>,
    },
    Checking {
        manual: bool,
    },
    UpToDate {
        checked_ms: u64,
        /// The feed's version; `None` when the channel has no release (yet).
        latest: Option<ReleaseVersion>,
    },
    /// A newer release the user installs by clicking: `automatic` is off, it cannot be
    /// installed in place, or its background downloads stopped.
    Available {
        release: Box<OfferedRelease>,
        install: InstallCapability,
    },
    Downloading {
        release: Box<OfferedRelease>,
        received: u64,
        total: u64,
        user_started: bool,
    },
    /// Downloaded and verified.
    Ready {
        release: Box<OfferedRelease>,
        install: InstallCapability,
    },
    Applying {
        relaunch: bool,
    },
    Failed {
        error: UpdateError,
        during: UpdatePhase,
        release: Option<Box<OfferedRelease>>,
        user_started: bool,
    },
}

/// The result of a manual download, shown in a modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManualDownload {
    /// Where the file is, for display; the runtime keeps the real path.
    pub path_display: String,
}

/// Where a download goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadTo {
    /// The staging place of an in-place update.
    Staging,
    /// The user's Downloads folder (manual install).
    Downloads,
}

/// What the store asks of the updater runtime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateCommand {
    /// Fetch the channel's manifest; answered with [`UpdateEvent::Checked`].
    Check { channel: Channel },
    /// Download and verify the release's asset; answered with [`UpdateEvent::Progress`] and
    /// [`UpdateEvent::Downloaded`].
    Download {
        release: Box<OfferedRelease>,
        to: DownloadTo,
    },
    /// Stop the running download.
    CancelDownload,
    /// Shut down cleanly, install the downloaded update of `version` (exactly that one; it is
    /// an error when it is not there) and, with `relaunch`, start it. A failure before the
    /// process exits comes back as [`UpdateEvent::ApplyFailed`].
    Apply {
        version: ReleaseVersion,
        relaunch: bool,
    },
    /// The store has settled on `version` as the update to install (`None`: none): the
    /// runtime forgets every other download and frees its disk space. Sent only between
    /// downloads.
    Keep { version: Option<ReleaseVersion> },
    /// Show the manually downloaded file in the file manager.
    RevealDownload,
    /// Open the folder the running app is installed in ([`UpdateEvent::Started`]'s
    /// `install_location`) in the file manager.
    OpenInstallLocation,
}

/// A finished, verified download.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadedFile {
    pub version: ReleaseVersion,
    /// Where it is, for display; the runtime keeps the path.
    pub location_display: String,
}

/// What the updater runtime reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateEvent {
    /// Sent once at start.
    Started {
        build: BuildInfo,
        install: InstallCapability,
        /// The folder the running app is installed in, for display (the AppImage's folder;
        /// Velopack's `%LocalAppData%\Flaxative\current`); the runtime keeps the path.
        /// `None` when it cannot be told.
        install_location: Option<String>,
        now_ms: u64,
    },
    /// The runtime has no configured feed; no checks or downloads may run.
    FeedUnavailable,
    /// The answer to [`UpdateCommand::Check`]; `Ok(None)` when the channel has no manifest
    /// (404).
    Checked {
        channel: Channel,
        result: Result<Option<Manifest>, UpdateError>,
        now_ms: u64,
    },
    Progress {
        received: u64,
        total: u64,
    },
    Downloaded(Result<DownloadedFile, UpdateError>),
    ApplyFailed(UpdateError),
    /// The window is closing; sent before the shutdown so an update can be installed on
    /// quit.
    Quitting,
    /// The install on quit waited too long for a newer download already running
    /// ([`UpdateState::waiting_to_install`]), or the user insisted on quitting: install the
    /// update already downloaded.
    QuitDeadline,
}

/// What the user does with the updater.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateAction {
    /// The header button. On a user-started failure it opens the error modal; with that
    /// modal open it is "Try again".
    ButtonClicked,
    /// "Check for updates" in the settings.
    CheckNow,
    SetChannel(Channel),
    SetAutomatic(bool),
    /// "Restart" in the in-call confirmation.
    ConfirmRestart,
    /// "Later" in the in-call confirmation.
    CancelRestart,
    /// Closes the error modal (and the manual download modal).
    DismissError,
    /// "What's new" / "Download manually": the release page.
    OpenNotes,
    /// "Show in folder" in the manual download modal.
    RevealDownload,
    /// "Open folder" beside the install location in the settings; works in a development
    /// build too.
    OpenInstallLocation,
    /// "Show all changes" (`true`) / "Show fewer changes" under "What's new", or the
    /// "What's new in <version>" expander when up to date.
    ShowAllChanges(bool),
    /// A changelog line's "#1541": opens [`issue_url`] in the browser.
    OpenIssue(u32),
    /// Opens Aurora's releases listing; it may not contain assets yet.
    OpenReleases,
}

/// What a manifest offers this build.
enum Verdict {
    /// Nothing newer; the feed's version when it has one for this platform.
    UpToDate(Option<ReleaseVersion>),
    Newer(Box<OfferedRelease>, InstallCapability),
}

/// The updater's part of the store, `App::update`.
#[derive(Clone, Debug, PartialEq)]
pub struct UpdateState {
    pub status: UpdateStatus,
    /// The settings as the user set them; persisted in `LocalSettings::update`.
    pub settings_view: UpdateSettings,
    /// Verification failures per version (update §4.5).
    pub failures_by_version: BTreeMap<ReleaseVersion, u32>,
    /// The timer of the next check.
    pub next_check: Option<TimerId>,
    /// The in-call "Restart to update?" confirmation is open.
    pub confirm_restart: bool,
    /// The manual download modal is open with this file.
    pub manual_result: Option<ManualDownload>,
    /// The error modal of a user-started failure is open.
    pub error_open: bool,
    /// Whether the stable channel has a release; `None` until it was checked.
    pub stable_published: Option<bool>,
    /// "What's new" shows every line (or, up to date, is open).
    pub changelog_expanded: bool,
    /// The changelog of the last manifest a check fetched (newest version first); empty
    /// before one, after a 404 and when the manifest has none.
    changelog: Vec<ChangelogVersion>,
    build: Option<BuildInfo>,
    install: InstallCapability,
    /// Where the running app is installed, for display; `None` before
    /// [`UpdateEvent::Started`] or when the runtime could not tell.
    install_location: Option<String>,
    /// The check in flight: its channel and whether the user asked for it.
    pending_check: Option<(Channel, bool)>,
    /// The status before a background check, restored when it fails.
    before_check: Option<UpdateStatus>,
    /// The retry delay after the last failed background check.
    backoff: Option<Duration>,
    last_checked_ms: Option<u64>,
    /// The user clicked on `Available`: install as soon as the download is `Ready`.
    apply_when_ready: bool,
    /// The running download goes to Downloads (a manual install).
    download_to: DownloadTo,
    /// The release being installed, for the error of a failed install.
    applying: Option<Box<OfferedRelease>>,
    /// How the offered release installs (the build's capability, unless the release rules
    /// it out).
    release_install: InstallCapability,
    /// The verified in-place update the runtime holds (the last `Ready`), kept while a newer
    /// one downloads: it is what gets installed when the newer one cannot be had (#740).
    staged: Option<Box<OfferedRelease>>,
    /// An install (`relaunch`) waits for the check made just before it.
    apply_after_check: Option<bool>,
    /// An install (`relaunch`) waits for the running download of a newer release; if it
    /// fails, [`UpdateState::staged`] is installed.
    apply_after_download: Option<bool>,
    /// A newer release was seen while a download ran: check again once it ends.
    look_again: bool,
    /// The feed went back below the release downloading (a withdrawn release): it is not
    /// staged when it finishes.
    withdrawn: Option<ReleaseVersion>,
}

impl Default for UpdateState {
    fn default() -> Self {
        Self {
            // Until the runtime says what this build is, nothing happens.
            status: UpdateStatus::Disabled(DisabledReason::DevBuild),
            settings_view: UpdateSettings::default(),
            failures_by_version: BTreeMap::new(),
            next_check: None,
            confirm_restart: false,
            manual_result: None,
            error_open: false,
            stable_published: None,
            changelog_expanded: false,
            changelog: Vec::new(),
            build: None,
            install: InstallCapability::Restart,
            install_location: None,
            pending_check: None,
            before_check: None,
            backoff: None,
            last_checked_ms: None,
            apply_when_ready: false,
            download_to: DownloadTo::Staging,
            applying: None,
            release_install: InstallCapability::Restart,
            staged: None,
            apply_after_check: None,
            apply_after_download: None,
            look_again: false,
            withdrawn: None,
        }
    }
}

impl UpdateState {
    /// What the runtime said this build is; `None` before [`UpdateEvent::Started`].
    #[must_use]
    pub fn build(&self) -> Option<&BuildInfo> {
        self.build.as_ref()
    }

    /// The changelog of the last manifest fetched, newest version first.
    #[must_use]
    pub fn changelog(&self) -> &[ChangelogVersion] {
        &self.changelog
    }

    /// Keeps the changelog of a manifest just fetched (none: a 404). A different one folds
    /// "What's new" again.
    fn take_changelog(&mut self, manifest: Option<&Manifest>) {
        let changelog = manifest.map(|m| m.changelog.clone()).unwrap_or_default();
        if changelog != self.changelog {
            self.changelog = changelog;
            self.changelog_expanded = false;
        }
    }

    /// Where the running app is installed, as [`UpdateEvent::Started`] said.
    #[must_use]
    pub fn install_location(&self) -> Option<&str> {
        self.install_location.as_deref()
    }

    /// The channel followed: the setting, else the build's.
    #[must_use]
    pub fn channel(&self) -> Channel {
        self.settings_view
            .channel
            .or_else(|| self.build.as_ref().map(|build| build.channel))
            .unwrap_or(Channel::Nightly)
    }

    /// The release the status is about, if any.
    #[must_use]
    pub fn release(&self) -> Option<&OfferedRelease> {
        match &self.status {
            UpdateStatus::Available { release, .. }
            | UpdateStatus::Downloading { release, .. }
            | UpdateStatus::Ready { release, .. } => Some(release),
            UpdateStatus::Failed { release, .. } => release.as_deref(),
            UpdateStatus::Applying { .. } => self.applying.as_deref(),
            _ => None,
        }
    }

    /// The verified update waiting to be installed in place, also while a newer one
    /// downloads to replace it.
    #[must_use]
    pub fn staged(&self) -> Option<&OfferedRelease> {
        self.staged.as_deref()
    }

    /// An install waits for its re-check or for the download of a newer release (on quit
    /// only the latter: the runtime keeps going until it is decided, for a bounded time, then
    /// sends [`UpdateEvent::QuitDeadline`]).
    #[must_use]
    pub fn waiting_to_install(&self) -> bool {
        self.apply_after_check.is_some() || self.apply_after_download.is_some()
    }

    /// The button stops the newer release's download and installs the staged update instead.
    #[must_use]
    pub fn can_skip_download(&self) -> bool {
        matches!(
            self.status,
            UpdateStatus::Downloading {
                user_started: true,
                ..
            }
        ) && self.apply_after_download.is_some()
            && self.staged.is_some()
    }

    /// Something verified can be installed now: `Ready`, or a newer release downloading while
    /// a verified one waits.
    fn installable(&self) -> bool {
        match &self.status {
            UpdateStatus::Ready { .. } => true,
            UpdateStatus::Downloading { .. } => self.staged.is_some(),
            _ => false,
        }
    }

    fn enabled(&self) -> bool {
        !matches!(self.status, UpdateStatus::Disabled(_))
    }

    /// Reduces one event. `in_call`: the user is connected to voice or streams, so the
    /// button asks before restarting.
    pub(crate) fn reduce(&mut self, event: &CoreEvent, in_call: bool, effects: &mut Effects<'_>) {
        match event {
            CoreEvent::Persisted(PersistResult::Loaded { settings, .. }) => {
                self.settings_view = settings.update;
            }
            CoreEvent::Update(event) => self.on_event(event, in_call, effects),
            CoreEvent::User(UserAction::Update(action)) => {
                self.on_action(*action, in_call, effects);
            }
            CoreEvent::Timer(id) if self.next_check == Some(*id) => {
                self.next_check = None;
                self.on_timer(effects);
            }
            _ => {}
        }
    }

    fn on_event(&mut self, event: &UpdateEvent, in_call: bool, effects: &mut Effects<'_>) {
        match event {
            UpdateEvent::Started {
                build,
                install,
                install_location,
                now_ms: _,
            } => {
                self.install_location.clone_from(install_location);
                self.on_started(build, *install, effects);
            }
            UpdateEvent::FeedUnavailable => {
                self.next_check = None;
                self.pending_check = None;
                self.status = UpdateStatus::Disabled(DisabledReason::NoFeed);
            }
            UpdateEvent::Checked {
                channel,
                result,
                now_ms,
            } => self.on_checked(*channel, result, *now_ms, effects),
            UpdateEvent::Progress {
                received: r,
                total: t,
            } => {
                if let UpdateStatus::Downloading {
                    received, total, ..
                } = &mut self.status
                {
                    *received = *r;
                    *total = *t;
                }
            }
            UpdateEvent::Downloaded(result) => self.on_downloaded(result, in_call, effects),
            UpdateEvent::ApplyFailed(UpdateError::Busy) => {
                if matches!(self.status, UpdateStatus::Applying { .. }) {
                    tracing::info!("another copy of the app is updating; leaving it to it");
                    self.applying = None;
                    self.settle();
                }
            }
            UpdateEvent::ApplyFailed(error) => {
                if let UpdateStatus::Applying { relaunch } = self.status {
                    tracing::warn!(?error, "installing the update failed");
                    self.status = UpdateStatus::Failed {
                        error: error.clone(),
                        during: UpdatePhase::Apply,
                        release: self.applying.take(),
                        user_started: relaunch,
                    };
                }
            }
            UpdateEvent::Quitting => self.on_quitting(effects),
            UpdateEvent::QuitDeadline => {
                let after_check = self.apply_after_check.take();
                let after_download = self.apply_after_download.take();
                if let Some(relaunch) = after_check.or(after_download) {
                    tracing::info!("no newer update in time; installing the downloaded one");
                    self.pending_check = None;
                    if matches!(self.status, UpdateStatus::Downloading { .. }) {
                        effects.push(Effect::Update(UpdateCommand::CancelDownload));
                    }
                    self.look_again = false;
                    self.withdrawn = None;
                    self.apply_staged(relaunch, effects);
                }
            }
        }
    }

    /// The window is closing (#740, #744). Nothing staged: nothing happens and nothing is
    /// fetched. Otherwise the staged update is installed without a relaunch, at once: no
    /// check and no new download at quit (the next run fetches anything newer). Only a newer
    /// download already running is waited for, for the bounded time the runtime gives it
    /// ([`UpdateEvent::QuitDeadline`]). An install the user asked for (the button, "Restart")
    /// counts even with `automatic` off, but never relaunches once the window is closed.
    /// A download the quit does not wait for is stopped, so it cannot keep the closed app
    /// alive (#744 W1).
    fn on_quitting(&mut self, effects: &mut Effects<'_>) {
        let asked = self.apply_after_check.is_some() || self.apply_after_download.is_some();
        let installs = self.staged.is_some() && (self.settings_view.automatic || asked);
        let waits = installs
            && matches!(self.status, UpdateStatus::Downloading { .. })
            && self.download_to == DownloadTo::Staging;
        if matches!(self.status, UpdateStatus::Downloading { .. }) && !waits {
            tracing::info!("quitting: stopping the update download");
            effects.push(Effect::Update(UpdateCommand::CancelDownload));
            self.apply_when_ready = false;
            self.apply_after_download = None;
            self.look_again = false;
            self.withdrawn = None;
            self.settle();
        }
        if !installs {
            return;
        }
        match self.status {
            UpdateStatus::Disabled(_) => {}
            UpdateStatus::Applying { .. } => {
                // Waiting for the re-check of the button: install now, no relaunch.
                if self.apply_after_check.take().is_some() {
                    self.pending_check = None;
                    self.apply_staged(false, effects);
                }
            }
            UpdateStatus::Downloading { .. } if self.download_to == DownloadTo::Staging => {
                self.apply_when_ready = false;
                self.apply_after_download = Some(false);
            }
            _ => self.apply_staged(false, effects),
        }
    }

    /// Back to where the updater rests: the staged update `Ready`, else idle.
    fn settle(&mut self) {
        self.status = match &self.staged {
            Some(staged) => UpdateStatus::Ready {
                release: staged.clone(),
                install: InstallCapability::Restart,
            },
            None => UpdateStatus::Idle {
                last_checked_ms: self.last_checked_ms,
            },
        };
    }

    fn on_started(
        &mut self,
        build: &BuildInfo,
        install: InstallCapability,
        effects: &mut Effects<'_>,
    ) {
        self.build = Some(build.clone());
        self.install = install;
        self.next_check = None;
        self.pending_check = None;
        if build.version.is_none() {
            self.status = UpdateStatus::Disabled(DisabledReason::DevBuild);
            return;
        }
        if build.platform.is_none() {
            self.status = UpdateStatus::Disabled(DisabledReason::NoPlatform);
            return;
        }
        self.status = UpdateStatus::Idle {
            last_checked_ms: None,
        };
        self.next_check = Some(effects.schedule(FIRST_CHECK_DELAY));
    }

    fn on_timer(&mut self, effects: &mut Effects<'_>) {
        match self.status {
            UpdateStatus::Disabled(_) => {}
            // Busy: look again later. A waiting or downloading update is checked too: a newer
            // release replaces it (#740).
            UpdateStatus::Checking { .. } | UpdateStatus::Applying { .. } => {
                self.next_check = Some(effects.schedule(CHECK_INTERVAL));
            }
            _ => self.check(false, effects),
        }
    }

    /// Asks for the followed channel's manifest.
    fn check(&mut self, manual: bool, effects: &mut Effects<'_>) {
        let channel = self.channel();
        self.pending_check = Some((channel, manual));
        let quiet = matches!(
            self.status,
            UpdateStatus::Idle { .. }
                | UpdateStatus::UpToDate { .. }
                | UpdateStatus::Checking { .. }
                | UpdateStatus::Failed { .. }
        );
        if manual || quiet {
            // An offered release stays visible during a background check.
            let previous = std::mem::replace(&mut self.status, UpdateStatus::Checking { manual });
            self.before_check = Some(match previous {
                UpdateStatus::Checking { .. } | UpdateStatus::Failed { .. } => UpdateStatus::Idle {
                    last_checked_ms: self.last_checked_ms,
                },
                other => other,
            });
        } else {
            self.before_check = None;
        }
        effects.push(Effect::Update(UpdateCommand::Check { channel }));
    }

    fn on_checked(
        &mut self,
        channel: Channel,
        result: &Result<Option<Manifest>, UpdateError>,
        now_ms: u64,
        effects: &mut Effects<'_>,
    ) {
        if channel == Channel::Stable && result.is_ok() {
            self.stable_published = Some(matches!(result, Ok(Some(_))));
        }
        let Some((pending, manual)) = self.pending_check else {
            tracing::debug!("dropping an update check nobody waits for");
            return;
        };
        if pending != channel {
            tracing::debug!(%channel, "dropping the check of a channel no longer followed");
            return;
        }
        self.pending_check = None;
        if let Some(relaunch) = self.apply_after_check.take() {
            self.checked_before_install(relaunch, result, now_ms, effects);
            return;
        }
        let before = self.before_check.take();
        match result {
            Err(error) => {
                if manual {
                    self.status = UpdateStatus::Failed {
                        error: error.clone(),
                        during: UpdatePhase::Check,
                        release: None,
                        user_started: true,
                    };
                    self.next_check = Some(effects.schedule(CHECK_INTERVAL));
                } else {
                    tracing::info!(?error, "update check failed; retrying later");
                    if let Some(before) = before {
                        self.status = before;
                    }
                    let delay = self
                        .backoff
                        .map_or(BACKOFF_START, |last| (last * 2).min(CHECK_INTERVAL));
                    self.backoff = Some(delay);
                    self.next_check = Some(effects.schedule(delay));
                }
            }
            Ok(manifest) => {
                self.backoff = None;
                self.last_checked_ms = Some(now_ms);
                self.take_changelog(manifest.as_ref());
                self.next_check = Some(effects.schedule(CHECK_INTERVAL));
                self.take_manifest(manifest.as_ref(), now_ms, effects);
            }
        }
    }

    /// What a manifest offers this build: `None` before `Started`, else up to date (with the
    /// feed's version) or a newer release and how it installs.
    fn judge(&self, manifest: Option<&Manifest>) -> Option<Verdict> {
        let build = self.build.as_ref()?;
        let (Some(current), Some(platform)) = (build.version, build.platform.as_ref()) else {
            return None;
        };
        let Some(manifest) = manifest else {
            return Some(Verdict::UpToDate(None));
        };
        let same_commit = !build.commit.is_empty()
            && !manifest.commit.is_empty()
            && (manifest.commit.starts_with(&build.commit)
                || build.commit.starts_with(&manifest.commit));
        if manifest.version == current && !same_commit {
            tracing::warn!(version = %current, "the feed's release has this version but another commit");
        }
        if manifest.version <= current || same_commit {
            return Some(Verdict::UpToDate(Some(manifest.version)));
        }
        let Some(asset) = manifest.asset_for(platform) else {
            tracing::info!(%platform, version = %manifest.version, "the release has no asset for this platform");
            return Some(Verdict::UpToDate(None));
        };
        let install = if manifest
            .minimum_version
            .is_some_and(|minimum| minimum > current)
        {
            InstallCapability::Manual(ManualReason::BelowMinimumVersion)
        } else if matches!(asset.kind, AssetKind::Unknown(_)) {
            InstallCapability::Manual(ManualReason::UnknownKind)
        } else {
            self.install
        };
        let release = Box::new(OfferedRelease {
            version: manifest.version,
            channel: manifest.channel,
            commit: manifest.commit.clone(),
            notes_url: manifest.notes_url.clone(),
            asset: asset.clone(),
        });
        Some(Verdict::Newer(release, install))
    }

    fn blocked(&self, version: ReleaseVersion) -> bool {
        self.failures_by_version
            .get(&version)
            .is_some_and(|failures| *failures >= MAX_VERIFY_FAILURES)
    }

    /// Decides what a manifest means for this build.
    fn take_manifest(
        &mut self,
        manifest: Option<&Manifest>,
        now_ms: u64,
        effects: &mut Effects<'_>,
    ) {
        let Some(verdict) = self.judge(manifest) else {
            return;
        };
        // A running download is never replaced (#744): note what the feed says and look
        // again when it ends.
        if let UpdateStatus::Downloading { release, .. } = &self.status {
            let running = release.version;
            match &verdict {
                Verdict::Newer(newer, _) if newer.version > running => {
                    self.look_again = true;
                    self.withdrawn = None;
                }
                Verdict::Newer(same, _) if same.version == running => self.withdrawn = None,
                // The feed went back below it: a withdrawn release is not staged.
                Verdict::Newer(..) | Verdict::UpToDate(Some(_)) => self.withdrawn = Some(running),
                // No release (404) or none for this platform says nothing about it.
                Verdict::UpToDate(None) => {}
            }
            return;
        }
        let (release, install) = match verdict {
            Verdict::UpToDate(latest) => {
                // Never backwards: an update already verified stays (a feed moved back).
                self.status = match &self.staged {
                    Some(staged) => UpdateStatus::Ready {
                        release: staged.clone(),
                        install: InstallCapability::Restart,
                    },
                    None => UpdateStatus::UpToDate {
                        checked_ms: now_ms,
                        latest,
                    },
                };
                return;
            }
            Verdict::Newer(release, install) => (release, install),
        };
        // Not newer than the update waiting to be installed: keep that one.
        if self
            .staged
            .as_ref()
            .is_some_and(|staged| release.version <= staged.version)
        {
            self.settle();
            return;
        }
        self.release_install = install;
        let blocked = self.blocked(release.version);
        if self.settings_view.automatic && install == InstallCapability::Restart && !blocked {
            self.download(release, false, effects);
        } else if self.staged.is_some() {
            // The waiting update stays visible; the button checks again and fetches the newer
            // one when it can (#744 m4).
            self.settle();
        } else {
            self.status = UpdateStatus::Available { release, install };
        }
    }

    /// The answer to the check made just before installing: a newer release that can be
    /// installed in place is downloaded and installed instead; anything else (no newer
    /// release, an error, offline) installs the staged update.
    fn checked_before_install(
        &mut self,
        relaunch: bool,
        result: &Result<Option<Manifest>, UpdateError>,
        now_ms: u64,
        effects: &mut Effects<'_>,
    ) {
        self.before_check = None;
        self.next_check = Some(effects.schedule(CHECK_INTERVAL));
        let newer = match result {
            Ok(manifest) => {
                self.backoff = None;
                self.last_checked_ms = Some(now_ms);
                self.take_changelog(manifest.as_ref());
                match self.judge(manifest.as_ref()) {
                    Some(Verdict::Newer(release, InstallCapability::Restart))
                        if self
                            .staged
                            .as_ref()
                            .is_some_and(|staged| release.version > staged.version)
                            && !self.blocked(release.version) =>
                    {
                        Some(release)
                    }
                    _ => None,
                }
            }
            Err(error) => {
                tracing::info!(
                    ?error,
                    "cannot check again before installing; installing the downloaded update"
                );
                None
            }
        };
        match newer {
            Some(release) => {
                tracing::info!(version = %release.version, "a newer release is out; installing it instead");
                self.release_install = InstallCapability::Restart;
                self.apply_after_download = Some(relaunch);
                self.download(release, relaunch, effects);
            }
            None => self.apply_staged(relaunch, effects),
        }
    }

    fn download(
        &mut self,
        release: Box<OfferedRelease>,
        user_started: bool,
        effects: &mut Effects<'_>,
    ) {
        let to = if self.release_install == InstallCapability::Restart {
            DownloadTo::Staging
        } else {
            DownloadTo::Downloads
        };
        self.download_to = to;
        self.apply_when_ready = user_started && to == DownloadTo::Staging;
        self.status = UpdateStatus::Downloading {
            release: release.clone(),
            received: 0,
            total: release.asset.size,
            user_started,
        };
        effects.push(Effect::Update(UpdateCommand::Download { release, to }));
    }

    fn on_downloaded(
        &mut self,
        result: &Result<DownloadedFile, UpdateError>,
        in_call: bool,
        effects: &mut Effects<'_>,
    ) {
        let UpdateStatus::Downloading {
            release,
            user_started,
            ..
        } = &self.status
        else {
            tracing::debug!("dropping the end of a download nobody waits for");
            return;
        };
        let (release, user_started) = (release.clone(), *user_started);
        if let Ok(file) = result
            && file.version != release.version
        {
            tracing::warn!(got = %file.version, want = %release.version, "a download of another version; ignored");
            return;
        }
        let look_again = std::mem::take(&mut self.look_again);
        let withdrawn = self.withdrawn.take() == Some(release.version);
        match result {
            Ok(file) => {
                self.failures_by_version.remove(&release.version);
                if self.download_to == DownloadTo::Downloads {
                    self.manual_result = Some(ManualDownload {
                        path_display: file.location_display.clone(),
                    });
                    let install = self.release_install;
                    self.status = UpdateStatus::Available { release, install };
                    return;
                }
                if withdrawn {
                    // The feed went back below it meanwhile: never installed (#744 B2).
                    tracing::info!(version = %release.version, "the feed withdrew this release; it is not installed");
                    effects.push(Effect::Update(UpdateCommand::Keep {
                        version: self.staged.as_ref().map(|staged| staged.version),
                    }));
                    self.apply_when_ready = false;
                    match self.apply_after_download.take() {
                        Some(relaunch) if self.staged.is_some() => {
                            self.apply_staged(relaunch, effects);
                        }
                        _ => self.settle(),
                    }
                    return;
                }
                self.staged = Some(release.clone());
                // Both sides agree on the update to install before anything is removed.
                effects.push(Effect::Update(UpdateCommand::Keep {
                    version: Some(release.version),
                }));
                self.status = UpdateStatus::Ready {
                    release,
                    install: InstallCapability::Restart,
                };
                if let Some(relaunch) = self.apply_after_download.take() {
                    // Checked just before: install it now.
                    self.apply_when_ready = false;
                    self.apply_staged(relaunch, effects);
                } else if std::mem::take(&mut self.apply_when_ready) {
                    self.click_ready(in_call, effects);
                } else if look_again {
                    self.check(false, effects);
                }
            }
            Err(UpdateError::Busy) => {
                // Another copy of the app is updating: leave it to it, silently. A click keeps
                // its button ("Update available", clickable again) rather than losing it
                // (#744 m6).
                tracing::info!(version = %release.version, "another copy of the app is updating; not downloading here");
                self.apply_when_ready = false;
                self.apply_after_download = None;
                if user_started && self.staged.is_none() {
                    let install = self.release_install;
                    self.status = UpdateStatus::Available { release, install };
                } else {
                    self.settle();
                }
            }
            Err(error) => {
                if *error == UpdateError::Verify {
                    *self.failures_by_version.entry(release.version).or_insert(0) += 1;
                }
                self.apply_when_ready = false;
                if let Some(relaunch) = self.apply_after_download.take()
                    && self.staged.is_some()
                {
                    tracing::info!(?error, version = %release.version, "the newer update did not download; installing the one already downloaded");
                    self.apply_staged(relaunch, effects);
                    return;
                }
                if let Some(staged) = self.staged.clone().filter(|_| !user_started) {
                    tracing::info!(?error, version = %release.version, "background download failed; the downloaded update stays ready");
                    self.status = UpdateStatus::Ready {
                        release: staged,
                        install: InstallCapability::Restart,
                    };
                } else if user_started {
                    self.status = UpdateStatus::Failed {
                        error: error.clone(),
                        during: UpdatePhase::Download,
                        release: Some(release),
                        user_started: true,
                    };
                    return;
                } else {
                    tracing::info!(?error, version = %release.version, "background download failed; retrying at the next check");
                    self.status = UpdateStatus::Idle {
                        last_checked_ms: self.last_checked_ms,
                    };
                }
                if look_again {
                    self.check(false, effects);
                }
            }
        }
    }

    fn on_action(&mut self, action: UpdateAction, in_call: bool, effects: &mut Effects<'_>) {
        // Where the app is installed is worth showing whether or not it updates itself.
        match action {
            UpdateAction::OpenInstallLocation => {
                if self.install_location.is_some() {
                    effects.push(Effect::Update(UpdateCommand::OpenInstallLocation));
                }
                return;
            }
            UpdateAction::ShowAllChanges(all) => {
                self.changelog_expanded = all;
                return;
            }
            UpdateAction::OpenIssue(number) => {
                // The app's own issue tracker, built from the number: no link warning, as
                // "What's new" of the release page.
                match issue_url(number) {
                    Some(url) => effects.push(Effect::OpenUrl(url)),
                    None => tracing::debug!(number, "not an issue number; not opened"),
                }
                return;
            }
            UpdateAction::OpenReleases => {
                effects.push(Effect::OpenUrl(
                    url::Url::parse("https://github.com/nueidris/flaxative/releases")
                        .expect("static releases URL"),
                ));
                return;
            }
            _ => {}
        }
        if !self.enabled() {
            return;
        }
        match action {
            UpdateAction::OpenInstallLocation
            | UpdateAction::ShowAllChanges(_)
            | UpdateAction::OpenIssue(_) => {}
            UpdateAction::OpenReleases => unreachable!("handled above"),
            UpdateAction::ButtonClicked => self.click(in_call, effects),
            UpdateAction::CheckNow => {
                if !matches!(
                    self.status,
                    UpdateStatus::Checking { manual: true }
                        | UpdateStatus::Downloading { .. }
                        | UpdateStatus::Applying { .. }
                ) {
                    self.error_open = false;
                    self.check(true, effects);
                }
            }
            UpdateAction::SetChannel(channel) => {
                let before = self.channel();
                self.settings_view.channel = Some(channel);
                if channel != before {
                    self.switch_channel(channel, effects);
                }
            }
            UpdateAction::SetAutomatic(automatic) => self.settings_view.automatic = automatic,
            UpdateAction::ConfirmRestart => {
                if std::mem::take(&mut self.confirm_restart) && self.installable() {
                    self.begin_apply(true, effects);
                }
            }
            UpdateAction::CancelRestart => self.confirm_restart = false,
            UpdateAction::DismissError => {
                self.error_open = false;
                self.manual_result = None;
                if let UpdateStatus::Failed { release, .. } = &self.status {
                    self.status = match release {
                        Some(release) => UpdateStatus::Available {
                            install: self.release_install,
                            release: release.clone(),
                        },
                        // A staged update is still there (#744 m3).
                        None => match &self.staged {
                            Some(staged) => UpdateStatus::Ready {
                                release: staged.clone(),
                                install: InstallCapability::Restart,
                            },
                            None => UpdateStatus::Idle {
                                last_checked_ms: self.last_checked_ms,
                            },
                        },
                    };
                }
            }
            UpdateAction::OpenNotes => {
                if let Some(url) = self.release().and_then(|release| release.notes_url.clone())
                    && matches!(url.scheme(), "http" | "https")
                {
                    effects.push(Effect::OpenUrl(url));
                }
            }
            UpdateAction::RevealDownload => {
                if self.manual_result.is_some() {
                    effects.push(Effect::Update(UpdateCommand::RevealDownload));
                }
            }
        }
    }

    fn click(&mut self, in_call: bool, effects: &mut Effects<'_>) {
        if self.can_skip_download() {
            // Stop the newer download; install the update already verified (#744 m2).
            let relaunch = self.apply_after_download.take().unwrap_or(true);
            tracing::info!("the user stopped the newer download; installing the downloaded update");
            effects.push(Effect::Update(UpdateCommand::CancelDownload));
            self.look_again = false;
            self.withdrawn = None;
            self.apply_staged(relaunch, effects);
            return;
        }
        match &self.status {
            UpdateStatus::Available { release, .. } => {
                let release = release.clone();
                self.download(release, true, effects);
            }
            UpdateStatus::Ready { .. }
            | UpdateStatus::Downloading {
                user_started: false,
                ..
            } => self.click_ready(in_call, effects),
            UpdateStatus::Failed {
                release,
                user_started: true,
                ..
            } => {
                if !self.error_open {
                    self.error_open = true;
                    return;
                }
                // "Try again".
                self.error_open = false;
                match release {
                    Some(release) => {
                        let release = release.clone();
                        self.download(release, true, effects);
                    }
                    None => self.check(true, effects),
                }
            }
            _ => {}
        }
    }

    /// The button on `Ready` (or on a newer release downloading while one is ready): ask
    /// first during a call, else install and restart.
    fn click_ready(&mut self, in_call: bool, effects: &mut Effects<'_>) {
        if !self.installable() {
            return;
        }
        if in_call {
            self.confirm_restart = true;
        } else {
            self.begin_apply(true, effects);
        }
    }

    /// The user (or the quit) asked to install. A newer release already downloading is
    /// waited for; otherwise the feed is checked once more first (#740).
    fn begin_apply(&mut self, relaunch: bool, effects: &mut Effects<'_>) {
        self.confirm_restart = false;
        match &mut self.status {
            UpdateStatus::Downloading { user_started, .. } if self.staged.is_some() => {
                *user_started |= relaunch;
                self.apply_when_ready = false;
                self.apply_after_download = Some(relaunch);
            }
            UpdateStatus::Ready { release, .. } => {
                self.applying = Some(release.clone());
                self.status = UpdateStatus::Applying { relaunch };
                self.apply_after_check = Some(relaunch);
                let channel = self.channel();
                self.pending_check = Some((channel, false));
                self.before_check = None;
                effects.push(Effect::Update(UpdateCommand::Check { channel }));
            }
            _ => {}
        }
    }

    /// Installs the staged update.
    fn apply_staged(&mut self, relaunch: bool, effects: &mut Effects<'_>) {
        match self.staged.clone() {
            Some(release) => {
                self.applying = Some(release);
                self.apply(relaunch, effects);
            }
            None => self.idle(),
        }
    }

    /// Installs [`UpdateState::applying`]'s release.
    fn apply(&mut self, relaunch: bool, effects: &mut Effects<'_>) {
        self.confirm_restart = false;
        let Some(version) = self.applying.as_ref().map(|release| release.version) else {
            self.settle();
            return;
        };
        self.status = UpdateStatus::Applying { relaunch };
        effects.push(Effect::Update(UpdateCommand::Apply { version, relaunch }));
    }

    /// A channel change: drop what the other channel offered and check the new one now.
    fn switch_channel(&mut self, channel: Channel, effects: &mut Effects<'_>) {
        match &self.status {
            UpdateStatus::Downloading { release, .. } if release.channel != channel => {
                effects.push(Effect::Update(UpdateCommand::CancelDownload));
                self.idle();
            }
            UpdateStatus::Available { release, .. } | UpdateStatus::Ready { release, .. }
                if release.channel != channel =>
            {
                self.idle();
            }
            UpdateStatus::Failed { .. } => self.idle(),
            // Installing: too late to change anything.
            UpdateStatus::Applying { .. } => return,
            _ => {}
        }
        if self
            .staged
            .as_ref()
            .is_some_and(|staged| staged.channel != channel)
        {
            self.staged = None;
        }
        self.confirm_restart = false;
        self.apply_when_ready = false;
        self.apply_after_download = None;
        self.look_again = false;
        self.withdrawn = None;
        self.error_open = false;
        self.check(false, effects);
    }

    fn idle(&mut self) {
        self.status = UpdateStatus::Idle {
            last_checked_ms: self.last_checked_ms,
        };
    }
}

//! The effect runtime: the one place where the store meets the outside world.
//!
//! [`Runtime::start`] spawns a tokio task that owns the [`Client`] (the machine and every
//! account) and its runtimes (multi-instance plan, Task 13): one machine runtime
//! (`machine_rt.rs`) and one account link per account (`account_link.rs`, each with its own
//! API client, gateway, epoch and generation). It receives
//! [`ClientEvent`]s (the UI's [`CoreEvent`]s through the returned sender as
//! `ClientEvent::Front`, others through [`Handle::client_events`], I/O through an internal
//! queue; each queue keeps its own order, but there is none between the queues), feeds each
//! to [`Client::apply`] and executes the [`Effect`]s that come back, in order; each effect's
//! kind (`flaxative_core::effect_scope`) says whether it is the machine's (executed once by the
//! machine runtime) or the account's its key names (executed by that account's link), and a
//! timer comes back to whoever started it:
//!
//! | Effect | Executed by |
//! |---|---|
//! | `Api` | `fluxer-api`, one task per request; message writes go through one queue so they reach the server in the order they were made |
//! | `ConnectGateway`, `DisconnectGateway`, `SendGateway` | one task per connection driving a `fluxer_gateway::Connection` |
//! | `Persist` | a blocking worker owning local storage (`storage_rt.rs`), strictly in order |
//! | `Schedule` | `tokio::time::sleep` |
//! | `OpenUrl` | the link opener of [`Desktop::with_link_opener`] (`main`: the system's); none: nothing opens |
//! | `Notify` | the author's avatar fetched through the image cache ([`Runtime::with_images`]), then a blocking worker owning the `flaxative_platform::Notifier`; a click on a notification comes back for the account it is of as `ClientAction::NotificationClicked` |
//! | `Window` | the window's controls ([`Desktop::with_window`]): raised on a notification click |
//! | `Voice`, `Audio` | the voice session and the audio engine ([`VoiceBackend`]); see `voice_rt.rs` |
//! | `Capture` | the screen and stream audio capture ([`CaptureBackend`]) on a worker thread; see `capture_rt.rs` |
//! | `Camera` | the camera ([`CameraBackend`]) on a worker thread; its frames to the `FrameBus` and, while published, the voice session; see `camera_rt.rs` |
//! | `Upload` | one task per message sent with files, multipart or presigned; see `upload_rt.rs` |
//! | `Clipboard`, `OpenFileDialog` | the desktop services of [`Desktop`]; see `desktop_rt.rs` |
//! | `Overlay` | the in-game overlay's thread ([`Runtime::with_overlay`]); see `overlay_rt.rs`, which also follows the store once per batch of its loop (#1083) |
//! | `Games` | game detection's thread ([`Runtime::with_games`]); see `games_rt.rs` |
//! | `ForgetMedia` | the image cache of [`Runtime::with_images`] (`ImageLoader::forget`: memory and disk) on the blocking pool; the UI's image map follows at its next snapshot; see `machine_rt.rs` |
//! | `Streamer` | streaming privacy's capture-program detector, on its own thread while "auto enable" is on; see `streamer_rt.rs` |
//! | `Media` | the video players (`flaxative-media-playback`), their sound in the audio engine and their pictures on the [`FrameBus`]; see `media_rt.rs` |
//! | `Update` | the updater runtime: feed checks, downloads, installs; see `update_rt.rs` |
//!
//! The daily-use requests (guild settings, read-state acks, relationships, invites, guilds,
//! member voice moderation, reports, notes, group DM icons) are made in `dailyuse_rt.rs`,
//! which also sends `CoreEvent::Idle` every 15 s ([`Runtime::with_idle`]) and, on the same
//! tick, `CoreEvent::SystemUtcOffset` when the system's UTC offset changes
//! ([`Runtime::with_utc_offset`]).
//!
//! The user settings' requests and `Effect::Settings` go through `account_rt.rs` (the account,
//! security, devices, authorized apps, the authenticator secret) and `settings_rt.rs` (the
//! write queue, voice activity, the data requests). After a password change the runtime uses
//! the new token in place of the store's old one ([`account_rt::TokenSwap`]): the API client,
//! the keyring, then the gateway (Settings spec §8.2).
//!
//! Stream previews (`ApiRequest::UploadStreamPreview`, `FetchStreamPreview`) go through
//! `preview_rt.rs`, between the REST client and the [`FrameBus`] the handle shares with the
//! window ([`Handle::frame_bus`]).
//!
//! Results come back as events. After every batch of events the new state is published as a
//! [`ClientSnapshot`] and, for the account shown, an [`AppSnapshot`], on two `watch` channels
//! ([`Handle::client_snapshots`], [`Handle::snapshots`]). After every event the voice status is published on
//! the local status API (`flaxative-status-api`), which follows the "Companion apps" setting.
//!
//! When the store installs an update (`UpdateCommand::Apply`), the runtime stops as for a
//! closed window and the installer runs after the shutdown ([`Handle::stopped_for_update`]).
//! Closing the window (or the event senders going away) first tells the store
//! (`UpdateEvent::Quitting`), so a ready update installs on quit. Quitting fetches nothing; only
//! a newer release's download already running is waited for (#740, #744): the runtime
//! keeps handling the updater's events until that is decided, at most until
//! [`QUIT_INSTALL_LIMIT`] after the quit began, or until the user insists (a second Ctrl-C,
//! SIGTERM, [`QuitInterrupter::interrupt`]); then it sends `UpdateEvent::QuitDeadline`. The
//! signals are heard from before the quit began ([`QuitSignals`], handed over by `supervise`,
//! #1558).

use std::future::Future;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use flaxative_core::chat::{ArchivedBefore, ArchivedKind};
use flaxative_core::shell::companion::{CompanionOp, companion_action};
use flaxative_core::shell::{ActivationToken, InstanceMessage, ShellCommand, ShellEvent};
use flaxative_core::update::{InstallCapability, UpdateCommand, UpdateEvent, UpdateStatus};
use flaxative_core::voice::MediaPurpose;
use flaxative_core::{
    AccountKey, ApiRequest, ApiResult, App, Client, ClientAction, ClientEvent, ClientLoad,
    ClientSnapshot, CoreConfig, CoreError, CoreEvent, Effect, EffectId, GatewayState,
    LocalSettings, Notification, NotificationScope, PersistOp, PersistResult, Scope, WindowCommand,
    effect_scope,
};
use flaxative_platform::NotificationIcon;
use flaxative_platform::keep_awake::KeepAwake;
use flaxative_platform::media_source::MediaHttp;
use flaxative_platform::single_instance::InstanceListener;
use flaxative_platform::{
    KeyringStore, Notifier, OnClick, Paths, SilentNotifier, TokenStore, settings,
};
use flaxative_status_api::{AppInfo, StatusApi, StatusApiConfig};
use flaxative_ui::images::ImageLoader;
use flaxative_video::FrameBus;
use fluxer_api::{ApiClient, ApiError, FormOutcome, RegisterOutcome, SoundUpload};
use fluxer_gateway::{Connection, ConnectionEvent, FrameTap, GatewayMachine};
use fluxer_proto::gateway::ClientProperties;
use fluxer_proto::models::{ArchivedThreads, ArchivedThreadsQuery, SaveMemeRequest, SearchRequest};
use fluxer_proto::{
    EditMessageRequest, EntranceSoundScope, Envelope, LoginRequest, MessagesQuery, MfaTotpRequest,
    SendMessageRequest, Snowflake, UserProfileQuery,
};
use secrecy::{ExposeSecret, SecretString};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use url::Url;
use uuid::Uuid;

use crate::account_link::{AccountLink, AccountLinks, LinkPersistence, LinkShared};
use crate::account_rt::AccountScope;
use crate::admin_rt::{SudoScope, SudoTokens};
use crate::audio_rt::{Media, Sink};
use crate::camera_rt::{CameraBackend, CameraRuntime};
use crate::capture_rt::{CaptureBackend, CaptureRuntime};
use crate::config::Config;
use crate::dailyuse_rt::{IdleProbe, IdleSources, InputClock, UtcOffsetSource};
use crate::debug_info::{GIT_SHA, VERSION};
use crate::desktop_rt::{Desktop, DesktopRuntime};
use crate::games_rt::{
    DetectorSource, GamesClock, GamesRuntime, GamesServices, GamesWaker, SystemGamesClock,
};
use crate::machine_rt::{MachineParts, MachineRuntime};
use crate::media_rt::MediaRuntime;
use crate::overlay_rt::{
    OverlayClock, OverlayRuntime, OverlayServices, OverlayWaker, RendererFactory, SurfaceSource,
    SystemClock,
};
use crate::preview_rt::Previews;
use crate::record::Recorder;
use crate::shell_rt::{ShellPlatform, ShellRuntime, WindowHostEvents};
use crate::shortcuts_rt::{ShortcutsPlatform, ShortcutsRuntime};
use crate::storage_rt::AccountStorage;
use crate::update_rt::{FeedBase, Installer, Prepared, UpdateRuntime, UpdateSetup};
use crate::upload_rt::{FileReader, UploadReader};
use crate::voice_rt::{VoiceBackend, VoiceRuntime};

/// The prefix of the devserver scenarios that start logged out, at the registration form's
/// way in (`fixtures/scenarios/registration*.toml`).
const REGISTRATION_SCENARIOS: &str = "registration";

/// The prefix of the devserver scenarios that start logged out, at "Forgot your password?"
/// (`fixtures/scenarios/forgot_password*.toml`, #1350).
const FORGOT_PASSWORD_SCENARIOS: &str = "forgot_password";
/// The browser sign-in scenario (#1534), which starts at the login screen too.
const BROWSER_SIGNIN_SCENARIOS: &str = "browser_signin";

/// The state the UI renders: an immutable snapshot of the store. Cloning is a reference
/// count; the runtime copies the store only when it changes while a snapshot is still held.
pub type AppSnapshot = Arc<App>;

/// Capacity of the two public event channels.
const EVENT_QUEUE: usize = 1024;
/// How many queued events are reduced before a snapshot is published.
const MAX_BATCH: usize = 64;
/// How often an idempotent GET is sent before its failure is reported.
const GET_TRIES: u32 = 3;
/// Wait before the second try of a GET; doubled for the third.
const GET_BACKOFF: Duration = Duration::from_millis(500);
/// Wait before the second attempt to open the first gateway socket; doubled per attempt.
const CONNECT_BACKOFF: Duration = Duration::from_secs(1);
/// Longest wait between two such attempts.
const CONNECT_BACKOFF_MAX: Duration = Duration::from_secs(60);
/// How long shutdown waits for the gateway to close and for pending writes to land.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

/// How long after the quit began the install on quit may wait for a newer release's download
/// that was already running; then the update already downloaded is installed (#740, #744).
pub const QUIT_INSTALL_LIMIT: Duration = Duration::from_secs(30);

/// Makes the [`Notifier`] the runtime shows desktop notifications with. It is given the
/// handler to call when a notification is clicked, and runs on the blocking thread that
/// then owns the notifier.
pub type NotifierFactory = Box<dyn FnOnce(OnClick) -> Box<dyn Notifier> + Send>;

/// The effect runtime, not yet running.
pub struct Runtime {
    config: Config,
    /// The instance a start without a command-line one begins on when storage names none
    /// ([`Runtime::with_default_instance`]); none without it (#1556: there is no default
    /// instance, the login screen asks for one).
    default_instance: Option<Url>,
    paths: Paths,
    notifier: NotifierFactory,
    voice: Option<VoiceBackend>,
    capture: Option<CaptureBackend>,
    camera: Option<CameraBackend>,
    desktop: Desktop,
    upload_reader: Option<Arc<dyn UploadReader>>,
    media_http: Option<MediaHttp>,
    /// The template lookup's HTTP layer (#1533); `None`: its own `reqwest` client.
    template_http: Option<Arc<dyn flaxative_platform::template::TemplateHttp>>,
    update_build: Option<flaxative_core::update::BuildInfo>,
    update_installer: Option<(
        Arc<dyn Installer>,
        flaxative_core::update::InstallCapability,
    )>,
    quit_install_limit: Duration,
    images: Option<Arc<dyn ImageLoader>>,
    /// `None`: the system's probe (not with `--devserver`) and the window's last input.
    idle: Option<(Option<IdleProbe>, InputClock)>,
    idle_every: Duration,
    /// `None`: the system's offset (`flaxative_platform::settings::local_utc_offset_minutes`).
    utc_offset: Option<UtcOffsetSource>,
    /// With `--devserver`, read and write the settings file under `paths` (#643).
    devserver_settings: bool,
    /// With `--devserver`, also keep the token and the cache under `paths` (#615).
    devserver_session: bool,
    /// With `--devserver`, the fixtures to serve instead of the repository's.
    devserver_fixtures: Option<PathBuf>,
    /// With `--devserver`, the loopback port to serve on; `0`: an ephemeral one.
    devserver_port: u16,
    /// The identity check's token holder; `None`: one on the system clock.
    sudo_tokens: Option<SudoTokens>,
    /// The desktop shell's platform; `None`: [`ShellPlatform::inert`].
    shell: Option<ShellPlatform>,
    /// The single-instance channel, when this process holds it.
    instance: Option<InstanceListener>,
    /// The window's handles, from the UI's `WindowHost`.
    window_host: Option<WindowHostEvents>,
    /// Global shortcuts' desktop and back ends; `None`: [`ShortcutsPlatform::inert`].
    shortcuts: Option<ShortcutsPlatform>,
    /// Keeps the display awake while sharing, watching or showing a camera (#913); `None`: nothing is kept awake.
    keep_awake: Option<(Arc<dyn KeepAwake>, Vec<Duration>)>,
    /// The in-game overlay's renderer and, for tests, its surfaces ([`Runtime::with_overlay`]).
    overlay: Option<(RendererFactory, Option<SurfaceSource>)>,
    /// The overlay's clock and the test's way to its thread ([`Runtime::with_overlay_clock`]).
    overlay_clock: Option<(Arc<dyn OverlayClock>, OverlayWaker)>,
    /// Game detection ([`Runtime::with_games`]): `Some(None)` is the default source.
    games: Option<Option<DetectorSource>>,
    /// The games thread's clock and the test's way to it ([`Runtime::with_games_clock`]).
    games_clock: Option<(Arc<dyn GamesClock>, GamesWaker)>,
    /// Streaming privacy's detector ([`Runtime::with_streamer_source`]); `None`: the default.
    streamer: Option<crate::streamer_rt::StreamerSource>,
    speech_backend: Option<Arc<dyn crate::speech_rt::Backend>>,
    /// Where the session token is kept ([`Runtime::with_token_store`]); `None`: the OS keyring.
    token_store: Option<Arc<dyn TokenStore>>,
    /// The store's clock ([`Runtime::with_clock`]); `None`: the system clock.
    clock: Option<flaxative_core::notif_settings::Clock>,
}

impl std::fmt::Debug for Runtime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Runtime")
            .field("config", &self.config)
            .field("paths", &self.paths)
            .field("voice", &self.voice)
            .field("capture", &self.capture)
            .field("camera", &self.camera)
            .field("desktop", &self.desktop)
            .finish_non_exhaustive()
    }
}

/// What the runtime task hands back to its owner.
///
/// Dropping the handle stops the runtime at once; [`Handle::shutdown`] stops it cleanly.
#[derive(Debug)]
pub struct Handle {
    snapshots: watch::Receiver<AppSnapshot>,
    /// The whole client, published with every [`AppSnapshot`] (multi-instance plan, Task 12).
    client_snapshots: watch::Receiver<Arc<ClientSnapshot>>,
    /// Events addressed to an account, to the shown one or to the machine.
    client_events: mpsc::Sender<ClientEvent>,
    stop: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
    /// The tokio runtime the task runs on, when [`Runtime::start`] had to make one.
    own_runtime: Option<tokio::runtime::Runtime>,
    status: Option<Arc<StatusApi>>,
    bus: FrameBus,
    /// The devserver's voice script, once the devserver runs.
    #[cfg(feature = "devserver")]
    voice_script: Arc<OnceLock<fluxer_devserver::VoiceScript>>,
    /// The devserver's fake update feed, once the devserver runs.
    #[cfg(feature = "devserver")]
    update_feed: Arc<OnceLock<fluxer_devserver::UpdateFeed>>,
    /// The devserver's presence watch and chat script, once the devserver runs.
    #[cfg(feature = "devserver")]
    devserver_view: Arc<OnceLock<devserver::View>>,
    /// The runtime stopped to install an update.
    updating: Arc<AtomicBool>,
    /// The store asked to quit or restart (`ShellCommand::Quit`, `ShellCommand::Restart`).
    stop_asked: Arc<AtomicBool>,
    /// Ends the install on quit's wait for a newer download.
    quit_interrupt: Arc<tokio::sync::Notify>,
    /// The supervisor's quit signals, for the shutdown ([`Handle::hand_quit_signals`]).
    quit_signals: Arc<Mutex<Option<QuitSignals>>>,
}

/// Ends the wait of the install on quit for a newer download at once, as a second Ctrl-C or
/// SIGTERM does: the update already downloaded is installed and the process ends. Clones share
/// it.
#[derive(Clone, Debug)]
pub struct QuitInterrupter(Arc<tokio::sync::Notify>);

impl QuitInterrupter {
    pub fn interrupt(&self) {
        self.0.notify_one();
    }
}

impl Handle {
    /// The published state. `borrow()` is the latest snapshot; `changed().await` waits for
    /// the next one.
    #[must_use]
    pub fn snapshots(&self) -> watch::Receiver<AppSnapshot> {
        self.snapshots.clone()
    }

    /// The latest snapshot.
    #[must_use]
    pub fn snapshot(&self) -> AppSnapshot {
        AppSnapshot::clone(&self.snapshots.borrow())
    }

    /// The published client: the machine and every account. Published together with
    /// [`Handle::snapshots`], whose store is this snapshot's shown account
    /// ([`ClientSnapshot::shown`]).
    #[must_use]
    pub fn client_snapshots(&self) -> watch::Receiver<Arc<ClientSnapshot>> {
        self.client_snapshots.clone()
    }

    /// Where events for the client go: for one account (`ClientEvent::Account`), for the one
    /// shown (`ClientEvent::Front`, as the sender of [`Runtime::start`] does), for the machine
    /// or about the accounts themselves. Events on this sender are reduced in the order they
    /// were sent, and so are the events on the sender of [`Runtime::start`], but there is no
    /// order between the two senders: when both have events waiting, the runtime takes the
    /// latter's first. A caller whose events must stay in order (a `BringToFront` followed by
    /// a draft for the new front account) sends all of them on this one sender.
    #[must_use]
    pub fn client_events(&self) -> mpsc::Sender<ClientEvent> {
        self.client_events.clone()
    }

    /// Whether the runtime task is still running. It ends when every event sender is gone,
    /// on [`Handle::shutdown`], or when it could not start (the reason is logged).
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.task.as_ref().is_some_and(|task| !task.is_finished())
    }

    /// Where the local status API listens: `127.0.0.1:21863`, or a free port with
    /// `--devserver`. `None` if it could not bind.
    #[must_use]
    pub fn status_api_addr(&self) -> Option<SocketAddr> {
        self.status.as_ref().and_then(|status| status.local_addr())
    }

    /// The latest frame of every video the runtime receives or captures: watched streams
    /// (`Remote { sid }`), the own share (`LocalCapture`), fetched previews
    /// (`Preview { stream_key }`) and the picker's thumbnails (`Source { id }`). The window
    /// draws from it; it never waits for the runtime.
    #[must_use]
    pub fn frame_bus(&self) -> FrameBus {
        self.bus.clone()
    }

    /// With `--devserver`, the scenario's voice script: what other members do in voice.
    /// `None` until the devserver runs.
    #[cfg(feature = "devserver")]
    #[must_use]
    pub fn voice_script(&self) -> Option<fluxer_devserver::VoiceScript> {
        self.voice_script.get().cloned()
    }

    /// With `--devserver`, the fake update feed: what it offers and what it was asked.
    /// `None` until the devserver runs.
    #[cfg(feature = "devserver")]
    #[must_use]
    pub fn update_feed(&self) -> Option<fluxer_devserver::UpdateFeed> {
        self.update_feed.get().cloned()
    }

    /// With `--devserver`, what other people's clients see of the user's presence: the op 3s
    /// the server received (Daily use 28). `None` until the devserver runs.
    #[cfg(feature = "devserver")]
    #[must_use]
    pub fn devserver_presence(&self) -> Option<fluxer_devserver::PresenceWatch> {
        self.devserver_view.get().map(|view| view.0.clone())
    }

    /// With `--devserver`, the scenario's chat script: what other members write. `None`
    /// until the devserver runs.
    #[cfg(feature = "devserver")]
    #[must_use]
    pub fn chat_script(&self) -> Option<fluxer_devserver::ChatScript> {
        self.devserver_view.get().map(|view| view.1.clone())
    }

    /// With `--devserver`, the gateway's connections and the members' statuses: what a test
    /// of reconnecting drives (#706). `None` until the devserver runs.
    #[cfg(feature = "devserver")]
    #[must_use]
    pub fn devserver_gateway(&self) -> Option<fluxer_devserver::GatewayControl> {
        self.devserver_view.get().map(|view| view.2.clone())
    }

    /// With `--devserver`, the administration script: the requests the server accepted
    /// (bodies and sudo tokens) and the scripted steps of another administrator (Server
    /// administration 22). `None` until the devserver runs.
    #[cfg(feature = "devserver")]
    #[must_use]
    pub fn admin_script(&self) -> Option<fluxer_devserver::AdminScript> {
        self.devserver_view.get().map(|view| view.3.clone())
    }

    /// With `--devserver`, the profile steps (`[[profile.remote]]`): the account's other
    /// session saving the profile, another member changing their name and avatar (Profile
    /// plan Task 12). `None` until the devserver runs.
    #[cfg(feature = "devserver")]
    #[must_use]
    pub fn profile_script(&self) -> Option<fluxer_devserver::ProfileScript> {
        self.devserver_view.get().map(|view| view.4.clone())
    }

    /// With `--devserver`, the settings steps and the scenario's clock (Settings plan Task
    /// 6): what a test of the account runtime drives (Task 14). `None` until the devserver
    /// runs.
    #[cfg(feature = "devserver")]
    #[must_use]
    pub fn settings_script(&self) -> Option<fluxer_devserver::SettingsScript> {
        self.devserver_view.get().map(|view| view.5.clone())
    }

    /// With `--devserver` playing a scenario with two worlds (`multi`, multi-instance plan
    /// Task 18), the second world's instance URL, on `localhost`: an account can be added
    /// there. `None` until the devserver runs, and for a scenario with one world.
    #[cfg(feature = "devserver")]
    #[must_use]
    pub fn devserver_second_world(&self) -> Option<Url> {
        self.devserver_view.get().and_then(|view| view.6.clone())
    }

    /// Whether the runtime stopped to install an update (the button, or install on quit):
    /// the process should exit successfully, the installer has run or been started.
    #[must_use]
    pub fn stopped_for_update(&self) -> bool {
        self.updating.load(Ordering::SeqCst)
    }

    /// Whether the runtime stopped because the store asked it to (the tray's "Quit" or
    /// "Restart", a relaunched update taking over): the process should exit successfully.
    #[must_use]
    pub fn stopped_on_request(&self) -> bool {
        self.stop_asked.load(Ordering::SeqCst)
    }

    /// Gives the runtime's shutdown `signals`, which has listened since before the quit began:
    /// a Ctrl-C or SIGTERM that comes before the shutdown is ready for it is not lost (#1558).
    /// Call before [`Handle::shutdown`].
    pub fn hand_quit_signals(&self, signals: QuitSignals) {
        *self
            .quit_signals
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(signals);
    }

    /// Ends the install on quit's wait (see [`QuitInterrupter`]); usable while
    /// [`Handle::shutdown`] runs.
    #[must_use]
    pub fn quit_interrupter(&self) -> QuitInterrupter {
        QuitInterrupter(Arc::clone(&self.quit_interrupt))
    }

    /// Stops the runtime: closes the gateway session cleanly and waits for queued writes
    /// (settings, token, cache, recording) to land.
    pub async fn shutdown(mut self) {
        if let Some(stop) = self.stop.take() {
            // An error means the task has already ended.
            let _ = stop.send(());
        }
        if let Some(task) = self.task.take()
            && let Err(error) = task.await
            && error.is_panic()
        {
            tracing::error!(%error, "the runtime task panicked");
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
        if let Some(runtime) = self.own_runtime.take() {
            // Dropping a tokio runtime blocks, which is not allowed inside another one.
            runtime.shutdown_background();
        }
    }
}

impl Runtime {
    #[must_use]
    pub fn new(config: Config, paths: Paths) -> Self {
        Self {
            config,
            paths,
            // Silent unless the caller brings a notifier: `main` brings the system's, so
            // tests and headless runs never show a notification on the desktop (#874).
            notifier: Box::new(SilentNotifier::factory),
            voice: None,
            capture: None,
            camera: None,
            desktop: Desktop::new(),
            upload_reader: None,
            media_http: None,
            template_http: None,
            update_build: None,
            update_installer: None,
            quit_install_limit: QUIT_INSTALL_LIMIT,
            images: None,
            idle: None,
            idle_every: crate::dailyuse_rt::IDLE_POLL,
            utc_offset: None,
            devserver_settings: false,
            devserver_session: false,
            devserver_fixtures: None,
            devserver_port: 0,
            sudo_tokens: None,
            default_instance: None,
            shell: None,
            instance: None,
            window_host: None,
            shortcuts: None,
            // Nothing unless the caller brings it: `main` brings the system's, so tests never
            // keep the desktop's display awake (#913).
            keep_awake: None,
            overlay: None,
            overlay_clock: None,
            streamer: None,
            speech_backend: None,
            // Nothing unless the caller brings it: `main` brings the system's, so tests never
            // look at the machine's processes (Game activity spec §14).
            games: None,
            games_clock: None,
            token_store: None,
            clock: None,
        }
    }

    /// Keeps the session token in `store` instead of the OS keyring, and keeps local storage
    /// as an installed client does even with `--devserver`: the settings file, `store` and
    /// the cache under the runtime's `Paths`. For tests: the I/O baseline
    /// (`tests/io_baseline.rs`) gives a `MemoryTokenStore` and reads what was asked of it.
    #[doc(hidden)]
    #[must_use]
    pub fn with_token_store(mut self, store: Arc<dyn TokenStore>) -> Self {
        self.token_store = Some(store);
        self
    }

    /// Gives the store `clock` (`NotifSettings::set_clock`) before every event instead of the
    /// system clock: the times it writes (recent visits, the rejoin intent) are then
    /// `clock`'s. For tests.
    #[doc(hidden)]
    #[must_use]
    pub fn with_clock(mut self, clock: flaxative_core::notif_settings::Clock) -> Self {
        self.clock = Some(clock);
        self
    }

    /// Detects the games the user runs (Game activity spec §6, §13) while "Detect the games I
    /// run" is on: with the system's detector (`--no-games`: none), or the fake with
    /// `--devserver`; `source` replaces them (tests). Without it no detector is ever made, and
    /// switching detection on reports it as not available here.
    #[must_use]
    pub fn with_games(mut self, source: Option<DetectorSource>) -> Self {
        self.games = Some(source);
        self
    }

    /// Shows the in-game overlay (Overlay spec §5.4), drawn with `renderer` (`main`:
    /// `flaxative_ui::overlay::Renderer`) on the system's back end (`--no-overlay`: none), or on
    /// the fake surface with `--devserver`; `surfaces` replaces them (tests). Without it there
    /// is no overlay.
    #[must_use]
    pub fn with_overlay(
        mut self,
        renderer: RendererFactory,
        surfaces: Option<SurfaceSource>,
    ) -> Self {
        self.overlay = Some((renderer, surfaces));
        self
    }

    /// Runs game detection on `clock` instead of the system's, and lets `waker` reach its
    /// thread (tell it the clock moved, wait for it). For tests, whose clock moves only when
    /// they say (Game activity plan Task 18); with [`Self::with_games`].
    #[doc(hidden)]
    #[must_use]
    pub fn with_games_clock(mut self, clock: Arc<dyn GamesClock>, waker: GamesWaker) -> Self {
        self.games_clock = Some((clock, waker));
        self
    }

    /// Speaks with `backend` instead of the real one (eSpeak NG, Kokoro, WinRT): the read aloud
    /// end-to-end tests record what is said (read aloud Task 14). For tests.
    #[doc(hidden)]
    #[must_use]
    pub fn with_speech_backend(mut self, backend: Arc<dyn crate::speech_rt::Backend>) -> Self {
        self.speech_backend = Some(backend);
        self
    }

    /// Takes streaming privacy's capture-program detector from `source` instead of the default
    /// (the system's, or the fake with `--devserver`): a test keeps the fake's control
    /// (`StreamerSource::fake`) and scripts what the detector's looks answer, rather than racing
    /// the devserver fake's own first answer. For tests.
    #[doc(hidden)]
    #[must_use]
    pub fn with_streamer_source(mut self, source: crate::streamer_rt::StreamerSource) -> Self {
        self.streamer = Some(source);
        self
    }

    /// Runs the overlay on `clock` instead of the system's, and lets `waker` reach its thread
    /// (tell it the clock moved, wait for it). For tests, whose clock moves only when they say
    /// (Overlay plan Task 14); after [`Self::with_overlay`].
    #[doc(hidden)]
    #[must_use]
    pub fn with_overlay_clock(mut self, clock: Arc<dyn OverlayClock>, waker: OverlayWaker) -> Self {
        self.overlay_clock = Some((clock, waker));
        self
    }

    /// Keeps the display awake with `keeper` while the own screen share runs, a stream is
    /// watched or a camera is shown (#913, `flaxative_core::selectors::keep_display_awake`). Without it nothing is kept awake: the
    /// client passes `flaxative_platform::keep_awake::system()`, tests a fake.
    #[must_use]
    pub fn with_keep_awake(mut self, keeper: Arc<dyn KeepAwake>) -> Self {
        self.keep_awake = Some((keeper, Vec::new()));
        self
    }

    /// Asks again for a refused inhibition after the waits of `retry` (the last repeats)
    /// instead of 5 s, 15 s, then every 60 s. For tests; after [`Self::with_keep_awake`].
    #[must_use]
    pub fn with_keep_awake_retry(mut self, retry: Vec<Duration>) -> Self {
        if let Some((_, waits)) = &mut self.keep_awake {
            *waits = retry;
        }
        self
    }

    /// Global shortcuts: the desktop found and the back ends of `flaxative-platform` (`main`
    /// gives [`ShortcutsPlatform::system`]). Without it, [`ShortcutsPlatform::inert`]: no back
    /// end ever reads the input.
    #[must_use]
    pub fn with_shortcuts(mut self, platform: ShortcutsPlatform) -> Self {
        self.shortcuts = Some(platform);
        self
    }

    /// The desktop shell's tray, autostart entry, badge, displays, sound state, desktop entry
    /// and relaunch (`main` gives [`ShellPlatform::system`]). Without it,
    /// [`ShellPlatform::inert`]: nothing on the desktop.
    #[must_use]
    pub fn with_shell(mut self, platform: ShellPlatform) -> Self {
        self.shell = Some(platform);
        self
    }

    /// Serves the single-instance channel this process holds: later launches' messages reach
    /// the store, and the lock is released before a relaunch (Desktop shell spec §7.2).
    #[must_use]
    pub fn with_instance(mut self, listener: InstanceListener) -> Self {
        self.instance = Some(listener);
        self
    }

    /// The window's handles, as the UI's `WindowHost` reports them
    /// ([`crate::shell_rt::window_host`]): the badge goes on that window.
    #[must_use]
    pub fn with_window_host(mut self, events: WindowHostEvents) -> Self {
        self.window_host = Some(events);
        self
    }

    /// Loads the icons of desktop notifications (the author's avatar, #54) with `images`, the
    /// window's image cache (`flaxative_platform::ImageCache`). Without it, a notification
    /// whose author has an avatar of their own is shown without an icon.
    #[must_use]
    pub fn with_images(mut self, images: Arc<dyn ImageLoader>) -> Self {
        self.images = Some(images);
        self
    }

    /// Measures how long the user has been idle (`CoreEvent::Idle`, every 15 s) with `probe`
    /// (the system's idle time; `None`, or a probe answering `None`, when the OS does not
    /// say) and else with `input` (the time since the last input in the client's windows).
    /// By default the probe is `flaxative_platform::idle::system_idle` (none with
    /// `--devserver`, whose sessions must not depend on the machine) and `input` reads
    /// `flaxative_ui::app::last_input`. For tests, which fake both.
    #[must_use]
    pub fn with_idle(mut self, probe: Option<IdleProbe>, input: InputClock) -> Self {
        self.idle = Some((probe, input));
        self
    }

    /// Reads the system's UTC offset with `source` on the idle tick and tells the store when
    /// it changes (`CoreEvent::SystemUtcOffset`, #1001). By default
    /// `flaxative_platform::settings::local_utc_offset_minutes`. For tests, which fake it.
    #[must_use]
    pub fn with_utc_offset(mut self, source: UtcOffsetSource) -> Self {
        self.utc_offset = Some(source);
        self
    }

    /// Measures the idle time (and reads the UTC offset) every `every` instead of every
    /// 15 s. For tests.
    #[doc(hidden)]
    #[must_use]
    pub fn with_idle_every(mut self, every: Duration) -> Self {
        self.idle_every = every;
        self
    }

    /// With `--devserver`, keeps the settings file under the runtime's `Paths` (read at start,
    /// written on every change) instead of nothing, so a restart against the devserver keeps
    /// drafts, recent searches, `[navigation]` and the other local settings (#643). The token
    /// and the cache are still never stored: the next start logs in again. For tests, whose
    /// `Paths` are a temporary directory; `--devserver` alone never touches the real files.
    #[doc(hidden)]
    #[must_use]
    pub fn with_devserver_settings(mut self) -> Self {
        self.devserver_settings = true;
        self
    }

    /// [`Runtime::with_devserver_settings`], and the session as an installed client keeps
    /// it: the token (in a plain file under the test's `Paths`, not the OS keyring) and the
    /// cache (the SQLite file under them). A start that finds a stored token restores the
    /// session from it, with the cached `READY`, instead of the demo login (#615). For
    /// tests: `--devserver` alone never stores a token.
    #[doc(hidden)]
    #[must_use]
    pub fn with_devserver_session(mut self) -> Self {
        self.devserver_settings = true;
        self.devserver_session = true;
        self
    }

    /// With `--devserver`, serves the fixtures under `dir` instead of the repository's
    /// `fixtures/` (or `FLUXER_FIXTURES`): a test that needs the instance to say something
    /// else (a limit, a feature) serves a copy that says it. For tests.
    #[doc(hidden)]
    #[must_use]
    pub fn with_devserver_fixtures(mut self, dir: PathBuf) -> Self {
        self.devserver_fixtures = Some(dir);
        self
    }

    /// With `--devserver`, serves on the loopback `port` instead of an ephemeral one: the
    /// port is part of the instance URL, so a test restarting the client against the same
    /// instance starts it on the first start's port. For tests.
    #[doc(hidden)]
    #[must_use]
    pub fn with_devserver_port(mut self, port: u16) -> Self {
        self.devserver_port = port;
        self
    }

    /// Begins on `instance` when neither the command line nor storage names one, instead of
    /// on no instance: a test starts without a command-line instance and without
    /// sending anything to a real one. For tests.
    #[doc(hidden)]
    #[must_use]
    pub fn with_default_instance(mut self, instance: Url) -> Self {
        self.default_instance = Some(instance);
        self
    }

    /// Holds the identity check's token in `tokens` instead of a holder on the system clock:
    /// a test keeps a clone, moves its clock past the token's 4.5 minutes and asks whether a
    /// token is held (Server administration 35). For tests.
    #[doc(hidden)]
    #[must_use]
    pub fn with_sudo_tokens(mut self, tokens: SudoTokens) -> Self {
        self.sudo_tokens = Some(tokens);
        self
    }

    /// Fetches video for playback with `http`, the client the image cache shares, instead of
    /// a client of its own. The runtime gives it the instance's media hosts.
    #[must_use]
    pub fn with_media_http(mut self, http: MediaHttp) -> Self {
        self.media_http = Some(http);
        self
    }

    /// Fetches template documents ("Import Discord template", #1533) through `http` instead
    /// of a client of its own; the address is still the runtime's (the devserver's with
    /// `--devserver`). For tests.
    #[doc(hidden)]
    #[must_use]
    pub fn with_template_http(
        mut self,
        http: Arc<dyn flaxative_platform::template::TemplateHttp>,
    ) -> Self {
        self.template_http = Some(http);
        self
    }

    /// Fakes the build the updater sees (its release version, channel, commit, platform)
    /// instead of the baked-in one. For tests.
    #[must_use]
    pub fn with_update_build(mut self, build: flaxative_core::update::BuildInfo) -> Self {
        self.update_build = Some(build);
        self
    }

    /// Downloads and installs updates with `installer`, reporting `capability` at start,
    /// instead of what the install target calls for (see `update_rt::choose_installer`).
    /// For tests.
    #[must_use]
    pub fn with_installer(
        mut self,
        installer: Arc<dyn Installer>,
        capability: flaxative_core::update::InstallCapability,
    ) -> Self {
        self.update_installer = Some((installer, capability));
        self
    }

    /// How long the install on quit may wait for a newer release instead of
    /// [`QUIT_INSTALL_LIMIT`]. For tests.
    #[must_use]
    pub fn with_quit_install_limit(mut self, limit: Duration) -> Self {
        self.quit_install_limit = limit;
        self
    }

    /// Carries out the clipboard and file dialog effects of text chat with `desktop`'s
    /// services; without them those effects are dropped (tests, a session without a display).
    #[must_use]
    pub fn with_desktop(mut self, desktop: Desktop) -> Self {
        self.desktop = desktop;
        self
    }

    /// Reads the files of uploads with `reader` instead of from disk, the pasted images and
    /// the text ([`FileReader`]). For tests.
    #[must_use]
    pub fn with_upload_reader(mut self, reader: Arc<dyn UploadReader>) -> Self {
        self.upload_reader = Some(reader);
        self
    }

    /// Joins voice rooms and plays sound with `backend` instead of the default (see
    /// [`VoiceBackend`]). For tests, which keep the controls of a fake room and virtual
    /// devices.
    #[must_use]
    pub fn with_voice_backend(mut self, backend: VoiceBackend) -> Self {
        self.voice = Some(backend);
        self
    }

    /// Captures screens and stream audio with `backend` instead of the default (see
    /// [`CaptureBackend`]). For tests, which script the fake backends.
    #[must_use]
    pub fn with_capture_backend(mut self, backend: CaptureBackend) -> Self {
        self.capture = Some(backend);
        self
    }

    /// Captures the camera with `backend` instead of the default (see [`CameraBackend`]).
    /// For tests, which script the fake camera.
    #[must_use]
    pub fn with_camera_backend(mut self, backend: CameraBackend) -> Self {
        self.camera = Some(backend);
        self
    }

    /// Shows desktop notifications with the notifier `factory` makes. Without it nothing is
    /// shown (`flaxative_platform::SilentNotifier`, #874): the client passes the system's
    /// (`flaxative_platform::system_notifier`), tests a fake.
    #[must_use]
    pub fn with_notifier(
        mut self,
        factory: impl FnOnce(OnClick) -> Box<dyn Notifier> + Send + 'static,
    ) -> Self {
        self.notifier = Box::new(factory);
        self
    }

    /// Starts the runtime task and returns:
    ///
    /// 1. the sender the UI puts its [`CoreEvent`]s into (`CoreEvent::User`);
    /// 2. a receiver of every event the store has reduced, in order, for a UI that reacts to
    ///    events and not only to state. It is advisory: when it is not drained and fills up,
    ///    events are left out of it (never out of the store), so the snapshot stays the
    ///    source of truth. Drop it if it is not needed;
    /// 3. the [`Handle`], with the snapshots.
    ///
    /// The first event the store sees is the startup load
    /// (`CoreEvent::Persisted(PersistResult::Loaded)`), read from local storage on a blocking
    /// thread; with [`Config::devserver`] a demo login follows.
    ///
    /// The task runs on the current tokio runtime; outside of one, the handle brings its own.
    #[must_use]
    pub fn start(self) -> (mpsc::Sender<CoreEvent>, mpsc::Receiver<CoreEvent>, Handle) {
        let (ui_tx, ui_rx) = mpsc::channel(EVENT_QUEUE);
        let (applied_tx, applied_rx) = mpsc::channel(EVENT_QUEUE);
        let (stop_tx, stop_rx) = oneshot::channel();

        // Replaced by the settings' instance with the startup load.
        let instance = self
            .config
            .instance
            .clone()
            .or_else(|| self.default_instance.clone());
        let client =
            Client::new(instance.map_or_else(CoreConfig::without_instance, CoreConfig::new));
        let (snapshot_tx, snapshots) = watch::channel(AppSnapshot::clone(&client.shown().app));
        let (client_snapshot_tx, client_snapshots) = watch::channel(Arc::new(client.snapshot()));
        let (client_tx, client_rx) = mpsc::channel(EVENT_QUEUE);

        let (own_runtime, spawner) = match tokio::runtime::Handle::try_current() {
            Ok(current) => (None, Some(current)),
            Err(_) => match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_name("fluxer-runtime")
                .build()
            {
                Ok(runtime) => {
                    let spawner = runtime.handle().clone();
                    (Some(runtime), Some(spawner))
                }
                Err(error) => {
                    tracing::error!(%error, "cannot start the async runtime");
                    (None, None)
                }
            },
        };
        // Created here, disabled (no port held); the settings switch it on once they are
        // loaded, and it then binds, retrying while another app holds the port. The
        // devserver's never takes the companion apps' port.
        let status = spawner.as_ref().map(|spawner| {
            let _context = spawner.enter();
            Arc::new(StatusApi::start(StatusApiConfig {
                enabled: false,
                token: SecretString::from(Uuid::new_v4().to_string()),
                port: status_api_port(self.config.devserver.is_some()),
                app: AppInfo::stable(VERSION),
                // Off until the settings say otherwise (`publish_status`).
                control: false,
                // The bundled default avatars, for the payload's default-avatar URLs (#889).
                default_avatars: flaxative_ui::widgets::avatar::DEFAULT_AVATARS
                    .iter()
                    .map(|png| bytes::Bytes::from_static(png))
                    .collect(),
            }))
        });
        let voice_script = Arc::new(OnceLock::new());
        let update_feed = Arc::new(OnceLock::new());
        let devserver_view = Arc::new(OnceLock::new());
        let updating = Arc::new(AtomicBool::new(false));
        let stop_asked = Arc::new(AtomicBool::new(false));
        let quit_interrupt = Arc::new(tokio::sync::Notify::new());
        let quit_signals = Arc::new(Mutex::new(None));
        let bus = FrameBus::new();
        let task = spawner.map(|spawner| {
            spawner.spawn(run(Setup {
                config: self.config,
                paths: self.paths,
                notifier: self.notifier,
                voice: self.voice,
                capture: self.capture,
                camera: self.camera,
                desktop: self.desktop,
                upload_reader: self.upload_reader,
                media_http: self.media_http.unwrap_or_default(),
                template_http: self.template_http,
                update_build: self.update_build,
                update_installer: self.update_installer,
                quit_install_limit: self.quit_install_limit,
                images: self.images,
                idle: self.idle,
                idle_every: self.idle_every,
                utc_offset: self.utc_offset,
                devserver_settings: self.devserver_settings,
                devserver_fixtures: self.devserver_fixtures,
                devserver_port: self.devserver_port,
                devserver_session: self.devserver_session,
                sudo_tokens: self.sudo_tokens,
                keep_awake: self.keep_awake,
                overlay: self.overlay,
                overlay_clock: self.overlay_clock,
                games_clock: self.games_clock,
                games: self.games,
                streamer: self.streamer,
                speech_backend: self.speech_backend,
                token_store: self.token_store,
                clock: self.clock,
                bus: bus.clone(),
                status: status.clone(),
                voice_script: Arc::clone(&voice_script),
                update_feed: Arc::clone(&update_feed),
                devserver_view: Arc::clone(&devserver_view),
                updating: Arc::clone(&updating),
                stop_asked: Arc::clone(&stop_asked),
                quit_interrupt: Arc::clone(&quit_interrupt),
                quit_signals: Arc::clone(&quit_signals),
                shell: self.shell,
                instance: self.instance,
                window_host: self.window_host,
                shortcuts: self.shortcuts,
                client,
                ui_rx,
                client_rx,
                applied_tx,
                snapshot_tx,
                client_snapshot_tx,
                stop_rx,
            }))
        });
        #[cfg(not(feature = "devserver"))]
        drop((voice_script, update_feed, devserver_view));
        let handle = Handle {
            snapshots,
            client_snapshots,
            client_events: client_tx,
            stop: Some(stop_tx),
            task,
            own_runtime,
            status,
            bus,
            #[cfg(feature = "devserver")]
            voice_script,
            #[cfg(feature = "devserver")]
            update_feed,
            #[cfg(feature = "devserver")]
            devserver_view,
            updating,
            stop_asked,
            quit_interrupt,
            quit_signals,
        };
        (ui_tx, applied_rx, handle)
    }
}

/// The overlay's surfaces when the caller gave none: the fake with `--devserver` (it shows
/// nothing), else the system's back end.
fn default_overlay_surfaces(config: &Config, devserver: bool) -> SurfaceSource {
    #[cfg(feature = "devserver")]
    if devserver {
        return SurfaceSource::fake().0;
    }
    #[cfg(not(feature = "devserver"))]
    let _ = devserver;
    SurfaceSource::system(config.no_overlay)
}

/// The games detector when the caller gave none: the fake with `--devserver` (it sees no
/// game), else the system's back end (`--no-games`: none).
fn default_games_source(config: &Config, devserver: bool) -> DetectorSource {
    #[cfg(feature = "devserver")]
    if devserver {
        return DetectorSource::fake().0;
    }
    #[cfg(not(feature = "devserver"))]
    let _ = devserver;
    DetectorSource::system(config.no_games)
}

/// The status API's port: the companion apps' ([`flaxative_status_api::DEFAULT_PORT`]); the
/// devserver's never takes it (a free one).
fn status_api_port(devserver: bool) -> u16 {
    if devserver {
        0
    } else {
        flaxative_status_api::DEFAULT_PORT
    }
}

/// Everything [`run`] starts with.
struct Setup {
    config: Config,
    paths: Paths,
    notifier: NotifierFactory,
    voice: Option<VoiceBackend>,
    capture: Option<CaptureBackend>,
    camera: Option<CameraBackend>,
    desktop: Desktop,
    upload_reader: Option<Arc<dyn UploadReader>>,
    media_http: MediaHttp,
    template_http: Option<Arc<dyn flaxative_platform::template::TemplateHttp>>,
    update_build: Option<flaxative_core::update::BuildInfo>,
    update_installer: Option<(
        Arc<dyn Installer>,
        flaxative_core::update::InstallCapability,
    )>,
    quit_install_limit: Duration,
    images: Option<Arc<dyn ImageLoader>>,
    idle: Option<(Option<IdleProbe>, InputClock)>,
    idle_every: Duration,
    utc_offset: Option<UtcOffsetSource>,
    devserver_settings: bool,
    devserver_session: bool,
    devserver_fixtures: Option<PathBuf>,
    devserver_port: u16,
    sudo_tokens: Option<SudoTokens>,
    keep_awake: Option<(Arc<dyn KeepAwake>, Vec<Duration>)>,
    overlay: Option<(RendererFactory, Option<SurfaceSource>)>,
    overlay_clock: Option<(Arc<dyn OverlayClock>, OverlayWaker)>,
    games: Option<Option<DetectorSource>>,
    games_clock: Option<(Arc<dyn GamesClock>, GamesWaker)>,
    streamer: Option<crate::streamer_rt::StreamerSource>,
    speech_backend: Option<Arc<dyn crate::speech_rt::Backend>>,
    token_store: Option<Arc<dyn TokenStore>>,
    clock: Option<flaxative_core::notif_settings::Clock>,
    bus: FrameBus,
    status: Option<Arc<StatusApi>>,
    voice_script: Arc<OnceLock<devserver::VoiceScript>>,
    update_feed: Arc<OnceLock<devserver::UpdateFeed>>,
    devserver_view: Arc<OnceLock<devserver::View>>,
    updating: Arc<AtomicBool>,
    stop_asked: Arc<AtomicBool>,
    quit_interrupt: Arc<tokio::sync::Notify>,
    quit_signals: Arc<Mutex<Option<QuitSignals>>>,
    shell: Option<ShellPlatform>,
    instance: Option<InstanceListener>,
    window_host: Option<WindowHostEvents>,
    shortcuts: Option<ShortcutsPlatform>,
    client: Client,
    ui_rx: mpsc::Receiver<CoreEvent>,
    client_rx: mpsc::Receiver<ClientEvent>,
    applied_tx: mpsc::Sender<CoreEvent>,
    snapshot_tx: watch::Sender<AppSnapshot>,
    client_snapshot_tx: watch::Sender<Arc<ClientSnapshot>>,
    stop_rx: oneshot::Receiver<()>,
}

/// An event from an I/O task, with what is needed to tell whether it is still wanted.
pub(crate) enum IoEvent {
    /// Always delivered: persistence results, timers, the machine's devices and threads.
    Client(ClientEvent),
    /// The answer to a REST request account `key`'s link made under its session number
    /// `epoch`.
    Api {
        key: AccountKey,
        epoch: u64,
        event: CoreEvent,
    },
    /// From account `key`'s gateway connection number `generation`.
    Gateway {
        key: AccountKey,
        generation: u64,
        event: CoreEvent,
    },
    /// The user clicked the desktop notification of this message of account `key`.
    NotificationClicked {
        key: AccountKey,
        channel_id: Snowflake,
        message_id: Snowflake,
        scope: Option<NotificationScope>,
        /// The notification server's activation token: the window is raised with it (#941).
        activation_token: Option<ActivationToken>,
    },
    /// An event that came with an activation token (a tray click): the window command it
    /// leads to raises the window with the token (#941).
    Activated {
        token: ActivationToken,
        event: ClientEvent,
    },
    /// The window opened (with its handles) or closed (the UI's `WindowHost`).
    WindowHost(Option<flaxative_ui::shell::WindowRef>),
    /// A companion app's control op (status API, Desktop shell spec §11).
    Companion(CompanionOp),
    /// The new session token of a password change account `key`'s link made under its
    /// session number `epoch` (Settings plan Task 14, `account_rt.rs`); before the store
    /// hears `PasswordChanged`.
    NewToken {
        key: AccountKey,
        epoch: u64,
        token: SecretString,
    },
    /// The persist worker put account `key`'s new token in the keyring (`stored`) or could
    /// not.
    TokenStored { key: AccountKey, stored: bool },
}

/// What the persist worker is asked to do: the store's operations, and the token swap's
/// keyring step (Settings plan Task 14), in one queue so that a later `ClearToken` comes
/// after it. Each job names the account its answer goes to: the link that sent it, or, for a
/// machine settings write, the account it came through (`account_link::LinkPersistence`).
#[allow(
    clippy::large_enum_variant,
    reason = "the store's operations went through the queue by value before; one job at a time"
)]
pub(crate) enum PersistJob {
    Op(AccountKey, PersistOp),
    /// Put the token of a password change where the old one is; answered with
    /// [`IoEvent::TokenStored`].
    ReplaceToken(AccountKey, SecretString),
    /// The account's link is on this instance now: a token it saves before its user is
    /// recorded is filed under it (multi-instance plan, Task 15). Sent before each of the
    /// link's token operations; not answered.
    Session(AccountKey, Url),
}

pub(crate) type Job = Pin<Box<dyn Future<Output = ()> + Send>>;

/// The gateway connection task, as a link holds it. Dropping `stop` asks the task to close
/// the session and end.
pub(crate) struct GatewayLink {
    pub(crate) frames: mpsc::UnboundedSender<Envelope>,
    pub(crate) stop: oneshot::Sender<()>,
    pub(crate) task: JoinHandle<()>,
}

/// The runtime task.
async fn run(setup: Setup) {
    let speech_data_dir = setup.paths.data_dir.clone();
    let Setup {
        config,
        paths,
        notifier,
        voice,
        capture,
        camera,
        desktop,
        upload_reader,
        media_http,
        template_http,
        update_build,
        update_installer,
        quit_install_limit,
        images,
        idle,
        idle_every,
        utc_offset,
        devserver_settings,
        devserver_session,
        devserver_fixtures,
        devserver_port,
        sudo_tokens,
        keep_awake,
        overlay,
        overlay_clock,
        games,
        games_clock,
        streamer: streamer_source,
        speech_backend,
        token_store,
        clock,
        bus,
        status,
        voice_script,
        update_feed,
        devserver_view,
        updating,
        stop_asked,
        quit_interrupt,
        quit_signals,
        shell,
        instance: instance_listener,
        window_host,
        shortcuts,
        client,
        mut ui_rx,
        mut client_rx,
        applied_tx,
        snapshot_tx,
        client_snapshot_tx,
        mut stop_rx,
    } = setup;

    let recorder = config.record.as_deref().and_then(|dir| {
        match Recorder::create(dir) {
            Ok(recorder) => {
                tracing::info!(dir = %dir.display(), "recording the session");
                Some(Arc::new(recorder))
            }
            Err(error) => {
                // Not fatal: the session works, it is just not recorded.
                tracing::error!(%error, dir = %dir.display(), "cannot record the session");
                None
            }
        }
    });

    // With `--devserver`, the instance is a fixture server living as long as this task, and
    // local storage is left alone.
    let mut instance = config.instance.clone();
    // The registration scenarios (#1349), the forgot-password ones (#1350) and the browser
    // sign-in one (#1534) start at the login screen, where their forms are; every other one
    // logs in as the demo user.
    let devserver_logs_in = !config.devserver.as_deref().is_some_and(|scenario| {
        scenario.starts_with(REGISTRATION_SCENARIOS)
            || scenario.starts_with(FORGOT_PASSWORD_SCENARIOS)
            || scenario.starts_with(BROWSER_SIGNIN_SCENARIOS)
    });
    let devserver = match &config.devserver {
        Some(scenario) => {
            match devserver::spawn(scenario, devserver_fixtures.as_deref(), devserver_port) {
                Ok(server) => {
                    instance = Some(server.instance_url());
                    Some(server)
                }
                Err(error) => {
                    // Falling back to a real instance would be the opposite of what was asked.
                    tracing::error!(%error, %scenario, "cannot start the devserver; stopping");
                    return;
                }
            }
        }
        None => None,
    };
    // With `--devserver`, the scripted room and virtual devices; their script is the
    // devserver's.
    let voice = match (voice, &devserver) {
        (Some(backend), _) => backend,
        (None, Some(server)) => devserver::voice_backend(server, snapshot_tx.subscribe()),
        (None, None) => VoiceBackend::system(config.audio_null),
    };
    if let Some(server) = &devserver {
        let _ = voice_script.set(server.voice_script());
        let feed = server.update_feed();
        if let Some(scenario) = &config.update_scenario {
            devserver::set_update_scenario(&feed, scenario);
        }
        let _ = update_feed.set(feed);
        let _ = devserver_view.set(server.view());
    }
    // Without the feature the server types are uninhabited, so the block above is dead code
    // and the view would count as unused (#1054).
    #[cfg(not(feature = "devserver"))]
    let _ = &devserver_view;
    let feed_base = FeedBase::resolve(
        config.update_feed_base.as_ref(),
        update_feed.get().map(devserver::feed_base).as_ref(),
    );
    // The keyring cleanup list is acted on only by the process that holds the instance lock
    // (a test's injected store has folders of its own).
    let exclusive = instance_listener.is_some() || token_store.is_some();
    // Voice messages record into the cache directory (sub-project 15).
    let voice_notes_cache = paths.cache_dir.clone();
    // Fixture runs must never read or create the signed-in user's local sound database.
    let custom_notification_sounds = if devserver.is_none() {
        flaxative_platform::CustomNotificationSounds::open(&paths)
            .map(Arc::new)
            .map_err(|error| tracing::warn!(%error, "custom notification sounds are unavailable"))
            .ok()
    } else {
        None
    };
    let persistence = if token_store.is_some() {
        PersistenceKind::Disk(paths, token_store, exclusive)
    } else if devserver.is_some() && devserver_session {
        PersistenceKind::DevserverSession(paths)
    } else if devserver.is_some() {
        PersistenceKind::Ephemeral(devserver_settings.then_some(paths))
    } else {
        PersistenceKind::Disk(paths, None, exclusive)
    };

    // The client starts on the command line's instance (the devserver's with `--devserver`):
    // an account being added at the startup load starts there, never on the default one.
    let client = match (&devserver, &instance) {
        (Some(_), Some(instance)) => Client::new(CoreConfig::new(instance.clone())),
        _ => client,
    };
    let (io_tx, mut io_rx) = mpsc::unbounded_channel();
    let (loaded_tx, loaded_rx) = oneshot::channel();
    let (persist_tx, persist_rx) = mpsc::unbounded_channel();
    // Closed once the shutdown hands the local storage over to another process (#1269).
    let storage_gate = Arc::new(StorageGate::default());
    // The command line's instance, for the client once it is loaded (#1360).
    let start_on = instance.clone();
    let persist_task = {
        let io_tx = io_tx.clone();
        let gate = Arc::clone(&storage_gate);
        tokio::task::spawn_blocking(move || {
            persist_worker(persistence, instance, loaded_tx, persist_rx, &io_tx, &gate);
        })
    };
    // Not awaited at shutdown: a notification service that hangs must not hold it up. The
    // icons are fetched one notification after the other, so they are shown in order.
    // Each notification travels with the account it is of (multi-instance spec §7), so that
    // its click comes back to that account.
    let (notify_tx, mut notify_rx) = mpsc::unbounded_channel::<(AccountKey, Notification)>();
    let (show_tx, show_rx) = mpsc::unbounded_channel();
    {
        let io_tx = io_tx.clone();
        tokio::task::spawn_blocking(move || notify_worker(notifier, show_rx, io_tx));
    }
    let overlay_images = images.clone();
    // `Effect::ForgetMedia` drops pictures from this cache (personal name banners Task 6).
    let forget_images = images.clone();
    let icons_task = tokio::spawn(async move {
        while let Some((key, notification)) = notify_rx.recv().await {
            let icon =
                crate::dailyuse_rt::notification_icon(images.as_ref(), notification.icon.as_ref())
                    .await;
            if show_tx.send((key, notification, icon)).is_err() {
                break;
            }
        }
    });
    // How long the user has been idle, every 15 s, from the first moment (spec §9, §17 Q4).
    let idle_task = {
        let (probe, input) = idle.unwrap_or_else(|| {
            let probe: Option<IdleProbe> = config
                .devserver
                .is_none()
                .then(|| Arc::new(flaxative_platform::idle::system_idle) as IdleProbe);
            let input: InputClock = Arc::new(|| flaxative_ui::app::last_input().elapsed());
            (probe, input)
        });
        let sources = IdleSources {
            probe,
            input,
            every: idle_every,
        };
        let io_tx = io_tx.clone();
        tokio::spawn(crate::dailyuse_rt::idle_loop(sources, move |event| {
            io_tx
                .send(IoEvent::Client(ClientEvent::Machine(event)))
                .is_ok()
        }))
    };
    // The status API's port, for the companion apps' warning while another program holds
    // it (#889).
    let status_port_task = status.as_ref().map(|status| {
        let status = Arc::clone(status);
        let io_tx = io_tx.clone();
        tokio::spawn(crate::shell_rt::status_port_loop(
            move || status.bind_error(),
            status_api_port(config.devserver.is_some()),
            crate::shell_rt::STATUS_PORT_POLL,
            move |event| {
                io_tx
                    .send(IoEvent::Client(ClientEvent::Machine(event)))
                    .is_ok()
            },
        ))
    });
    // The system's UTC offset, on the same tick: daylight saving time and a new system
    // zone show without a restart (#1001).
    let utc_offset_task = {
        let source = utc_offset.unwrap_or_else(|| {
            Arc::new(flaxative_platform::settings::local_utc_offset_minutes) as UtcOffsetSource
        });
        let io_tx = io_tx.clone();
        tokio::spawn(crate::dailyuse_rt::utc_offset_loop(
            source,
            idle_every,
            move |event| {
                io_tx
                    .send(IoEvent::Client(ClientEvent::Machine(event)))
                    .is_ok()
            },
        ))
    };
    // The display stays awake while sharing, watching or showing a camera (#913), in the call's
    // account, whichever is in front (#1397).
    let keep_awake_task = keep_awake.map(|(keeper, retry)| {
        tokio::spawn(crate::keep_awake_rt::follow(
            keeper,
            retry,
            client_snapshot_tx.subscribe(),
        ))
    });

    // The machine's devices and threads report through the machine; an account's event
    // among them (files, media) is answered by the account shown (multi-instance plan,
    // Task 12), a room event of the voice session by the account in the call (Task 29,
    // `Executor::to_the_call`).
    let sink: Sink = {
        let io_tx = io_tx.clone();
        Arc::new(move |event| {
            let _ = io_tx.send(IoEvent::Client(ClientEvent::Machine(event)));
        })
    };
    // The desktop shell: the tray, autostart, the badge, the displays, the sound state and
    // later launches' messages; their reports go through the I/O queue, after the load.
    // A tray click's activation token goes with its event: the window it shows is raised
    // with it (#941).
    let activated: crate::shell_rt::ActivatedSink = {
        let io_tx = io_tx.clone();
        Arc::new(move |token, event| {
            let _ = io_tx.send(IoEvent::Activated {
                token,
                event: ClientEvent::Machine(event),
            });
        })
    };
    let mut shell = ShellRuntime::start(
        shell.unwrap_or_else(ShellPlatform::inert),
        config.no_tray,
        instance_listener,
        &sink,
        &activated,
    );
    // Global shortcuts: the desktop is told the store once the settings are loaded (through
    // the I/O queue), and the back end it asks for reports the same way.
    let shortcuts = ShortcutsRuntime::start(
        shortcuts.unwrap_or_else(ShortcutsPlatform::inert),
        config.input_hook,
        &sink,
    );
    // The in-game overlay: its thread starts the first time it is wanted; with the system's
    // back end on a desktop that has none, it says why now and never starts.
    let (overlay_clock, overlay_waker) = overlay_clock.map_or_else(
        || (Arc::new(SystemClock::new()) as Arc<dyn OverlayClock>, None),
        |(clock, waker)| (clock, Some(waker)),
    );
    let mut overlay = match overlay {
        Some((renderer, surfaces)) => OverlayRuntime::start(OverlayServices {
            surfaces: surfaces
                .unwrap_or_else(|| default_overlay_surfaces(&config, devserver.is_some())),
            renderer,
            images: overlay_images,
            spawner: Some(tokio::runtime::Handle::current()),
            clock: overlay_clock,
            sink: Arc::clone(&sink),
        }),
        None => OverlayRuntime::off(),
    };
    if let Some(waker) = overlay_waker {
        overlay.attach(waker);
    }
    // Game detection: its thread starts when "Detect the games I run" is on; `--no-games` and
    // the forbid switch are reported now, and nothing starts.
    let (games_clock, games_waker) = games_clock.map_or_else(
        || (Arc::new(SystemGamesClock) as Arc<dyn GamesClock>, None),
        |(clock, waker)| (clock, Some(waker)),
    );
    let mut games = GamesRuntime::start(GamesServices {
        source: games.map(|source| {
            source.unwrap_or_else(|| default_games_source(&config, devserver.is_some()))
        }),
        clock: games_clock,
        sink: Arc::clone(&sink),
    });
    if let Some(waker) = games_waker {
        games.attach(waker);
    }
    // Streaming privacy's detector (Settings plan Task 21): its thread starts only while
    // "auto enable" is on.
    let streamer = crate::streamer_rt::StreamerRuntime::new(
        streamer_source.unwrap_or_else(|| {
            crate::streamer_rt::StreamerSource::default_for(devserver.is_some())
        }),
        Arc::clone(&sink),
    );
    // Companion apps' control ops (Desktop shell spec §11): the status API forwards them only
    // while control is on; the store decides each one (`companion_action`).
    let companion_task = status
        .as_ref()
        .and_then(|status| status.take_ops())
        .map(|mut ops| {
            let io_tx = io_tx.clone();
            tokio::spawn(async move {
                while let Some(op) = ops.recv().await {
                    if io_tx.send(IoEvent::Companion(op)).is_err() {
                        break;
                    }
                }
            })
        });
    let window_host_task = window_host.map(|WindowHostEvents { mut events, window }| {
        shell.attach_window(window);
        let io_tx = io_tx.clone();
        tokio::spawn(async move {
            while let Some(window) = events.recv().await {
                if io_tx.send(IoEvent::WindowHost(window)).is_err() {
                    break;
                }
            }
        })
    });
    // What the launch asked for besides the window: a link or a launcher task.
    let launch_messages: Vec<InstanceMessage> = config
        .url
        .clone()
        .map(InstanceMessage::OpenUrl)
        .into_iter()
        .chain(config.task.map(InstanceMessage::Task))
        .collect();
    let voice = VoiceRuntime::start(
        voice,
        Arc::clone(&sink),
        bus.clone(),
        custom_notification_sounds,
    );
    // The fake cameras, shared by the camera and the share's capture devices, so that a
    // device open as one is busy to the other as a real one is.
    let fake_cameras = fake_cameras();
    // A scenario that stands for a machine with a capture card lists its devices.
    if let Some(server) = &devserver {
        devserver::plug_video_devices(server, &fake_cameras);
    }
    // With `--devserver` or `--capture-fake`, a test pattern and a tone.
    let capture = match capture {
        Some(backend) => Some(backend),
        None if devserver.is_some() || config.capture_fake => Some(fake_capture(&fake_cameras)),
        None => None,
    };
    let capture = CaptureRuntime::start(
        capture,
        Arc::clone(voice.handle()),
        bus.clone(),
        Arc::clone(&sink),
    );
    // With `--devserver` or `--camera-fake`, the camera test pattern. Opens nothing: the
    // worker only lists the cameras until the store asks for one.
    let camera = match camera {
        Some(backend) => Some(backend),
        None if devserver.is_some() || config.camera_fake => Some(fake_camera(&fake_cameras)),
        None => None,
    };
    let camera = CameraRuntime::start(
        camera,
        Arc::clone(voice.handle()),
        bus.clone(),
        Arc::clone(&sink),
    );
    let upload_reader: Arc<dyn UploadReader> =
        upload_reader.unwrap_or_else(|| Arc::new(FileReader::new(desktop.pasted_images().clone())));
    let media = MediaRuntime::new(
        media_http,
        bus.clone(),
        Arc::clone(voice.audio_engine()),
        Arc::clone(&sink),
    );
    // Read aloud's speech (read aloud plan Task 13): its threads start now, nothing is
    // fetched or loaded until something is to be said in the natural voice.
    let speech = match speech_backend {
        Some(backend) => crate::speech_rt::SpeechRt::with_backend(
            voice.audio_engine(),
            backend,
            Arc::clone(&sink),
        ),
        None => crate::speech_rt::SpeechRt::new(
            voice.audio_engine(),
            &speech_data_dir,
            Arc::clone(&sink),
        ),
    };
    // Its `Started` goes through the I/O queue, so the store sees it after the startup load.
    let update = UpdateRuntime::start(
        UpdateSetup {
            feed: feed_base,
            devserver: devserver.is_some(),
            build: update_build,
            installer: update_installer,
        },
        Arc::clone(&sink),
    );
    let previews = Previews::new(bus);
    // "Import Discord template" (#1533): Discord's API, or the devserver's loopback copy of
    // it; never anything else.
    let templates = {
        let endpoint = match &devserver {
            Some(server) => devserver::template_base(server)
                .and_then(flaxative_platform::template::TemplateEndpoint::loopback),
            None => Some(flaxative_platform::template::TemplateEndpoint::discord()),
        };
        let http = template_http
            .unwrap_or_else(|| Arc::new(flaxative_platform::template::ReqwestTemplateHttp::new()));
        endpoint.map(|endpoint| crate::template_rt::TemplateLookup::new(http, endpoint))
    };
    // One voice message runtime for the process; what a crash or an unsent failed message
    // left in its folder goes first (spec §8), only by the process that holds the instance
    // lock, as the keyring cleanup: another one would delete the files of the running one
    // (review finding 8).
    let voice_notes =
        crate::voice_note_rt::VoiceNotes::new(Arc::clone(voice.audio_engine()), &voice_notes_cache);
    if exclusive {
        voice_notes.sweep();
    }
    // The client's one account's link (phase A2), made once the startup load says which
    // account that is.
    let seed = LinkSeed {
        sudo: sudo_tokens.unwrap_or_default(),
        shared: LinkShared {
            io: io_tx.clone(),
            media: voice.media().clone(),
            previews: previews.clone(),
            files: upload_reader,
            recorder,
            templates,
            voice_notes,
        },
    };
    let machine = MachineRuntime::new(
        MachineParts {
            voice,
            capture,
            camera,
            desktop: DesktopRuntime::new(desktop, sink),
            media,
            previews,
            update,
            shell,
            shortcuts,
            overlay,
            games,
            streamer,
            speech,
            status,
            notify_tx,
            images: forget_images,
        },
        &client,
    );
    let mut executor = Executor {
        client,
        dirty: false,
        machine,
        links: AccountLinks::new(),
        seed,
        stop_asked: None,
        io_tx,
        persist_tx,
        applied_tx,
        clock,
    };

    // The startup load is the first event the store sees.
    let loaded = tokio::select! {
        loaded = loaded_rx => loaded,
        _ = &mut stop_rx => return,
    };
    let Ok(loaded) = loaded else {
        tracing::error!("local storage could not be loaded; stopping");
        return;
    };
    // With two worlds (`--devserver multi`) the client keeps its account list in memory, so
    // that accounts can be added (a client without records has one account only); nothing is
    // stored. The demo login below signs in its first account.
    let loaded = match loaded {
        Startup::Solo(PersistResult::Loaded {
            token: None,
            settings,
            ..
        }) if devserver.as_ref().is_some_and(devserver::has_second_world) => {
            Startup::Client(ClientLoad {
                machine: settings.split().0,
                stored: flaxative_core::AccountsStored::default(),
                accounts: Vec::new(),
            })
        }
        loaded => loaded,
    };
    // The displays are read meanwhile; they go into the first snapshot with the settings, so
    // the first window is placed on them.
    let displays = executor.machine.shell.displays().await;
    match loaded {
        Startup::Solo(loaded) => {
            let first = executor.client.shown().key;
            executor.add_link(first);
            executor.dispatch(ClientEvent::Account(first, CoreEvent::Persisted(loaded)));
        }
        Startup::Client(load) => {
            executor.load(load);
            // The command line's instance (#1360): the account on it comes to the front, else
            // an account is being added there; no other account is changed.
            if let Some(instance) = start_on {
                executor.dispatch(ClientEvent::Client(ClientAction::StartOn { instance }));
            }
        }
    }
    // Whether the account shown starts from a stored token (not the one being added).
    let stored_token = executor.client.shown().app.session.token().is_some();
    if let Some(displays) = displays {
        executor.dispatch(ClientEvent::Machine(displays));
    }
    // A stored token (only with `with_devserver_session`) restores the session instead.
    if devserver.is_some() && !stored_token && devserver_logs_in {
        executor.dispatch(ClientEvent::Front(CoreEvent::User(devserver::demo_login())));
    }
    // A link waits for the login; a task raises the window and runs once logged in.
    for message in launch_messages {
        executor.dispatch(ClientEvent::Machine(CoreEvent::Shell(
            ShellEvent::Instance(message),
        )));
    }
    executor.publish(&snapshot_tx, &client_snapshot_tx);

    loop {
        tokio::select! {
            biased;
            _ = &mut stop_rx => break,
            event = io_rx.recv() => match event {
                Some(event) => executor.on_io(event),
                // Cannot happen: the executor holds a sender.
                None => break,
            },
            event = ui_rx.recv() => match event {
                Some(event) => executor.dispatch(ClientEvent::Front(event)),
                // Every sender is gone: nobody is left to drive the client.
                None => break,
            },
            // The handle holds a sender: this queue ends only with the handle.
            Some(event) = client_rx.recv() => executor.dispatch(event),
        }
        // Reduce what else is waiting before publishing: one copy of the store per batch.
        for _ in 0..MAX_BATCH {
            if let Ok(event) = io_rx.try_recv() {
                executor.on_io(event);
            } else if let Ok(event) = ui_rx.try_recv() {
                executor.dispatch(ClientEvent::Front(event));
            } else if let Ok(event) = client_rx.try_recv() {
                executor.dispatch(event);
            } else {
                break;
            }
        }
        executor.publish(&snapshot_tx, &client_snapshot_tx);
        if executor.machine.exit_for_update.is_some() {
            tracing::info!("shutting down to install the update");
            break;
        }
        if let Some(asked) = executor.stop_asked {
            tracing::info!(?asked, "shutting down as asked");
            stop_asked.store(true, Ordering::SeqCst);
            break;
        }
    }
    let mut quit_timing = QuitTiming::begin("runtime");
    // From here on a quit signal is the user insisting (#1558): the supervisor's own listener
    // when it handed it over (it has heard every signal since the first), else one made now.
    let mut signals = quit_signals
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
        .unwrap_or_default();
    // A browser sign-in still waiting withdraws its code (#1534), best effort: the request
    // goes out with the account's link and has the gateway's closing time to land; else the
    // code dies on the server after its 5 minutes.
    executor.withdraw_browser_sign_ins();
    quit_timing.phase("withdraw_browser_sign_in");
    // The camera is closed first, before anything below can wait (the shortcuts, the install
    // on quit, the gateway, local storage): Camera spec §13.2.
    executor.machine.camera.shutdown();
    quit_timing.phase("camera");
    // So is a capture device streamed or previewed, and the line input of its sound
    // (Capture card spec §8.2).
    executor.machine.capture.shutdown();
    quit_timing.phase("capture");
    executor.machine.voice.shutdown_line_input();
    quit_timing.phase("line_input");
    // The video players' decoders close on a thread of their own while the rest shuts down;
    // `main` waits for what is left of that (`wait_for_gpu_threads`).
    executor.machine.media.shutdown();
    quit_timing.phase("media_players_stop");
    // The overlay's window goes (at most 1 s).
    executor.machine.overlay.shutdown();
    quit_timing.phase("overlay");
    // The games thread ends (at most 1 s).
    executor.machine.games.shutdown();
    quit_timing.phase("games");
    executor.machine.streamer.shutdown();
    quit_timing.phase("streamer");
    // Later launches now wait for this one to end; the tray icon goes; global shortcuts let
    // go of the input.
    executor.machine.shell.begin_shutdown();
    quit_timing.phase("tray_and_instance_busy");
    executor.machine.shortcuts.shutdown().await;
    quit_timing.phase("shortcuts");
    // The room is left, its peer connections closed, before the runtime can end under the
    // leave (a crash otherwise: `VoiceRuntime::shutdown`). A quit signal meanwhile is the
    // user insisting (#1558): the process ends now, as below.
    tokio::select! {
        () = executor.machine.voice.shutdown() => {}
        signal = signals.next() => end_on_signal(signal).await,
    }
    quit_timing.phase("voice_leave");

    // Quitting: a ready update installs now when the user wants that (update §4.5).
    if executor.machine.exit_for_update.is_none() {
        let quit_began = tokio::time::Instant::now();
        executor.dispatch(ClientEvent::Machine(CoreEvent::Update(
            UpdateEvent::Quitting,
        )));
        executor
            .finish_install_on_quit(
                &mut io_rx,
                quit_began + quit_install_limit,
                &mut signals,
                &quit_interrupt,
            )
            .await;
    }
    quit_timing.phase("install_on_quit_decision");
    // Whatever the updater still downloads is not waited for (#744 W1).
    executor.machine.update.cancel_download();
    quit_timing.phase("cancel_update_download");
    exit_on_signal(signals);

    // Shutdown: close the gateway session, let queued writes land.
    let Executor {
        links,
        persist_tx,
        machine,
        stop_asked: asked,
        ..
    } = executor;
    let MachineRuntime {
        mut update,
        exit_for_update,
        mut shell,
        ..
    } = machine;
    idle_task.abort();
    utc_offset_task.abort();
    if let Some(task) = status_port_task {
        task.abort();
    }
    icons_task.abort();
    if let Some(task) = window_host_task {
        task.abort();
    }
    if let Some(task) = companion_task {
        task.abort();
    }
    // Releases the display (#913).
    if let Some(task) = keep_awake_task {
        task.abort();
    }
    quit_timing.phase("background_task_abort");
    // Every link's gateway session closes; their queues to local storage go with them.
    let closing: Vec<_> = links.into_values().filter_map(AccountLink::stop).collect();
    for closed in closing {
        let _ = closed.await;
    }
    quit_timing.phase("gateway_closes");
    drop(persist_tx);
    if tokio::time::timeout(SHUTDOWN_TIMEOUT, persist_task)
        .await
        .is_err()
    {
        tracing::warn!("local storage is still busy; not waiting for it");
    }
    quit_timing.phase("flush_storage");
    // A worker still busy past the wait writes nothing more from here on: once the locks
    // are released, the settings file is the next process's, which may already have consumed
    // `[rejoin_voice]` from it (#1269). Every write the worker had finished is on disk.
    hand_over_storage(storage_gate).await;
    quit_timing.phase("storage_handover");
    let restart = asked == Some(StopAsked::Restart);
    // Then the install, once everything is written (update §4.5, §5); a restart asked for
    // relaunches with it.
    if let Some((version, relaunch)) = exit_for_update {
        // The instance and update locks are held through the install and released right after
        // (#1558): a launch waiting for this process takes over only once the new image is in
        // place (it then starts that one, `InstanceStart::Replaced`, instead of downloading
        // the update again), and no other process sweeps the staging folder meanwhile. The
        // relaunched process waits for this one to end anyway (`--relaunched-from`), and
        // Velopack installs only after it has.
        updating.store(true, Ordering::SeqCst);
        let installer = update.installer();
        let args = shell.relaunch_args();
        let relaunch = relaunch || restart;
        match tokio::task::spawn_blocking(move || installer.apply(&version, relaunch, &args)).await
        {
            Ok(Ok(())) => {
                tracing::info!(%version, relaunch, "the update is installed or on its way");
            }
            Ok(Err(error)) => tracing::error!(?error, "installing the update failed"),
            Err(error) => tracing::error!(%error, "the install task failed"),
        }
        shell.close_instance().await;
        update.release_lock();
    } else {
        // Before a relaunch starts the new process the instance and update locks are released
        // (#754): the new process takes them at once.
        shell.close_instance().await;
        update.release_lock();
        if restart {
            shell.relaunch();
        }
    }
    quit_timing.phase("install_unlock_or_relaunch");
    quit_timing.phase("runtime_return");
    // `devserver` is dropped here, after everything that talks to it has stopped.
}

/// Opt-in shutdown phase timing, using monotonic time. Static labels and durations only.
/// Enable for a single diagnostic run with `FLAXATIVE_TRACE_QUIT=1`.
/// The normal shutdown sequence, deadlines and ownership are unchanged.
pub struct QuitTiming {
    scope: &'static str,
    times: Option<(std::time::Instant, std::time::Instant)>,
}

static SHELL_QUIT_REQUESTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

fn quit_timing_enabled() -> bool {
    std::env::var_os("FLAXATIVE_TRACE_QUIT").as_deref() == Some(std::ffi::OsStr::new("1"))
}

fn record_shell_quit_request() {
    if quit_timing_enabled() && SHELL_QUIT_REQUESTED.set(std::time::Instant::now()).is_ok() {
        tracing::info!(target: "flaxative::quit_timing", phase = "shell_quit_requested", "quit timing");
    }
}

impl QuitTiming {
    fn at(scope: &'static str, enabled: bool, now: std::time::Instant) -> Self {
        Self { scope, times: enabled.then_some((now, now)) }
    }

    /// Begins an independent cleanup scope. No logging when disabled.
    pub fn begin(scope: &'static str) -> Self {
        let timing = Self::at(scope, quit_timing_enabled(), std::time::Instant::now());
        if timing.times.is_some() {
            tracing::info!(target: "flaxative::quit_timing", scope, phase = "begin", "quit timing");
        }
        timing
    }

    /// Begins the main thread's cleanup immediately after the window loop returns.
    pub fn after_window() -> Self {
        let timing = Self::begin("main_after_window");
        if let Some((window, _)) = timing.times
            && let Some(request) = SHELL_QUIT_REQUESTED.get()
        {
            tracing::info!(target: "flaxative::quit_timing", request_to_window_ms = %window.saturating_duration_since(*request).as_millis(), "quit timing");
        }
        timing
    }

    fn sample_at(&mut self, now: std::time::Instant) -> Option<(Duration, Duration)> {
        let (start, last) = self.times.as_mut()?;
        let since_last = now.saturating_duration_since(*last);
        let total = now.saturating_duration_since(*start);
        *last = now;
        Some((since_last, total))
    }

    /// Marks the phase's completion and cumulative time in this scope.
    pub fn phase(&mut self, phase: &'static str) {
        if let Some((elapsed, total)) = self.sample_at(std::time::Instant::now()) {
            tracing::info!(target: "flaxative::quit_timing", scope = self.scope, phase, elapsed_ms = %elapsed.as_millis(), total_ms = %total.as_millis(), "quit timing");
        }
    }

    /// Final monotonic total before main returns (the process exits just afterward).
    pub fn ready_to_exit(&mut self) {
        self.phase("ready_to_exit");
        if let Some((window, _)) = self.times {
            let requested = SHELL_QUIT_REQUESTED.get().copied();
            let origin = requested.unwrap_or(window);
            let basis = if requested.is_some() { "shell_request" } else { "window_return" };
            tracing::info!(target: "flaxative::quit_timing", basis, total_to_main_return_ms = %origin.elapsed().as_millis(), "quit timing total");
        }
    }
}

/// Ends at the next Ctrl-C, SIGTERM or SIGHUP: the session asks the client to end (the user
/// logs out or shuts down, `systemctl --user stop`, `kill`, the terminal closes). Listening
/// starts when this is called, inside the runtime: from then on these signals no longer end the
/// process by themselves (the callers make them do so). `main`'s supervisor answers the first
/// with the shutdown the tray's Quit makes, so the window closes without an error and the name
/// fonts' crash sentinel counts the run as clean (cosmetics re-check, finding 3).
pub fn quit_signal() -> impl Future<Output = ()> + Send + 'static {
    let which = which_quit_signal();
    async move {
        which.await;
    }
}

/// Which signal asked the process to end ([`quit_signal`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuitSignal {
    /// Ctrl-C (`SIGINT`; on Windows, Ctrl-C or Ctrl-Break).
    Interrupt,
    /// `SIGTERM`: `kill`, `systemctl --user stop`, the session ending.
    Terminate,
    /// `SIGHUP`: the terminal closed.
    HangUp,
}

impl QuitSignal {
    /// The exit code of a process this signal ended: 128 plus the signal's number, as a
    /// shell reports a process the signal killed (130, 143, 129; #754).
    #[must_use]
    pub fn exit_code(self) -> i32 {
        match self {
            Self::Interrupt => 130,
            Self::Terminate => 143,
            Self::HangUp => 129,
        }
    }
}

/// [`quit_signal`], saying which signal it was.
pub fn which_quit_signal() -> impl Future<Output = QuitSignal> + Send + 'static {
    let mut signals = QuitSignals::new();
    async move { signals.next().await }
}

/// The quit signals (Ctrl-C, `SIGTERM`, `SIGHUP`; on Windows Ctrl-C), listened for from the
/// moment this is made until it is dropped: one that comes while nothing awaits
/// [`QuitSignals::next`] is kept for the next call, never lost (#1558). `main`'s supervisor
/// makes it before the first, and hands it to the runtime's shutdown
/// ([`Handle::hand_quit_signals`]), so a second Ctrl-C at any moment of the shutdown is heard.
pub struct QuitSignals {
    #[cfg(unix)]
    interrupted: Option<tokio::signal::unix::Signal>,
    #[cfg(unix)]
    terminated: Option<tokio::signal::unix::Signal>,
    #[cfg(unix)]
    hung_up: Option<tokio::signal::unix::Signal>,
    #[cfg(windows)]
    ctrl_c: Option<tokio::signal::windows::CtrlC>,
}

impl std::fmt::Debug for QuitSignals {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuitSignals").finish_non_exhaustive()
    }
}

impl QuitSignals {
    /// Starts listening. A signal that cannot be listened for is never reported.
    ///
    /// # Panics
    ///
    /// Outside a tokio runtime.
    #[must_use]
    pub fn new() -> Self {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            Self {
                interrupted: signal(SignalKind::interrupt()).ok(),
                terminated: signal(SignalKind::terminate()).ok(),
                hung_up: signal(SignalKind::hangup()).ok(),
            }
        }
        #[cfg(windows)]
        {
            Self {
                ctrl_c: tokio::signal::windows::ctrl_c().ok(),
            }
        }
        #[cfg(not(any(unix, windows)))]
        {
            Self {}
        }
    }

    /// The next signal: one already come since the last call, or the next to come.
    /// Cancel-safe.
    pub async fn next(&mut self) -> QuitSignal {
        #[cfg(unix)]
        {
            async fn next(signal: &mut Option<tokio::signal::unix::Signal>) {
                match signal {
                    Some(signal) => {
                        if signal.recv().await.is_none() {
                            std::future::pending::<()>().await;
                        }
                    }
                    None => std::future::pending::<()>().await,
                }
            }
            tokio::select! {
                () = next(&mut self.interrupted) => QuitSignal::Interrupt,
                () = next(&mut self.terminated) => QuitSignal::Terminate,
                () = next(&mut self.hung_up) => QuitSignal::HangUp,
            }
        }
        #[cfg(windows)]
        {
            if let Some(ctrl_c) = &mut self.ctrl_c
                && ctrl_c.recv().await.is_some()
            {
                return QuitSignal::Interrupt;
            }
            std::future::pending().await
        }
        #[cfg(not(any(unix, windows)))]
        {
            std::future::pending().await
        }
    }
}

impl Default for QuitSignals {
    fn default() -> Self {
        Self::new()
    }
}

/// Ends when the user insists on quitting: a second Ctrl-C or SIGTERM (the first Ctrl-C is
/// `main`'s, which asked to quit; one that came earlier in the shutdown counts, #1558), or
/// `interrupt` (tests, [`QuitInterrupter`]).
async fn insistence(signals: &mut QuitSignals, interrupt: &tokio::sync::Notify) {
    tokio::select! {
        () = interrupt.notified() => {}
        _ = signals.next() => {}
    }
}

/// How long the end of `main` waits, in all, for the threads that may still be in the GPU
/// drivers once the runtime is shut down: the voice room's WebRTC warm-up (#1367) and the
/// video players' threads (#1389). As long as a relaunched client waits for this process
/// ([`crate::shell_rt::RELAUNCH_WAIT`]), so an update or rejoin restart is held no longer than
/// that; the room's own wait ([`flaxative_voice::WEBRTC_WARM_UP_WAIT`]) is longer, for a loaded
/// machine.
pub const EXIT_WARM_UP_WAIT: Duration = Duration::from_secs(10);

/// How long an interrupted shutdown waits for those threads before it ends the process
/// (#1367, #1389): short, the user asked to end now.
const INTERRUPTED_WARM_UP_WAIT: Duration = Duration::from_secs(2);

/// The app's own threads that may be in the GPU drivers, process-wide: the voice diagnostics
/// (a WebRTC factory, the codec and hardware decoder probes). See [`wait_for_gpu_threads`].
static GPU_THREADS_RUNNING: std::sync::Mutex<usize> = std::sync::Mutex::new(0);
static GPU_THREAD_ENDED: std::sync::Condvar = std::sync::Condvar::new();

/// Counts one of the app's threads in [`GPU_THREADS_RUNNING`] while held (moved into the
/// thread, also through a panic), so `main` waits for it before the process exits (#1389).
pub(crate) struct GpuThreadRunning;

impl GpuThreadRunning {
    pub(crate) fn start() -> Self {
        *GPU_THREADS_RUNNING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) += 1;
        Self
    }
}

impl Drop for GpuThreadRunning {
    fn drop(&mut self) {
        let mut running = GPU_THREADS_RUNNING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *running = running.saturating_sub(1);
        GPU_THREAD_ENDED.notify_all();
    }
}

/// Waits, at most `limit` in all, until no thread of the process is still loading, using or
/// closing a GPU driver: the voice room's WebRTC warm-up and its #931 remakes
/// ([`flaxative_voice::wait_for_webrtc_warm_up`]), and the video players' threads, which create
/// and close hardware decoders ([`flaxative_media_playback::wait_for_players`]), and the app's
/// own such threads ([`GpuThreadRunning`]: the voice diagnostics). `exit` runs
/// those drivers' destructors on the main thread, and running them under such a thread
/// crashes the process (#1367, #1389). Logs what is still running; returns whether nothing is.
pub fn wait_for_gpu_threads(limit: Duration) -> bool {
    let mut quit_timing = QuitTiming::begin("gpu_wait");
    let deadline = std::time::Instant::now() + limit;
    let warm_up = flaxative_voice::wait_for_webrtc_warm_up(limit);
    if !warm_up {
        tracing::warn!("exiting while the WebRTC warm-up still runs");
    }
    quit_timing.phase("webrtc_warmup");
    let players = flaxative_media_playback::wait_for_players(
        deadline.saturating_duration_since(std::time::Instant::now()),
    );
    if !players {
        tracing::warn!("exiting while a video player's thread still runs");
    }
    quit_timing.phase("media_players");
    let own = {
        let running = GPU_THREADS_RUNNING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let (running, _) = GPU_THREAD_ENDED
            .wait_timeout_while(running, left, |running| *running > 0)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *running == 0
    };
    if !own {
        tracing::warn!("exiting while the voice diagnostics still probe the GPU");
    }
    quit_timing.phase("voice_diagnostics");
    warm_up && players && own
}

/// For the rest of the shutdown, after the install on quit's wait: Ctrl-C or SIGTERM ends the
/// process at once (#744 m7), as they did before anything listened for them, also one that came
/// earlier in the shutdown when there was no wait to end (#1558); at most
/// [`INTERRUPTED_WARM_UP_WAIT`] later when a thread is still in the GPU drivers
/// ([`wait_for_gpu_threads`]), which `exit` would crash under (#1367, #1389).
fn exit_on_signal(mut signals: QuitSignals) {
    tokio::spawn(async move {
        let signal = signals.next().await;
        end_on_signal(signal).await;
    });
}

/// Ends the process on `signal`, heard during the shutdown: the user insists (#1558).
async fn end_on_signal(signal: QuitSignal) {
    tracing::warn!(?signal, "interrupted during the shutdown; ending now");
    let _ = tokio::task::spawn_blocking(|| wait_for_gpu_threads(INTERRUPTED_WARM_UP_WAIT)).await;
    // 143 for SIGTERM, as a shell reports a process it killed (#754), not Ctrl-C's 130.
    std::process::exit(signal.exit_code());
}

/// How long the end of `main` waits for blocking tasks still running once the client has
/// shut down (its writes and the install are done by then): none may keep the process alive
/// (#744 W1).
pub const RUNTIME_SHUTDOWN_LIMIT: Duration = Duration::from_secs(3);

/// Ends `runtime` within `limit`, leaving any blocking task still running behind (it ends with
/// the process) instead of waiting for it without limit as dropping it would.
pub fn shut_down_runtime(runtime: tokio::runtime::Runtime, limit: Duration) {
    runtime.shutdown_timeout(limit);
}

/// The end of a run for the name fonts' crash sentinel (hostile-server review, finding 2):
/// only a window that ended without an error clears it, so the fonts in use when a run ends
/// any other way (an error here, a crash or a kill, which never reach this) are kept out of
/// the next run.
pub fn end_name_fonts_run(images: &dyn ImageLoader, window_ended_cleanly: bool) {
    if window_ended_cleanly {
        images.end_run_cleanly();
    }
}

/// Logs where the session stands whenever it changes, until the window is closed or the
/// process is interrupted; then stops the effect runtime cleanly. When it is Ctrl-C that
/// ends it, stopping the runtime is also what closes the window: the UI exits when the
/// snapshots end.
///
/// `events` is held, unused, until then: the runtime stops by itself once every sender of
/// that event queue is gone. The window sends on the client's queue
/// (`Handle::client_events`), which the handle keeps open.
///
/// Returns whether it was the window, Ctrl-C or an update install that ended it; if not,
/// the runtime stopped on its own and has logged why. Closing the window installs a ready
/// update on the way out (the runtime's shutdown does it).
pub async fn supervise(
    handle: Handle,
    events: mpsc::Sender<CoreEvent>,
    mut window_closed: oneshot::Receiver<()>,
) -> bool {
    let mut snapshots = handle.snapshots();
    let mut last = String::new();
    // Ctrl-C, SIGTERM and SIGHUP (the session ending, `kill`) quit as the tray's Quit does
    // (cosmetics re-check, finding 3).
    // One listener from now to the end of the shutdown, handed to it: a second Ctrl-C at any
    // moment of the shutdown is heard (#1558).
    let mut signals = QuitSignals::new();
    let asked = loop {
        let summary = summary(&snapshots.borrow_and_update());
        if summary != last {
            tracing::info!("{summary}");
            last = summary;
        }
        tokio::select! {
            signal = signals.next() => {
                tracing::info!(?signal, "interrupted; shutting down");
                break true;
            }
            _ = &mut window_closed => {
                tracing::info!("window closed; shutting down");
                break true;
            }
            changed = snapshots.changed() => if changed.is_err() {
                // The runtime stopped: to install an update, as the store asked (quit,
                // restart), or on its own.
                break handle.stopped_for_update() || handle.stopped_on_request();
            },
        }
    };
    handle.hand_quit_signals(signals);
    handle.shutdown().await;
    drop(events);
    asked
}

/// One line saying where the session stands; logged whenever it changes.
fn summary(app: &App) -> String {
    use flaxative_core::Auth;
    let auth = match &app.session.auth {
        Auth::LoggedOut { error: None } => "logged out".to_owned(),
        Auth::LoggedOut { error: Some(error) } => format!("logged out ({error:?})"),
        Auth::Discovering => "discovering the instance".to_owned(),
        Auth::LoggingIn => "logging in".to_owned(),
        // Never the login, the ticket or the code.
        Auth::Identifying => "signing in by identifier".to_owned(),
        Auth::Registering => "registering".to_owned(),
        Auth::Recovering => "recovering the account".to_owned(),
        Auth::AwaitingTotp { .. } => "waiting for a TOTP code".to_owned(),
        // Never the code or the secret (#1534).
        Auth::Browser if app.session.browser.is_waiting() => {
            "waiting for the browser to approve the sign-in".to_owned()
        }
        Auth::Browser => "starting a browser sign-in".to_owned(),
        Auth::LoggedIn { user, .. } => format!("logged in as {}", user.username),
    };
    format!(
        "{} at {}; gateway {}; {} guilds, {} channels{}",
        auth,
        app.session.instance,
        gateway_summary(app),
        app.guilds.by_id.len(),
        app.channels.by_id.len(),
        if app.stale { " (cached)" } else { "" },
    )
}

/// The gateway state without the session id.
fn gateway_summary(app: &App) -> &'static str {
    match app.session.gateway {
        GatewayState::Disconnected => "disconnected",
        GatewayState::Connecting => "connecting",
        GatewayState::Identifying => "identifying",
        GatewayState::Resuming => "resuming",
        GatewayState::Ready { .. } => "ready",
        GatewayState::Reconnecting => "reconnecting",
        GatewayState::AuthFailed => "rejected",
    }
}

/// Asks a gateway task to close its session and waits (briefly) for it.
pub(crate) async fn close_gateway(link: GatewayLink) {
    let GatewayLink { frames, stop, task } = link;
    drop(stop);
    drop(frames);
    if tokio::time::timeout(SHUTDOWN_TIMEOUT, task).await.is_err() {
        tracing::debug!("the gateway did not close in time");
    }
}

/// Why the store asked the runtime to stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StopAsked {
    /// `ShellCommand::Quit`.
    Quit,
    /// `ShellCommand::Restart`: relaunched after the shutdown.
    Restart,
}

/// What an account's link is made from ([`Executor::add_link`]).
#[derive(Clone)]
struct LinkSeed {
    sudo: SudoTokens,
    shared: LinkShared,
}

/// The state of the runtime task between events.
struct Executor {
    /// The machine and the accounts.
    client: Client,
    /// The store changed since the last published snapshot.
    dirty: bool,
    /// The machine's runtimes: one of each, whatever the accounts (`machine_rt.rs`).
    machine: MachineRuntime,
    /// One link per account (`account_link.rs`), the one being added included: made when the
    /// account is first shown or an effect is first for it (plan Tasks 16 and 18), dropped
    /// when the client no longer has the account.
    links: AccountLinks,
    /// What a link is made from.
    seed: LinkSeed,
    /// The store asked to quit or restart: the loop ends.
    stop_asked: Option<StopAsked>,
    io_tx: mpsc::UnboundedSender<IoEvent>,
    persist_tx: mpsc::UnboundedSender<PersistJob>,
    applied_tx: mpsc::Sender<CoreEvent>,
    /// Given to the store before every event ([`Runtime::with_clock`]): a logged-out store
    /// drops its notification settings, clock included.
    clock: Option<flaxative_core::notif_settings::Clock>,
}

impl Executor {
    /// The install on quit waits only for a newer release's download already running (#740,
    /// #744): handle the updater's events (nothing else: the client is closing) until the store
    /// has decided, at most until `deadline` or until the user insists (a second Ctrl-C,
    /// SIGTERM, `interrupt`); then `QuitDeadline` makes it install the update already
    /// downloaded.
    async fn finish_install_on_quit(
        &mut self,
        io_rx: &mut mpsc::UnboundedReceiver<IoEvent>,
        deadline: tokio::time::Instant,
        signals: &mut QuitSignals,
        interrupt: &tokio::sync::Notify,
    ) {
        if !self.client.machine().update.waiting_to_install() {
            return;
        }
        tracing::info!(
            "waiting a little for the newer update downloading before installing on quit"
        );
        let mut insisted = std::pin::pin!(insistence(signals, interrupt));
        while self.machine.exit_for_update.is_none()
            && self.client.machine().update.waiting_to_install()
        {
            let give_up = tokio::select! {
                event = io_rx.recv() => match event {
                    Some(IoEvent::Client(ClientEvent::Machine(event @ CoreEvent::Update(_)))) => {
                        self.dispatch(ClientEvent::Machine(event));
                        false
                    }
                    Some(_) => false,
                    None => true,
                },
                () = tokio::time::sleep_until(deadline) => {
                    tracing::info!("the newer update did not come in time; installing the downloaded one");
                    true
                }
                () = &mut insisted => {
                    tracing::info!("quitting now; installing the downloaded update");
                    true
                }
            };
            if give_up {
                self.dispatch(ClientEvent::Machine(CoreEvent::Update(
                    UpdateEvent::QuitDeadline,
                )));
                break;
            }
        }
    }

    fn on_io(&mut self, event: IoEvent) {
        match event {
            IoEvent::Client(event) => {
                let event = self.to_the_call(event);
                self.dispatch(event);
            }
            IoEvent::Api { key, epoch, event } => {
                let Some(event) = self.link(key).and_then(|link| link.on_api(epoch, event)) else {
                    return;
                };
                self.dispatch(ClientEvent::Account(key, event));
                if let Some(held) = self.link(key).and_then(AccountLink::take_held) {
                    self.dispatch(ClientEvent::Account(key, held));
                }
            }
            IoEvent::Gateway {
                key,
                generation,
                event,
            } => {
                if let Some(event) = self
                    .link(key)
                    .and_then(|link| link.on_gateway(generation, event))
                {
                    self.dispatch(ClientEvent::Account(key, event));
                }
            }
            IoEvent::NewToken { key, epoch, token } => {
                if let Some(link) = self.link(key) {
                    link.on_new_token(epoch, token);
                }
            }
            IoEvent::TokenStored { key, stored } => {
                if let Some(link) = self.link(key) {
                    link.token_stored(stored);
                }
            }
            // The account the notification is of comes to the front, its settings close when
            // open (they cover the message) and it goes to the message, which raises the
            // window (multi-instance spec §7; `Client`'s `NotificationClicked`).
            IoEvent::NotificationClicked {
                key,
                channel_id,
                message_id,
                scope,
                activation_token,
            } => self.dispatch_activated(
                activation_token,
                ClientEvent::Client(ClientAction::NotificationClicked {
                    key,
                    channel_id,
                    message_id,
                    scope,
                }),
            ),
            IoEvent::Activated { token, event } => {
                let event = self.to_the_call(event);
                self.dispatch_activated(Some(token), event);
            }
            IoEvent::WindowHost(window) => self.machine.shell.window_changed(window),
            // The same actions as the tray's rows; nothing while control is off.
            // They act on the call, whichever account is in front (multi-instance spec §8):
            // "disconnect" leaves the call's account's voice, not the front one's.
            IoEvent::Companion(op) => {
                let key = self.call_account();
                let action = self
                    .client
                    .account(key)
                    .and_then(|account| companion_action(&account.app, op));
                if let Some(action) = action {
                    tracing::debug!(?op, account = %key, "companion app control op");
                    self.dispatch(ClientEvent::Account(key, CoreEvent::User(action)));
                }
            }
        }
    }

    /// The account in the call (multi-instance spec §8: the call's owner, else an account
    /// on its way into voice), else the account shown.
    fn call_account(&self) -> AccountKey {
        self.client
            .voice_account()
            .unwrap_or_else(|| self.client.shown().key)
    }

    /// The store of [`Executor::call_account`]: the voice lifecycle log follows the call.
    fn call_app(&self) -> &App {
        let key = self.call_account();
        self.client
            .account(key)
            .map_or_else(|| self.app(), |account| &*account.app)
    }

    /// The voice session's room events are the call's account's, not the shown one's
    /// (multi-instance spec §8): the machine's devices report through the machine, and the
    /// client runs a machine event through the account shown. With no account in voice
    /// (a room left, its last events) they stay machine events, as with one account.
    fn to_the_call(&self, event: ClientEvent) -> ClientEvent {
        match event {
            ClientEvent::Machine(event @ CoreEvent::Voice(_)) => {
                match self.client.voice_account() {
                    Some(key) => ClientEvent::Account(key, event),
                    None => ClientEvent::Machine(event),
                }
            }
            event => event,
        }
    }

    /// The store of the account shown: the one being added, else the front one.
    fn app(&self) -> &App {
        &self.client.shown().app
    }

    /// The link of account `key`; `None` (logged) for an account that has none.
    fn link(&mut self, key: AccountKey) -> Option<&mut AccountLink> {
        let link = self.links.get_mut(&key);
        if link.is_none() {
            tracing::debug!(account = %key, "dropping an answer for an account without a link");
        }
        link
    }

    /// Every link's account's session token, before an event.
    fn tokens(&self) -> Vec<(AccountKey, Option<SecretString>)> {
        self.links
            .keys()
            .map(|key| {
                let token = self
                    .client
                    .account(*key)
                    .and_then(|account| account.app.session.token().cloned());
                (*key, token)
            })
            .collect()
    }

    /// Reduces one event ([`Client::apply`]) and executes its effects, each where its kind
    /// says ([`effect_scope`]): an account's by the link its key names, the machine's once by
    /// the machine runtime.
    /// Cancels every browser sign-in an account waits for (#1534), at quit.
    fn withdraw_browser_sign_ins(&mut self) {
        let waiting: Vec<AccountKey> = self
            .client
            .accounts()
            .iter()
            .chain(self.client.adding())
            .filter(|account| matches!(account.app.session.auth, flaxative_core::Auth::Browser))
            .map(|account| account.key)
            .collect();
        for key in waiting {
            tracing::info!(account = %key, "withdrawing a browser sign-in at quit");
            self.dispatch(ClientEvent::Account(
                key,
                CoreEvent::User(flaxative_core::UserAction::BrowserSignIn(
                    flaxative_core::browser_signin::BrowserAction::Cancel,
                )),
            ));
        }
    }

    /// [`Self::dispatch`] with the activation token the event came with: the first raise of
    /// the window it leads to raises it with the token (#941, `shell_rt::with_token`). The
    /// token is single-use and goes with the event's effects.
    fn dispatch_activated(&mut self, token: Option<ActivationToken>, event: ClientEvent) {
        self.machine.activation = token;
        self.dispatch(event);
        self.machine.activation = None;
    }

    fn dispatch(&mut self, event: ClientEvent) {
        let core = match &event {
            ClientEvent::Account(_, event)
            | ClientEvent::Front(event)
            | ClientEvent::Machine(event) => Some(event),
            ClientEvent::Client(_) | ClientEvent::Loaded(_) => None,
        };
        // Advisory copy for the UI; skipped when nobody listens or the queue is full.
        if let Some(core) = core
            && !self.applied_tx.is_closed()
            && self.applied_tx.capacity() > 0
        {
            let _ = self.applied_tx.try_send(core.clone());
        }

        let tokens_before = self.tokens();
        let logged_in_before = self.app().session.user().is_some();
        let voice_before = self.call_app().voice.connection.clone();
        let cause = core.map_or(std::borrow::Cow::Borrowed("the accounts"), |core| {
            crate::voice_rt::cause(core)
        });
        if let Some(clock) = self.clock
            && (self.client.machine().clock != clock
                || self
                    .client
                    .accounts()
                    .iter()
                    .chain(self.client.adding())
                    .any(|account| account.app.notif_settings.clock() != clock))
        {
            // A logged-out store drops its notification settings, clock included; the
            // machine's clock is the same one (multi-instance plan decision 8). Only when
            // either differs: setting it copies the machine and every store.
            self.client.set_clock(clock);
        }
        let effects = self.client.apply(event);
        self.after_apply(
            effects,
            &tokens_before,
            logged_in_before,
            &voice_before,
            &cause,
        );
    }

    /// The startup load of the per-account layout (multi-instance plan, Task 15): the client
    /// is rebuilt from it ([`ClientEvent::Loaded`]), the link of the account it shows is made,
    /// and the loads' effects run. The UI's copy of the events gets the shown account's
    /// `Persisted(Loaded)`, the event its store reduced.
    fn load(&mut self, load: ClientLoad) {
        let mut starts: Vec<(AccountKey, CoreEvent)> = load
            .accounts
            .iter()
            .map(|account| {
                let settings = LocalSettings::join(load.machine.clone(), account.local.clone());
                let event = CoreEvent::Persisted(PersistResult::Loaded {
                    token: account.token.clone(),
                    settings,
                    cached_ready: account.cached_ready.clone(),
                });
                (account.key, event)
            })
            .collect();
        let machine_settings = load.machine.clone();
        let voice_before = self.call_app().voice.connection.clone();
        if let Some(clock) = self.clock {
            self.client.set_clock(clock);
        }
        let effects = self.client.apply(ClientEvent::Loaded(Box::new(load)));
        let shown = self.client.shown().key;
        let start = match starts.iter().position(|(key, _)| *key == shown) {
            Some(at) => starts.swap_remove(at).1,
            // The account being added: nothing kept, on its instance.
            None => CoreEvent::Persisted(PersistResult::Loaded {
                token: None,
                settings: LocalSettings::join(
                    machine_settings,
                    flaxative_core::AccountLocal::new(
                        self.client.shown().app.session.instance.clone(),
                    ),
                ),
                cached_ready: None,
            }),
        };
        if !self.applied_tx.is_closed() && self.applied_tx.capacity() > 0 {
            let _ = self.applied_tx.try_send(start);
        }
        self.add_link(shown);
        self.after_apply(
            effects,
            &[(shown, None)],
            false,
            &voice_before,
            "the startup load",
        );
    }

    /// Makes the link of account `key` from the seed, unless it has one. The identity
    /// check's tokens are the seed's when no other account's link stays (the link of an
    /// account removed hands over, as the one store's runtime did across a sign-out), else
    /// the new link's own.
    fn add_link(&mut self, key: AccountKey) {
        if self.links.contains_key(&key) {
            return;
        }
        let LinkSeed { sudo, shared } = self.seed.clone();
        let sudo = if self
            .links
            .keys()
            .any(|other| self.client.account(*other).is_some())
        {
            SudoTokens::default()
        } else {
            sudo
        };
        let instance = self.client.account(key).map_or_else(
            || self.client.shown().app.session.instance.clone(),
            |account| account.app.session.instance.clone(),
        );
        let link = AccountLink::new(
            key,
            instance,
            sudo,
            LinkPersistence::new(key, self.persist_tx.clone()),
            shared,
        );
        self.links.insert(key, link);
    }

    /// What follows [`Client::apply`]: the links and the machine runtime take the client as
    /// the event left it, then its effects run.
    fn after_apply(
        &mut self,
        effects: Vec<(Option<AccountKey>, Effect)>,
        tokens_before: &[(AccountKey, Option<SecretString>)],
        logged_in_before: bool,
        voice_before: &flaxative_core::voice::VoiceConnection,
        cause: &str,
    ) {
        crate::voice_rt::log_transition(voice_before, &self.call_app().voice.connection, cause);
        self.dirty = true;
        // Each link takes its account's store as the event left it: a new session token is a
        // new session of that link only.
        let installation_id = self
            .client
            .machine()
            .settings
            .as_ref()
            .map_or_else(Uuid::nil, |settings| settings.installation_id);
        let mut hosts_changed = false;
        // The account shown has a link before its effects run: the account being added, or
        // the one a login moved to (plan Task 16), is new.
        let shown = self.client.shown().key;
        let mut tokens_before = tokens_before.to_vec();
        if !self.links.contains_key(&shown) {
            tracing::info!(account = %shown, "a link for the account shown");
            self.add_link(shown);
            tokens_before.push((shown, None));
        }
        // So has every other account an effect is for (plan Task 18): at the startup load
        // every stored account connects at once, none waiting for another.
        for key in effects.iter().filter_map(|(key, _)| *key) {
            if !self.links.contains_key(&key) && self.client.account(key).is_some() {
                tracing::info!(account = %key, "a link for the account");
                self.add_link(key);
                tokens_before.push((key, None));
            }
        }
        for (key, token_before) in &tokens_before {
            if let (Some(link), Some(account)) =
                (self.links.get_mut(key), self.client.account(*key))
            {
                hosts_changed |= link.follow(&account.app, installation_id, token_before.as_ref());
            }
        }
        self.machine.before_effects(&self.client, logged_in_before);
        if hosts_changed {
            self.machine.set_media_hosts(&self.links);
        }
        self.machine.follow_device_lists(self.client.machine());
        self.execute_all(effects, &tokens_before);
        for link in self.links.values_mut() {
            link.effects_done();
        }
        // An account the client no longer has (removed, or an add given up) loses its link
        // once its last effects (the server's logout, the token's deletion) are sent.
        let gone: Vec<AccountKey> = self
            .links
            .keys()
            .filter(|key| self.client.account(**key).is_none())
            .copied()
            .collect();
        for key in &gone {
            if let Some(link) = self.links.remove(key) {
                tracing::info!(account = %key, "the account's link stops");
                // Its gateway closes on its own task.
                let _closing = link.stop();
            }
        }
        if !gone.is_empty() {
            self.machine.set_media_hosts(&self.links);
        }
        self.machine.follow(&self.client);
    }

    /// Publishes the client and, from the same snapshot, the store of its shown account; the
    /// overlay follows the batch's end state (#1083).
    fn publish(
        &mut self,
        snapshots: &watch::Sender<AppSnapshot>,
        client_snapshots: &watch::Sender<Arc<ClientSnapshot>>,
    ) {
        self.machine.follow_overlay(&self.client);
        if self.dirty {
            self.dirty = false;
            let client = Arc::new(self.client.snapshot());
            let shown = AppSnapshot::clone(client.shown().1);
            client_snapshots.send_replace(client);
            snapshots.send_replace(shown);
        }
    }

    /// Executes what [`Client::apply`] returned, in order. The kind decides whose effect it
    /// is ([`effect_scope`]); the key only picks the account: an account's effect is
    /// executed by its link (`tokens_before` holds each account's session token before the
    /// event: a logout drops the token in the store before its `Logout` request is
    /// executed), a machine effect once by the machine runtime. A timer comes back to the
    /// account it names, or to the machine without one.
    fn execute_all(
        &mut self,
        effects: Vec<(Option<AccountKey>, Effect)>,
        tokens_before: &[(AccountKey, Option<SecretString>)],
    ) {
        for (key, effect) in effects {
            // A tray Quit (or a close that really quits) is a Window effect, not Shell::Quit.
            // Trace it before dispatch, without changing the existing window/shutdown path.
            if matches!(&effect, Effect::Window(WindowCommand::Quit)) {
                record_shell_quit_request();
            }
            crate::voice_rt::log_effect(key, &effect);
            match effect {
                Effect::Update(UpdateCommand::Apply { version, relaunch }) => {
                    self.apply_update(version, relaunch);
                }
                Effect::Shell(ShellCommand::Quit) => self.stop(StopAsked::Quit),
                Effect::Shell(ShellCommand::Restart) => self.stop(StopAsked::Restart),
                // A timer without a key is the machine's.
                Effect::Schedule { id, after } if key.is_none() => {
                    crate::account_link::schedule(&self.io_tx, None, id, after);
                }
                effect => match effect_scope(&effect) {
                    Scope::Account => {
                        // In phase A1 every account effect carries its account's key; one
                        // without (none is known) goes to the account shown, as before.
                        let key = key.unwrap_or_else(|| self.client.shown().key);
                        let token_before = tokens_before
                            .iter()
                            .find(|(account, _)| *account == key)
                            .and_then(|(_, token)| token.as_ref());
                        match self.links.get_mut(&key) {
                            Some(link) => link.execute(effect, token_before),
                            None => {
                                tracing::debug!(account = %key, "an effect for an account without a link is dropped");
                            }
                        }
                    }
                    Scope::Machine => self.machine.execute(key, effect, &mut self.links),
                },
            }
        }
    }

    /// The store asked to quit or to restart: the window is told to quit, and the loop ends
    /// after this batch (a restart wins over a quit asked in the same batch).
    fn stop(&mut self, asked: StopAsked) {
        if self.stop_asked.is_none() {
            record_shell_quit_request();
            self.machine.desktop.window(WindowCommand::Quit);
        }
        if self.stop_asked != Some(StopAsked::Restart) {
            self.stop_asked = Some(asked);
        }
    }

    /// `UpdateCommand::Apply`: the installer checks it can install while the client still
    /// runs; then the loop ends, or with the dry run of `--devserver` the update stays ready.
    fn apply_update(&mut self, version: fluxer_proto::update::ReleaseVersion, relaunch: bool) {
        match self.machine.update.prepare(&version, relaunch) {
            Ok(Prepared::Exit) => self.machine.exit_for_update = Some((version, relaunch)),
            Ok(Prepared::DryRun) => {
                // Nothing was installed: back to where the button was (the store has no
                // event for "installed nothing"; this is the devserver's dry run only).
                if let Some(release) = self.client.machine().update.release().cloned() {
                    let effects = self.client.write_machine(|machine| {
                        machine.update.status = UpdateStatus::Ready {
                            release: Box::new(release),
                            install: InstallCapability::Restart,
                        };
                    });
                    self.dirty = true;
                    self.execute_all(effects, &[]);
                }
            }
            Err(error) => {
                tracing::warn!(?error, "the update cannot be installed");
                self.send_io(IoEvent::Client(ClientEvent::Machine(CoreEvent::Update(
                    UpdateEvent::ApplyFailed(error),
                ))));
            }
        }
    }

    fn send_io(&self, event: IoEvent) {
        // The receiver lives in the task that owns this executor.
        let _ = self.io_tx.send(event);
    }
}

/// The fake cameras of a build that has them: one control for the camera and the share's
/// capture devices.
#[cfg(feature = "capture-fake")]
type FakeCameras = flaxative_capture::camera::fake::FakeCameraControl;

/// No fake cameras in a build without them.
#[cfg(not(feature = "capture-fake"))]
struct FakeCameras;

/// The fake cameras' control, made before anything uses it; opens nothing.
#[cfg(feature = "capture-fake")]
fn fake_cameras() -> FakeCameras {
    FakeCameras::new()
}

/// Nothing, in a build without fake cameras.
#[cfg(not(feature = "capture-fake"))]
fn fake_cameras() -> FakeCameras {
    FakeCameras
}

/// The fake capture backends, in a build that has them; the capture devices are `cameras`.
#[cfg(feature = "capture-fake")]
fn fake_capture(cameras: &FakeCameras) -> CaptureBackend {
    CaptureBackend::fake_with_devices(
        flaxative_capture::fake::FakeCaptureControl::new(),
        cameras.clone(),
    )
}

/// `--capture-fake` in a build without the fake backends (release packages): nothing is
/// captured rather than the real screen.
#[cfg(not(feature = "capture-fake"))]
fn fake_capture(_cameras: &FakeCameras) -> CaptureBackend {
    CaptureBackend::unsupported("this build has no fake capture (feature `capture-fake`)")
}

/// The fake camera, in a build that has it.
#[cfg(feature = "capture-fake")]
fn fake_camera(cameras: &FakeCameras) -> CameraBackend {
    CameraBackend::fake(cameras.clone())
}

/// `--camera-fake` in a build without the fake camera (release packages): no camera rather
/// than the real one.
#[cfg(not(feature = "capture-fake"))]
fn fake_camera(_cameras: &FakeCameras) -> CameraBackend {
    CameraBackend::unsupported("this build has no fake camera (feature `capture-fake`)")
}

/// Requests that change messages go to the server one at a time, in the order the user made
/// them: two messages sent in quick succession must not swap places.
pub(crate) fn is_ordered_write(req: &ApiRequest) -> bool {
    matches!(
        req,
        ApiRequest::SendMessage { .. }
            | ApiRequest::EditMessage { .. }
            | ApiRequest::DeleteMessage { .. }
            | ApiRequest::SendRichMessage { .. }
            | ApiRequest::PatchMessage { .. }
    )
}

/// Writes of the signed-in user (`PATCH /users/@me`: the mention preference and the profile
/// save) go to the server one at a time too, in a queue of their own (a message is not held
/// up by a profile's pictures). Each answer is the whole user as the server has it after that
/// write, and the store takes it whole: two writes in flight at once could be applied in one
/// order and answered in the other, and the older user then replaced the newer one (#1169:
/// the profile save's answer, made before the mention preference's write, arrived after its
/// answer and took the new `mention_flags` back; in the other order the pronouns).
pub(crate) fn is_own_user_write(req: &ApiRequest) -> bool {
    matches!(
        req,
        ApiRequest::PatchMe(_) | ApiRequest::UpdateProfile { .. }
    )
}

/// Writes of the account's settings (`PATCH /users/@me/settings`: the status, the custom
/// status and the inactive timeout of the presence, the links and chat settings, and the
/// settings write queue's batches) go to the server one at a time, in a queue of their own.
/// Sent at once, two of them could be applied by the server in the other order (#1169: the
/// status set to invisible, then online, both in flight; the server took online, then
/// invisible, and its answers and echoes put the client back to invisible: op 3s
/// `invisible, online, invisible`). Each answer is the whole settings after that write.
pub(crate) fn is_own_settings_write(req: &ApiRequest) -> bool {
    matches!(
        req,
        ApiRequest::PatchUserSettings(_) | ApiRequest::WriteUserSettings { .. }
    )
}

/// What a request is carried out with besides the client.
pub(crate) struct Services<'a> {
    /// The template lookup (#1533); `None` when the devserver's address could not be made.
    pub(crate) templates: Option<&'a crate::template_rt::TemplateLookup>,
    pub(crate) media: &'a Media,
    pub(crate) previews: &'a Previews,
    pub(crate) files: &'a dyn UploadReader,
    pub(crate) sudo: &'a SudoScope,
    pub(crate) account: &'a AccountScope,
    /// Where a request's body progress goes, as the store's `CoreEvent::RequestProgress` of
    /// this effect (a personal name banner's upload, #1546); throttled by the caller.
    pub(crate) progress: fluxer_api::Progress,
}

/// Makes the REST call for `req`. Idempotent GETs are tried up to [`GET_TRIES`] times
/// (not the member cosmetics ones: [`cosmetics_get`]); everything else is sent once.
pub(crate) async fn perform(
    client: &ApiClient,
    services: &Services<'_>,
    id: EffectId,
    req: ApiRequest,
) -> Result<ApiResult, ApiError> {
    let Services {
        templates,
        media,
        previews,
        files,
        sudo,
        account,
        ref progress,
    } = *services;
    Ok(match req {
        ApiRequest::Discover => ApiResult::Discovered {
            id,
            instance: client.instance().clone(),
            answer: Box::new(retry_get(GET_BACKOFF, || client.discover()).await?),
        },
        ApiRequest::Login { login, password } => {
            let request = LoginRequest {
                login,
                password: password.expose_secret().to_owned(),
            };
            ApiResult::LoginAnswered {
                id,
                instance: client.instance().clone(),
                answer: Box::new(client.login(&request).await?),
            }
        }
        ApiRequest::LoginTotp { ticket, code } => ApiResult::LoginTotpAnswered {
            id,
            instance: client.instance().clone(),
            answer: Box::new(client.login_totp(&MfaTotpRequest { code, ticket }).await?),
        },
        ApiRequest::Register(form) => match client.register(&form.request()).await? {
            RegisterOutcome::Answered(answer) => ApiResult::Registered(answer),
            RegisterOutcome::Refused(fields) => ApiResult::RegistrationRefused(fields),
        },
        // "Forgot your password?" (#1350).
        ApiRequest::RecoverAccount(form) => match client.recover_account(&form.request()).await? {
            FormOutcome::Answered(answer) => ApiResult::AccountRecovered(Box::new(answer)),
            FormOutcome::Refused(fields) => ApiResult::RecoveryRefused(fields),
        },
        // Not the account's client: that origin is asked without any credential or header
        // of this installation (review of #1468, M2).
        ApiRequest::ConfirmWebApp { origin } => ApiResult::WebAppConfirmed {
            api: fluxer_api::web_app_api(&origin).await?,
            origin,
        },
        // A public-only HTTP client reads the discovery-selected summary. It has no account
        // headers or cookies, and never follows a redirect to another host.
        ApiRequest::FetchStatusPage { page } => ApiResult::StatusPageRead {
            id,
            events: match templates {
                Some(templates) => templates.status_events(&page).await,
                None => None,
            },
        },
        // A username change on an instance with tags (#1093).
        ApiRequest::CheckUsernameTag {
            username,
            discriminator,
        } => ApiResult::UsernameTagChecked {
            taken: client.check_tag(&username, &discriminator).await?,
            username,
            discriminator,
        },
        // The registration form's username helpers (#1351).
        ApiRequest::UsernameSuggestions { global_name } => ApiResult::UsernameSuggestions {
            suggestions: client.username_suggestions(&global_name).await?,
            global_name,
        },
        ApiRequest::UsernameAvailability { username } => ApiResult::UsernameAvailability {
            available: client.username_availability(&username).await?,
            username,
        },
        // Settings → Profile → "Badges" (#1095).
        ApiRequest::PreviewProfileBadges(request) => ApiResult::ProfileBadgePreview {
            id,
            preview: Box::new(client.preview_profile_badges(&request).await?),
        },
        // On an email instance (#1461).
        ApiRequest::ForgotPassword(request) => match client.forgot_password(&request).await? {
            FormOutcome::Answered(()) => ApiResult::ResetEmailSent,
            FormOutcome::Refused(fields) => ApiResult::RecoveryRefused(fields),
        },
        ApiRequest::CheckResetToken(token) => ApiResult::ResetTokenChecked {
            valid: client.validate_reset_token(token.expose()).await?,
        },
        ApiRequest::ResetPassword { token, password } => {
            let request = fluxer_proto::ResetPasswordRequest {
                token: token.expose().to_owned(),
                password: password.expose_secret().to_owned(),
            };
            match client.reset_password(&request).await? {
                FormOutcome::Answered(answer) => ApiResult::PasswordReset(answer),
                FormOutcome::Refused(fields) => ApiResult::RecoveryRefused(fields),
            }
        }
        // "Sign in with your browser" (#1534): sent without a token (`account_link.rs`); the
        // poll secret goes only into the bodies, never into a log line.
        ApiRequest::StartBrowserSignIn { serial } => ApiResult::BrowserSignInStarted {
            serial,
            answer: client.initiate_handoff().await?,
        },
        ApiRequest::PollBrowserSignIn { code, poll_secret } => {
            let request = fluxer_proto::HandoffStatusRequest {
                poll_secret: poll_secret.expose_secret().to_owned(),
                grant: None,
            };
            let answer = client.handoff_status(&code, &request).await?;
            ApiResult::BrowserSignInStatus {
                code,
                answer: Box::new(answer),
            }
        }
        ApiRequest::CancelBrowserSignIn { code, poll_secret } => {
            client
                .cancel_handoff(&code, poll_secret.expose_secret())
                .await?;
            ApiResult::BrowserSignInCancelled
        }
        // Identifier-first sign-in (#29): sent without a token (`account_link.rs`); the ticket
        // and the code go only into the bodies, never into a log line.
        ApiRequest::Identify { serial, request, .. } => match client.identify(&request).await? {
            FormOutcome::Answered(answer) => ApiResult::Identified { serial, answer },
            FormOutcome::Refused(fields) => ApiResult::IdentifyRefused { serial, fields },
        },
        ApiRequest::SendSignInCode { serial, ticket } => {
            let request = fluxer_proto::EmailCodeSendRequest {
                ticket: ticket.expose_secret().to_owned(),
            };
            match client.send_email_code(&request).await? {
                FormOutcome::Answered(answer) => ApiResult::SignInCodeSent { serial, answer },
                FormOutcome::Refused(fields) => ApiResult::IdentifyRefused { serial, fields },
            }
        }
        ApiRequest::VerifySignInCode {
            serial,
            ticket,
            code,
            consent,
            global_name,
        } => {
            let request = fluxer_proto::EmailCodeVerifyRequest {
                ticket: ticket.expose_secret().to_owned(),
                code: code.expose_secret().to_owned(),
                consent,
                global_name,
            };
            match client.verify_email_code(&request).await? {
                FormOutcome::Answered(answer) => ApiResult::SignInCodeVerified {
                    serial,
                    answer: Box::new(answer),
                },
                FormOutcome::Refused(fields) => ApiResult::IdentifyRefused { serial, fields },
            }
        }
        // The link signs this client in with the request's own token (#1366).
        ApiRequest::Logout | ApiRequest::RevokeLogin { .. } => {
            client.logout().await?;
            ApiResult::LoggedOut
        }
        ApiRequest::Me => ApiResult::Me(Box::new(retry_get(GET_BACKOFF, || client.me()).await?)),
        ApiRequest::FetchExperimentAssignments { owner_id } => {
            ApiResult::ExperimentAssignments {
                request_id: id,
                owner_id,
                response: Box::new(retry_get(GET_BACKOFF, || client.experiment_assignments()).await?),
            }
        }
        ApiRequest::FetchMessages {
            channel_id,
            before,
            around,
            limit,
        } => {
            let query = MessagesQuery {
                limit,
                before,
                after: None,
                around,
            };
            let items = retry_get(GET_BACKOFF, || client.messages(channel_id, &query)).await?;
            match around {
                Some(around) => ApiResult::MessagesAround {
                    channel_id,
                    around,
                    items,
                },
                None => ApiResult::Messages {
                    channel_id,
                    before,
                    items,
                },
            }
        }
        ApiRequest::SendMessage {
            channel_id,
            content,
            nonce,
        } => {
            let request = SendMessageRequest {
                content,
                nonce: nonce.clone(),
                ..SendMessageRequest::default()
            };
            let message = client.send_message(channel_id, &request).await?;
            ApiResult::Sent {
                nonce,
                message: Box::new(message),
            }
        }
        ApiRequest::EditMessage {
            channel_id,
            message_id,
            content,
        } => {
            let request = EditMessageRequest {
                content: Some(content),
                ..EditMessageRequest::default()
            };
            let message = client
                .edit_message(channel_id, message_id, &request)
                .await?;
            ApiResult::Edited(Box::new(message))
        }
        ApiRequest::DeleteMessage {
            channel_id,
            message_id,
        } => {
            client.delete_message(channel_id, message_id).await?;
            ApiResult::Deleted {
                channel_id,
                message_id,
            }
        }
        // Under slowmode the answer says how long until the next send (#307).
        ApiRequest::Typing { channel_id } => match client.typing(channel_id).await? {
            cooldowns if cooldowns.message_send_cooldown_ms > 0 => ApiResult::TypingCooldown {
                channel_id,
                message_send_cooldown_ms: cooldowns.message_send_cooldown_ms,
            },
            _ => ApiResult::TypingOk,
        },
        ApiRequest::Ack {
            channel_id,
            message_id,
        } => {
            client
                .ack(
                    channel_id,
                    message_id,
                    &fluxer_proto::models::AckBody::default(),
                )
                .await?;
            ApiResult::AckOk
        }
        ApiRequest::CallEligibility { channel_id } => ApiResult::CallEligibility {
            channel_id,
            eligibility: retry_get(GET_BACKOFF, || client.call_eligibility(channel_id)).await?,
        },
        ApiRequest::Ring {
            channel_id,
            recipients,
        } => {
            client.ring(channel_id, recipients.as_deref()).await?;
            ApiResult::RingOk
        }
        ApiRequest::StopRinging {
            channel_id,
            recipients,
        } => {
            client
                .stop_ringing(channel_id, recipients.as_deref())
                .await?;
            ApiResult::StopRingingOk
        }
        ApiRequest::EndCall { channel_id } => {
            client.end_call(channel_id).await?;
            ApiResult::EndCallOk
        }
        ApiRequest::FetchGuildSounds { guild_id } => ApiResult::GuildSounds {
            guild_id,
            sounds: retry_get(GET_BACKOFF, || client.guild_soundboard_sounds(guild_id)).await?,
        },
        ApiRequest::FetchDefaultSounds => ApiResult::DefaultSounds(
            retry_get(GET_BACKOFF, || client.soundboard_default_sounds()).await?,
        ),
        ApiRequest::ProbeSoundboard { probe } => ApiResult::SoundboardProbe {
            probe,
            sounds: retry_get(GET_BACKOFF, || client.soundboard_default_sounds()).await?,
        },
        // Member cosmetics (Member cosmetics plan, Task 20): the store sends them only while
        // the account's server advertises the feature.
        ApiRequest::CosmeticsCatalogue
        | ApiRequest::GuildNameplates(_)
        | ApiRequest::NameplateBlocklist(_) => cosmetics_get(client, id, req).await?,
        // The writes of Member cosmetics 21: each sent once, its answer naming its effect.
        ApiRequest::SetMemberCosmetics { guild_id, choice } => ApiResult::MemberCosmeticsSaved {
            id,
            guild_id,
            member: Box::new(client.set_member_cosmetics(guild_id, &choice).await?),
        },
        ApiRequest::SetCosmeticsEverywhere(choice) => ApiResult::CosmeticsEverywhere {
            id,
            accepted: client.set_cosmetics_everywhere(&choice).await?,
        },
        ApiRequest::CreateNameplate {
            guild_id,
            name,
            image,
        } => {
            // The picked file, read here; neither its path nor its content is logged.
            let image = crate::dailyuse_rt::image_data_uri(files, &image).await?;
            let request = fluxer_proto::models::NameplateCreate { name, image };
            ApiResult::NameplateCreated {
                id,
                guild_id,
                nameplate: Box::new(client.create_guild_nameplate(guild_id, &request).await?),
            }
        }
        ApiRequest::RenameNameplate {
            guild_id,
            nameplate_id,
            name,
        } => {
            let request = fluxer_proto::models::NameplateRename { name };
            ApiResult::NameplateRenamed {
                id,
                guild_id,
                nameplate: Box::new(
                    client
                        .rename_guild_nameplate(guild_id, nameplate_id, &request)
                        .await?,
                ),
            }
        }
        ApiRequest::DeleteNameplate {
            guild_id,
            nameplate_id,
        } => {
            client
                .delete_guild_nameplate(guild_id, nameplate_id)
                .await?;
            ApiResult::NameplateDeleted {
                id,
                guild_id,
                nameplate_id,
            }
        }
        ApiRequest::ResetMemberCosmetics {
            guild_id,
            user_id,
            reset,
        } => {
            client
                .reset_member_cosmetics(guild_id, user_id, &reset)
                .await?;
            ApiResult::MemberCosmeticsReset {
                id,
                guild_id,
                user_id,
            }
        }
        ApiRequest::SetNameplateBlocklist {
            guild_id,
            nameplate_ids,
        } => {
            let request = fluxer_proto::models::NameplateBlocklist { nameplate_ids };
            ApiResult::NameplateBlocklistSaved {
                id,
                guild_id,
                nameplate_ids: client
                    .set_nameplate_blocklist(guild_id, &request)
                    .await?
                    .nameplate_ids,
            }
        }
        ApiRequest::SendSound {
            channel_id,
            sound_id,
            source_guild_id,
        } => {
            client
                .send_soundboard_sound(channel_id, sound_id, source_guild_id)
                .await?;
            ApiResult::SoundSent
        }
        ApiRequest::CreateSound {
            guild_id,
            name,
            content_type,
            bytes,
            volume,
            emoji_id,
            emoji_name,
        } => {
            let upload = SoundUpload {
                name: &name,
                content_type: &content_type,
                audio: bytes.as_slice(),
                volume,
                emoji_id,
                emoji_name: emoji_name.as_deref(),
            };
            ApiResult::SoundCreated(Box::new(
                client.create_soundboard_sound(guild_id, &upload).await?,
            ))
        }
        ApiRequest::UpdateSound {
            guild_id,
            sound_id,
            changes,
        } => ApiResult::SoundUpdated(Box::new(
            client
                .update_soundboard_sound(guild_id, sound_id, &changes)
                .await?,
        )),
        ApiRequest::DeleteSound { guild_id, sound_id } => {
            client.delete_soundboard_sound(guild_id, sound_id).await?;
            ApiResult::SoundDeleted { guild_id, sound_id }
        }
        ApiRequest::FetchEntranceSounds => {
            ApiResult::EntranceSounds(retry_get(GET_BACKOFF, || client.entrance_sounds()).await?)
        }
        ApiRequest::PostEntranceSound {
            channel_id,
            sound_id,
        } => {
            client.post_entrance_sound(channel_id, sound_id).await?;
            ApiResult::EntranceSoundPosted
        }
        ApiRequest::UploadEntranceSound { name, bytes } => ApiResult::EntranceSoundUploaded(
            client
                .upload_entrance_sound(&name, bytes.as_slice())
                .await?,
        ),
        ApiRequest::RenameEntranceSound { sound_id, name } => {
            ApiResult::EntranceSoundRenamed(client.rename_entrance_sound(sound_id, &name).await?)
        }
        ApiRequest::DeleteEntranceSound { sound_id } => {
            client.delete_entrance_sound(sound_id).await?;
            ApiResult::EntranceSoundDeleted(sound_id)
        }
        ApiRequest::PutEntranceSoundSelection { scope_id, sound_id } => {
            // The store builds the id from an `EntranceSoundScope`; one that does not parse
            // would be a bug there, not something to send.
            let Some(scope) = EntranceSoundScope::parse(&scope_id) else {
                return Err(ApiError::Http {
                    status: 400,
                    code: None,
                    message: "not an entrance-sound scope".to_owned(),
                });
            };
            client
                .set_entrance_sound_selection(&scope, sound_id)
                .await?;
            ApiResult::EntranceSelectionSet { scope_id, sound_id }
        }
        // The bytes wait for the `PlayClip` that follows. A clip the engine still holds
        // decoded is not downloaded again.
        ApiRequest::FetchMedia { url, purpose } => match &purpose {
            MediaPurpose::Clip { key } => {
                if !media.has_clip(key) {
                    let bytes = client.fetch_media(&url).await?;
                    media.keep(key.clone(), bytes);
                }
                ApiResult::Media { purpose }
            }
            // A text attachment's preview (#377): its text, or `None` past the size cap.
            MediaPurpose::Text { attachment_id } => {
                let max =
                    usize::try_from(flaxative_core::chat::text_previews::TEXT_PREVIEW_MAX_BYTES)
                        .unwrap_or(usize::MAX);
                let bytes = client.fetch_media_within(&url, max).await?;
                ApiResult::AttachmentText {
                    attachment_id: *attachment_id,
                    text: bytes.map(|bytes| String::from_utf8_lossy(&bytes).into_owned()),
                }
            }
        },
        request @ (ApiRequest::FetchProfile { user_id, guild_id }
        | ApiRequest::FetchCachedProfile { user_id, guild_id }) => {
            // The web app always asks for the mutuals (`UserProfileCommands.tsx:37-43`).
            let query = UserProfileQuery {
                guild_id,
                with_mutual_friends: true,
                with_mutual_guilds: true,
            };
            let profile = Box::new(
                retry_get(GET_BACKOFF, || client.user_profile(user_id, &query)).await?,
            );
            if matches!(request, ApiRequest::FetchCachedProfile { .. }) {
                ApiResult::CachedProfile {
                    id,
                    user_id,
                    guild_id,
                    profile,
                }
            } else {
                ApiResult::Profile {
                    user_id,
                    guild_id,
                    profile,
                }
            }
        }
        ApiRequest::OpenDm { recipient_id } => {
            ApiResult::DmOpened(Box::new(client.create_dm(recipient_id).await?))
        }
        ApiRequest::UploadStreamPreview { key, channel_id } => {
            previews.upload(client, key, channel_id).await?
        }
        ApiRequest::FetchStreamPreview { key } => previews.fetch(client, key).await?,
        // "Import Discord template" (#1533): not the API client; always answered, a failure
        // included, so the view can say which.
        ApiRequest::FetchTemplate { code } => {
            let outcome = match templates {
                Some(templates) => templates.fetch(&code).await.map(Box::new),
                None => Err(fluxer_proto::models::TemplateFetchError::Network),
            };
            ApiResult::TemplateFetched { code, outcome }
        }
        // The daily-use requests (Daily use 4, 5 and 28), the member PATCH (#134) and the
        // group DM icon (#317).
        req @ (ApiRequest::UpdateMemberVoice { .. }
        | ApiRequest::EditGroupDmIcon { .. }
        | ApiRequest::PatchUserGuildSettings { .. }
        | ApiRequest::AckReadStates(_)
        | ApiRequest::UnreadCounts(_)
        | ApiRequest::SendFriendRequestByTag(_)
        | ApiRequest::SendFriendRequest { .. }
        | ApiRequest::AcceptFriendRequest { .. }
        | ApiRequest::BlockUser { .. }
        | ApiRequest::RemoveRelationship { .. }
        | ApiRequest::SetFriendNickname { .. }
        | ApiRequest::FetchInvite { .. }
        | ApiRequest::AcceptInvite { .. }
        | ApiRequest::CreateChannelInvite { .. }
        | ApiRequest::FetchChannelInvites { .. }
        | ApiRequest::CreateGuild { .. }
        | ApiRequest::CreateGuildChannel { .. }
        | ApiRequest::LeaveGuild { .. }
        | ApiRequest::LeaveGroupDm { .. }
        | ApiRequest::FetchReportFlow { .. }
        | ApiRequest::SubmitMessageReport(_)
        | ApiRequest::ReportMessageLegacy(_)
        | ApiRequest::FetchUserNote { .. }
        | ApiRequest::FetchUserNotes
        | ApiRequest::PutUserNote { .. }
        | ApiRequest::PinDm { .. }) => {
            return crate::dailyuse_rt::perform(client, files, req).await;
        }
        // Settings → Profile's save and the username change (Profile plan, Task 8), and the
        // community profile's save (Community profiles plan, Task 8).
        req if crate::profile_rt::handles(&req) => {
            return crate::profile_rt::perform(client, files, sudo, req).await;
        }
        // The server administration requests (Server administration 9a, 22).
        req if crate::admin_rt::handles(&req) => {
            return crate::admin_rt::perform(client, files, sudo, req).await;
        }
        // The account, security, devices and authorized apps (Settings plan Task 14).
        req if crate::account_rt::handles(&req) => {
            return crate::account_rt::perform(client, sudo, account, req).await;
        }
        // The settings write queue, voice activity and the data requests (Settings 14).
        req if crate::settings_rt::handles(&req) => {
            return crate::settings_rt::perform(client, sudo, req).await;
        }
        // The own game's icon (game icons spec §6.7): one try (and one wait on a 429, in
        // `fluxer-api`); the store asks once more after a failure. A 404 is no icon.
        ApiRequest::OwnGameIcon { app_id } => ApiResult::OwnGameIcon {
            id,
            app_id,
            icon: client.own_game_icon(app_id.get()).await?.icon,
        },
        // Personal name banners (personal name banners client plan, Task 3): the store sends
        // them only while this connection's READY listed the feature. Each is sent once (the
        // GETs wait once on a 429, in `fluxer-api`), for the reason `cosmetics_get` gives;
        // the replace and delete paths name the slot. Neither the file's path nor its content
        // is logged.
        ApiRequest::PersonalNameplates => {
            ApiResult::PersonalNameplates(client.personal_nameplates().await?)
        }
        // The body's progress goes to the card (#1546).
        ApiRequest::UploadPersonalNameplate { file } => {
            let image = crate::dailyuse_rt::image_data_uri(files, &file).await?;
            let request = fluxer_proto::models::PersonalUpload { image };
            ApiResult::PersonalNameplateUploaded {
                id,
                nameplate: client
                    .upload_personal_nameplate_with_progress(&request, Arc::clone(progress))
                    .await?,
            }
        }
        ApiRequest::ReplacePersonalNameplate { slot, file } => {
            let image = crate::dailyuse_rt::image_data_uri(files, &file).await?;
            let request = fluxer_proto::models::PersonalUpload { image };
            ApiResult::PersonalNameplateReplaced {
                id,
                nameplate: client
                    .replace_personal_nameplate_with_progress(slot, &request, Arc::clone(progress))
                    .await?,
            }
        }
        ApiRequest::DeletePersonalNameplate { slot } => {
            client.delete_personal_nameplate(slot).await?;
            ApiResult::PersonalNameplateDeleted { id, slot }
        }
        ApiRequest::MyGuildCosmetics { guild_id } => ApiResult::MyGuildCosmetics {
            id,
            guild_id,
            cosmetics: client.my_guild_cosmetics(guild_id).await?,
        },
        // Community tags (#1530).
        ApiRequest::GuildTagCard { guild_id } => ApiResult::GuildTagCard {
            id,
            guild_id,
            card: Box::new(client.guild_tag_card(guild_id).await?),
        },
        ApiRequest::SetGuildTag { guild_id, request } => {
            client.set_guild_tag(guild_id, &request).await?;
            ApiResult::GuildTagSaved { id, guild_id }
        }
        ApiRequest::RemoveGuildTag { guild_id } => {
            client.remove_guild_tag(guild_id).await?;
            ApiResult::GuildTagSaved { id, guild_id }
        }
        ApiRequest::WearGuildTag(request) => ApiResult::GuildTagWorn {
            id,
            tag: client.wear_guild_tag(&request).await?,
        },
        ApiRequest::OwnGuildTag => ApiResult::OwnGuildTag {
            id,
            tag: client.my_guild_tag().await?,
        },
        // The answer names its request, so each writer takes only its own (#1169).
        ApiRequest::PatchUserSettings(patch) => ApiResult::UserSettingsPatched {
            id,
            settings: Box::new(client.patch_user_settings(&patch).await?),
        },
        // The answer names its request, so a superseded search's is dropped (#353).
        ApiRequest::SearchMessages(search) => return perform_search(client, id, &search).await,
        ApiRequest::FetchSavedState {
            channel_id,
            message_id,
        } => ApiResult::SavedState {
            id,
            message_id,
            saved: retry_get(GET_BACKOFF, || client.saved_state(channel_id, message_id))
                .await?
                .saved,
        },
        ApiRequest::Favorites(request) => {
            use flaxative_core::chat::favorites::{Reply, Request, Source};
            let reply = match *request {
                Request::Check => Reply::Ready(client.favorites_ready().await?.ready),
                Request::List { messages, cursor } => {
                    Reply::Page(client.favorites_page(messages, cursor).await?)
                }
                Request::Search {
                    messages,
                    query,
                    cursor,
                } => Reply::Search(
                    client
                        .search_favorites(messages, &query, cursor.as_deref())
                        .await?,
                ),
                Request::Add(Source::Link(url)) => Reply::Item(client.favorite_link(&url).await?),
                Request::ArchiveCreate(metadata) => {
                    let (item, created) = client.create_favorite_archive_item(&metadata).await?;
                    Reply::ArchiveCreated(item, created)
                }
                Request::ArchiveRestore {
                    id,
                    name,
                    mime,
                    bytes,
                } => {
                    let (item, stored) = client
                        .restore_favorite_file(id, &name, &mime, Arc::unwrap_or_clone(bytes))
                        .await?;
                    Reply::ArchiveRestored(item, stored)
                }
                Request::Add(Source::File { name, mime, bytes }) => Reply::Item(
                    client
                        .favorite_upload(&name, &mime, bytes.as_slice().to_vec())
                        .await?,
                ),
                Request::Edit { id, name, tags } => {
                    Reply::Item(client.edit_favorite(id, &name, &tags).await?)
                }
                Request::Delete(id) => {
                    client.delete_favorite(id).await?;
                    Reply::Deleted
                }
            };
            ApiResult::Favorites {
                id,
                reply: Box::new(reply),
            }
        }
        ApiRequest::FetchSavedMessages { limit, before } => ApiResult::SavedMessages {
            id,
            items: retry_get(GET_BACKOFF, || client.saved_messages(limit, before)).await?,
        },
        req => return perform_chat(client, req).await,
    })
}

/// `POST /search/messages` for the search effect `id`. A POST, but it changes nothing: tried
/// again like a GET.
///
/// Public for the end-to-end tests.
#[doc(hidden)]
pub async fn perform_search(
    client: &ApiClient,
    id: EffectId,
    search: &SearchRequest,
) -> Result<ApiResult, ApiError> {
    Ok(ApiResult::SearchResults {
        id,
        response: Box::new(retry_get(GET_BACKOFF, || client.search_messages(search)).await?),
    })
}

/// The answer to a request that is not one of [`perform_chat`]'s.
fn not_a_chat_request() -> ApiError {
    ApiError::Http {
        status: 501,
        code: Some("CLIENT_NOT_WIRED".to_owned()),
        message: "not a text chat request".to_owned(),
    }
}

/// Makes the REST call for one of the text chat requests (Text chat 5 and 6). Idempotent
/// GETs are tried up to [`GET_TRIES`] times; everything else is sent once. Any other request
/// fails without calling the server.
///
/// Public for the end-to-end tests of requests the store does not emit yet.
#[doc(hidden)]
#[allow(clippy::too_many_lines, reason = "one short arm per request")]
pub async fn perform_chat(client: &ApiClient, req: ApiRequest) -> Result<ApiResult, ApiError> {
    Ok(match req {
        ApiRequest::SendRichMessage {
            channel_id,
            request,
        } => {
            let message = client.send_message(channel_id, &request).await?;
            ApiResult::Sent {
                nonce: request.nonce.clone(),
                message: Box::new(message),
            }
        }
        ApiRequest::PatchMessage {
            channel_id,
            message_id,
            request,
        } => ApiResult::Edited(Box::new(
            client
                .edit_message(channel_id, message_id, &request)
                .await?,
        )),
        ApiRequest::AckManual {
            channel_id,
            message_id,
        } => {
            client
                .ack(
                    channel_id,
                    message_id,
                    &fluxer_proto::models::AckBody {
                        manual: true,
                        mention_count: None,
                    },
                )
                .await?;
            ApiResult::AckOk
        }
        ApiRequest::DeleteAttachment {
            channel_id,
            message_id,
            attachment_id,
        } => {
            client
                .delete_attachment(channel_id, message_id, attachment_id)
                .await?;
            ApiResult::AttachmentDeleted {
                channel_id,
                message_id,
                attachment_id,
            }
        }
        ApiRequest::RefreshAttachmentUrls { urls } => {
            // A URL that does not parse cannot be signed again; it is left out.
            let parsed: Vec<Url> = urls.iter().filter_map(|url| Url::parse(url).ok()).collect();
            let refreshed = client.refresh_attachment_urls(&parsed).await?;
            ApiResult::AttachmentUrlsRefreshed(
                refreshed
                    .into_iter()
                    .map(|entry| flaxative_core::chat::RefreshedUrl {
                        original: entry.original,
                        url: entry.refreshed,
                    })
                    .collect(),
            )
        }
        ApiRequest::AddReaction {
            channel_id,
            message_id,
            emoji,
        } => {
            client.add_reaction(channel_id, message_id, &emoji).await?;
            ApiResult::ReactionDone {
                channel_id,
                message_id,
            }
        }
        ApiRequest::RemoveOwnReaction {
            channel_id,
            message_id,
            emoji,
        } => {
            client
                .remove_own_reaction(channel_id, message_id, &emoji)
                .await?;
            ApiResult::ReactionDone {
                channel_id,
                message_id,
            }
        }
        ApiRequest::RemoveUserReaction {
            channel_id,
            message_id,
            emoji,
            user_id,
        } => {
            client
                .remove_user_reaction(channel_id, message_id, &emoji, user_id)
                .await?;
            ApiResult::ReactionDone {
                channel_id,
                message_id,
            }
        }
        ApiRequest::RemoveEmojiReactions {
            channel_id,
            message_id,
            emoji,
        } => {
            client
                .remove_emoji_reactions(channel_id, message_id, &emoji)
                .await?;
            ApiResult::ReactionDone {
                channel_id,
                message_id,
            }
        }
        ApiRequest::RemoveAllReactions {
            channel_id,
            message_id,
        } => {
            client.remove_all_reactions(channel_id, message_id).await?;
            ApiResult::ReactionDone {
                channel_id,
                message_id,
            }
        }
        ApiRequest::FetchMessage {
            channel_id,
            message_id,
        } => ApiResult::Edited(Box::new(
            retry_get(GET_BACKOFF, || client.message(channel_id, message_id)).await?,
        )),
        ApiRequest::VotePoll {
            channel_id,
            message_id,
            answers,
        } => {
            client
                .vote_poll(channel_id, message_id, answers.clone())
                .await?;
            ApiResult::PollVoted {
                channel_id,
                message_id,
                answers,
            }
        }
        ApiRequest::EndPoll {
            channel_id,
            message_id,
        } => ApiResult::Edited(Box::new(client.end_poll(channel_id, message_id).await?)),
        ApiRequest::FetchPollVoters {
            channel_id,
            message_id,
            answer,
            after,
            limit,
        } => {
            let page = retry_get(GET_BACKOFF, || {
                client.poll_voters(channel_id, message_id, answer, after, limit)
            })
            .await?;
            ApiResult::PollVoters {
                channel_id,
                message_id,
                answer,
                after,
                limit,
                page,
            }
        }
        ApiRequest::FetchReactionUsers {
            channel_id,
            message_id,
            emoji,
            after,
            limit,
        } => {
            let page = retry_get(GET_BACKOFF, || {
                client.reaction_users(channel_id, message_id, &emoji, after, limit)
            })
            .await?;
            ApiResult::ReactionUsers {
                channel_id,
                message_id,
                emoji,
                after,
                limit,
                page,
            }
        }
        ApiRequest::FetchPins { channel_id, query } => {
            let page = retry_get(GET_BACKOFF, || client.pins(channel_id, &query)).await?;
            ApiResult::Pins {
                channel_id,
                before: query.before,
                page,
            }
        }
        ApiRequest::Pin {
            channel_id,
            message_id,
        } => {
            client.pin(channel_id, message_id).await?;
            ApiResult::Pinned {
                channel_id,
                message_id,
                pinned: true,
            }
        }
        ApiRequest::Unpin {
            channel_id,
            message_id,
        } => {
            client.unpin(channel_id, message_id).await?;
            ApiResult::Pinned {
                channel_id,
                message_id,
                pinned: false,
            }
        }
        ApiRequest::AckPins { channel_id } => {
            client.ack_pins(channel_id).await?;
            ApiResult::PinsAcked { channel_id }
        }
        // Answered in `perform`, which names the request's effect (#353).
        ApiRequest::SearchMessages(_)
        | ApiRequest::FetchSavedState { .. }
        | ApiRequest::Favorites(..)
        | ApiRequest::FetchSavedMessages { .. } => return Err(not_a_chat_request()),
        ApiRequest::SaveMessage {
            channel_id,
            message_id,
        } => {
            // The route is chosen before the write: a failed save is never sent to the other one.
            if matches!(client.favorites_ready().await, Ok(state) if state.ready) {
                client.favorite_message(channel_id, message_id).await?;
            } else {
                client.save_message(channel_id, message_id).await?;
            }
            ApiResult::Saved {
                message_id,
                saved: true,
            }
        }
        ApiRequest::UnsaveMessage { message_id } => {
            client.unsave_message(message_id).await?;
            ApiResult::Saved {
                message_id,
                saved: false,
            }
        }
        ApiRequest::FetchRecentMentions(query) => ApiResult::RecentMentions(
            retry_get(GET_BACKOFF, || client.recent_mentions(&query)).await?,
        ),
        ApiRequest::DeleteRecentMention { message_id } => {
            client.delete_recent_mention(message_id).await?;
            ApiResult::RecentMentionDeleted { message_id }
        }
        ApiRequest::CreateGroupDm(request) => {
            ApiResult::DmOpened(Box::new(client.create_group_dm(&request).await?))
        }
        ApiRequest::AddRecipient {
            channel_id,
            user_id,
        } => {
            client.add_recipient(channel_id, user_id).await?;
            ApiResult::RecipientAdded {
                channel_id,
                user_id,
            }
        }
        ApiRequest::RemoveRecipient {
            channel_id,
            user_id,
        } => {
            client.remove_recipient(channel_id, user_id).await?;
            ApiResult::RecipientRemoved {
                channel_id,
                user_id,
            }
        }
        ApiRequest::EditChannel {
            channel_id,
            request,
        } => ApiResult::ChannelEdited(Box::new(client.edit_channel(channel_id, &request).await?)),
        // The group DM icon needs the picked file read and sent as a data URI: the runtime
        // makes it with the file reader (`dailyuse_rt::perform`), not here.
        ApiRequest::EditGroupDmIcon { .. } => return Err(not_a_chat_request()),
        ApiRequest::CloseChannel { channel_id } => {
            client.close_channel(channel_id).await?;
            ApiResult::ChannelClosed { channel_id }
        }
        ApiRequest::FetchRelationships => {
            ApiResult::Relationships(retry_get(GET_BACKOFF, || client.relationships()).await?)
        }
        // Answered in `perform`, which names the request's effect (#1169).
        ApiRequest::PatchUserSettings(_) => return Err(not_a_chat_request()),
        // The notification settings' mention preference (Desktop shell 14).
        ApiRequest::PatchMe(patch) => ApiResult::Me(Box::new(client.patch_me(&patch).await?)),
        ApiRequest::FetchGifsFeatured { locale } => ApiResult::GifsFeatured(Box::new(
            retry_get(GET_BACKOFF, || client.gifs_featured(&locale)).await?,
        )),
        ApiRequest::FetchGifsTrending { locale } => {
            ApiResult::GifsTrending(retry_get(GET_BACKOFF, || client.gifs_trending(&locale)).await?)
        }
        ApiRequest::SearchGifs { query, locale } => {
            let gifs = retry_get(GET_BACKOFF, || client.gifs_search(&query, &locale)).await?;
            ApiResult::GifSearchResults { query, gifs }
        }
        ApiRequest::SuggestGifs { query, locale } => {
            let suggestions =
                retry_get(GET_BACKOFF, || client.gifs_suggest(&query, &locale)).await?;
            ApiResult::GifSuggestions { query, suggestions }
        }
        ApiRequest::RegisterGifShare { id, query, locale } => {
            client.gif_register_share(&id, &query, &locale).await?;
            ApiResult::GifShareRegistered
        }
        ApiRequest::FetchMemes => {
            ApiResult::Memes(retry_get(GET_BACKOFF, || client.memes()).await?)
        }
        ApiRequest::SaveMemeFromMessage {
            channel_id,
            message_id,
            attachment_id,
            embed_index,
            name,
            alt_text,
            tags,
        } => {
            let request = SaveMemeRequest {
                name,
                alt_text,
                tags,
                attachment_id,
                embed_index,
            };
            ApiResult::MemeSaved(Box::new(
                client
                    .save_meme_from_message(channel_id, message_id, &request)
                    .await?,
            ))
        }
        ApiRequest::DeleteMeme { meme_id } => {
            client.delete_meme(meme_id).await?;
            ApiResult::MemeDeleted { meme_id }
        }
        ApiRequest::FetchGuildEmojis { guild_id } => ApiResult::GuildEmojis {
            guild_id,
            emojis: retry_get(GET_BACKOFF, || client.guild_emojis(guild_id)).await?,
        },
        ApiRequest::FetchGuildStickers { guild_id } => ApiResult::GuildStickers {
            guild_id,
            stickers: retry_get(GET_BACKOFF, || client.guild_stickers(guild_id)).await?,
        },
        ApiRequest::CreateThreadFromMessage {
            channel_id,
            message_id,
            request,
        } => ApiResult::ThreadCreated(Box::new(
            client
                .create_thread_from_message(channel_id, message_id, &request)
                .await?,
        )),
        ApiRequest::CreateThread {
            channel_id,
            request,
        } => ApiResult::ThreadCreated(Box::new(client.create_thread(channel_id, &request).await?)),
        ApiRequest::FetchActiveThreads { guild_id } => ApiResult::ActiveThreads {
            guild_id,
            threads: retry_get(GET_BACKOFF, || client.active_threads(guild_id))
                .await?
                .threads,
        },
        ApiRequest::JoinThread { thread_id } => {
            client.join_thread(thread_id).await?;
            ApiResult::ThreadJoined { thread_id }
        }
        ApiRequest::LeaveThread { thread_id } => {
            client.leave_thread(thread_id).await?;
            ApiResult::ThreadLeft { thread_id }
        }
        // Channel types (Text chat plan, Tasks 37, 38 and 42; spec §18.3).
        ApiRequest::FetchChannel { id } => ApiResult::Channel(Box::new(
            retry_get(GET_BACKOFF, || client.get_channel(id)).await?,
        )),
        ApiRequest::CreateForumPost { forum_id, request } => ApiResult::ForumPostCreated(Box::new(
            client.create_forum_post(forum_id, &request).await?,
        )),
        ApiRequest::SearchThreads { channel_id, query } => {
            let response =
                retry_get(GET_BACKOFF, || client.search_threads(channel_id, &query)).await?;
            ApiResult::ThreadSearch {
                channel_id,
                query,
                response,
            }
        }
        ApiRequest::PostData { forum_id, ids } => ApiResult::PostData {
            forum_id,
            data: client.post_data(forum_id, &ids).await?,
        },
        ApiRequest::ArchivedThreads {
            channel_id,
            kind,
            before,
            limit,
        } => {
            let page = retry_get(GET_BACKOFF, || {
                archived_threads(client, channel_id, kind, before, limit)
            })
            .await?;
            ApiResult::ArchivedThreads {
                channel_id,
                kind,
                page,
            }
        }
        ApiRequest::EditThread { thread_id, request } => {
            ApiResult::ThreadEdited(Box::new(client.edit_thread(thread_id, &request).await?))
        }
        ApiRequest::DeleteChannel { id } => {
            client.delete_channel(id).await?;
            ApiResult::ChannelDeleted { id }
        }
        ApiRequest::AddThreadMember { thread_id, user_id } => {
            client.add_thread_member(thread_id, user_id).await?;
            ApiResult::ThreadMemberAdded { thread_id, user_id }
        }
        ApiRequest::RemoveThreadMember { thread_id, user_id } => {
            client.remove_thread_member(thread_id, user_id).await?;
            ApiResult::ThreadMemberRemoved { thread_id, user_id }
        }
        ApiRequest::PatchThreadMemberSettings { thread_id, patch } => {
            client
                .patch_thread_member_settings(thread_id, &patch)
                .await?;
            ApiResult::ThreadMemberSettingsPatched { thread_id }
        }
        ApiRequest::Crosspost {
            channel_id,
            message_id,
        } => ApiResult::Crossposted(Box::new(client.crosspost(channel_id, message_id).await?)),
        ApiRequest::CrosspostSource {
            channel_id,
            message_id,
        } => ApiResult::CrosspostSource {
            channel_id,
            message_id,
            source: retry_get(GET_BACKOFF, || {
                client.crosspost_source(channel_id, message_id)
            })
            .await?,
        },
        ApiRequest::FollowChannel {
            channel_id,
            request,
        } => ApiResult::Followed(client.follow_channel(channel_id, &request).await?),
        ApiRequest::PurgeNotes { channel_id } => {
            ApiResult::NotesPurged(client.purge_personal_notes(channel_id).await?)
        }
        // The DM list's previews (#1259): one try (and one wait on a 429, in `fluxer-api`);
        // a failure only leaves those previews out.
        ApiRequest::PreloadMessages { serial, channels } => ApiResult::PreloadedMessages {
            serial,
            messages: client.preload_messages(&channels).await?,
        },
        // Listed, not a wildcard: a new request must be placed here or in `perform`.
        ApiRequest::Ack { .. }
        | ApiRequest::CallEligibility { .. }
        | ApiRequest::CreateSound { .. }
        | ApiRequest::DeleteMessage { .. }
        | ApiRequest::DeleteSound { .. }
        | ApiRequest::Discover
        | ApiRequest::EditMessage { .. }
        | ApiRequest::EndCall { .. }
        | ApiRequest::FetchDefaultSounds
        | ApiRequest::ProbeSoundboard { .. }
        | ApiRequest::CosmeticsCatalogue
        | ApiRequest::GuildNameplates(_)
        | ApiRequest::SetMemberCosmetics { .. }
        | ApiRequest::SetCosmeticsEverywhere(_)
        | ApiRequest::CreateNameplate { .. }
        | ApiRequest::RenameNameplate { .. }
        | ApiRequest::DeleteNameplate { .. }
        | ApiRequest::ResetMemberCosmetics { .. }
        | ApiRequest::NameplateBlocklist(_)
        | ApiRequest::SetNameplateBlocklist { .. }
        | ApiRequest::OwnGameIcon { .. }
        | ApiRequest::PersonalNameplates
        | ApiRequest::UploadPersonalNameplate { .. }
        | ApiRequest::ReplacePersonalNameplate { .. }
        | ApiRequest::DeletePersonalNameplate { .. }
        | ApiRequest::MyGuildCosmetics { .. }
        | ApiRequest::GuildTagCard { .. }
        | ApiRequest::SetGuildTag { .. }
        | ApiRequest::RemoveGuildTag { .. }
        | ApiRequest::WearGuildTag(_)
        | ApiRequest::OwnGuildTag
        | ApiRequest::FetchEntranceSounds
        | ApiRequest::FetchGuildSounds { .. }
        | ApiRequest::FetchMedia { .. }
        | ApiRequest::FetchMessages { .. }
        | ApiRequest::FetchProfile { .. }
        | ApiRequest::FetchCachedProfile { .. }
        | ApiRequest::FetchStreamPreview { .. }
        | ApiRequest::Login { .. }
        | ApiRequest::LoginTotp { .. }
        | ApiRequest::StartBrowserSignIn { .. }
        | ApiRequest::PollBrowserSignIn { .. }
        | ApiRequest::CancelBrowserSignIn { .. }
        | ApiRequest::Identify { .. }
        | ApiRequest::SendSignInCode { .. }
        | ApiRequest::VerifySignInCode { .. }
        | ApiRequest::Register(_)
        | ApiRequest::RecoverAccount(_)
        | ApiRequest::CheckResetToken(_)
        | ApiRequest::ForgotPassword(_)
        | ApiRequest::UsernameSuggestions { .. }
        | ApiRequest::CheckUsernameTag { .. }
        | ApiRequest::UsernameAvailability { .. }
        | ApiRequest::ConfirmWebApp { .. }
        | ApiRequest::FetchStatusPage { .. }
        | ApiRequest::ResetPassword { .. }
        | ApiRequest::Logout
        | ApiRequest::RevokeLogin { .. }
        | ApiRequest::Me
        | ApiRequest::OpenDm { .. }
        | ApiRequest::PostEntranceSound { .. }
        | ApiRequest::UploadEntranceSound { .. }
        | ApiRequest::RenameEntranceSound { .. }
        | ApiRequest::DeleteEntranceSound { .. }
        | ApiRequest::PutEntranceSoundSelection { .. }
        | ApiRequest::Ring { .. }
        | ApiRequest::SendMessage { .. }
        | ApiRequest::SendSound { .. }
        | ApiRequest::StopRinging { .. }
        | ApiRequest::Typing { .. }
        | ApiRequest::UpdateMemberVoice { .. }
        | ApiRequest::UpdateSound { .. }
        | ApiRequest::UploadStreamPreview { .. }
        | ApiRequest::PatchUserGuildSettings { .. }
        | ApiRequest::AckReadStates(_)
        | ApiRequest::UnreadCounts(_)
        | ApiRequest::SendFriendRequestByTag(_)
        | ApiRequest::SendFriendRequest { .. }
        | ApiRequest::AcceptFriendRequest { .. }
        | ApiRequest::BlockUser { .. }
        | ApiRequest::RemoveRelationship { .. }
        | ApiRequest::SetFriendNickname { .. }
        | ApiRequest::FetchInvite { .. }
        | ApiRequest::AcceptInvite { .. }
        | ApiRequest::CreateChannelInvite { .. }
        | ApiRequest::FetchChannelInvites { .. }
        | ApiRequest::CreateGuild { .. }
        | ApiRequest::FetchTemplate { .. }
        | ApiRequest::CreateGuildChannel { .. }
        | ApiRequest::LeaveGuild { .. }
        | ApiRequest::LeaveGroupDm { .. }
        | ApiRequest::FetchReportFlow { .. }
        | ApiRequest::SubmitMessageReport(_)
        | ApiRequest::ReportMessageLegacy(_)
        | ApiRequest::FetchUserNote { .. }
        | ApiRequest::FetchUserNotes
        | ApiRequest::PutUserNote { .. }
        | ApiRequest::PinDm { .. }
        | ApiRequest::UpdateGuild { .. }
        | ApiRequest::DeleteGuild { .. }
        | ApiRequest::TransferOwnership { .. }
        | ApiRequest::CreateRole { .. }
        | ApiRequest::UpdateRole { .. }
        | ApiRequest::DeleteRole { .. }
        | ApiRequest::UpdateRolePositions { .. }
        | ApiRequest::UpdateChannel { .. }
        | ApiRequest::UpdateChannelPositions { .. }
        | ApiRequest::FetchFollowerStats { .. }
        | ApiRequest::UpdateMember { .. }
        | ApiRequest::UpdateOwnMember { .. }
        | ApiRequest::UpdateOwnMemberProfile { .. }
        | ApiRequest::AddMemberRole { .. }
        | ApiRequest::RemoveMemberRole { .. }
        | ApiRequest::AddOwnMemberRole { .. }
        | ApiRequest::RemoveOwnMemberRole { .. }
        | ApiRequest::UpdateSelfAssignableRoleSections { .. }
        | ApiRequest::KickMember { .. }
        | ApiRequest::BanMember { .. }
        | ApiRequest::FetchBans { .. }
        | ApiRequest::UnbanMember { .. }
        | ApiRequest::SearchMembers { .. }
        | ApiRequest::FetchGuildInvites { .. }
        | ApiRequest::DeleteInvite { .. }
        | ApiRequest::FetchRtcRegions { .. }
        | ApiRequest::UpdateProfile { .. }
        | ApiRequest::PreviewProfileBadges(_)
        // The user settings' requests: Settings plan Task 14 wires them.
        | ApiRequest::WriteUserSettings { .. }
        | ApiRequest::FetchUserSettings
        | ApiRequest::FetchExperimentAssignments { .. }
        | ApiRequest::ChangePassword { .. }
        | ApiRequest::FetchRecoveryKitStatus
        | ApiRequest::CreateRecoveryKit { .. }
        | ApiRequest::FetchSessions
        | ApiRequest::LogoutSessions { .. }
        | ApiRequest::EnableTotp { .. }
        | ApiRequest::DisableTotp { .. }
        | ApiRequest::FetchBackupCodes { .. }
        | ApiRequest::FetchPasskeys
        | ApiRequest::RenamePasskey { .. }
        | ApiRequest::DeletePasskey { .. }
        | ApiRequest::FetchAuthorizations
        | ApiRequest::RevokeAuthorizations { .. }
        | ApiRequest::DisableAccount { .. }
        | ApiRequest::DeleteAccount { .. }
        | ApiRequest::SetVoiceActivitySharing { .. }
        | ApiRequest::RequestHarvest { .. }
        | ApiRequest::FetchLatestHarvest
        | ApiRequest::FetchHarvestDownload { .. }
        | ApiRequest::BulkDeleteMyMessages { .. } => return Err(not_a_chat_request()),
    })
}

/// One page of at most `limit` threads of an archived-thread list. The public and private
/// lists page by archive time, the user's own private list by thread id; a `before` of the
/// other kind (which the store never sends) starts from the newest.
async fn archived_threads(
    client: &ApiClient,
    channel_id: Snowflake,
    kind: ArchivedKind,
    before: Option<ArchivedBefore>,
    limit: u8,
) -> Result<ArchivedThreads, ApiError> {
    let by_time = || ArchivedThreadsQuery {
        before: match before {
            Some(ArchivedBefore::Archived(at)) => Some(at),
            Some(ArchivedBefore::Thread(_)) | None => None,
        },
        limit,
    };
    match kind {
        ArchivedKind::Public => client.archived_public_threads(channel_id, &by_time()).await,
        ArchivedKind::Private => {
            client
                .archived_private_threads(channel_id, &by_time())
                .await
        }
        ArchivedKind::MinePrivate => {
            let before = match before {
                Some(ArchivedBefore::Thread(id)) => Some(id),
                Some(ArchivedBefore::Archived(_)) | None => None,
            };
            client
                .my_archived_private_threads(channel_id, before, limit)
                .await
        }
    }
}

/// The member cosmetics GETs (Member cosmetics plan, Task 20), each sent once, unlike the
/// other GETs ([`GET_TRIES`]): a later try could reach a server that has withdrawn the
/// feature meanwhile (a reconnect `READY` without `member_cosmetics` during the backoff),
/// and the store asks again itself when it next needs the answer (the picker's next
/// opening, the Banners tab's "Try again", community settings opening again).
async fn cosmetics_get(
    client: &ApiClient,
    id: EffectId,
    req: ApiRequest,
) -> Result<ApiResult, ApiError> {
    Ok(match req {
        ApiRequest::CosmeticsCatalogue => {
            ApiResult::CosmeticsCatalogue(client.cosmetics_catalogue().await?)
        }
        ApiRequest::GuildNameplates(guild_id) => ApiResult::GuildNameplates {
            guild_id,
            nameplates: client.guild_nameplates(guild_id).await?,
        },
        ApiRequest::NameplateBlocklist(guild_id) => ApiResult::NameplateBlocklist {
            id,
            guild_id,
            nameplate_ids: client.nameplate_blocklist(guild_id).await?.nameplate_ids,
        },
        other => unreachable!("not a cosmetics GET: {other:?}"),
    })
}

/// Runs an idempotent request, again after `backoff` (then twice that) while it fails in a
/// way another try can fix, [`GET_TRIES`] times in all.
async fn retry_get<T, F, Fut>(backoff: Duration, mut request: F) -> Result<T, ApiError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, ApiError>>,
{
    let mut wait = backoff;
    let mut tries = 1;
    loop {
        match request().await {
            Err(error) if tries < GET_TRIES && is_transient(&error) => {
                tracing::debug!(%error, tries, "retrying a GET");
                let pause = match &error {
                    ApiError::RateLimited { retry_after } => wait.max(*retry_after),
                    _ => wait,
                };
                tokio::time::sleep(pause).await;
                wait = wait.saturating_mul(2);
                tries += 1;
            }
            result => return result,
        }
    }
}

/// Whether sending the same request again can succeed: the network or the server had a bad
/// moment. A rate limit the client is asked to sit out for longer than `fluxer-api` itself
/// would wait is reported instead.
fn is_transient(error: &ApiError) -> bool {
    match error {
        ApiError::Transport(_) => true,
        ApiError::Http { status, .. } => matches!(status, 500 | 502 | 503 | 504),
        // A 503 that names its wait is still a 503, as it was before it had its own variant.
        ApiError::Unavailable { .. } => true,
        ApiError::RateLimited { retry_after } => *retry_after <= fluxer_api::MAX_RETRY_WAIT,
        ApiError::Unauthorized
        | ApiError::CaptchaRequired { .. }
        | ApiError::IpAuthorizationRequired
        | ApiError::Invalid { .. }
        | ApiError::Decode(_) => false,
    }
}

/// `ApiError` as the store knows it (`flaxative-core` cannot depend on `fluxer-api`).
pub(crate) fn core_error(error: ApiError) -> CoreError {
    match error {
        ApiError::Unauthorized => CoreError::Unauthorized,
        ApiError::CaptchaRequired { site_key } => CoreError::CaptchaRequired { site_key },
        ApiError::IpAuthorizationRequired => CoreError::IpAuthorizationRequired,
        ApiError::RateLimited { retry_after } => CoreError::RateLimited { retry_after },
        ApiError::Http {
            status,
            code,
            message,
        } => CoreError::Http {
            status,
            code,
            message,
        },
        ApiError::Invalid { message, fields } => CoreError::Invalid { message, fields },
        // Every request but the personal banner ones sees a busy 503 as it always did.
        ApiError::Unavailable { code, message, .. } => CoreError::Http {
            status: 503,
            code,
            message,
        },
        // The URL is the instance's and adds nothing the user does not know.
        ApiError::Transport(error) => CoreError::Network(error.without_url().to_string()),
        ApiError::Decode(error) => CoreError::Decode(error.to_string()),
    }
}

/// The text of a personal name banner answer that did not decode (#1522 item 4): serde's own
/// message can quote the offending value, which then reached the debug log.
pub(crate) const PERSONAL_DECODE: &str = "the answer is not the expected name banner JSON";

/// `ApiError` as the store knows it, for a personal name banner request: a busy 503 keeps its
/// wait ([`CoreError::Unavailable`]), which the "Your banner" card shows ("Your old banner is
/// still being removed"). An answer that did not decode is [`PERSONAL_DECODE`], whatever it
/// held. Everything else as [`core_error`].
pub(crate) fn personal_core_error(error: ApiError) -> CoreError {
    match error {
        ApiError::Decode(_) => CoreError::Decode(PERSONAL_DECODE.to_owned()),
        ApiError::Unavailable {
            retry_after,
            code,
            message,
        } => CoreError::Unavailable {
            retry_after,
            code,
            message,
        },
        other => core_error(other),
    }
}

/// `fluxer_gateway::GatewayState` as the store knows it (`flaxative-core` cannot depend on
/// `fluxer-gateway`).
fn core_gateway_state(state: fluxer_gateway::GatewayState) -> GatewayState {
    use fluxer_gateway::GatewayState as Wire;
    match state {
        Wire::Disconnected => GatewayState::Disconnected,
        Wire::Connecting => GatewayState::Connecting,
        Wire::Identifying => GatewayState::Identifying,
        Wire::Resuming => GatewayState::Resuming,
        Wire::Ready { session_id } => GatewayState::Ready { session_id },
        Wire::Reconnecting => GatewayState::Reconnecting,
        Wire::AuthFailed => GatewayState::AuthFailed,
    }
}

/// What one gateway connection task works with.
pub(crate) struct GatewaySession {
    /// The account whose link the connection is.
    pub(crate) key: AccountKey,
    pub(crate) url: Url,
    pub(crate) token: SecretString,
    /// `e2ee_capable` of `IDENTIFY`.
    pub(crate) e2ee_capable: bool,
    pub(crate) generation: u64,
    pub(crate) io: mpsc::UnboundedSender<IoEvent>,
    pub(crate) frames: mpsc::UnboundedReceiver<Envelope>,
    pub(crate) stop: oneshot::Receiver<()>,
    pub(crate) tap: Option<FrameTap>,
}

/// Drives one gateway connection until it is told to stop or the token is rejected. Once
/// the first socket is open the `Connection` keeps itself alive; until then this task
/// retries with backoff.
pub(crate) async fn gateway_task(session: GatewaySession) {
    let GatewaySession {
        key,
        url,
        token,
        e2ee_capable,
        generation,
        io,
        mut frames,
        mut stop,
        tap,
    } = session;
    let report = |event: CoreEvent| {
        let _ = io.send(IoEvent::Gateway {
            key,
            generation,
            event,
        });
    };

    let mut wait = CONNECT_BACKOFF;
    let mut connection = loop {
        report(CoreEvent::GatewayState(GatewayState::Connecting));
        let machine = GatewayMachine::new(token.clone(), client_properties(e2ee_capable));
        let attempt = Connection::connect_with_tap(url.clone(), machine, tap.clone());
        let error = tokio::select! {
            _ = &mut stop => return,
            result = attempt => match result {
                Ok(connection) => break connection,
                Err(error) => error,
            },
        };
        tracing::warn!(%error, retry_in = ?wait, "cannot connect to the gateway");
        report(CoreEvent::GatewayState(GatewayState::Reconnecting));
        tokio::select! {
            _ = &mut stop => return,
            () = tokio::time::sleep(wait) => {}
        }
        wait = wait.saturating_mul(2).min(CONNECT_BACKOFF_MAX);
    };

    loop {
        tokio::select! {
            _ = &mut stop => break,
            frame = frames.recv() => match frame {
                Some(frame) => connection.send(frame),
                None => break,
            },
            event = connection.next() => match event {
                Some(ConnectionEvent::Dispatch(_, event)) => report(CoreEvent::Gateway(event)),
                Some(ConnectionEvent::State(state)) => {
                    report(CoreEvent::GatewayState(core_gateway_state(state)));
                }
                // A refused request (op 12): the core fails what it was waiting for (#108).
                Some(ConnectionEvent::Error(error)) => report(CoreEvent::GatewayError(error)),
                // The connection stopped for good; its last state said why.
                None => return,
            },
        }
    }
    connection.close().await;
}

/// What this client says it is in `IDENTIFY`; `e2ee_capable` is the store's
/// (`Effect::ConnectGateway`).
fn client_properties(e2ee_capable: bool) -> ClientProperties {
    let os = std::env::consts::OS.to_owned();
    ClientProperties {
        os: os.clone(),
        browser_version: VERSION.to_owned(),
        system_locale: "en-US".to_owned(),
        locale: "en-US".to_owned(),
        build_version: GIT_SHA.to_owned(),
        desktop_app_version: VERSION.to_owned(),
        desktop_arch: std::env::consts::ARCH.to_owned(),
        desktop_os: os,
        e2ee_capable,
        ..ClientProperties::default()
    }
}

/// Where the persist worker keeps things.
enum PersistenceKind {
    /// The per-account layout (multi-instance spec §10.1, `storage_rt.rs`) under these
    /// directories, upgraded to it first: `settings.toml`, each account's `account.toml` and
    /// cache, and the tokens in the OS keyring (or the given token store,
    /// [`Runtime::with_token_store`]).
    /// The `bool`: this process holds the instance lock, or the folders are a test's own
    /// (an injected token store): the keyring cleanup list is this process's to act on
    /// (review of PR #1412, S3).
    Disk(Paths, Option<Arc<dyn TokenStore>>, bool),
    /// Nowhere: `--devserver` must not read or change the real client's settings, token or
    /// cache. Every operation succeeds and is forgotten, but with
    /// [`Runtime::with_devserver_settings`] the settings file under these (test) directories
    /// (#643).
    Ephemeral(Option<Paths>),
    /// `--devserver` with [`Runtime::with_devserver_session`]: the settings file, the token
    /// (a plain file) and the cache under these (test) directories.
    DevserverSession(Paths),
}

/// What local storage held at startup: the per-account layout's [`ClientLoad`], or the
/// one-account load of the devserver's storage.
#[allow(clippy::large_enum_variant, reason = "sent once, at startup")]
enum Startup {
    Solo(PersistResult),
    Client(ClientLoad),
}

/// Local storage as the worker uses it.
enum Persistence {
    Disk(Box<AccountStorage>),
    Ephemeral(Option<Paths>),
    DevserverSession(Paths, Box<flaxative_platform::Cache>),
}

/// Ends the server session of a stored token nothing points to any more, on its own task
/// (`revoke_rt`: the logout on the token's own instance, then a compare-and-clear of its
/// entry). Without a Tokio runtime (unit tests of the worker) nothing is sent.
fn revoker(tokens: Arc<dyn TokenStore>) -> crate::storage_rt::Revoker {
    let handle = tokio::runtime::Handle::try_current().ok();
    Arc::new(move |revocation: crate::storage_rt::Revocation| {
        let Some(handle) = &handle else {
            tracing::warn!("no runtime to end a forgotten session; trying again at the next start");
            return;
        };
        handle.spawn(crate::revoke_rt::revoke(Arc::clone(&tokens), revocation));
    })
}

/// The devserver session's token file (only with [`Runtime::with_devserver_session`]).
fn devserver_token_file(paths: &Paths) -> std::path::PathBuf {
    paths.data_dir.join("devserver-token")
}

impl Persistence {
    /// Opens local storage and reads what the client wants first. `instance` replaces the
    /// instance of the settings.
    fn load(
        kind: PersistenceKind,
        instance: Option<Url>,
        gate: &Arc<StorageGate>,
    ) -> (Self, Startup) {
        match kind {
            PersistenceKind::Disk(paths, tokens, exclusive) => {
                let tokens = tokens.unwrap_or_else(|| Arc::new(KeyringStore::new()));
                let revoke = revoker(Arc::clone(&tokens));
                // The keyring cleanup list goes through the gate, as the settings files do
                // (review of PR #1412, round 2, N2).
                let ledger_gate: crate::storage_rt::WriteGate = {
                    let gate = Arc::clone(gate);
                    Arc::new(move |write: &mut dyn FnMut()| gate.write(&mut *write).is_some())
                };
                let (storage, load) = AccountStorage::load_with(
                    paths,
                    tokens,
                    instance.as_ref(),
                    revoke,
                    exclusive,
                    ledger_gate,
                );
                (Self::Disk(Box::new(storage)), Startup::Client(load))
            }
            kind => {
                let (persistence, loaded) = Self::load_solo(kind, instance);
                (persistence, Startup::Solo(loaded))
            }
        }
    }

    /// [`Persistence::load`] of the devserver's storage, in the one-account layout.
    fn load_solo(kind: PersistenceKind, instance: Option<Url>) -> (Self, PersistResult) {
        match kind {
            PersistenceKind::Ephemeral(paths) => {
                let mut local = paths.as_ref().map_or_else(
                    || LocalSettings::new(Uuid::new_v4(), settings::new_status_token()),
                    settings::load,
                );
                if let Some(instance) = instance {
                    local.instance_url = instance;
                }
                let loaded = PersistResult::Loaded {
                    token: None,
                    settings: local,
                    cached_ready: None,
                };
                (Self::Ephemeral(paths), loaded)
            }
            PersistenceKind::DevserverSession(paths) => {
                let mut local = settings::load(&paths);
                if let Some(instance) = instance {
                    local.instance_url = instance;
                }
                let cache = flaxative_platform::Cache::open(&paths);
                let token = std::fs::read_to_string(devserver_token_file(&paths))
                    .ok()
                    .filter(|token| !token.is_empty())
                    .map(SecretString::from);
                let cached_ready = token
                    .as_ref()
                    .and_then(|_| cache.get_ready().ok().flatten())
                    .map(Box::new);
                let loaded = PersistResult::Loaded {
                    token,
                    settings: local,
                    cached_ready,
                };
                (Self::DevserverSession(paths, Box::new(cache)), loaded)
            }
            PersistenceKind::Disk(..) => unreachable!("the per-account layout loads in `load`"),
        }
    }

    /// Carries out `op`. `file` is the settings file as last written (seeded from the startup
    /// load): a half of the settings is taken into it and the file is written whole, joined
    /// as it is today (multi-instance plan, Task 5); a navigation write keeps it in step.
    /// `key` is the account the operation came through.
    fn execute(
        &mut self,
        key: AccountKey,
        op: &PersistOp,
        file: &mut LocalSettings,
    ) -> Option<PersistResult> {
        take_half(file, op);
        let local = &*file;
        match self {
            // Nothing is kept (but the test settings file), but a new status API token is
            // still a new token.
            Self::Ephemeral(paths) => Some(match op {
                PersistOp::SaveMachineSettings(_) | PersistOp::SaveAccountLocal(_)
                    if let Some(paths) = paths =>
                {
                    if let Err(error) = settings::save(paths, local) {
                        tracing::warn!(%error, "cannot write the devserver settings file");
                    }
                    PersistResult::Ok
                }
                PersistOp::Navigation(navigation) if let Some(paths) = paths => {
                    if let Err(error) = settings::save_navigation(paths, navigation) {
                        tracing::warn!(%error, "cannot write the devserver settings file");
                    }
                    PersistResult::Ok
                }
                PersistOp::RegenerateStatusToken => {
                    PersistResult::StatusToken(SecretString::from(settings::new_status_token()))
                }
                _ => PersistResult::Ok,
            }),
            Self::DevserverSession(paths, cache) => {
                let written = match op {
                    PersistOp::SaveMachineSettings(_) | PersistOp::SaveAccountLocal(_) => {
                        settings::save(paths, local).err().map(|e| e.to_string())
                    }
                    PersistOp::Navigation(navigation) => {
                        settings::save_navigation(paths, navigation)
                            .err()
                            .map(|e| e.to_string())
                    }
                    PersistOp::SaveToken(token) => std::fs::create_dir_all(&paths.data_dir)
                        .and_then(|()| {
                            std::fs::write(devserver_token_file(paths), token.expose_secret())
                        })
                        .err()
                        .map(|e| e.to_string()),
                    PersistOp::ClearToken => {
                        let _ = cache.clear();
                        std::fs::remove_file(devserver_token_file(paths))
                            .err()
                            .map(|e| e.to_string())
                    }
                    PersistOp::CacheReady(ready) => {
                        cache.put_ready(ready).err().map(|e| e.to_string())
                    }
                    PersistOp::CacheMessages {
                        channel_id,
                        messages,
                    } => cache
                        .put_messages(*channel_id, messages)
                        .err()
                        .map(|e| e.to_string()),
                    PersistOp::RegenerateStatusToken => {
                        return Some(PersistResult::StatusToken(SecretString::from(
                            settings::new_status_token(),
                        )));
                    }
                    // The per-account layout's (multi-instance plan, Task 15); a client of
                    // this layout emits none.
                    PersistOp::SaveAccounts(_) | PersistOp::RekeyToken { .. } => None,
                };
                if let Some(error) = written {
                    tracing::warn!(%error, op = persist_op_name(op), "devserver session write failed");
                }
                Some(PersistResult::Ok)
            }
            Self::Disk(storage) => storage.execute(key, op),
        }
    }
}

impl Persistence {
    /// The token swap's keyring step (Settings plan Task 14): `token` goes where the
    /// session's token is kept (the OS keyring; the test token file of
    /// [`Runtime::with_devserver_session`]; nowhere with plain `--devserver`). Whether it is
    /// stored; a failure is logged without the token.
    fn replace_token(&mut self, key: AccountKey, token: &SecretString) -> bool {
        let failed = match self {
            Self::Ephemeral(_) => return true,
            Self::DevserverSession(paths, _) => std::fs::create_dir_all(&paths.data_dir)
                .and_then(|()| std::fs::write(devserver_token_file(paths), token.expose_secret()))
                .err()
                .map(|error| error.to_string()),
            Self::Disk(storage) => return storage.replace_token(key, token),
        };
        if let Some(error) = &failed {
            tracing::warn!(%error, "cannot store the new session token");
        }
        failed.is_none()
    }
}

/// Takes `op`'s half of the settings into `file`, the settings file as last written, and
/// keeps its `[navigation]` table in step with a [`PersistOp::Navigation`]: the runtime
/// keeps the last of each half and writes them joined (multi-instance plan, Task 5).
/// Whether `op` is a half, which writes the file whole.
fn take_half(file: &mut LocalSettings, op: &PersistOp) -> bool {
    match op {
        PersistOp::SaveMachineSettings(machine) => {
            let (_, account) = file.clone().split();
            *file = LocalSettings::join(machine.as_ref().clone(), account);
            true
        }
        PersistOp::SaveAccountLocal(account) => {
            let (machine, _) = file.clone().split();
            *file = LocalSettings::join(machine, account.as_ref().clone());
            true
        }
        PersistOp::Navigation(navigation) => {
            (*file.navigation).clone_from(navigation);
            false
        }
        _ => false,
    }
}

/// Whether `next`, queued right after `op` of account `key`, writes the same half of the
/// settings (the machine's, or the same account's): `op` is then superseded by it. A half of
/// one kind is never superseded by the other, which the per-account layout writes to another
/// file.
fn supersedes(key: AccountKey, op: &PersistOp, next: Option<&PersistJob>) -> bool {
    match (op, next) {
        (
            PersistOp::SaveMachineSettings(_),
            Some(PersistJob::Op(_, PersistOp::SaveMachineSettings(_))),
        ) => true,
        (
            PersistOp::SaveAccountLocal(_),
            Some(PersistJob::Op(next_key, PersistOp::SaveAccountLocal(_))),
        ) => *next_key == key,
        _ => false,
    }
}

/// The operation's name, for logs: the operations themselves hold tokens and message text.
pub(crate) fn persist_op_name(op: &PersistOp) -> &'static str {
    match op {
        PersistOp::SaveToken(_) => "SaveToken",
        PersistOp::ClearToken => "ClearToken",
        PersistOp::SaveMachineSettings(_) => "SaveMachineSettings",
        PersistOp::SaveAccountLocal(_) => "SaveAccountLocal",
        PersistOp::CacheMessages { .. } => "CacheMessages",
        PersistOp::CacheReady(_) => "CacheReady",
        PersistOp::RegenerateStatusToken => "RegenerateStatusToken",
        PersistOp::Navigation(_) => "Navigation",
        PersistOp::SaveAccounts(_) => "SaveAccounts",
        PersistOp::RekeyToken { .. } => "RekeyToken",
    }
}

/// Whether this process may still write its local storage (#1269).
///
/// The shutdown waits a while for the storage worker ([`SHUTDOWN_TIMEOUT`]), then releases
/// the instance lock and relaunches: from then on the settings file is the next process's,
/// which consumes `[rejoin_voice]` from it at its start. A worker still busy past the wait
/// (a keyring or a cache write that hangs) would afterwards write its own copy of the
/// settings, intent included, over the consumed one, and a later start would join the call
/// again. The shutdown closes the gate before it releases the lock, and the worker writes the
/// settings file only through the gate: a write in progress is waited for, and none starts
/// once it is closed.
#[derive(Default)]
struct StorageGate {
    handed_over: std::sync::atomic::AtomicBool,
    writes: std::sync::Mutex<()>,
}

impl StorageGate {
    /// Runs `write` unless handover has started, holding the gate meanwhile.
    fn write<T>(&self, write: impl FnOnce() -> T) -> Option<T> {
        use std::sync::atomic::Ordering;

        if self.handed_over.load(Ordering::Acquire) {
            return None;
        }

        let _writes = self
            .writes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        // Handover may have started while this writer waited for the mutex.
        if self.handed_over.load(Ordering::Acquire) {
            return None;
        }

        Some(write())
    }

    fn is_handed_over(&self) -> bool {
        self.handed_over
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// Synchronously refuses new writers.
    fn close_admission(&self) {
        self.handed_over
            .store(true, std::sync::atomic::Ordering::Release);
    }

    /// Waits for a write already in progress to leave the critical section.
    fn hand_over(&self) {
        self.close_admission();
        drop(
            self.writes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
    }
}

/// Closes `gate` before the locks are released ([`StorageGate`]). A settings write in progress
/// is waited for, at most [`SHUTDOWN_TIMEOUT`]; past that the file system itself may still be
/// blocked, but no queued or later write can start.
async fn hand_over_storage(gate: Arc<StorageGate>) {
    gate.close_admission();
    let closing = tokio::task::spawn_blocking(move || gate.hand_over());
    if tokio::time::timeout(SHUTDOWN_TIMEOUT, closing)
        .await
        .is_err()
    {
        tracing::warn!("a settings write is still in progress; handing over without it");
    }
}

/// Whether `op` writes a settings file, which the next process reads at its start: the
/// machine's half (where `[rejoin_voice]` is) or an account's half (its navigation too). The
/// account list goes through the gate too, but not the deletion of a removed account's files
/// ([`run_op`]).
fn writes_settings_file(op: &PersistOp) -> bool {
    matches!(
        op,
        PersistOp::SaveMachineSettings(_)
            | PersistOp::SaveAccountLocal(_)
            | PersistOp::Navigation(_)
    )
}

/// Carries out `op` of account `key`: the settings files only through `gate`; the keyring
/// and the cache, which may hang, outside it, so that the shutdown does not wait for them
/// twice. The account list (`SaveAccounts`, whose `settings.toml` carries `[rejoin_voice]`)
/// is written through the gate too, and the removed accounts' files are deleted after it,
/// outside (review of #1278, F7). `None` once the storage was handed over: nothing was
/// written.
fn run_op(
    persistence: &mut Persistence,
    key: AccountKey,
    op: &PersistOp,
    file: &mut LocalSettings,
    gate: &StorageGate,
) -> Option<Option<PersistResult>> {
    if writes_settings_file(op) {
        return gate.write(|| persistence.execute(key, op, file));
    }
    if let (PersistOp::SaveAccounts(given), Persistence::Disk(storage)) = (op, &mut *persistence) {
        let listed = gate.write(|| storage.save_account_list(given))?;
        return Some(storage.answer_saved_accounts(key, listed));
    }
    Some(persistence.execute(key, op, file))
}

/// The blocking thread that owns local storage: loads it, then carries out the operations
/// in the order they were queued until the queue is closed, or until the storage is handed
/// over to the next process ([`StorageGate`]).
fn persist_worker(
    kind: PersistenceKind,
    instance: Option<Url>,
    loaded: oneshot::Sender<Startup>,
    mut ops: mpsc::UnboundedReceiver<PersistJob>,
    io: &mpsc::UnboundedSender<IoEvent>,
    gate: &Arc<StorageGate>,
) {
    const HANDED_OVER: &str =
        "local storage was handed over to the next process; the writes left are dropped";
    let (mut persistence, result) = Persistence::load(kind, instance, gate);
    // The devserver's settings file as the store takes it at the load: each half it saves is
    // joined with the other.
    let mut file = match &result {
        Startup::Solo(PersistResult::Loaded { settings, .. }) => settings.clone().normalized(),
        _ => LocalSettings::new(Uuid::nil(), String::new()),
    };
    if loaded.send(result).is_err() {
        return;
    }
    // A session whose storage keeps nothing is told so (review of #1278, F4).
    if let Persistence::Disk(storage) = &persistence
        && let Some(problem) = storage.problem()
    {
        let _ = io.send(IoEvent::Client(ClientEvent::Machine(CoreEvent::Shell(
            ShellEvent::StorageProblem(Some(problem)),
        ))));
    }
    let mut next = ops.blocking_recv();
    while let Some(job) = next {
        if gate.is_handed_over() {
            tracing::warn!("{HANDED_OVER}");
            return;
        }
        next = ops.try_recv().ok();
        let (key, op) = match job {
            PersistJob::Op(key, op) => (key, op),
            PersistJob::ReplaceToken(key, token) => {
                let stored = persistence.replace_token(key, &token);
                let _ = io.send(IoEvent::TokenStored { key, stored });
                if next.is_none() {
                    next = ops.blocking_recv();
                }
                continue;
            }
            PersistJob::Session(key, instance) => {
                if let Persistence::Disk(storage) = &mut persistence {
                    storage.session(key, instance);
                }
                if next.is_none() {
                    next = ops.blocking_recv();
                }
                continue;
            }
        };
        // A settings write directly followed by another of the same half is superseded by it
        // (dragging the sidebar queues one per pixel): its half is kept for the write that
        // follows.
        if supersedes(key, &op, next.as_ref()) {
            take_half(&mut file, &op);
            continue;
        }
        let Some(result) = run_op(&mut persistence, key, &op, &mut file, gate) else {
            tracing::warn!("{HANDED_OVER}");
            return;
        };
        if let Some(result) = result {
            let _ = io.send(IoEvent::Client(ClientEvent::Account(
                key,
                CoreEvent::Persisted(result),
            )));
        }
        if next.is_none() {
            next = ops.blocking_recv();
        }
    }
}

/// How many shown notifications [`ShownNotifications`] remembers the account of.
const REMEMBERED_NOTIFICATIONS: usize = 1024;

/// The notifications shown, newest last, each with its account: a click hands back the
/// notification it was on (`Clicked::notification`, a copy of the one shown), and its
/// account is found here (multi-instance spec §7). Two accounts may share channel and
/// message ids (two logins on one instance, two instances reusing ids); their notifications
/// still differ by the title's account label, so the whole notification is compared first.
#[derive(Clone, Default)]
struct ShownNotifications(
    Arc<std::sync::Mutex<std::collections::VecDeque<(AccountKey, Notification)>>>,
);

impl ShownNotifications {
    fn remember(&self, key: AccountKey, notification: &Notification) {
        let mut shown = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if shown.len() == REMEMBERED_NOTIFICATIONS {
            shown.pop_front();
        }
        shown.push_back((key, notification.clone()));
    }

    /// The account of the clicked notification: the newest shown that equals it, else the
    /// newest with its channel and message; `None` when it is older than every one kept.
    fn account_of(&self, clicked: &Notification) -> Option<AccountKey> {
        let shown = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let newest = |matches: &dyn Fn(&Notification) -> bool| {
            shown
                .iter()
                .rev()
                .find(|(_, notification)| matches(notification))
                .map(|(key, _)| *key)
        };
        newest(&|notification| notification == clicked).or_else(|| {
            newest(&|notification| {
                notification.channel_id == clicked.channel_id
                    && notification.message_id == clicked.message_id
            })
        })
    }
}

/// The blocking thread that owns the notifier: shows the notifications, each with its icon,
/// in the order they were queued until the queue is closed. A click comes back as
/// [`IoEvent::NotificationClicked`] for the account the notification is of.
fn notify_worker(
    factory: NotifierFactory,
    mut notifications: mpsc::UnboundedReceiver<(
        AccountKey,
        Notification,
        Option<NotificationIcon>,
    )>,
    io: mpsc::UnboundedSender<IoEvent>,
) {
    let shown = ShownNotifications::default();
    // The click's activation token goes with it: the window is raised with it (#941).
    let on_click: OnClick = {
        let shown = shown.clone();
        Arc::new(move |clicked: &flaxative_platform::notify::Clicked| {
            let notification = &clicked.notification;
            let Some(key) = shown.account_of(notification) else {
                tracing::debug!("a click on a notification whose account is no longer known");
                return;
            };
            let _ = io.send(IoEvent::NotificationClicked {
                key,
                channel_id: notification.channel_id,
                message_id: notification.message_id,
                scope: notification.scope,
                activation_token: clicked.activation_token.clone(),
            });
        })
    };
    let notifier = factory(on_click);
    let mut warned = false;
    while let Some((key, notification, icon)) = notifications.blocking_recv() {
        // Before it is shown: a click may come at once.
        shown.remember(key, &notification);
        // A notifier that panics (a bug in it or in the library under it, #752) costs that
        // notification, not the worker: with the worker gone, every later one would be lost
        // without a word.
        let shown = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            notifier.notify_with_icon(&notification, icon.as_ref())
        }));
        match shown {
            Ok(Ok(())) => warned = false,
            // Never fatal. A session without a notification service fails every time: say
            // it once.
            Ok(Err(error)) if warned => tracing::debug!(%error, "cannot show a notification"),
            Ok(Err(error)) => {
                warned = true;
                tracing::warn!(%error, "cannot show a notification");
            }
            Err(panic) => {
                let error = panic_message(panic.as_ref());
                tracing::warn!(%error, "showing a notification panicked");
            }
        }
    }
}

/// The message a panic was raised with, as `panic!` and `assert!` give it.
fn panic_message(payload: &(dyn std::any::Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("(no message)")
}

/// Hands a web link to the system's opener. The store only emits `http(s)` links; the check
/// is repeated here because this is where a mistake would start a program.
/// The system's opener for web links (`xdg-open`, `open`, `rundll32`): what `main` gives
/// [`Desktop::with_link_opener`]. A runtime without one opens nothing, so no test starts a
/// browser.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemLinkOpener;

/// How many links were handed to [`SystemLinkOpener`] in this process (tests).
static SYSTEM_OPENER_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
pub(crate) fn system_opener_calls() -> usize {
    SYSTEM_OPENER_CALLS.load(std::sync::atomic::Ordering::SeqCst)
}

impl crate::desktop_rt::LinkOpener for SystemLinkOpener {
    fn open(&self, url: &Url) {
        SYSTEM_OPENER_CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        open_url(url);
    }
}

fn open_url(url: &Url) {
    if !matches!(url.scheme(), "http" | "https") {
        tracing::warn!(scheme = url.scheme(), "not opening a non-web link");
        return;
    }
    let mut command = opener(url.as_str());
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    match command.spawn() {
        Ok(mut child) => {
            // Reap the opener when it exits, off the async threads.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(error) => tracing::warn!(%error, "cannot open the link in a browser"),
    }
}

/// The command that opens `url` with the default browser. The URL is one argument of a
/// program started directly, never text for a shell.
fn opener(url: &str) -> std::process::Command {
    #[cfg(target_os = "windows")]
    {
        let mut command = std::process::Command::new("rundll32");
        command.args(["url.dll,FileProtocolHandler", url]);
        command
    }
    #[cfg(target_os = "macos")]
    {
        let mut command = std::process::Command::new("open");
        command.arg(url);
        command
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(url);
        command
    }
}

/// `--devserver`: the fixture server and the demo login.
#[cfg(feature = "devserver")]
mod devserver {
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::Duration;

    use flaxative_audio::{Direction, NullControl, NullHost};
    use flaxative_core::voice::TrackSource;
    use flaxative_core::{Auth, UserAction};
    use flaxative_video::pattern::TestPattern;
    use flaxative_voice::{FakeRoom, FakeRoomControl, stereo_tone_frame};
    use fluxer_devserver::{
        DEMO_LOGIN, DEMO_PASSWORD, DevServer, FakeModes, LocalDevices, VoiceStep,
    };
    pub(super) use fluxer_devserver::{UpdateFeed, VoiceScript};
    use fluxer_proto::Snowflake;
    use secrecy::SecretString;
    use tokio::sync::broadcast::error::RecvError;
    use tokio::sync::watch;
    use url::Url;

    use super::AppSnapshot;
    use crate::voice_rt::VoiceBackend;

    /// Environment variable naming the fixtures directory, for a binary that is run from
    /// somewhere else than the checkout it was built in.
    pub(super) const ENV_FIXTURES: &str = "FLUXER_FIXTURES";

    /// A running fixture server, and the second world of a scenario that names one
    /// (`[worlds] second`, multi-instance plan Task 18); dropping it stops both.
    pub(super) struct Server(DevServer, Option<DevServer>);

    impl Server {
        pub(super) fn instance_url(&self) -> Url {
            self.0.instance_url.clone()
        }

        pub(super) fn voice_script(&self) -> VoiceScript {
            self.0.voice_script()
        }

        pub(super) fn update_feed(&self) -> UpdateFeed {
            self.0.update_feed()
        }

        /// The devserver's copy of the template address (#1533).
        pub(super) fn template_base(&self) -> Url {
            let mut base = self.0.instance_url.clone();
            base.set_path(fluxer_devserver::TEMPLATE_PATH);
            base.set_query(None);
            base
        }

        pub(super) fn view(&self) -> View {
            (
                self.0.presence(),
                self.0.chat_script(),
                self.0.gateway(),
                self.0.admin_script(),
                self.0.profile_script(),
                self.0.settings_script(),
                self.1.as_ref().map(|second| second.instance_url.clone()),
            )
        }
    }

    /// The parts of the server tests watch and drive: the user's presence as others see it,
    /// the chat script, the gateway's connections and members' statuses, the
    /// administration requests the server accepted, the profile steps of the account's
    /// other session and of other members, and the second world's URL.
    pub(super) type View = (
        fluxer_devserver::PresenceWatch,
        fluxer_devserver::ChatScript,
        fluxer_devserver::GatewayControl,
        fluxer_devserver::AdminScript,
        fluxer_devserver::ProfileScript,
        fluxer_devserver::SettingsScript,
        Option<Url>,
    );

    /// The feed base of the fake update feed.
    pub(super) fn feed_base(feed: &UpdateFeed) -> Url {
        feed.feed_base()
    }

    /// The devserver's copy of the template address (#1533).
    pub(super) fn template_base(server: &Server) -> Option<Url> {
        Some(server.template_base())
    }

    /// `--update-scenario`; clap has checked the name.
    pub(super) fn set_update_scenario(feed: &UpdateFeed, name: &str) {
        match name.parse() {
            Ok(scenario) => feed.set_scenario(scenario),
            Err(error) => tracing::warn!(%error, "keeping the default update scenario"),
        }
    }

    /// The scripted room and virtual devices. The room follows the scenario's voice script:
    /// a member who speaks is in the room with a microphone and among its active speakers;
    /// one who leaves voice is gone; the own media connection dropping or returning
    /// (`media_connection`) is the room reconnecting; every other member's screen share
    /// (`VoiceScript::streams`) is a test-pattern `screen_share` track and a 440 Hz
    /// `screen_share_audio` track, and every other member's camera (`VoiceScript::cameras`) a
    /// test-pattern `camera` track, played while this client receives them. `snapshots`
    /// tells the signed-in user's own share and camera from the others'. Must be called inside
    /// a tokio runtime.
    pub(super) fn voice_backend(
        server: &Server,
        snapshots: watch::Receiver<AppSnapshot>,
    ) -> VoiceBackend {
        let (room, control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let script = server.voice_script();
        plug_audio_inputs(&script.local_devices(), &audio);
        let steps = script.subscribe();
        let streams = SharedStreams::default();
        let cameras = SharedCameras::default();
        tokio::spawn(follow_script(
            steps,
            control.clone(),
            script,
            snapshots,
            Arc::clone(&streams),
            Arc::clone(&cameras),
        ));
        tokio::spawn(play_streams(control, streams, cameras));
        VoiceBackend::paced_null(room, host, audio)
    }

    /// The remote screen shares the fake room plays: identity → (video sid, audio sid).
    type SharedStreams = Arc<Mutex<BTreeMap<String, (String, String)>>>;

    /// The remote cameras the fake room plays: identity → video sid.
    type SharedCameras = Arc<Mutex<BTreeMap<String, String>>>;

    /// Frame rate of the fake streams (and cameras).
    const STREAM_FPS: u64 = 15;
    /// Size of the fake streams' test pattern.
    const STREAM_SIZE: (u32, u32) = (1280, 720);
    /// Size of the fake cameras' test pattern.
    const CAMERA_SIZE: (u32, u32) = (640, 360);

    /// Makes the fake room's cameras those of `script`, minus the own user's.
    fn sync_cameras(
        script: &VoiceScript,
        room: &FakeRoomControl,
        own: Option<Snowflake>,
        cameras: &SharedCameras,
    ) {
        let wanted: BTreeMap<String, String> = script
            .cameras()
            .into_iter()
            .filter(|camera| Some(camera.user_id) != own)
            .map(|camera| {
                let identity = camera.identity();
                let sid = format!("TR_{identity}_camera");
                (identity, sid)
            })
            .collect();
        let mut playing = cameras.lock().unwrap_or_else(PoisonError::into_inner);
        for (identity, sid) in playing.iter() {
            if !wanted.contains_key(identity) {
                room.unpublish_track(identity, sid);
            }
        }
        for (identity, sid) in &wanted {
            if !playing.contains_key(identity) {
                room.publish_track(identity, sid, TrackSource::Camera);
            }
        }
        *playing = wanted;
    }

    /// Makes the fake room's screen shares those of `script`, minus the own user's.
    fn sync_streams(
        script: &VoiceScript,
        room: &FakeRoomControl,
        own: Option<Snowflake>,
        streams: &SharedStreams,
    ) {
        let wanted: BTreeMap<String, (String, String)> = script
            .streams()
            .into_iter()
            .filter(|stream| Some(stream.user_id) != own)
            .map(|stream| {
                let identity = stream.identity();
                let tracks = (
                    format!("TR_{identity}_screen"),
                    format!("TR_{identity}_screen_audio"),
                );
                (identity, tracks)
            })
            .collect();
        let mut playing = streams.lock().unwrap_or_else(PoisonError::into_inner);
        for (identity, (video, audio)) in playing.iter() {
            if !wanted.contains_key(identity) {
                room.unpublish_track(identity, video);
                room.unpublish_track(identity, audio);
            }
        }
        for (identity, (video, audio)) in &wanted {
            if !playing.contains_key(identity) {
                room.publish_track(identity, video, TrackSource::ScreenShare);
                room.publish_track(identity, audio, TrackSource::ScreenShareAudio);
            }
        }
        *playing = wanted;
    }

    /// Plays the test pattern and the tone of every fake stream, and the test pattern of every
    /// fake camera, this client receives.
    async fn play_streams(room: FakeRoomControl, streams: SharedStreams, cameras: SharedCameras) {
        let pattern = TestPattern::new(STREAM_SIZE.0, STREAM_SIZE.1);
        let camera_pattern = TestPattern::new(CAMERA_SIZE.0, CAMERA_SIZE.1);
        let mut tick = tokio::time::interval(Duration::from_millis(10));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let frames_every = 100 / STREAM_FPS;
        let mut n: u64 = 0;
        loop {
            tick.tick().await;
            n = n.wrapping_add(1);
            let playing = streams
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            for (identity, (video, audio)) in &playing {
                if room.is_subscribed(identity, audio) {
                    room.push_audio(identity, audio, stereo_tone_frame(440.0, n as usize));
                }
                if n.is_multiple_of(frames_every) && room.is_subscribed(identity, video) {
                    let mut frame = pattern.frame((n / frames_every) as u32);
                    frame.timestamp_us = (n * 10_000) as i64;
                    room.push_remote_video(identity, video, frame);
                }
            }
            if !n.is_multiple_of(frames_every) {
                continue;
            }
            let showing = cameras
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            for (identity, video) in &showing {
                if room.is_subscribed(identity, video) {
                    let mut frame = camera_pattern.frame((n / frames_every) as u32);
                    frame.timestamp_us = (n * 10_000) as i64;
                    room.push_remote_video(identity, video, frame);
                }
            }
        }
    }

    fn own_user(snapshots: &watch::Receiver<AppSnapshot>) -> Option<Snowflake> {
        match &snapshots.borrow().session.auth {
            Auth::LoggedIn { user, .. } => Some(user.id),
            _ => None,
        }
    }

    async fn follow_script(
        mut steps: tokio::sync::broadcast::Receiver<VoiceStep>,
        room: FakeRoomControl,
        script: VoiceScript,
        snapshots: watch::Receiver<AppSnapshot>,
        streams: SharedStreams,
        cameras: SharedCameras,
    ) {
        let mut present = std::collections::BTreeSet::new();
        let mut speaking = std::collections::BTreeSet::new();
        sync_streams(&script, &room, own_user(&snapshots), &streams);
        sync_cameras(&script, &room, own_user(&snapshots), &cameras);
        loop {
            let step = match steps.recv().await {
                Ok(step) => step,
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return,
            };
            sync_streams(&script, &room, own_user(&snapshots), &streams);
            sync_cameras(&script, &room, own_user(&snapshots), &cameras);
            match step {
                VoiceStep::Speak {
                    user_id,
                    connection_id: Some(connection_id),
                    speaking: now,
                } => {
                    let identity = format!("user_{}_{connection_id}", user_id.0);
                    if present.insert(identity.clone()) {
                        room.add_participant(&identity);
                        room.publish_track(
                            &identity,
                            &format!("TR_{identity}"),
                            TrackSource::Microphone,
                        );
                    }
                    if now {
                        speaking.insert(identity);
                    } else {
                        speaking.remove(&identity);
                    }
                }
                VoiceStep::Leave {
                    user_id,
                    connection_id: Some(connection_id),
                } => {
                    let identity = format!("user_{}_{connection_id}", user_id.0);
                    speaking.remove(&identity);
                    if present.remove(&identity) {
                        room.remove_participant(&identity);
                    }
                }
                // The signed-in user's media connection drops and returns (the overlay
                // scenario): the room reconnects, as LiveKit's does.
                VoiceStep::MediaConnection { connected } => {
                    if connected {
                        room.finish_reconnect();
                    } else {
                        room.start_reconnect();
                    }
                    continue;
                }
                _ => continue,
            }
            let speakers: Vec<&str> = speaking.iter().map(String::as_str).collect();
            room.set_active_speakers(&speakers);
        }
    }

    /// Starts a server playing `scenario` from the repository's `fixtures/` directory (or
    /// `FLUXER_FIXTURES`), and its second world when it names one (`multi`: two worlds,
    /// `DevWorlds`). Must be called inside a tokio runtime.
    pub(super) fn spawn(
        scenario: &str,
        fixtures: Option<&std::path::Path>,
        port: u16,
    ) -> Result<Server, fluxer_devserver::Error> {
        let fixtures = fixtures.map_or_else(
            || {
                std::env::var_os(ENV_FIXTURES).map_or_else(
                    || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures"),
                    PathBuf::from,
                )
            },
            std::path::Path::to_path_buf,
        );
        if let Some(worlds) =
            fluxer_devserver::DevWorlds::try_spawn_on_port(&fixtures, scenario, port)?
        {
            tracing::info!(
                second = %worlds.second.instance_url,
                "the devserver's second world: add an account there"
            );
            return Ok(Server(worlds.first, Some(worlds.second)));
        }
        DevServer::try_spawn_on_port(&fixtures, scenario, port).map(|server| Server(server, None))
    }

    /// Whether the scenario runs two worlds.
    pub(super) fn has_second_world(server: &Server) -> bool {
        server.1.is_some()
    }

    /// The login the devserver accepts without a second factor.
    pub(super) fn demo_login() -> UserAction {
        UserAction::SubmitLogin {
            login: DEMO_LOGIN.to_owned(),
            password: SecretString::from(DEMO_PASSWORD),
        }
    }

    /// The scenario's video devices (`[[voice.video_device]]`, the `capture-card` scenario)
    /// as the fake cameras, in place of the fakes' own; a scenario without any keeps them.
    /// Opens nothing.
    pub(super) fn plug_video_devices(server: &Server, cameras: &super::FakeCameras) {
        use flaxative_capture::camera::{CameraDevice, fake};
        let devices = server.voice_script().local_devices();
        if devices.video.is_empty() {
            return;
        }
        cameras.set_devices(Vec::new());
        for device in devices.video {
            let modes = match device.modes {
                FakeModes::Webcam => fake::webcam_modes(),
                FakeModes::CaptureCard => fake::capture_card_modes(),
                FakeModes::CaptureCardMjpeg1080p60 => fake::capture_card_mjpeg_1080p60_modes(),
                FakeModes::CaptureCardUsb3 => fake::capture_card_usb3_modes(),
                FakeModes::CaptureCard1080p30 => fake::capture_card_1080p30_modes(),
            };
            cameras.plug_with_modes(
                CameraDevice {
                    id: device.id,
                    name: device.name,
                },
                modes,
            );
        }
    }

    /// The scenario's sound inputs (`[[voice.audio_input]]`) beside the virtual host's own;
    /// one with `tones` is stereo with a tone per side (a capture card's sound).
    fn plug_audio_inputs(devices: &LocalDevices, audio: &NullControl) {
        for input in &devices.inputs {
            audio.plug(Direction::Input, &input.id, &input.name);
            if let Some([[left, left_peak], [right, right_peak]]) = input.tones {
                audio.set_stereo_tone(&input.id, Some([(left, left_peak), (right, right_peak)]));
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use flaxative_audio::{AudioHost, Direction, NullHost};
        use flaxative_capture::camera::fake::FakeCameraControl;

        /// `--devserver capture-card`: the scenario's card and webcam are the fake cameras,
        /// its two inputs join the virtual host's; another scenario changes nothing.
        #[tokio::test]
        async fn capture_card_scenario_devices_reach_the_fakes() {
            let server = super::spawn("capture-card", None, 0).expect("the scenario loads");
            let cameras = FakeCameraControl::new();
            super::plug_video_devices(&server, &cameras);
            let names: Vec<String> = cameras.devices().into_iter().map(|d| d.name).collect();
            assert_eq!(names, ["USB Video", "Integrated Camera"]);
            assert_eq!(cameras.opened(), 0, "listing opens nothing");

            let (host, audio) = NullHost::new();
            super::plug_audio_inputs(&server.voice_script().local_devices(), &audio);
            let inputs: Vec<String> = host
                .devices(Direction::Input)
                .expect("the inputs")
                .into_iter()
                .map(|input| input.name)
                .collect();
            for name in ["Digital Audio Interface (USB Video)", "USB Microphone"] {
                assert!(
                    inputs.iter().any(|input| input == name),
                    "{name} in {inputs:?}"
                );
            }
            assert!(
                audio.open_devices(Direction::Input).is_empty(),
                "nothing opened"
            );

            let camera = super::spawn("camera", None, 0).expect("the scenario loads");
            let cameras = FakeCameraControl::new();
            let before = cameras.devices();
            super::plug_video_devices(&camera, &cameras);
            assert_eq!(cameras.devices(), before);
        }
    }
}

/// `--devserver` in a build without the `devserver` feature (release packages).
#[cfg(not(feature = "devserver"))]
mod devserver {
    use flaxative_core::UserAction;
    use secrecy::SecretString;
    use url::Url;

    use crate::voice_rt::VoiceBackend;

    /// Never constructed: [`spawn`] always fails in this build.
    pub(super) enum Server {}

    /// Never constructed either.
    pub(super) enum VoiceScript {}

    /// Never constructed either.
    pub(super) enum UpdateFeed {}

    /// Never constructed either.
    pub(super) enum View {}

    impl Server {
        pub(super) fn instance_url(&self) -> Url {
            match *self {}
        }

        pub(super) fn voice_script(&self) -> VoiceScript {
            match *self {}
        }

        pub(super) fn update_feed(&self) -> UpdateFeed {
            match *self {}
        }

        pub(super) fn view(&self) -> View {
            match *self {}
        }
    }

    pub(super) fn feed_base(feed: &UpdateFeed) -> Url {
        match *feed {}
    }

    pub(super) fn template_base(server: &Server) -> Option<Url> {
        match *server {}
    }

    pub(super) fn has_second_world(server: &Server) -> bool {
        match *server {}
    }

    pub(super) fn set_update_scenario(feed: &UpdateFeed, _name: &str) {
        match *feed {}
    }

    pub(super) fn voice_backend(
        server: &Server,
        _snapshots: tokio::sync::watch::Receiver<super::AppSnapshot>,
    ) -> VoiceBackend {
        match *server {}
    }

    #[derive(Debug, thiserror::Error)]
    #[error("this build has no devserver (it was built without the `devserver` feature)")]
    pub(super) struct Unavailable;

    pub(super) fn spawn(
        _scenario: &str,
        _fixtures: Option<&std::path::Path>,
        _port: u16,
    ) -> Result<Server, Unavailable> {
        Err(Unavailable)
    }

    pub(super) fn demo_login() -> UserAction {
        UserAction::SubmitLogin {
            login: String::new(),
            password: SecretString::from(String::new()),
        }
    }

    pub(super) fn plug_video_devices(server: &Server, _cameras: &super::FakeCameras) {
        match *server {}
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;
    use flaxative_core::{TimerId, UserAction};

    use crate::account_link::{same_token, timer_event};

    #[test]
    fn quit_timing_is_opt_in_and_reports_phase_and_total_durations() {
        let now = std::time::Instant::now();
        let mut disabled = QuitTiming::at("test", false, now);
        assert_eq!(disabled.sample_at(now + Duration::from_secs(5)), None);
        let mut enabled = QuitTiming::at("test", true, now);
        assert_eq!(enabled.sample_at(now + Duration::from_millis(15)), Some((Duration::from_millis(15), Duration::from_millis(15))));
        assert_eq!(enabled.sample_at(now + Duration::from_millis(42)), Some((Duration::from_millis(27), Duration::from_millis(42))));
    }

    /// #754: a shutdown a signal ends exits as a shell reports a process the signal killed.
    #[test]
    fn quit_signals_exit_with_128_plus_their_number() {
        assert_eq!(QuitSignal::Interrupt.exit_code(), 130);
        assert_eq!(QuitSignal::Terminate.exit_code(), 143);
        assert_eq!(QuitSignal::HangUp.exit_code(), 129);
    }

    fn http(status: u16) -> ApiError {
        ApiError::Http {
            status,
            code: None,
            message: "failed".to_owned(),
        }
    }

    #[test]
    fn timers_return_where_they_were_started() {
        let key = AccountKey::FIRST;
        assert!(matches!(
            timer_event(Some(key), TimerId(7)),
            ClientEvent::Account(to, CoreEvent::Timer(TimerId(7))) if to == key
        ));
        assert!(matches!(
            timer_event(None, TimerId(8)),
            ClientEvent::Machine(CoreEvent::Timer(TimerId(8)))
        ));
    }

    #[test]
    fn only_server_and_network_trouble_is_transient() {
        for status in [500, 502, 503, 504] {
            assert!(is_transient(&http(status)), "{status}");
        }
        for status in [400, 403, 404, 409, 501] {
            assert!(!is_transient(&http(status)), "{status}");
        }
        assert!(is_transient(&ApiError::RateLimited {
            retry_after: Duration::from_secs(1),
        }));
        assert!(!is_transient(&ApiError::RateLimited {
            retry_after: fluxer_api::MAX_RETRY_WAIT + Duration::from_secs(1),
        }));
        assert!(!is_transient(&ApiError::Unauthorized));
        assert!(!is_transient(&ApiError::CaptchaRequired { site_key: None }));
        assert!(!is_transient(&ApiError::IpAuthorizationRequired));
    }

    #[tokio::test(start_paused = true)]
    async fn get_is_tried_three_times_with_growing_backoff() {
        let calls = AtomicU32::new(0);
        let started = tokio::time::Instant::now();
        let result: Result<(), ApiError> = retry_get(Duration::from_millis(500), || {
            calls.fetch_add(1, Ordering::SeqCst);
            async { Err(http(503)) }
        })
        .await;
        assert!(matches!(result, Err(ApiError::Http { status: 503, .. })));
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        // 500 ms before the second try, 1 s before the third.
        assert_eq!(started.elapsed(), Duration::from_millis(1500));
    }

    #[tokio::test(start_paused = true)]
    async fn get_stops_retrying_once_it_succeeds() {
        let calls = AtomicU32::new(0);
        let result = retry_get(Duration::from_millis(500), || {
            let call = calls.fetch_add(1, Ordering::SeqCst);
            async move { if call == 0 { Err(http(502)) } else { Ok(call) } }
        })
        .await;
        assert_eq!(result.ok(), Some(1));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn get_is_not_retried_when_trying_again_cannot_help() {
        let calls = AtomicU32::new(0);
        let result: Result<(), ApiError> = retry_get(Duration::from_millis(500), || {
            calls.fetch_add(1, Ordering::SeqCst);
            async { Err(ApiError::Unauthorized) }
        })
        .await;
        assert!(matches!(result, Err(ApiError::Unauthorized)));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn get_waits_as_long_as_a_rate_limit_asks() {
        let calls = AtomicU32::new(0);
        let started = tokio::time::Instant::now();
        let result = retry_get(Duration::from_millis(500), || {
            let call = calls.fetch_add(1, Ordering::SeqCst);
            async move {
                if call == 0 {
                    Err(ApiError::RateLimited {
                        retry_after: Duration::from_secs(2),
                    })
                } else {
                    Ok(())
                }
            }
        })
        .await;
        assert!(result.is_ok());
        assert_eq!(started.elapsed(), Duration::from_secs(2));
    }

    #[test]
    fn only_message_writes_are_queued_in_order() {
        let channel_id = Snowflake(1);
        let message_id = Snowflake(2);
        assert!(is_ordered_write(&ApiRequest::SendMessage {
            channel_id,
            content: "a".to_owned(),
            nonce: "1".to_owned(),
        }));
        assert!(is_ordered_write(&ApiRequest::EditMessage {
            channel_id,
            message_id,
            content: "b".to_owned(),
        }));
        assert!(is_ordered_write(&ApiRequest::DeleteMessage {
            channel_id,
            message_id,
        }));
        assert!(!is_ordered_write(&ApiRequest::Typing { channel_id }));
        assert!(!is_ordered_write(&ApiRequest::Me));
        assert!(!is_ordered_write(&ApiRequest::FetchMessages {
            channel_id,
            before: None,
            around: None,
            limit: 50,
        }));
    }

    /// #1169: the two writers of `PATCH /users/@me` share a queue of their own, apart from
    /// the messages' and from the requests sent at once.
    #[test]
    fn own_user_writes_are_queued_in_order_apart_from_messages() {
        let mention = ApiRequest::PatchMe(Box::default());
        let profile = ApiRequest::UpdateProfile {
            patch: Box::default(),
            avatar: None,
            banner: None,
            sudo: None,
        };
        for req in [&mention, &profile] {
            assert!(is_own_user_write(req), "{req:?}");
            assert!(!is_ordered_write(req), "{req:?}");
        }
        assert!(!is_own_user_write(&ApiRequest::Me));
        assert!(!is_own_user_write(&ApiRequest::Typing {
            channel_id: Snowflake(1)
        }));
    }

    /// #1169: every writer of `PATCH /users/@me/settings` shares one queue, apart from the
    /// others.
    #[test]
    fn own_settings_writes_are_queued_in_order_apart_from_the_others() {
        let status = ApiRequest::PatchUserSettings(Box::default());
        let batch = ApiRequest::WriteUserSettings {
            seq: 1,
            patch: Box::default(),
            prefs_base: None,
        };
        for req in [&status, &batch] {
            assert!(is_own_settings_write(req), "{req:?}");
            assert!(!is_own_user_write(req), "{req:?}");
            assert!(!is_ordered_write(req), "{req:?}");
        }
        assert!(!is_own_settings_write(&ApiRequest::FetchUserSettings));
        assert!(!is_own_settings_write(&ApiRequest::PatchMe(Box::default())));
    }

    /// The unread counts request (unread counts plan, Task 13): a read, sent alongside the
    /// others, never queued behind a write; its failures reach the store as the planner reads
    /// them (spec §7.4): a 429 with its wait, a 404 or 405 as itself, a busy 503 as a 503.
    #[test]
    fn unread_counts_is_a_plain_read_and_its_failures_keep_their_meaning() {
        let req = ApiRequest::UnreadCounts(fluxer_proto::models::UnreadCountsRequest {
            channel_ids: vec![fluxer_proto::Snowflake(1)],
        });
        assert!(!is_ordered_write(&req));
        assert!(!is_own_user_write(&req));
        assert!(!is_own_settings_write(&req));
        assert!(!req.needs_personal_nameplates());
        assert_eq!(
            core_error(ApiError::RateLimited {
                retry_after: Duration::from_millis(2_500),
            }),
            CoreError::RateLimited {
                retry_after: Duration::from_millis(2_500),
            }
        );
        for status in [404, 405] {
            assert!(matches!(
                core_error(http(status)),
                CoreError::Http { status: got, .. } if got == status
            ));
        }
        assert!(matches!(
            core_error(ApiError::Unavailable {
                retry_after: Duration::from_secs(5),
                code: None,
                message: "busy".to_owned(),
            }),
            CoreError::Http { status: 503, .. }
        ));
    }

    #[test]
    fn api_errors_map_onto_core_errors() {
        assert_eq!(core_error(ApiError::Unauthorized), CoreError::Unauthorized);
        assert_eq!(
            core_error(ApiError::CaptchaRequired {
                site_key: Some("key".to_owned()),
            }),
            CoreError::CaptchaRequired {
                site_key: Some("key".to_owned()),
            }
        );
        assert_eq!(
            core_error(ApiError::IpAuthorizationRequired),
            CoreError::IpAuthorizationRequired
        );
        assert_eq!(
            core_error(http(418)),
            CoreError::Http {
                status: 418,
                code: None,
                message: "failed".to_owned(),
            }
        );
        let decode = serde_json::from_str::<u8>("x").expect_err("not a number");
        assert!(matches!(
            core_error(ApiError::Decode(decode)),
            CoreError::Decode(_)
        ));
        // A busy 503 that names its wait reaches the store as the 503 it always was, and is
        // retried like one.
        let busy = ApiError::Unavailable {
            retry_after: Duration::from_secs(5),
            code: Some("SERVICE_UNAVAILABLE".to_owned()),
            message: "busy".to_owned(),
        };
        assert!(is_transient(&busy));
        // A personal name banner request keeps the wait.
        let personal = ApiError::Unavailable {
            retry_after: Duration::from_secs(5),
            code: Some("SERVICE_UNAVAILABLE".to_owned()),
            message: "busy".to_owned(),
        };
        assert_eq!(
            personal_core_error(personal),
            CoreError::Unavailable {
                retry_after: Duration::from_secs(5),
                code: Some("SERVICE_UNAVAILABLE".to_owned()),
                message: "busy".to_owned(),
            }
        );
        assert_eq!(personal_core_error(http(418)), core_error(http(418)));
        assert_eq!(
            core_error(busy),
            CoreError::Http {
                status: 503,
                code: Some("SERVICE_UNAVAILABLE".to_owned()),
                message: "busy".to_owned(),
            }
        );
    }

    /// #1522 item 4: a personal name banner answer that does not decode reaches the store, the
    /// card and the debug log (`AccountLink`'s "request failed" line logs this error) as a
    /// fixed text: serde's message can quote the server's offending value.
    #[test]
    fn personal_decode_error_quotes_nothing() {
        let decode = serde_json::from_str::<u8>("\"a-hostile-value\"").expect_err("not a number");
        assert!(decode.to_string().contains("a-hostile-value"), "{decode}");
        let error = personal_core_error(ApiError::Decode(decode));
        assert_eq!(error, CoreError::Decode(PERSONAL_DECODE.to_owned()));
        assert!(!error.to_string().contains("a-hostile-value"), "{error}");
    }

    #[test]
    fn gateway_states_map_one_to_one() {
        use fluxer_gateway::GatewayState as Wire;
        let pairs = [
            (Wire::Disconnected, GatewayState::Disconnected),
            (Wire::Connecting, GatewayState::Connecting),
            (Wire::Identifying, GatewayState::Identifying),
            (Wire::Resuming, GatewayState::Resuming),
            (
                Wire::Ready {
                    session_id: "s".to_owned(),
                },
                GatewayState::Ready {
                    session_id: "s".to_owned(),
                },
            ),
            (Wire::Reconnecting, GatewayState::Reconnecting),
            (Wire::AuthFailed, GatewayState::AuthFailed),
        ];
        for (wire, core) in pairs {
            assert_eq!(core_gateway_state(wire), core);
        }
    }

    #[test]
    fn tokens_are_compared_by_value() {
        let a = SecretString::from("flx_a");
        let same = SecretString::from("flx_a");
        let b = SecretString::from("flx_b");
        assert!(same_token(Some(&a), Some(&same)));
        assert!(!same_token(Some(&a), Some(&b)));
        assert!(!same_token(Some(&a), None));
        assert!(same_token(None, None));
    }

    #[test]
    fn ephemeral_storage_holds_nothing_and_points_at_the_given_instance() {
        let instance = Url::parse("http://127.0.0.1:4000/").expect("url");
        let (mut persistence, loaded) =
            Persistence::load_solo(PersistenceKind::Ephemeral(None), Some(instance.clone()));
        let PersistResult::Loaded {
            token,
            settings: local,
            cached_ready,
        } = loaded
        else {
            panic!("expected Loaded");
        };
        assert!(token.is_none());
        assert!(cached_ready.is_none());
        assert_eq!(local.instance_url, instance);
        assert!(matches!(
            persistence.execute(
                AccountKey::FIRST,
                &PersistOp::SaveToken(SecretString::from("flx_x")),
                &mut local.clone()
            ),
            Some(PersistResult::Ok)
        ));
    }

    /// `with_devserver_settings` (#643): the settings file under the test's paths survives
    /// a restart; the token never reaches the keyring.
    #[test]
    fn devserver_settings_file_survives_a_restart() {
        let dir = tempfile::tempdir().expect("temp dir");
        let paths = Paths::under(dir.path());
        let instance = Url::parse("http://127.0.0.1:4000/").expect("url");
        let (mut persistence, loaded) = Persistence::load_solo(
            PersistenceKind::Ephemeral(Some(paths.clone())),
            Some(instance.clone()),
        );
        let PersistResult::Loaded {
            settings: mut local,
            ..
        } = loaded
        else {
            panic!("expected Loaded");
        };
        let mut file = local.clone();
        local
            .chat
            .drafts
            .insert(fluxer_proto::Snowflake(7), "half a thought".to_owned());
        assert!(matches!(
            persistence.execute(
                AccountKey::FIRST,
                &PersistOp::SaveAccountLocal(Box::new(local.split().1)),
                &mut file
            ),
            Some(PersistResult::Ok)
        ));
        assert!(matches!(
            persistence.execute(
                AccountKey::FIRST,
                &PersistOp::SaveToken(SecretString::from("flx_x")),
                &mut file
            ),
            Some(PersistResult::Ok)
        ));
        let (_, loaded) =
            Persistence::load_solo(PersistenceKind::Ephemeral(Some(paths)), Some(instance));
        let PersistResult::Loaded {
            token,
            settings: local,
            ..
        } = loaded
        else {
            panic!("expected Loaded");
        };
        assert!(token.is_none());
        assert_eq!(
            local
                .chat
                .drafts
                .get(&fluxer_proto::Snowflake(7))
                .map(String::as_str),
            Some("half a thought")
        );
    }

    /// A notification sound switched in Settings → Notifications reaches the settings file
    /// (Desktop shell 14 joined with 7): the store writes it into the stored
    /// `[notifications.sounds]` table and the save writes the table, keeping the names a newer
    /// version put there.
    #[test]
    fn notification_sound_switch_reaches_the_settings_file() {
        use flaxative_core::shell::notif_prefs::{NotificationPrefsAction, NotificationSound};
        use flaxative_core::shell::{NotificationPrefs, ShellAction};

        let dir = tempfile::tempdir().expect("temp dir");
        let paths = Paths::under(dir.path());
        let instance = Url::parse("http://127.0.0.1:4000/").expect("url");
        let load = || {
            let (persistence, loaded) = Persistence::load_solo(
                PersistenceKind::Ephemeral(Some(paths.clone())),
                Some(instance.clone()),
            );
            let PersistResult::Loaded { settings, .. } = loaded else {
                panic!("expected Loaded");
            };
            (persistence, settings)
        };
        // A newer version's file: a sound and a value this one does not know.
        let (_, first) = load();
        settings::save(&paths, &first).expect("save");
        let text = std::fs::read_to_string(settings::file(&paths)).expect("read");
        let planted = "future-sound = false\nmessage_volume = 40\n";
        let text = if text.contains("[notifications.sounds]\n") {
            text.replacen(
                "[notifications.sounds]\n",
                &format!("[notifications.sounds]\n{planted}"),
                1,
            )
        } else {
            format!("{text}\n[notifications.sounds]\n{planted}")
        };
        std::fs::write(settings::file(&paths), text).expect("write");

        let (mut persistence, local) = load();
        let mut app = App::new(CoreConfig::new(instance.clone()));
        app.apply(CoreEvent::Persisted(PersistResult::Loaded {
            token: None,
            settings: local.clone(),
            cached_ready: None,
        }));
        let effects = app.apply(CoreEvent::User(UserAction::Shell(
            ShellAction::NotificationPrefs(NotificationPrefsAction::SetSoundEnabled(
                NotificationSound::Mute,
                false,
            )),
        )));
        let save = effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Persist(op @ PersistOp::SaveMachineSettings(_)) => Some(op),
                _ => None,
            })
            .expect("the switch saves the settings");
        assert!(matches!(
            persistence.execute(AccountKey::FIRST, save, &mut local.clone()),
            Some(PersistResult::Ok)
        ));

        let text = std::fs::read_to_string(settings::file(&paths)).expect("read");
        let sounds = text
            .split("[notifications.sounds]\n")
            .nth(1)
            .expect("the table is written");
        assert!(sounds.lines().any(|line| line == "mute = false"), "{text}");
        assert!(sounds.contains("future-sound = false"), "{text}");
        assert!(sounds.contains("message_volume = 40"), "{text}");

        // And the next start sees it.
        let (_, reloaded) = load();
        let prefs = NotificationPrefs::from_stored(&reloaded.notification_sounds);
        assert!(!prefs.enabled(NotificationSound::Mute));
        assert!(prefs.enabled(NotificationSound::Unmute));
    }

    /// Each half the store saves is joined with the other as last written (multi-instance
    /// plan, Task 5): a machine save keeps the drafts, an account save the sidebar width,
    /// and a navigation write is kept for the next save.
    #[test]
    fn a_saved_half_is_joined_with_the_other() {
        let mut file = LocalSettings::new(Uuid::nil(), String::new());
        file.chat
            .drafts
            .insert(fluxer_proto::Snowflake(7), "half a thought".to_owned());
        let (mut machine, mut account) = file.clone().split();

        machine.sidebar_width = 250;
        assert!(take_half(
            &mut file,
            &PersistOp::SaveMachineSettings(Box::new(machine.clone()))
        ));
        assert_eq!(file.sidebar_width, 250);
        assert_eq!(file.chat.drafts.len(), 1);

        account.drafts.clear();
        assert!(take_half(
            &mut file,
            &PersistOp::SaveAccountLocal(Box::new(account.clone()))
        ));
        assert!(file.chat.drafts.is_empty());
        assert_eq!(file.sidebar_width, 250);

        let mut navigation = flaxative_core::NavigationStored::default();
        navigation
            .selected_channels
            .insert(None, fluxer_proto::Snowflake(7));
        assert!(!take_half(
            &mut file,
            &PersistOp::Navigation(navigation.clone())
        ));
        assert_eq!(*file.navigation, navigation);
        assert_eq!(
            file,
            LocalSettings::join(
                machine,
                flaxative_core::AccountLocal {
                    navigation: Box::new(navigation),
                    ..account
                }
            )
        );
    }

    /// The review of plan Task 13: one account's half is never superseded by another
    /// account's, which goes to another file; the machine's half by the next machine half,
    /// whichever account it came through.
    #[test]
    fn an_account_half_is_superseded_only_by_the_same_accounts() {
        let second = AccountKey::from_stored(2).expect("a key");
        let (machine, account) = LocalSettings::new(Uuid::nil(), String::new()).split();
        let account_half = PersistOp::SaveAccountLocal(Box::new(account.clone()));
        let next_account_half = |key| {
            Some(PersistJob::Op(
                key,
                PersistOp::SaveAccountLocal(Box::new(account.clone())),
            ))
        };
        assert!(supersedes(
            AccountKey::FIRST,
            &account_half,
            next_account_half(AccountKey::FIRST).as_ref()
        ));
        assert!(!supersedes(
            AccountKey::FIRST,
            &account_half,
            next_account_half(second).as_ref()
        ));
        let machine_half = PersistOp::SaveMachineSettings(Box::new(machine.clone()));
        let next_machine_half =
            PersistJob::Op(second, PersistOp::SaveMachineSettings(Box::new(machine)));
        assert!(supersedes(
            AccountKey::FIRST,
            &machine_half,
            Some(&next_machine_half)
        ));
        assert!(!supersedes(
            AccountKey::FIRST,
            &machine_half,
            next_account_half(AccountKey::FIRST).as_ref()
        ));
        assert!(!supersedes(AccountKey::FIRST, &account_half, None));
    }

    #[test]
    fn superseded_settings_writes_are_skipped_and_order_is_kept() {
        let (ops_tx, ops_rx) = mpsc::unbounded_channel();
        let (io_tx, mut io_rx) = mpsc::unbounded_channel();
        let (loaded_tx, mut loaded_rx) = oneshot::channel();
        let local = LocalSettings::new(Uuid::nil(), String::new());
        // Three settings writes in a row count as one; the token write is its own.
        for op in [
            PersistOp::SaveMachineSettings(Box::new(local.clone().split().0)),
            PersistOp::SaveMachineSettings(Box::new(local.clone().split().0)),
            PersistOp::SaveMachineSettings(Box::new(local.split().0)),
            PersistOp::SaveToken(SecretString::from("flx_x")),
        ] {
            ops_tx
                .send(PersistJob::Op(AccountKey::FIRST, op))
                .expect("queue");
        }
        drop(ops_tx);
        persist_worker(
            PersistenceKind::Ephemeral(None),
            None,
            loaded_tx,
            ops_rx,
            &io_tx,
            &Arc::new(StorageGate::default()),
        );

        assert!(matches!(
            loaded_rx.try_recv(),
            Ok(Startup::Solo(PersistResult::Loaded { .. }))
        ));
        let mut results = 0;
        while let Ok(event) = io_rx.try_recv() {
            assert!(matches!(
                event,
                IoEvent::Client(ClientEvent::Account(
                    _,
                    CoreEvent::Persisted(PersistResult::Ok)
                ))
            ));
            results += 1;
        }
        assert_eq!(results, 2);
    }

    #[test]
    fn a_writer_waiting_at_handover_is_refused() {
        use std::sync::{
            Barrier,
            atomic::{AtomicBool, Ordering},
            mpsc,
        };

        let gate = Arc::new(StorageGate::default());
        let held = gate.writes.lock().expect("hold storage gate");
        let ready = Arc::new(Barrier::new(2));
        let wrote = Arc::new(AtomicBool::new(false));
        let (attempted_tx, attempted_rx) = mpsc::channel();

        let writer = {
            let gate = Arc::clone(&gate);
            let ready = Arc::clone(&ready);
            let wrote = Arc::clone(&wrote);
            std::thread::spawn(move || {
                ready.wait();
                attempted_tx.send(()).expect("signal lock attempt");
                gate.write(|| wrote.store(true, Ordering::SeqCst))
            })
        };

        ready.wait();
        attempted_rx.recv().expect("writer reached lock attempt");

        gate.close_admission();
        // A caller after admission is closed does not block on the held mutex.
        assert_eq!(gate.write(|| "late writer"), None);
        drop(held);

        assert_eq!(writer.join().expect("writer thread"), None);
        assert!(!wrote.load(Ordering::SeqCst));
        assert!(gate.is_handed_over());
    }

    #[test]
    fn the_account_list_is_written_only_through_the_gate() {
        // Review of #1278, F7: `SaveAccounts` writes `settings.toml`, which carries
        // `[rejoin_voice]`; once the storage is handed over to the next process it must not.
        let dir = tempfile::tempdir().expect("temp dir");
        let paths = Paths::under(dir.path());
        let tokens: Arc<dyn TokenStore> = Arc::new(flaxative_platform::MemoryTokenStore::new());
        let (mut persistence, startup) = Persistence::load(
            PersistenceKind::Disk(paths.clone(), Some(tokens), true),
            Some(Url::parse("http://127.0.0.1:4567/").expect("url")),
            &Arc::new(StorageGate::default()),
        );
        let Startup::Client(load) = startup else {
            panic!("the per-account layout");
        };
        let on_disk = std::fs::read(settings::file(&paths)).expect("a fresh install's file");
        let gate = StorageGate::default();
        gate.hand_over();
        let mut listed = load.stored.clone();
        listed.accounts.push(flaxative_core::AccountRecord {
            key: AccountKey::FIRST,
            instance: Url::parse("http://127.0.0.1:4567/").expect("url"),
            user_id: Some(Snowflake(7)),
            username: None,
            avatar: None,
            collapsed: false,
        });
        listed.next_key = 2;
        let mut file = LocalSettings::new(Uuid::nil(), String::new());
        let ran = run_op(
            &mut persistence,
            AccountKey::FIRST,
            &PersistOp::SaveAccounts(listed),
            &mut file,
            &gate,
        );
        assert!(ran.is_none(), "handed over: nothing runs");
        assert_eq!(
            std::fs::read(settings::file(&paths)).expect("settings"),
            on_disk
        );
    }

    /// #1269, the race: the shutdown waits [`SHUTDOWN_TIMEOUT`] for the storage worker, then
    /// releases the locks and relaunches. A worker still stuck in a slow operation (a hanging
    /// keyring in the field; here the session token's write into a FIFO whose buffer is full)
    /// carries out the settings write queued behind it afterwards: the old process's copy,
    /// rejoin intent included, over the file the new process has already consumed the intent
    /// from. With the gate closed at the hand-over, that write is dropped.
    ///
    /// Linux only: the worker is known to be inside the token's write once the FIFO is open
    /// three times in this process (`/proc/self/fd`).
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_worker_stuck_past_the_hand_over_does_not_write_the_intent_back() {
        use std::io::{ErrorKind, Read as _, Write as _};
        use std::os::unix::fs::OpenOptionsExt as _;

        /// `O_NONBLOCK` on these architectures.
        const O_NONBLOCK: i32 = 0o4000;
        let dir = tempfile::tempdir().expect("temp dir");
        let paths = Paths::under(dir.path());
        let token_file = devserver_token_file(&paths);
        let opened = || {
            std::fs::read_dir("/proc/self/fd")
                .expect("/proc/self/fd")
                .filter_map(Result::ok)
                .filter(|fd| std::fs::read_link(fd.path()).is_ok_and(|to| to == token_file))
                .count()
        };

        let (ops_tx, ops_rx) = mpsc::unbounded_channel();
        let (io_tx, mut io_rx) = mpsc::unbounded_channel();
        let (loaded_tx, loaded_rx) = oneshot::channel();
        let gate = Arc::new(StorageGate::default());
        let worker = {
            let paths = paths.clone();
            let gate = Arc::clone(&gate);
            std::thread::spawn(move || {
                persist_worker(
                    PersistenceKind::DevserverSession(paths),
                    None,
                    loaded_tx,
                    ops_rx,
                    &io_tx,
                    &gate,
                );
            })
        };
        loaded_rx.blocking_recv().expect("loaded");
        // After the load, which reads the token file.
        // A FIFO with a reader and a full buffer: the token's write blocks once it has opened.
        std::fs::create_dir_all(&paths.data_dir).expect("data dir");
        let made = std::process::Command::new("mkfifo")
            .arg(&token_file)
            .status()
            .expect("mkfifo");
        assert!(made.success(), "mkfifo: {made}");
        let nonblocking = |read: bool| {
            std::fs::OpenOptions::new()
                .read(read)
                .write(!read)
                .custom_flags(O_NONBLOCK)
                .open(&token_file)
                .expect("open the FIFO")
        };
        let mut reader = nonblocking(true);
        let mut filler = nonblocking(false);
        let mut filled = 0;
        for chunk in [4096, 1] {
            loop {
                match filler.write(&vec![b'x'; chunk]) {
                    Ok(n) => filled += n,
                    Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                    Err(error) => panic!("fill the FIFO: {error}"),
                }
            }
        }
        assert_eq!(opened(), 2);
        let mut old = LocalSettings::new(Uuid::from_u128(1), String::new());
        old.rejoin_voice = Some(Box::new(flaxative_core::VoiceRejoin {
            user_id: Snowflake(1),
            guild_id: Some(Snowflake(2)),
            channel_id: Snowflake(3),
            self_mute: false,
            self_deaf: false,
            at_ms: 1,
            account: None,
        }));
        ops_tx
            .send(PersistJob::Op(
                AccountKey::FIRST,
                PersistOp::SaveToken(SecretString::from("token".to_owned())),
            ))
            .expect("queue");
        // `[rejoin_voice]` is in the machine's half (multi-instance spec §10.1).
        ops_tx
            .send(PersistJob::Op(
                AccountKey::FIRST,
                PersistOp::SaveMachineSettings(Box::new(old.split().0)),
            ))
            .expect("queue");
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while opened() < 3 {
            assert!(
                std::time::Instant::now() < deadline,
                "the worker never opened the token file"
            );
            std::thread::yield_now();
        }

        // The shutdown's wait is over: the storage is handed over (the worker is in the
        // token's write, not in a settings write, so this does not wait), and the new process
        // consumes the intent.
        gate.hand_over();
        let consumed = LocalSettings::new(Uuid::from_u128(1), String::new());
        settings::save(&paths, &consumed).expect("the new process saves");
        let on_disk = std::fs::read_to_string(settings::file(&paths)).expect("settings file");

        // The token's write gets through; the worker ends with the queue.
        drop(filler);
        let mut drained = Vec::new();
        let mut buffer = [0_u8; 8192];
        while !drained.ends_with(b"token") {
            match reader.read(&mut buffer) {
                Ok(n) => drained.extend_from_slice(&buffer[..n]),
                Err(error) if error.kind() == ErrorKind::WouldBlock => std::thread::yield_now(),
                Err(error) => panic!("drain the FIFO: {error}"),
            }
            assert!(std::time::Instant::now() < deadline, "the token never came");
        }
        assert_eq!(drained.len(), filled + "token".len());
        drop(ops_tx);
        worker.join().expect("the worker ends");
        drop(reader);

        assert_eq!(
            std::fs::read_to_string(settings::file(&paths)).expect("settings file"),
            on_disk,
            "the old process wrote settings.toml after the hand-over"
        );
        assert_eq!(settings::load(&paths).rejoin_voice, None);
        // Only the token's result came back.
        let mut results = 0;
        while let Ok(event) = io_rx.try_recv() {
            assert!(matches!(
                event,
                IoEvent::Client(ClientEvent::Account(
                    AccountKey::FIRST,
                    CoreEvent::Persisted(PersistResult::Ok)
                ))
            ));
            results += 1;
        }
        assert_eq!(results, 1);
    }

    /// The hand-over waits for a settings write in progress (it cannot be undone once the
    /// next process reads the file), and no write starts after it.
    #[test]
    fn the_hand_over_waits_for_a_write_in_progress_and_stops_later_ones() {
        let gate = Arc::new(StorageGate::default());
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (finish_tx, finish_rx) = std::sync::mpsc::channel::<()>();
        let (handed_tx, handed_rx) = std::sync::mpsc::channel();
        let writer = {
            let gate = Arc::clone(&gate);
            std::thread::spawn(move || {
                gate.write(|| {
                    started_tx.send(()).expect("started");
                    finish_rx.recv().expect("finish");
                    "written"
                })
            })
        };
        started_rx.recv().expect("the write started");
        let handing = {
            let gate = Arc::clone(&gate);
            std::thread::spawn(move || {
                gate.hand_over();
                handed_tx.send(()).expect("handed over");
            })
        };
        assert!(
            handed_rx.try_recv().is_err(),
            "handed over during the write"
        );
        finish_tx.send(()).expect("finish");
        assert_eq!(writer.join().expect("writer"), Some("written"));
        handed_rx.recv().expect("handed over after the write");
        handing.join().expect("hand-over");
        assert!(gate.is_handed_over());
        assert_eq!(gate.write(|| "late"), None, "a write after the hand-over");
    }

    /// A notifier that records what it is asked to show and refuses when told to.
    struct Recording {
        shown: Arc<std::sync::Mutex<Vec<Notification>>>,
        fail: Fail,
        on_click: OnClick,
    }

    /// How a [`Recording`] notifier fails.
    #[derive(Clone, Copy)]
    enum Fail {
        Never,
        Always,
        /// Panics on the notifications of this channel, as `notify-rust` did (#752).
        PanicsOn(Snowflake),
    }

    impl Notifier for Recording {
        fn notify(&self, notification: &Notification) -> flaxative_platform::notify::Result<()> {
            match self.fail {
                Fail::Never => {}
                Fail::Always => return Err(flaxative_platform::NotifyError::Unsupported),
                Fail::PanicsOn(channel_id) => assert!(
                    notification.channel_id != channel_id,
                    "block_on called from a task this runtime is running"
                ),
            }
            self.shown.lock().expect("shown").push(notification.clone());
            // The user clicks every notification of the DM at once.
            if notification.channel_id == DM {
                (self.on_click)(&flaxative_platform::notify::Clicked {
                    notification: notification.clone(),
                    activation_token: Some(ActivationToken::new(CLICK_TOKEN)),
                });
            }
            Ok(())
        }
    }

    /// The activation token the notification server sends with every click (#941): it comes
    /// back with the click.
    const CLICK_TOKEN: &str = "plasma-notification-token";

    /// Guild text channels "general" and "staff" of the `READY` fixture, and its DM.
    const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
    const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
    const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);

    fn notification(channel_id: Snowflake) -> Notification {
        Notification {
            title: "ada".to_owned(),
            body: "ping".to_owned(),
            channel_id,
            message_id: Snowflake(1),
            scope: Some(if channel_id == DM {
                NotificationScope::DirectMessages
            } else {
                NotificationScope::Guild(Snowflake(2))
            }),
            icon: None,
        }
    }

    /// Runs the worker over `queued` with a [`Recording`] notifier; returns what it showed
    /// and the clicks that came back.
    fn run_notify_worker(
        queued: &[Notification],
        fail: Fail,
    ) -> (Vec<Notification>, Vec<(Snowflake, Snowflake)>) {
        let queued: Vec<(AccountKey, Notification)> = queued
            .iter()
            .map(|notification| (AccountKey::FIRST, notification.clone()))
            .collect();
        let (shown, clicks) = run_notify_worker_of(&queued, fail);
        let clicks = clicks
            .into_iter()
            .map(|(key, channel_id, message_id)| {
                assert_eq!(key, AccountKey::FIRST);
                (channel_id, message_id)
            })
            .collect();
        (shown, clicks)
    }

    /// [`run_notify_worker`] with each notification's account; the clicks name theirs.
    fn run_notify_worker_of(
        queued: &[(AccountKey, Notification)],
        fail: Fail,
    ) -> (Vec<Notification>, Vec<(AccountKey, Snowflake, Snowflake)>) {
        let (notify_tx, notify_rx) = mpsc::unbounded_channel();
        let (io_tx, mut io_rx) = mpsc::unbounded_channel();
        for (key, notification) in queued {
            notify_tx
                .send((*key, notification.clone(), None))
                .expect("queue");
        }
        drop(notify_tx);
        let shown = Arc::new(std::sync::Mutex::new(Vec::new()));
        let factory: NotifierFactory = {
            let shown = Arc::clone(&shown);
            Box::new(move |on_click| {
                Box::new(Recording {
                    shown,
                    fail,
                    on_click,
                })
            })
        };
        notify_worker(factory, notify_rx, io_tx);

        let shown = shown.lock().expect("shown").clone();
        let mut clicks = Vec::new();
        while let Ok(event) = io_rx.try_recv() {
            match event {
                IoEvent::NotificationClicked {
                    key,
                    channel_id,
                    message_id,
                    scope,
                    activation_token,
                } => {
                    assert_eq!(
                        activation_token.as_ref().map(ActivationToken::as_str),
                        Some(CLICK_TOKEN),
                        "the click's activation token"
                    );
                    let queued = queued
                        .iter()
                        .rev()
                        .find(|(owner, notice)| {
                            *owner == key
                                && notice.channel_id == channel_id
                                && notice.message_id == message_id
                        })
                        .expect("the clicked account and notification");
                    assert_eq!(scope, queued.1.scope, "the click's navigation scope");
                    clicks.push((key, channel_id, message_id));
                }
                _ => panic!("unexpected event from the notify worker"),
            }
        }
        (shown, clicks)
    }

    /// Multi-instance spec §7: a click comes back for the account its notification is of,
    /// also when another account's notification has the same channel and message ids (two
    /// worlds reusing ids); only the account label in the title tells them apart.
    #[test]
    fn a_click_names_the_account_of_its_notification() {
        let second = AccountKey::from_stored(2).expect("a key");
        let labelled = |label: &str| Notification {
            title: format!("ada in #general · {label}"),
            ..notification(DM)
        };
        let queued = [
            (AccountKey::FIRST, labelled("127.0.0.1")),
            (second, labelled("localhost")),
            (AccountKey::FIRST, notification(GENERAL)),
        ];
        let (_, clicks) = run_notify_worker_of(&queued, Fail::Never);
        // The recording notifier clicks every notification of the DM as it is shown.
        assert_eq!(
            clicks,
            [
                (AccountKey::FIRST, DM, Snowflake(1)),
                (second, DM, Snowflake(1)),
            ]
        );

        let shown = ShownNotifications::default();
        shown.remember(AccountKey::FIRST, &labelled("127.0.0.1"));
        shown.remember(second, &labelled("localhost"));
        assert_eq!(
            shown.account_of(&labelled("127.0.0.1")),
            Some(AccountKey::FIRST)
        );
        assert_eq!(shown.account_of(&labelled("localhost")), Some(second));
        // A copy that differs (a notifier that rebuilt it): the newest with its ids.
        assert_eq!(shown.account_of(&notification(DM)), Some(second));
        assert_eq!(shown.account_of(&notification(GENERAL)), None);
    }

    #[test]
    fn notifications_are_shown_in_order_and_clicks_come_back() {
        let queued = [notification(GENERAL), notification(DM), notification(STAFF)];
        let (shown, clicks) = run_notify_worker(&queued, Fail::Never);
        assert_eq!(shown, queued);
        assert_eq!(clicks, [(DM, Snowflake(1))]);
    }

    #[test]
    fn a_notifier_that_fails_does_not_stop_the_worker() {
        let queued = [notification(GENERAL), notification(DM)];
        let (shown, clicks) = run_notify_worker(&queued, Fail::Always);
        assert!(shown.is_empty());
        assert!(clicks.is_empty());
    }

    /// #752: the notifier panicked on the first notification with an icon, which ended the
    /// worker; every later notification was lost.
    #[test]
    fn a_notifier_that_panics_does_not_stop_the_worker() {
        let queued = [notification(STAFF), notification(GENERAL), notification(DM)];
        let (shown, clicks) = run_notify_worker(&queued, Fail::PanicsOn(STAFF));
        assert_eq!(shown, [notification(GENERAL), notification(DM)]);
        assert_eq!(clicks, [(DM, Snowflake(1))]);
    }

    /// #874: a runtime built without `with_notifier` (every test's) never asks for the
    /// system's notifier, so a test cannot show a notification on the desktop it runs on.
    #[test]
    fn the_default_notifier_is_silent() {
        let dir = tempfile::tempdir().expect("temp dir");
        let runtime = Runtime::new(Config::default(), Paths::under(dir.path()));
        let before = flaxative_platform::notify::system_notifier_calls();
        let notifier = (runtime.notifier)(Arc::new(|_: &flaxative_platform::notify::Clicked| {}));
        assert_eq!(
            flaxative_platform::notify::system_notifier_calls(),
            before,
            "Runtime::new asked for the system's notifier"
        );
        assert!(notifier.notify(&notification(GENERAL)).is_ok());
    }

    /// The desktop shell's ports default to nothing as the notifier does: a runtime built
    /// without `with_shell`, `with_shortcuts`, `with_instance`, `with_window_host` and
    /// `with_keep_awake` (every test's) puts no icon in the tray, writes no autostart or
    /// desktop entry, grabs no shortcut, serves no single-instance channel and keeps nothing
    /// awake on the desktop it runs on.
    #[test]
    fn the_default_shell_ports_are_inert() {
        let dir = tempfile::tempdir().expect("temp dir");
        let runtime = Runtime::new(Config::default(), Paths::under(dir.path()));
        assert!(
            runtime.shell.is_none(),
            "Runtime::new brings a shell platform"
        );
        assert!(runtime.shortcuts.is_none(), "Runtime::new brings shortcuts");
        assert!(
            runtime.games.is_none(),
            "Runtime::new brings a games detector"
        );
        assert!(
            runtime.instance.is_none(),
            "Runtime::new serves an instance"
        );
        assert!(
            runtime.window_host.is_none(),
            "Runtime::new follows a window"
        );
        assert!(
            runtime.keep_awake.is_none(),
            "Runtime::new keeps the display awake"
        );
        // What `start` uses in their place.
        let shell = ShellPlatform::inert();
        assert!(shell.tray.is_none(), "the inert shell has a tray");
        assert!(
            shell.desktop_entry.is_none(),
            "the inert shell writes a desktop entry"
        );
        assert!(
            matches!(
                shell.autostart.state(),
                flaxative_core::shell::AutostartState::Unavailable(_)
            ),
            "the inert shell can write an autostart entry"
        );
        assert!((shell.relaunch)(&[]).is_err(), "the inert shell relaunches");
        let shortcuts = ShortcutsPlatform::inert();
        assert!(
            shortcuts.env.is_none(),
            "the inert shortcuts report a desktop"
        );
        assert!(
            (shortcuts.backends)(flaxative_core::shell::BackendKind::Evdev).is_none(),
            "the inert shortcuts make a back end"
        );
        assert!(
            !(shortcuts.keyboard_readable)(),
            "the inert shortcuts read /dev/input"
        );
    }
}

#[cfg(test)]
mod cosmetics_get_tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use flaxative_core::ApiRequest;
    use fluxer_api::ApiClient;
    use fluxer_proto::Snowflake;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// A local server that answers every request with a 503, counting them.
    async fn unavailable() -> (url::Url, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a local port");
        let address = listener.local_addr().expect("its address");
        let hits = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&hits);
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let counted = Arc::clone(&counted);
                tokio::spawn(async move {
                    let mut buffer = [0_u8; 4096];
                    let mut seen = Vec::new();
                    while !seen.windows(4).any(|end| end == b"\r\n\r\n") {
                        match socket.read(&mut buffer).await {
                            Ok(0) | Err(_) => return,
                            Ok(read) => seen.extend_from_slice(&buffer[..read]),
                        }
                    }
                    counted.fetch_add(1, Ordering::SeqCst);
                    let _ = socket
                        .write_all(
                            b"HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                        )
                        .await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        let url = url::Url::parse(&format!("http://{address}/")).expect("its URL");
        (url, hits)
    }

    /// A cosmetics GET is sent once: a server that answered 503 may have withdrawn the
    /// feature by the time another try would go (whole-branch review of the cosmetics
    /// branch, finding 5), and the store asks again itself when it next needs the answer.
    #[tokio::test(start_paused = true)]
    async fn cosmetics_gets_are_not_retried() {
        for req in [
            ApiRequest::CosmeticsCatalogue,
            ApiRequest::GuildNameplates(Snowflake(1)),
            ApiRequest::NameplateBlocklist(Snowflake(1)),
        ] {
            let (url, hits) = unavailable().await;
            let client = ApiClient::new(url, uuid::Uuid::nil());
            let result =
                super::cosmetics_get(&client, flaxative_core::EffectId(1), req.clone()).await;
            assert!(result.is_err(), "{req:?}");
            assert_eq!(hits.load(Ordering::SeqCst), 1, "{req:?} was sent once");
        }
    }
}

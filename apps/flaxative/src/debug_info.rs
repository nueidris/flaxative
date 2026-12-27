//! `--debug-info`: what to paste into a bug report. Version, commit, release (channel and
//! release version of a release build), operating system, the
//! GPU adapters wgpu can see (the first one is what the renderer picks by default), the
//! screen-share capture backends, the camera back end and the cameras' names, and video
//! codecs ([`MediaInfo`]), the FFmpeg of video
//! playback and its hardware decoders ([`VideoPlaybackInfo`]), the updater
//! ([`UpdatesInfo`]: channel, feed, install target, capability), global shortcuts
//! ([`ShortcutsInfo`]: the desktop found and the back end it gets, never a binding), the
//! in-game overlay's back end or why there is none (`overlay_rt::debug_line`), and the
//! directories the client uses.
//!
//! The same report is what "Copy voice diagnostics" copies in developer mode (#1226):
//! [`ReportSource`] makes it from the options the client was started with, for both.

use std::fmt::Write as _;
use std::path::PathBuf;

use flaxative_core::shell::system_shortcuts::choose_backend;
use flaxative_core::shell::{BackendKind, Desktop, Env, InputHookMode, Os, SessionType};
use flaxative_core::update::InstallCapability;
use flaxative_core::voice::{CodecCap, EncoderGpu, VideoCodec, encoder_order};
use flaxative_media_playback::{FfmpegInfo, HwKind};
use flaxative_platform::games::GamesOptions;
use flaxative_platform::overlay::OverlayOptions;
use flaxative_platform::update::InstallTarget;
use flaxative_platform::{Cache, Paths, settings};
use flaxative_voice::{LiveKitRoom, Room};
use fluxer_proto::update::Channel;
use url::Url;

use crate::camera_rt::{CameraBackend, CameraInfo};
use crate::capture_rt::{CaptureBackend, CaptureInfo};

/// Version of this build.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Commit this build was made from (`unknown` when built outside a git checkout).
pub const GIT_SHA: &str = env!("FLUXER_GIT_SHA");
/// The release this binary is (auto-update spec §3.1): baked by `apps/flaxative/build.rs` from
/// `FLUXER_RELEASE_VERSION` / `FLUXER_RELEASE_CHANNEL`, which `cargo xtask package` sets for a
/// release version. `None` for a development build, whose updater stays off.
pub const RELEASE: Option<BuildRelease> = release_from(
    option_env!("FLUXER_RELEASE_VERSION"),
    option_env!("FLUXER_RELEASE_CHANNEL"),
);

/// The release version of a release build and the update channel it was built for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuildRelease {
    /// `YYYY.MMDD.N`.
    pub version: &'static str,
    /// The build's *default* channel (`nightly` for every CI build; a user can pick another).
    pub channel: &'static str,
}

/// The release of baked `version` and `channel` values: `None` when the version is missing
/// or empty; a missing or empty channel is `nightly`.
#[must_use]
pub const fn release_from(
    version: Option<&'static str>,
    channel: Option<&'static str>,
) -> Option<BuildRelease> {
    let Some(version) = version else {
        return None;
    };
    if version.is_empty() {
        return None;
    }
    let channel = match channel {
        Some(channel) if !channel.is_empty() => channel,
        _ => "nightly",
    };
    Some(BuildRelease { version, channel })
}

/// What the window title ends with after "Flaxative" (#760): the release version of a
/// release build (`2026.1116.343`); for a development build `dev` and the commit it was built
/// from (`dev 5817ae6c0d1e`), or `dev` alone when that is unknown.
#[must_use]
pub fn release_label(release: Option<BuildRelease>, git_sha: &str) -> String {
    match release {
        Some(release) => release.version.to_owned(),
        None if git_sha.is_empty() || git_sha == "unknown" => "dev".to_owned(),
        None => format!("dev {git_sha}"),
    }
}

/// What `flaxative --version` prints after `flaxative ` (#760): the release version first,
/// then the channel, the crate version and the commit (`2026.1116.343 (nightly, 0.1.0, git
/// 5817ae6c0d1e)`); for a development build `dev (0.1.0, git 5817ae6c0d1e)`.
#[must_use]
pub fn version_line(release: Option<BuildRelease>, crate_version: &str, git_sha: &str) -> String {
    match release {
        Some(release) => format!(
            "{} ({}, {crate_version}, git {git_sha})",
            release.version, release.channel
        ),
        None => format!("dev ({crate_version}, git {git_sha})"),
    }
}

/// The first line of the `--debug-info` report: `flaxative 0.1.0 (git 5817ae6c0d1e), nightly
/// 2026.1116.343`; a development build's ends after the commit. The client's title bar shows
/// it as its version's tooltip (#1500).
#[must_use]
pub fn first_line(crate_version: &str, git_sha: &str, release: Option<BuildRelease>) -> String {
    let mut out = format!("flaxative {crate_version} (git {git_sha})");
    if let Some(release) = release {
        // Writing to a `String` cannot fail.
        let _ = write!(out, ", {} {}", release.channel, release.version);
    }
    out
}

/// [`first_line`] of this build.
#[must_use]
pub fn this_first_line() -> String {
    first_line(VERSION, GIT_SHA, RELEASE)
}

/// [`version_line`] of this build, for clap's `--version`.
#[must_use]
pub fn this_version_line() -> &'static str {
    static LINE: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(|| version_line(RELEASE, VERSION, GIT_SHA));
    LINE.as_str()
}

/// A GPU adapter as wgpu reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adapter {
    pub name: String,
    /// The graphics API: `Vulkan`, `Dx12`, `Metal`, `Gl`.
    pub backend: String,
    /// `DiscreteGpu`, `IntegratedGpu`, `Cpu`, …
    pub device_type: String,
    /// The driver and its version, when the backend reports them.
    pub driver: String,
}

/// Everything `--debug-info` prints.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DebugInfo {
    pub version: &'static str,
    pub git_sha: &'static str,
    /// The release, for a release build ([`RELEASE`]).
    pub release: Option<BuildRelease>,
    pub os: String,
    pub adapters: Vec<Adapter>,
    /// Screen capture and video codecs; `None` leaves the section out.
    pub media: Option<MediaInfo>,
    /// In-client video playback (FFmpeg); `None` leaves the section out.
    pub video: Option<VideoPlaybackInfo>,
    /// The updater; `None` leaves the section out.
    pub updates: Option<UpdatesInfo>,
    /// Global shortcuts; `None` leaves the section out.
    pub shortcuts: Option<ShortcutsInfo>,
    /// Where the presence's idle time comes from (#1008, `flaxative_platform::idle::source`);
    /// `None` leaves the line out.
    pub idle_source: Option<String>,
    /// The in-game overlay's back end, or why there is none (`overlay_rt::debug_line`);
    /// `None` leaves the line out.
    pub overlay: Option<String>,
    /// Game detection: on, off or not available, the back end, the server's capability
    /// (`games_rt::debug_line`); `None` leaves the line out.
    pub games: Option<String>,
    pub paths: Paths,
}

impl DebugInfo {
    /// Gathers the information. Asking the GPU drivers for their adapters can take a moment.
    #[must_use]
    pub fn collect(paths: &Paths) -> Self {
        Self {
            version: VERSION,
            git_sha: GIT_SHA,
            release: RELEASE,
            os: os_description(),
            adapters: gpu_adapters(),
            media: Some(MediaInfo::collect()),
            video: Some(VideoPlaybackInfo::collect()),
            updates: Some(UpdatesInfo::collect(paths)),
            shortcuts: Some(ShortcutsInfo::collect(paths, InputHookMode::Auto)),
            // Asked by `report` only: it may connect to the compositor.
            idle_source: None,
            overlay: Some(crate::overlay_rt::debug_line(
                &OverlayOptions::default(),
                None,
            )),
            // Asked by `report` only: with detection on it makes the detector.
            games: None,
            paths: paths.clone(),
        }
    }

    /// The report, one `key: value` line each.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = first_line(self.version, self.git_sha, self.release);
        out.push('\n');
        let _ = writeln!(out, "os: {}", self.os);
        if self.adapters.is_empty() {
            let _ = writeln!(out, "gpu: no adapter found");
        }
        for (index, adapter) in self.adapters.iter().enumerate() {
            let label = if index == 0 { "gpu" } else { "gpu (other)" };
            let driver = if adapter.driver.is_empty() {
                String::new()
            } else {
                format!(", driver {}", adapter.driver)
            };
            let _ = writeln!(
                out,
                "{label}: {} (backend {}, {}{driver})",
                adapter.name, adapter.backend, adapter.device_type
            );
        }
        if let Some(media) = &self.media {
            out.push_str(&media.render());
        }
        if let Some(video) = &self.video {
            out.push_str(&video.render());
        }
        if let Some(updates) = &self.updates {
            out.push_str(&updates.render());
        }
        if let Some(shortcuts) = &self.shortcuts {
            out.push_str(&shortcuts.render());
        }
        if let Some(source) = &self.idle_source {
            let _ = writeln!(out, "idle source: {source}");
        }
        if let Some(overlay) = &self.overlay {
            let _ = writeln!(out, "overlay: {overlay}");
        }
        if let Some(games) = &self.games {
            let _ = writeln!(out, "games: {games}");
        }
        let paths = &self.paths;
        let _ = writeln!(out, "settings: {}", settings::file(paths).display());
        let _ = writeln!(out, "config dir: {}", paths.config_dir.display());
        let _ = writeln!(out, "data dir: {}", paths.data_dir.display());
        let _ = writeln!(out, "cache: {}", Cache::file(paths).display());
        let _ = writeln!(out, "log dir: {}", paths.log_dir.display());
        out
    }
}

/// The updater's part of the report (update §4.6): the channel followed, the feed, how the
/// app is installed and whether it can replace itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdatesInfo {
    pub channel: Channel,
    /// The channel is the settings' choice, not the build's default.
    pub channel_from_settings: bool,
    pub feed_base: Url,
    pub target: InstallTarget,
    /// The install folder of a Velopack install (the folder holding `current\`).
    pub install_root: Option<PathBuf>,
    pub capability: InstallCapability,
}

impl UpdatesInfo {
    /// What this process would use: the settings' channel (only read when the settings
    /// file exists), the feed base with `FLUXER_UPDATE_FEED_BASE` applied, the detected
    /// install.
    #[must_use]
    pub fn collect(paths: &Paths) -> Self {
        let chosen = settings::file(paths)
            .is_file()
            .then(|| settings::load(paths).update.channel)
            .flatten();
        let environment = std::env::var(crate::update_rt::ENV_FEED_BASE)
            .ok()
            .and_then(|value| Url::parse(value.trim()).ok());
        let (target, capability) = crate::update_rt::detect();
        let install_root = matches!(target, InstallTarget::Velopack)
            .then(|| {
                std::env::current_exe()
                    .ok()
                    .and_then(|exe| exe.parent()?.parent().map(PathBuf::from))
            })
            .flatten();
        Self {
            channel: chosen.unwrap_or_else(|| crate::update_rt::build_info().channel),
            channel_from_settings: chosen.is_some(),
            feed_base: crate::update_rt::FeedBase::resolve(environment.as_ref(), None).url,
            target,
            install_root,
            capability,
        }
    }

    /// Four `key: value` lines.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = String::new();
        let whose = if self.channel_from_settings {
            "settings"
        } else {
            "the build's"
        };
        let _ = writeln!(out, "update channel: {} ({whose})", self.channel);
        let _ = writeln!(out, "update feed: {}", self.feed_base);
        let _ = match &self.target {
            InstallTarget::AppImage { path } => {
                writeln!(out, "install: AppImage {}", path.display())
            }
            InstallTarget::Velopack => match &self.install_root {
                Some(root) => writeln!(out, "install: Velopack {}", root.display()),
                None => writeln!(out, "install: Velopack"),
            },
            InstallTarget::Unsupported => writeln!(out, "install: Unsupported"),
        };
        let _ = writeln!(
            out,
            "update capability: {}",
            crate::update_rt::capability_words(self.capability)
        );
        out
    }
}

/// The global shortcuts' part of the report (Desktop shell spec §8.3, §12): the desktop this
/// process found, with `--input-hook` and the stored settings applied, and the back end that
/// gives (it runs only while a global binding exists or the recorder is open, and the portal's
/// answer is known only once it ran). Never a binding, a key or a trigger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShortcutsInfo {
    pub env: Env,
    pub backend: BackendKind,
}

impl ShortcutsInfo {
    /// What this process would use: the desktop found, `input_hook` (`--input-hook`), and,
    /// when the settings file exists, the stored hook mode and direct-input switch.
    #[must_use]
    pub fn collect(paths: &Paths, input_hook: InputHookMode) -> Self {
        let mut env = crate::shortcuts_rt::detect_env();
        env.input_hook = input_hook;
        if settings::file(paths).is_file() {
            let stored = settings::load(paths).shell;
            if env.input_hook == InputHookMode::Auto {
                env.input_hook = stored.input_hook;
            }
            env.direct_input = stored.direct_input;
        }
        Self::from_env(env)
    }

    /// The report of an environment.
    #[must_use]
    pub const fn from_env(env: Env) -> Self {
        Self {
            env,
            backend: choose_backend(&env),
        }
    }

    /// Two `key: value` lines.
    #[must_use]
    pub fn render(&self) -> String {
        let env = &self.env;
        let backend = match self.backend {
            BackendKind::None => "none (shortcuts work while the window is focused)",
            BackendKind::HookWindows => "low-level hooks",
            BackendKind::XRecord => "XRecord",
            BackendKind::Portal => "GlobalShortcuts portal",
            BackendKind::Evdev => "direct input (evdev)",
        };
        let mut out = String::new();
        let _ = writeln!(out, "global shortcuts: {backend}");
        let os = match env.os {
            Os::Linux => "linux",
            Os::Windows => "windows",
        };
        let session = match env.session {
            SessionType::X11 => "x11",
            SessionType::Wayland => "wayland",
            SessionType::XWayland => "xwayland",
        };
        let desktop = match env.desktop {
            Desktop::Kde { major: 0 } => "kde".to_owned(),
            Desktop::Kde { major } => format!("kde {major}"),
            Desktop::Gnome => "gnome".to_owned(),
            Desktop::Hyprland => "hyprland".to_owned(),
            Desktop::Other => "other".to_owned(),
        };
        let on = |flag: bool| if flag { "yes" } else { "no" };
        let _ = match env.os {
            Os::Windows => writeln!(
                out,
                "global shortcuts input: {os}, input hook {}",
                env.input_hook.as_str()
            ),
            Os::Linux => writeln!(
                out,
                "global shortcuts input: {os} {session}, desktop {desktop}, input hook {}, direct input {}, keyboard readable {}",
                env.input_hook.as_str(),
                on(env.direct_input),
                on(env.keyboard_readable)
            ),
        };
        out
    }
}

/// The screen-share part of the report: the capture backends and what this build encodes
/// (in hardware or not) and decodes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaInfo {
    pub capture: CaptureInfo,
    pub encode: Vec<CodecCap>,
    pub decode: Vec<VideoCodec>,
    /// The GPUs, their kinds and hardware encoders, and so the screen share's encoder order
    /// (#857).
    pub gpus: Vec<EncoderGpu>,
    /// The camera back end and the cameras' names (Camera spec §5.5); `None` leaves the
    /// lines out.
    pub camera: Option<CameraInfo>,
    /// The name of the input a device share's line input has open (Capture card spec §5.2);
    /// `None` when it is closed, as it always is in a `--debug-info` run.
    pub line_input: Option<String>,
}

impl MediaInfo {
    #[must_use]
    pub fn new(capture: CaptureInfo, encode: Vec<CodecCap>, decode: Vec<VideoCodec>) -> Self {
        Self {
            capture,
            encode,
            decode,
            gpus: Vec::new(),
            camera: None,
            line_input: None,
        }
    }

    /// With the line input open on the input named `name`.
    #[must_use]
    pub fn with_line_input(mut self, name: impl Into<String>) -> Self {
        self.line_input = Some(name.into());
        self
    }

    /// With the camera back end and the cameras it lists.
    #[must_use]
    pub fn with_camera(mut self, camera: CameraInfo) -> Self {
        self.camera = Some(camera);
        self
    }

    /// With the GPUs `flaxative-voice` found (#857).
    #[must_use]
    pub fn with_gpus(mut self, gpus: Vec<EncoderGpu>) -> Self {
        self.gpus = gpus;
        self
    }

    /// This machine's: the system capture backends, the camera back end with the cameras'
    /// names (listing opens no camera), and the codecs the LiveKit SDK reports (probing them
    /// starts WebRTC, which takes a moment).
    #[must_use]
    pub fn collect() -> Self {
        let capture = CaptureBackend::system().info();
        let codecs = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map(|runtime| runtime.block_on(LiveKitRoom::new().codec_capabilities()))
            .unwrap_or_default();
        let camera = CameraBackend::system().info();
        Self::new(capture, codecs.encode, codecs.decode)
            .with_gpus(codecs.gpus)
            .with_camera(camera)
    }

    /// The section's lines.
    #[must_use]
    pub fn render(&self) -> String {
        let yes_no = |on: bool| if on { "yes" } else { "no" };
        let names = |codecs: &mut dyn Iterator<Item = VideoCodec>| {
            let names: Vec<&str> = codecs.map(codec_name).collect();
            if names.is_empty() {
                "none".to_owned()
            } else {
                names.join(", ")
            }
        };
        let mut out = String::new();
        let capture = &self.capture;
        let _ = writeln!(out, "screen capture: {}", capture.screen);
        let _ = writeln!(out, "stream audio: {}", capture.audio);
        let _ = writeln!(
            out,
            "in-app picker: {}; window audio: {}",
            yes_no(capture.in_app_picker),
            yes_no(capture.window_audio)
        );
        // Names only (Capture card spec §8.5).
        let _ = writeln!(out, "share device: {}", capture.device);
        match &self.line_input {
            Some(name) => {
                let _ = writeln!(out, "line input: open ({name})");
            }
            None => {
                let _ = writeln!(out, "line input: closed");
            }
        }
        // Names only: a camera's id can carry its serial number (Camera spec §13.5).
        if let Some(camera) = &self.camera {
            let _ = writeln!(out, "camera: {}", camera.backend);
            for name in &camera.devices {
                let _ = writeln!(out, "camera device: {name}");
            }
        }
        let mut encode = self.encode.iter().map(|cap| cap.codec);
        let _ = writeln!(out, "encode: {}", names(&mut encode));
        let mut hardware = self
            .encode
            .iter()
            .filter(|cap| cap.hardware)
            .map(|cap| cap.codec);
        let _ = writeln!(out, "hardware encoders: {}", names(&mut hardware));
        let mut decode = self.decode.iter().copied();
        let _ = writeln!(out, "decode: {}", names(&mut decode));
        // #857: which GPU drives the display, the kinds, and the order "Automatic" tries.
        for gpu in &self.gpus {
            let _ = writeln!(
                out,
                "encoder gpu: {} [{}] {}{}, encoder {}",
                gpu.name,
                gpu.id,
                gpu.kind.word(),
                if gpu.display { ", display" } else { "" },
                gpu.encoder.as_deref().unwrap_or("none"),
            );
        }
        if !self.gpus.is_empty() {
            let order = encoder_order(&self.gpus, None);
            let mut steps: Vec<String> = order
                .steps
                .iter()
                .map(|(index, _)| {
                    let gpu = &self.gpus[*index];
                    format!("{} ({})", gpu.encoder.as_deref().unwrap_or("?"), gpu.name)
                })
                .collect();
            steps.push("software".to_owned());
            let display = if order.display_known {
                ""
            } else {
                " (display GPU unknown)"
            };
            let _ = writeln!(out, "encoder order: {}{display}", steps.join(" > "));
        }
        out
    }
}

/// The video playback part of the report (Text chat 68): the FFmpeg the process loaded, its
/// licence, and the hardware decoders that open on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoPlaybackInfo {
    pub ffmpeg: FfmpegInfo,
    /// `flaxative_media_playback::ffmpeg_check`: the bundled FFmpeg is the one reached, with every
    /// decoder playback needs (#1577); else why not.
    pub check: Result<(), String>,
    pub hardware: Vec<HwKind>,
}

impl VideoPlaybackInfo {
    /// This process's: the versions FFmpeg reports and a probe of the hardware decoders
    /// (never fails; none without a GPU).
    #[must_use]
    pub fn collect() -> Self {
        Self {
            ffmpeg: flaxative_media_playback::ffmpeg_info(),
            check: flaxative_media_playback::ffmpeg_check(),
            hardware: flaxative_media_playback::hardware_decoders(),
        }
    }

    /// The section's lines.
    #[must_use]
    pub fn render(&self) -> String {
        let ffmpeg = &self.ffmpeg;
        let hardware: Vec<&str> = self.hardware.iter().map(|kind| hw_name(*kind)).collect();
        let mut out = String::new();
        let _ = writeln!(
            out,
            "video playback: FFmpeg (avcodec {}, avformat {}, avutil {})",
            ffmpeg.avcodec, ffmpeg.avformat, ffmpeg.avutil
        );
        let _ = writeln!(out, "ffmpeg licence: {}", ffmpeg.license);
        match &self.check {
            Ok(()) => {
                let _ = writeln!(out, "ffmpeg check: ok");
            }
            Err(problem) => {
                let _ = writeln!(out, "ffmpeg check: failed: {problem}");
            }
        }
        let _ = writeln!(
            out,
            "hardware decoders: {}",
            if hardware.is_empty() {
                "none".to_owned()
            } else {
                hardware.join(", ")
            }
        );
        out
    }
}

fn hw_name(kind: HwKind) -> &'static str {
    match kind {
        HwKind::Vaapi => "VAAPI",
        HwKind::Nvdec => "NVDEC",
        HwKind::D3d11va => "D3D11VA",
    }
}

fn codec_name(codec: VideoCodec) -> &'static str {
    match codec {
        VideoCodec::Av1 => "AV1",
        VideoCodec::H265 => "H265",
        VideoCodec::H264 => "H264",
        VideoCodec::Vp9 => "VP9",
        VideoCodec::Vp8 => "VP8",
    }
}

/// The `--debug-info` report for this machine, with `--input-hook`, `--no-overlay` and
/// `--no-games` as given.
#[must_use]
pub fn report(
    paths: &Paths,
    input_hook: InputHookMode,
    no_overlay: bool,
    no_games: bool,
) -> String {
    let mut info = DebugInfo::collect(paths);
    info.shortcuts = Some(ShortcutsInfo::collect(paths, input_hook));
    // The stored settings, only read when the file exists. The overlay's line asks nothing of
    // the compositor (the forbid switch included: nothing connects).
    let stored = settings::file(paths)
        .is_file()
        .then(|| settings::load(paths));
    info.overlay = Some(crate::overlay_rt::debug_line(
        &OverlayOptions { no_overlay },
        stored.as_ref().map(|stored| &*stored.overlay),
    ));
    info.idle_source = Some(flaxative_platform::idle::source().describe().to_owned());
    // "Detect the games I run".
    let detect = stored.as_ref().is_some_and(|stored| stored.games.detect);
    info.games = Some(crate::games_rt::debug_line(
        detect,
        &GamesOptions { disabled: no_games },
    ));
    let mut out = info.render();
    // The hardware encoders and their saved self-test verdicts (#888, Windows builds; empty
    // elsewhere): what `--check-hardware-encoder` prints, without running a test.
    out.push_str(&hardware_encoder_lines(&flaxative_voice::hwenc::summary(
        this_version_line(),
    )));
    out
}

/// What `--debug-info` prints and "Copy voice diagnostics" copies (#1226): [`report`] with
/// the paths and the options the client was started with (`--input-hook`, `--no-overlay`,
/// `--no-games`). `main` prints it for `--debug-info` and gives it to the runtime
/// (`Desktop::with_diagnostics`), so the copy is that text exactly: nothing more personal,
/// nothing less.
#[derive(Clone, Debug)]
pub struct ReportSource {
    paths: Paths,
    input_hook: InputHookMode,
    no_overlay: bool,
    no_games: bool,
}

impl ReportSource {
    /// The report of a client started with `config`, using `paths`.
    #[must_use]
    pub fn new(paths: &Paths, config: &crate::Config) -> Self {
        Self {
            paths: paths.clone(),
            input_hook: config.input_hook,
            no_overlay: config.no_overlay,
            no_games: config.no_games,
        }
    }

    /// The report ([`report`]). Asks the GPU drivers and probes the codecs: it takes a moment
    /// and starts a tokio runtime of its own, so it is not called on a runtime's thread.
    #[must_use]
    pub fn report(&self) -> String {
        report(&self.paths, self.input_hook, self.no_overlay, self.no_games)
    }
}

/// `summary`'s lines, each marked as the hardware encoder's.
fn hardware_encoder_lines(summary: &str) -> String {
    summary
        .lines()
        .map(|line| format!("hardware encoder: {line}\n"))
        .collect()
}

/// One line of `--time-startup` (#96): how long after the start of the process `what`
/// happened, in milliseconds (`startup: first frame after 412 ms`).
#[must_use]
pub fn startup_line(what: &str, elapsed: std::time::Duration) -> String {
    format!("startup: {what} after {} ms", elapsed.as_millis())
}

/// The OS family and CPU architecture, with the distribution's name where there is one.
#[must_use]
pub fn os_description() -> String {
    let base = format!("{} {}", std::env::consts::OS, std::env::consts::ARCH);
    match os_release_name() {
        Some(name) => format!("{base} ({name})"),
        None => base,
    }
}

/// `PRETTY_NAME` of `/etc/os-release` (Linux); `None` elsewhere.
fn os_release_name() -> Option<String> {
    let text = std::fs::read_to_string("/etc/os-release").ok()?;
    pretty_name(&text)
}

fn pretty_name(os_release: &str) -> Option<String> {
    let value = os_release
        .lines()
        .find_map(|line| line.strip_prefix("PRETTY_NAME="))?;
    let value = value.trim().trim_matches('"').trim();
    (!value.is_empty()).then(|| value.to_owned())
}

/// The adapters of every backend compiled in, in wgpu's order.
fn gpu_adapters() -> Vec<Adapter> {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    instance
        .enumerate_adapters(wgpu::Backends::all())
        .into_iter()
        .map(|adapter| {
            let info = adapter.get_info();
            let driver = [info.driver.trim(), info.driver_info.trim()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            Adapter {
                name: info.name,
                backend: format!("{:?}", info.backend),
                device_type: format!("{:?}", info.device_type),
                driver,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn startup_lines() {
        assert_eq!(
            super::startup_line("first frame", std::time::Duration::from_micros(412_900)),
            "startup: first frame after 412 ms"
        );
    }

    use std::path::Path;

    use super::*;

    /// "Copy voice diagnostics" and `--debug-info` make their report from the same options.
    #[test]
    fn report_source_takes_the_options_debug_info_takes() {
        let paths = Paths::under(Path::new("root"));
        let config = crate::Config {
            input_hook: InputHookMode::Off,
            no_overlay: true,
            no_games: true,
            ..crate::Config::default()
        };
        let source = ReportSource::new(&paths, &config);
        assert_eq!(source.paths, paths);
        assert_eq!(source.input_hook, InputHookMode::Off);
        assert!(source.no_overlay && source.no_games);
        let source = ReportSource::new(&paths, &crate::Config::default());
        assert_eq!(source.input_hook, InputHookMode::Auto);
        assert!(!source.no_overlay && !source.no_games);
    }

    fn info(adapters: Vec<Adapter>) -> DebugInfo {
        DebugInfo {
            version: VERSION,
            git_sha: GIT_SHA,
            os: "linux x86_64 (Test OS 1)".to_owned(),
            adapters,
            media: None,
            video: None,
            updates: None,
            shortcuts: None,
            idle_source: None,
            overlay: None,
            games: None,
            paths: Paths::under(Path::new("root")),
            release: None,
        }
    }

    #[test]
    fn the_hardware_encoder_summary_is_marked_line_by_line() {
        assert_eq!(hardware_encoder_lines(""), "");
        assert_eq!(
            hardware_encoder_lines("windows: 10.0.22631\nautomatic uses: software\n"),
            "hardware encoder: windows: 10.0.22631\nhardware encoder: automatic uses: software\n"
        );
    }

    #[test]
    fn debug_info_says_whether_games_are_detected() {
        let mut debug = info(Vec::new());
        assert!(!debug.render().contains("games"));
        // `--no-games` (or the forbid switch of `cargo xtask ci`, which comes first): no
        // detector is made.
        debug.games = Some(crate::games_rt::debug_line(
            true,
            &GamesOptions { disabled: true },
        ));
        let line = debug
            .render()
            .lines()
            .find(|line| line.starts_with("games: "))
            .expect("a games line")
            .to_owned();
        assert!(
            line == "games: unavailable: Game detection is turned off by the --no-games \
                     option; server capability: known once connected"
                || line
                    == "games: unavailable: Game detection is turned off for this run of \
                        Flaxative; server capability: known once connected",
            "{line}"
        );
        if !flaxative_platform::games::forbidden() {
            assert_eq!(
                crate::games_rt::debug_line(false, &GamesOptions::default()),
                "off; server capability: known once connected"
            );
        }
    }

    #[test]
    fn debug_info_names_the_idle_source() {
        let mut debug = info(Vec::new());
        assert!(!debug.render().contains("idle source"));
        debug.idle_source = Some(
            flaxative_platform::idle::IdleSource::IdleNotify
                .describe()
                .to_owned(),
        );
        assert!(
            debug
                .render()
                .lines()
                .any(|line| line == "idle source: Wayland ext-idle-notify-v1"),
            "{}",
            debug.render()
        );
    }

    #[test]
    fn debug_info_names_the_overlay_back_end() {
        let mut debug = info(Vec::new());
        assert!(!debug.render().contains("overlay"));
        debug.overlay = Some(crate::overlay_rt::debug_line(
            &OverlayOptions { no_overlay: true },
            None,
        ));
        // The forbid switch of `cargo xtask ci` comes before `--no-overlay`.
        assert!(
            debug.render().lines().any(|line| line
                == "overlay: none: The overlay is turned off by the --no-overlay option."
                || line == "overlay: none: The overlay is turned off for this run of Aurora."),
            "{}",
            debug.render()
        );
    }

    #[test]
    fn debug_info_names_the_release_when_baked() {
        let mut debug = info(Vec::new());
        debug.release = Some(BuildRelease {
            version: "2026.1113.412",
            channel: "nightly",
        });
        assert_eq!(
            debug.render().lines().next(),
            Some(format!("flaxative {VERSION} (git {GIT_SHA}), nightly 2026.1113.412").as_str())
        );
        assert_eq!(
            release_from(Some("2026.1113.412"), Some("stable")),
            Some(BuildRelease {
                version: "2026.1113.412",
                channel: "stable",
            })
        );
        // A version without a channel is a nightly build (the default every CI build has).
        assert_eq!(
            release_from(Some("2026.1113.412"), Some("")),
            Some(BuildRelease {
                version: "2026.1113.412",
                channel: "nightly",
            })
        );
    }

    /// The window title and `--version` name the release of a release build and the commit
    /// of a development build (#760).
    #[test]
    fn release_label_and_version_line() {
        let nightly = Some(BuildRelease {
            version: "2026.1116.343",
            channel: "nightly",
        });
        assert_eq!(release_label(nightly, "5817ae6c0d1e"), "2026.1116.343");
        assert_eq!(release_label(None, "5817ae6c0d1e"), "dev 5817ae6c0d1e");
        assert_eq!(release_label(None, "unknown"), "dev");
        assert_eq!(release_label(None, ""), "dev");
        assert_eq!(
            version_line(nightly, "0.1.0", "5817ae6c0d1e"),
            "2026.1116.343 (nightly, 0.1.0, git 5817ae6c0d1e)"
        );
        assert_eq!(
            version_line(None, "0.1.0", "5817ae6c0d1e"),
            "dev (0.1.0, git 5817ae6c0d1e)"
        );
        // Test builds are development builds.
        assert_eq!(
            this_version_line(),
            format!("dev ({VERSION}, git {GIT_SHA})")
        );
    }

    #[test]
    fn dev_build_has_no_release() {
        assert_eq!(release_from(None, None), None);
        assert_eq!(release_from(Some(""), Some("nightly")), None);
        assert_eq!(release_from(None, Some("nightly")), None);
        // Test builds are development builds: nothing sets FLUXER_RELEASE_VERSION for them.
        assert_eq!(RELEASE, None);
        assert_eq!(
            info(Vec::new()).render().lines().next(),
            Some(format!("flaxative {VERSION} (git {GIT_SHA})").as_str())
        );
    }

    #[test]
    fn report_names_version_commit_os_gpu_backend_and_paths() {
        let text = info(vec![
            Adapter {
                name: "Radeon RX 7800".to_owned(),
                backend: "Vulkan".to_owned(),
                device_type: "DiscreteGpu".to_owned(),
                driver: "radv Mesa 25".to_owned(),
            },
            Adapter {
                name: "llvmpipe".to_owned(),
                backend: "Gl".to_owned(),
                device_type: "Cpu".to_owned(),
                driver: String::new(),
            },
        ])
        .render();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], format!("flaxative {VERSION} (git {GIT_SHA})"));
        assert_eq!(lines[1], "os: linux x86_64 (Test OS 1)");
        assert_eq!(
            lines[2],
            "gpu: Radeon RX 7800 (backend Vulkan, DiscreteGpu, driver radv Mesa 25)"
        );
        assert_eq!(lines[3], "gpu (other): llvmpipe (backend Gl, Cpu)");
        for (label, dir) in [
            ("settings", "config"),
            ("config dir", "config"),
            ("data dir", "data"),
            ("cache", "cache"),
            ("log dir", "logs"),
        ] {
            assert!(
                lines
                    .iter()
                    .any(|line| line.starts_with(&format!("{label}: ")) && line.contains(dir)),
                "{label} in:\n{text}"
            );
        }
    }

    #[test]
    fn report_lists_capture_backends_and_codecs() {
        let mut debug = info(Vec::new());
        debug.media = Some(MediaInfo::new(
            CaptureInfo {
                screen: "desktop (libwebrtc, X11)".to_owned(),
                audio: "unavailable: no PipeWire".to_owned(),
                in_app_picker: true,
                window_audio: false,
                device: "V4L2".to_owned(),
            },
            vec![
                CodecCap {
                    codec: VideoCodec::H264,
                    hardware: true,
                },
                CodecCap {
                    codec: VideoCodec::Vp9,
                    hardware: false,
                },
            ],
            Vec::new(),
        ));
        let text = debug.render();
        for line in [
            "screen capture: desktop (libwebrtc, X11)",
            "stream audio: unavailable: no PipeWire",
            "in-app picker: yes; window audio: no",
            "share device: V4L2",
            "line input: closed",
            "encode: H264, VP9",
            "hardware encoders: H264",
            "decode: none",
        ] {
            assert!(text.lines().any(|l| l == line), "{line} in:\n{text}");
        }
    }

    /// #857: the GPUs, which one drives the display, and the order of their encoders.
    #[test]
    fn report_lists_the_encoder_gpus_and_their_order() {
        use flaxative_core::voice::GpuKind;
        let mut debug = info(Vec::new());
        let gpu = |id: &str, name: &str, kind, display, encoder: &str| EncoderGpu {
            id: id.to_owned(),
            name: name.to_owned(),
            kind,
            display,
            encoder: Some(encoder.to_owned()),
        };
        debug.media = Some(
            MediaInfo::new(
                CaptureInfo {
                    screen: "desktop".to_owned(),
                    audio: "pipewire".to_owned(),
                    in_app_picker: false,
                    window_audio: false,
                    device: "V4L2".to_owned(),
                },
                Vec::new(),
                Vec::new(),
            )
            .with_gpus(vec![
                gpu(
                    "1002:13c0@0000:13:00.0",
                    "AMD iGPU",
                    GpuKind::Integrated,
                    false,
                    "vaapi",
                ),
                gpu(
                    "10de:2b85@0000:01:00.0",
                    "RTX",
                    GpuKind::Discrete,
                    true,
                    "nvenc",
                ),
            ]),
        );
        let text = debug.render();
        for line in [
            "encoder gpu: AMD iGPU [1002:13c0@0000:13:00.0] integrated, encoder vaapi",
            "encoder gpu: RTX [10de:2b85@0000:01:00.0] discrete, display, encoder nvenc",
            "encoder order: nvenc (RTX) > vaapi (AMD iGPU) > software",
        ] {
            assert!(text.lines().any(|l| l == line), "{line} in:\n{text}");
        }
    }

    /// #229: the Windows GPUs (DXGI adapters, MediaFoundation transforms) are listed the
    /// same way: a hybrid laptop whose panel is on the Intel iGPU.
    #[test]
    fn report_lists_windows_encoder_gpus_the_same_way() {
        use flaxative_core::voice::GpuKind;
        let mut debug = info(Vec::new());
        let gpu = |id: &str, name: &str, kind, display| EncoderGpu {
            id: id.to_owned(),
            name: name.to_owned(),
            kind,
            display,
            encoder: Some("mft".to_owned()),
        };
        debug.media = Some(
            MediaInfo::new(
                CaptureInfo {
                    screen: "desktop".to_owned(),
                    audio: "wasapi".to_owned(),
                    in_app_picker: true,
                    window_audio: false,
                    device: "V4L2".to_owned(),
                },
                Vec::new(),
                Vec::new(),
            )
            .with_gpus(vec![
                gpu(
                    "10de:25a2@dxgi0",
                    "NVIDIA GeForce RTX 3050 Laptop GPU",
                    GpuKind::Discrete,
                    false,
                ),
                gpu(
                    "8086:a7a0@dxgi0",
                    "Intel(R) Iris(R) Xe Graphics",
                    GpuKind::Integrated,
                    true,
                ),
            ]),
        );
        let text = debug.render();
        for line in [
            "encoder gpu: Intel(R) Iris(R) Xe Graphics [8086:a7a0@dxgi0] integrated, display, encoder mft",
            "encoder order: mft (Intel(R) Iris(R) Xe Graphics) > mft (NVIDIA GeForce RTX 3050 \
             Laptop GPU) > software",
        ] {
            assert!(text.lines().any(|l| l == line), "{line} in:\n{text}");
        }
    }

    #[test]
    fn report_says_so_when_there_is_no_gpu() {
        assert!(info(Vec::new()).render().contains("gpu: no adapter found"));
    }

    #[test]
    fn git_sha_is_baked_in() {
        assert!(!GIT_SHA.is_empty());
        assert!(!GIT_SHA.contains(char::is_whitespace));
    }

    #[test]
    fn pretty_name_is_unquoted() {
        let os_release = "NAME=\"Ubuntu\"\nPRETTY_NAME=\"Ubuntu 22.04.5 LTS\"\nID=ubuntu\n";
        assert_eq!(
            pretty_name(os_release).as_deref(),
            Some("Ubuntu 22.04.5 LTS")
        );
        assert_eq!(pretty_name("NAME=x\n"), None);
        assert_eq!(pretty_name("PRETTY_NAME=\"\"\n"), None);
    }

    #[test]
    fn debug_info_first_line_names_flaxative() {
        let mut debug = info(Vec::new());
        debug.paths = Paths::new(flaxative_platform::APP_NAME);
        let text = debug.render();
        assert_eq!(
            text.lines().next(),
            Some(format!("flaxative {VERSION} (git {GIT_SHA})").as_str())
        );
        for key in ["config dir: ", "data dir: ", "cache: ", "log dir: "] {
            let line = text
                .lines()
                .find(|line| line.starts_with(key))
                .unwrap_or_else(|| panic!("{key}"));
            assert!(line.contains("flaxative"), "{line}");
            assert!(!line.contains("fluxer-native"), "{line}");
        }
    }

    #[test]
    fn report_names_the_shortcut_back_end() {
        let mut env = Env::linux(SessionType::Wayland, Desktop::Kde { major: 6 });
        env.keyboard_readable = true;
        let mut debug = info(Vec::new());
        debug.shortcuts = Some(ShortcutsInfo::from_env(env));
        let report = debug.render();
        assert!(
            report.contains("global shortcuts: GlobalShortcuts portal\n"),
            "{report}"
        );
        assert!(
            report.contains(
                "global shortcuts input: linux wayland, desktop kde 6, input hook auto, direct input no, keyboard readable yes\n"
            ),
            "{report}"
        );
        env.direct_input = true;
        assert_eq!(ShortcutsInfo::from_env(env).backend, BackendKind::Evdev);
        assert!(
            ShortcutsInfo::from_env(Env::windows())
                .render()
                .starts_with("global shortcuts: low-level hooks\n")
        );
    }

    /// `--debug-info` names the back end, never a binding (spec §12).
    #[test]
    fn debug_info_has_no_bindings() {
        use flaxative_core::shell::KeyCombo;

        let dir = tempfile::tempdir().expect("temp dir");
        let paths = Paths::under(dir.path());
        let mut stored = flaxative_core::LocalSettings::new(uuid::Uuid::nil(), "token".to_owned());
        stored.shell.input_hook = InputHookMode::Native;
        stored.keybinds.set(
            "voice_push_to_talk",
            vec![KeyCombo {
                code: Some("KeyZ".to_owned()),
                key: "z".to_owned(),
                ctrl: true,
                global: true,
                ..KeyCombo::default()
            }],
        );
        settings::save(&paths, &stored).expect("settings saved");
        let shortcuts = ShortcutsInfo::collect(&paths, InputHookMode::Auto);
        assert_eq!(shortcuts.env.input_hook, InputHookMode::Native);
        let mut debug = info(Vec::new());
        debug.shortcuts = Some(shortcuts);
        let report = debug.render();
        assert!(report.contains("global shortcuts: "), "{report}");
        assert!(report.contains("input hook native"), "{report}");
        for leak in [
            "KeyZ",
            "\"z\"",
            "Ctrl+Z",
            "voice_push_to_talk",
            "Push to talk",
        ] {
            assert!(!report.contains(leak), "{leak} in {report}");
        }
        // The command line wins over the stored mode. On Windows the hook mode does not
        // choose the back end (spec §8.3, step 1: Windows is always the low-level hooks).
        let off = ShortcutsInfo::collect(&paths, InputHookMode::Off);
        assert_eq!(off.env.input_hook, InputHookMode::Off);
        let expected = if cfg!(windows) {
            BackendKind::HookWindows
        } else {
            BackendKind::None
        };
        assert_eq!(off.backend, expected);
    }
}

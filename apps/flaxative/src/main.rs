//! Flaxative, the desktop client.
//!
//! On Windows, recognise only Velopack's inert installer callback arguments before startup.
//! Do not enter its package-scanning startup hook while managed updates are disabled.
//! Then it reads the configuration and takes the single instance of
//! its data directory, or hands this launch's message (show the window, a link, a task) to the
//! client already running and exits (Desktop shell spec §7.2). Then it moves the folders of the client's old name (once), sets up logging and the panic hook, starts the effect runtime
//! on a tokio runtime of its own and runs the iced application (`flaxative_ui::run`) on the
//! main thread. The window shows what the runtime publishes and feeds it what the user
//! does; closing the window, Ctrl-C, or the runtime stopping ends the process, after the
//! gateway session is closed and pending writes have landed.
//!
//! On Windows a release build is a GUI program, so no console window opens with it (#657).
//! Its command-line output (usage, `--help`, `--version`, `--debug-info`, startup errors)
//! goes to the console it was started from (`output_to_terminal`), or wherever stdout and
//! stderr are redirected. Debug builds stay console programs.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::process::ExitCode;
use std::sync::Arc;

use flaxative::desktop_rt::{SystemLinkOpener, window_clipboard, window_commands};
use flaxative::overlay_rt::{FrameRenderer, RendererFactory};
use flaxative::shell_rt::{InstanceStart, ShellPlatform, start_instance, window_host};
use flaxative::shortcuts_rt::ShortcutsPlatform;
use flaxative::sound_edit_rt::AppSoundFiles;
use flaxative::wallpaper_rt::WallpaperRuntime;
use flaxative::{Config, ConfigError, Desktop, Runtime, debug_info, logging};
use flaxative_core::shell::{ShellAction, TrayAction};
use flaxative_core::{ClientEvent, CoreEvent, UserAction};
use flaxative_platform::media_source::MediaHttp;
use flaxative_platform::{
    APP_NAME, ArboardClipboard, DEFAULT_MAX_MEM_BYTES, ImageCache, LEGACY_APP_NAME, Migration,
    Paths, RfdDialogs,
};
use tokio::sync::oneshot;

/// The hardware encoders' self-test verdicts, in the cache directory (#888).
const HARDWARE_ENCODER_CACHE: &str = "hardware-encoders.txt";

fn main() -> ExitCode {
    // `--time-startup` counts from here (#96): the closest the process gets to its start.
    let process_start = std::time::Instant::now();
    // A hardware encoder's self-test in a child process of the client (#888): before anything
    // else, so that a crashing driver takes only this process down.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = flaxative_voice::hwenc::child_main(&args) {
        return ExitCode::from(u8::try_from(code).unwrap_or(1));
    }
    // No registered lifecycle callback: acknowledge only the pinned fast-hook protocol.
    // Normal launches and diagnostics must never enter SDK package cleanup.
    if flaxative_platform::update::velopack::startup_hook(&args) {
        return ExitCode::SUCCESS;
    }

    let config = match Config::from_env() {
        Ok(config) => config,
        // Prints usage, `--help` or `--version` and exits with clap's status.
        Err(ConfigError::Usage(error)) => {
            output_to_terminal();
            error.exit()
        }
        Err(error) => {
            output_to_terminal();
            eprintln!("flaxative: {error}");
            return ExitCode::from(2);
        }
    };
    let paths = Paths::new(APP_NAME);
    // Where the hardware encoders' self-test verdicts are kept (#888): cheap, nothing is read.
    flaxative_voice::hwenc::configure(
        paths.cache_dir.join(HARDWARE_ENCODER_CACHE),
        debug_info::this_version_line(),
    );
    // Each hardware encoder self-test runs in a child process of this executable (#888).
    if let Ok(exe) = std::env::current_exe() {
        flaxative_voice::hwenc::isolate::isolate_self_tests_in(exe);
    }
    // Not for these two: they print and exit, next to a running client. With
    // `--time-startup` the client starts after the report and quits after its first frame
    // (#96).
    if config.debug_info {
        output_to_terminal();
        print!(
            "{}",
            debug_info::ReportSource::new(&paths, &config).report()
        );
        if !config.time_startup {
            return ExitCode::SUCCESS;
        }
    }
    // The hardware encoder check (#888): no window, no settings, no camera or screen.
    if config.check_hardware_encoder {
        output_to_terminal();
        flaxative_voice::hwenc::install_crash_reporter();
        let report = flaxative_voice::hwenc::check_report(debug_info::this_version_line());
        print!("{}", report.render());
        return ExitCode::SUCCESS;
    }
    // The packaging check (#868): no window, no settings, no sound device.
    if config.check_noise_suppression {
        output_to_terminal();
        return match flaxative::check_noise_suppression() {
            Ok(report) => {
                println!("{report}");
                ExitCode::SUCCESS
            }
            Err(report) => {
                eprintln!("{report}");
                ExitCode::FAILURE
            }
        };
    }

    // Before anything opens a file in either place: the instance's lock (without
    // `XDG_RUNTIME_DIR` it lives in the data directory), logging, the settings, the cache. The
    // fixture server runs in a scratch directory and leaves real folders alone. The Preview
    // build (feature `preview`) never moves them: the old name's folders are the daily build's.
    let migration = (config.devserver.is_none() && !cfg!(feature = "preview"))
        .then(|| flaxative_platform::paths::migrate_legacy(&Paths::new(LEGACY_APP_NAME), &paths));

    let fresh_theme_profile = config.devserver.is_none()
        && migration.as_ref().is_none_or(|migration| migration.is_empty())
        && matches!(paths.config_dir.try_exists(), Ok(false))
        && matches!(paths.data_dir.try_exists(), Ok(false));

    // The fixture server's images go to a scratch directory, so `--devserver` leaves the real
    // cache alone; its single instance is scoped to it, so it never meets a real session.
    let scratch = config
        .devserver
        .is_some()
        .then(|| std::env::temp_dir().join(format!("flaxative-devserver-{}", std::process::id())));
    // One client per data directory, before logging, the settings or the runtime (spec
    // §7.2): a second launch hands its message over and exits.
    let scope = scratch.clone().unwrap_or_else(|| paths.data_dir.clone());
    let appimage = std::env::current_exe().ok().and_then(|exe| {
        flaxative_platform::update::running_appimage(&flaxative_platform::update::ProcessEnv, &exe)
    });
    let instance = match start_instance(
        &config,
        &scope,
        &flaxative_platform::single_instance::runtime_dir_for(&scope),
        std::env::var("XDG_ACTIVATION_TOKEN").ok(),
        appimage.as_deref(),
    ) {
        InstanceStart::Primary(listener) => Ok(listener),
        // The client this launch waited for installed an update: the new version starts in
        // its place (#1558).
        InstanceStart::Replaced { path } => {
            return match flaxative::shell_rt::start_replaced(&path) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    output_to_terminal();
                    eprintln!("flaxative: cannot start the updated copy: {}", error.kind());
                    ExitCode::FAILURE
                }
            };
        }
        InstanceStart::Handed | InstanceStart::Refused => return ExitCode::SUCCESS,
        InstanceStart::StillRunning => {
            output_to_terminal();
            eprintln!("flaxative: another copy is running and does not answer");
            return ExitCode::FAILURE;
        }
        InstanceStart::Unavailable(error) => Err(error),
    };

    let _log = logging::init(config.log_filter.as_deref(), &paths.log_dir);
    logging::install_panic_hook(&paths.log_dir);
    tracing::info!(
        version = debug_info::VERSION,
        git = debug_info::GIT_SHA,
        "flaxative starting"
    );
    // Which FFmpeg video playback reaches, logged once (#1577); off the start-up path.
    let _ = std::thread::Builder::new()
        .name("ffmpeg-check".into())
        .spawn(|| match flaxative_media_playback::ffmpeg_check() {
            Ok(()) => {
                let info = flaxative_media_playback::ffmpeg_info();
                tracing::info!(
                    avcodec = info.avcodec,
                    avformat = info.avformat,
                    avutil = info.avutil,
                    "ffmpeg check: ok (the bundled FFmpeg, every playback decoder)"
                );
            }
            Err(problem) => tracing::warn!(problem, "ffmpeg check: failed"),
        });
    if let Some(migration) = &migration {
        log_migration(migration);
    }
    // The one-way move to the per-account layout (multi-instance spec §10.4), before the
    // runtime reads anything; logged by account key only. The fixture server leaves the real
    // files alone.
    if config.devserver.is_none() {
        let _ = flaxative::storage_rt::upgrade(&paths);
        #[cfg(windows)]
        flaxative_ui::widgets::message_row::set_clock_reader(regional_clock);
    }
    let instance = match instance {
        Ok(listener) => Some(listener),
        Err(error) => {
            tracing::warn!(kind = %error.kind(), %error, "no single-instance channel; a second launch will start a second client");
            None
        }
    };
    #[cfg(windows)]
    set_app_user_model_id();
    // Without a display iced's event loop panics (#98): say so and exit 1 before the
    // runtime connects anything.
    if let Some(reason) = flaxative_platform::display_check::no_display() {
        output_to_terminal();
        tracing::error!(%reason, "no display to open the window on");
        eprintln!("flaxative: {reason}");
        return ExitCode::FAILURE;
    }

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            output_to_terminal();
            tracing::error!(%error, "cannot start the async runtime");
            return ExitCode::FAILURE;
        }
    };

    // The effect runtime's tasks live on `runtime`; the window gets the two channel ends.
    // Avatars, icons and banners: memory, then `<cache_dir>/images`, then the network. The
    // fixture server's images go to a scratch directory, so `--devserver` leaves the real
    // cache alone.
    let image_dir = scratch.clone().unwrap_or_else(|| paths.cache_dir.clone());
    // The user's own CSS theme; the fixture server's is a scratch one too.
    let themes_dir = scratch
        .as_ref()
        .map_or_else(|| paths.themes_dir(), |scratch| scratch.join("themes"));
    let no_custom_theme = config.no_custom_theme;
    // Text the runtime copies goes to the window, which writes it with iced's clipboard.
    let (copy_text, copied) = window_clipboard();
    // A notification click raises the window: the runtime asks, the window does it.
    let (raise, raised) = window_commands();
    // The window's handles reach the runtime, which puts the badge on it.
    let (host, host_events) = window_host();
    let launch = config.launch();
    let (config_time_startup, config_debug_info) = (config.time_startup, config.debug_info);
    let (events, applied, handle, appearance, files, dialogs, clipboard, images, local_files) = {
        let _context = runtime.enter();
        // The system's open and save dialogs; picked files are described on the blocking pool.
        let dialogs: Arc<dyn flaxative_ui::files::Dialogs> = Arc::new(RfdDialogs::new());
        // Clipboard images, on a thread that owns the clipboard for the life of the client.
        let clipboard: Arc<dyn flaxative_ui::files::ClipboardImages> =
            Arc::new(ArboardClipboard::new());
        // Text chat's file dialogs and clipboard writes are carried out by the runtime too.
        let desktop = Desktop::new()
            .with_dialogs(Arc::clone(&dialogs))
            .with_clipboard_images(Arc::clone(&clipboard))
            .with_text_clipboard(Arc::new(copy_text))
            .with_window(Arc::new(raise))
            .with_link_opener(Arc::new(SystemLinkOpener))
            // "Copy voice diagnostics" (#1226): what `--debug-info` prints, exactly.
            .with_diagnostics({
                let source = debug_info::ReportSource::new(&paths, &config);
                Arc::new(move || source.report())
            });
        // Where an attachment goes when no save dialog can be shown (#1211).
        let desktop = match flaxative_platform::paths::downloads_dir() {
            Some(dir) => desktop.with_downloads_dir(dir),
            None => desktop,
        };
        // The window names dropped files and pasted images with the same services.
        let local_files: Arc<dyn flaxative_ui::files::LocalFiles> = Arc::new(desktop.clone());
        // One HTTP client for images and video playback: one connection pool to the media host.
        let media_http = MediaHttp::new();
        // Created inside the runtime: its loads run there, whichever executor polls them. The
        // runtime loads notification icons with it too.
        // The application's one cache keeps the name fonts' crash sentinel (hostile-server
        // review, finding 2) next to its images: per data directory, as the single instance is.
        let images: Arc<dyn flaxative_ui::images::ImageLoader> = Arc::new(
            ImageCache::with_http(image_dir, DEFAULT_MAX_MEM_BYTES, &media_http)
                .with_font_sentinel(),
        );
        // With `--devserver`, no tray, autostart, desktop entry or shortcut grab: the fixture
        // run leaves the session it runs in alone.
        let shell = ShellPlatform::for_config(&config);
        // The desktop's colour scheme and reduced motion (#1201, #1227); the fake with
        // `--devserver`.
        let appearance = flaxative_platform::appearance::AppearanceReader::start(
            flaxative::appearance_rt::source_for(&config),
        );
        let shortcuts = ShortcutsPlatform::for_config(&config);
        let mut runtime = Runtime::new(config, paths.clone())
            .with_shell(shell)
            .with_shortcuts(shortcuts)
            .with_window_host(host_events);
        if let Some(listener) = instance {
            runtime = runtime.with_instance(listener);
        }
        let (events, applied, handle) = runtime
            .with_notifier(flaxative_platform::system_notifier)
            .with_keep_awake(flaxative_platform::keep_awake::system())
            .with_desktop(desktop)
            .with_media_http(media_http.clone())
            .with_images(Arc::clone(&images))
            .with_overlay(overlay_renderer(), None)
            .with_games(None)
            .start();
        // Reads, outlines and trims the sound files picked in the soundboard and entrance
        // dialogs on this runtime's blocking pool.
        let files: Arc<dyn flaxative_ui::files::SoundFileReader> = Arc::new(
            if scratch.is_some() {
                AppSoundFiles::new()
            } else {
                AppSoundFiles::with_paths(paths.clone())
            },
        );
        (
            events,
            applied,
            handle,
            appearance,
            files,
            dialogs,
            clipboard,
            images,
            local_files,
        )
    };
    drop(applied);
    // The window draws the whole client and sends everything on the client's one event queue,
    // so the runtime reduces what it sends in order (multi-instance plan Task 19).
    let snapshots = handle.client_snapshots();
    let client_events = handle.client_events();
    // The frames the runtime publishes (watched screen shares, previews, the local capture,
    // capture thumbnails, video playback), read by the views when they draw.
    let frames = handle.frame_bus();
    // The first window opens where the settings say (or not at all, started minimised): wait
    // for them, briefly.
    let loaded = runtime.block_on(settings_loaded(handle.snapshots()));
    if config_time_startup {
        output_to_terminal();
        let line = if loaded {
            debug_info::startup_line("settings loaded", process_start.elapsed())
        } else {
            "startup: settings not loaded yet; the window opens with the defaults".to_owned()
        };
        tracing::info!("{line}");
        println!("{line}");
    }
    let (window_closed, on_window_closed) = oneshot::channel();
    let supervisor = runtime.spawn(flaxative::runtime::supervise(
        handle,
        events.clone(),
        on_window_closed,
    ));

    // Blocks the main thread until the store asks to quit (a close request without a tray)
    // or the runtime has stopped.
    let wallpaper = WallpaperRuntime::new(frames.clone());
    let mut services = flaxative_ui::Services::new(files, frames);
    let (theme_files, theme_downloads) = {
        let _context = runtime.enter();
        (
            flaxative_platform::ThemeFiles::new(themes_dir),
            flaxative_platform::ThemeDownloads::new(fluxer_api::USER_AGENT),
        )
    };
    services.custom_theme = Some(flaxative_ui::user_theme::CustomTheme {
        // Read before the window opens, so that it opens in the theme.
        start: theme_files.start_with_default(no_custom_theme, fresh_theme_profile),
        store: Arc::new(theme_files.clone()),
        downloads: Some(Arc::new(theme_downloads)),
        player: Some(Arc::new(wallpaper)),
    });
    runtime.spawn({
        let theme_files = theme_files.clone();
        async move {
            tokio::time::sleep(THEME_PROVEN).await;
            let _ = tokio::task::spawn_blocking(move || theme_files.works()).await;
        }
    });
    services.dialogs = Some(dialogs);
    // Kept to clear the sentinel once the window has closed.
    let fonts_sentinel = Arc::clone(&images);
    // The Windows session's end (sign-out, restart, shutdown) ends the process without closing
    // the window; it is not a crash either (cosmetics re-check, finding 3).
    flaxative_platform::session_end::watch({
        let images = Arc::clone(&images);
        let theme_files = theme_files.clone();
        move || {
            images.end_run_cleanly();
            theme_files.works();
        }
    });
    services.images = Some(images);
    services.clipboard = Some(clipboard);
    services.local_files = Some(local_files);
    services.copied = Some(copied);
    services.window_commands = Some(raised);
    services.window_host = Some(Arc::new(host));
    services.launch = launch;
    services.version = debug_info::release_label(debug_info::RELEASE, debug_info::GIT_SHA);
    services.version_line = debug_info::this_first_line();
    // `--time-startup` (#96): the first frame's time; with `--debug-info`, then quit.
    if config_time_startup {
        let quit = config_debug_info.then(|| client_events.clone());
        services.first_frame = Some(Box::new(move || {
            let line = debug_info::startup_line("first frame", process_start.elapsed());
            tracing::info!("{line}");
            println!("{line}");
            if let Some(events) = quit {
                let quit = CoreEvent::User(UserAction::Shell(ShellAction::Tray(TrayAction::Quit)));
                let _ = events.try_send(ClientEvent::Machine(quit));
            }
        }));
    }
    // Rounded corners under the client's title bar where the desktop shows a transparent
    // window's alpha (#1500); `FLUXER_SQUARE_WINDOW` forces square ones.
    let corners = flaxative_platform::window_corners::round_corners();
    tracing::info!(?corners, "window corners");
    services.round_corners = corners.rounded();
    // Its first reads are done by now as a rule (they take milliseconds); never wait long.
    let _ = appearance.wait_read(std::time::Duration::from_millis(500));
    flaxative::appearance_rt::hand_to(&appearance, &mut services);
    let window = flaxative_ui::run(snapshots, client_events, services);
    let mut quit_timing = flaxative::runtime::QuitTiming::after_window();
    appearance.stop();
    quit_timing.phase("appearance_reader");
    flaxative::runtime::end_name_fonts_run(fonts_sentinel.as_ref(), window.is_ok());
    if window.is_ok() {
        theme_files.works();
    }
    if let Err(error) = &window {
        output_to_terminal();
        tracing::error!(%error, "cannot run the user interface");
    }
    quit_timing.phase("font_and_theme_sentinels");
    // An error means the supervisor is already shutting down (Ctrl-C).
    let _ = window_closed.send(());
    if let Some(scratch) = &scratch {
        let _ = std::fs::remove_dir_all(scratch);
    }

    quit_timing.phase("window_signal_and_scratch");
    let supervised = runtime.block_on(supervisor);
    quit_timing.phase("supervisor_join");
    // Every write and the install are done by now (the supervisor waited for the runtime
    // task); a blocking task still running (a Velopack download) must not keep the process.
    flaxative::runtime::shut_down_runtime(runtime, flaxative::runtime::RUNTIME_SHUTDOWN_LIMIT);
    quit_timing.phase("tokio_shutdown");
    // A quit right after the start: the voice room's thread may still be loading the GPU
    // drivers (#1367), or a video player's thread still closing its hardware decoder (#1389),
    // and exiting under either crashes. The room and the players wait for their threads when
    // they go; this covers a runtime whose shutdown gave up before they went, and a player
    // thread left blocked on the network. Bounded well below the room's own wait: a hung
    // driver is left behind rather than holding an update install.
    flaxative::runtime::wait_for_gpu_threads(flaxative::runtime::EXIT_WARM_UP_WAIT);
    quit_timing.phase("gpu_threads");
    quit_timing.ready_to_exit();
    match supervised {
        Ok(clean) if clean && window.is_ok() => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err(error) => {
            tracing::error!(%error, "the shutdown task failed");
            ExitCode::FAILURE
        }
    }
}

/// How long the client has to run with the custom theme before a crash is no longer taken for
/// the theme's fault.
const THEME_PROVEN: std::time::Duration = std::time::Duration::from_secs(20);

/// How long the window waits for the settings before it opens.
const SETTINGS_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Waits until the store has its settings (and the displays, which come before them), at
/// most [`SETTINGS_WAIT`], or until the runtime stopped.
/// Whether they are loaded.
async fn settings_loaded(
    mut snapshots: tokio::sync::watch::Receiver<flaxative::AppSnapshot>,
) -> bool {
    let loaded = snapshots.wait_for(|app| app.machine.settings.is_some());
    match tokio::time::timeout(SETTINGS_WAIT, loaded).await {
        Ok(loaded) => loaded.is_ok(),
        Err(_) => {
            tracing::warn!("the settings are slow to load; opening the window with the defaults");
            false
        }
    }
}

/// Says once what the move of the old folders did: paths only, never what they hold.
/// The in-game overlay's renderer: iced's software renderer, made on the overlay's thread
/// (`flaxative_ui::overlay::Renderer`).
fn overlay_renderer() -> RendererFactory {
    struct Software(flaxative_ui::overlay::Renderer);

    impl FrameRenderer for Software {
        fn render(
            &mut self,
            frame: &flaxative_core::overlay::OverlayFrame,
            avatars: &flaxative_ui::overlay::Avatars,
            scale: f32,
            opaque: bool,
        ) -> flaxative_ui::overlay::OverlayBitmap {
            self.0.render(frame, avatars, scale, opaque)
        }
    }

    Arc::new(|| {
        Box::new(Software(flaxative_ui::overlay::Renderer::new())) as Box<dyn FrameRenderer>
    })
}

fn log_migration(migration: &Migration) {
    for (from, to) in &migration.moved {
        tracing::info!(
            from = %from.display(),
            to = %to.display(),
            "moved a folder of the client's old name"
        );
    }
    for old in &migration.kept_both {
        tracing::warn!(
            old = %old.display(),
            "left a folder of the client's old name alone: the new one exists already"
        );
    }
    for (link, to) in &migration.linked {
        tracing::info!(
            link = %link.display(),
            to = %to.display(),
            "left a link to the new config folder for companion apps"
        );
    }
    for (old, error) in &migration.unlinked {
        tracing::warn!(
            old = %old.display(),
            %error,
            "cannot leave a link to the new config folder; companion apps reading the old one will not find it"
        );
    }
    for (old, error) in &migration.failed {
        tracing::warn!(
            old = %old.display(),
            %error,
            "cannot move a folder of the client's old name; trying again at the next start"
        );
    }
}

/// Lets what the client is about to write to stdout and stderr reach the terminal it was
/// started from. A Windows release build is a GUI program, which Windows starts without a
/// console: unless the parent passed it handles, its standard handles are null and the
/// output would be lost. Then it attaches to the parent's console
/// (`AttachConsole(ATTACH_PARENT_PROCESS)`), which gives it console handles for stdout and
/// stderr; handles the parent passed (`STARTF_USESTDHANDLES`: `> file`, a pipe,
/// `Command::output`, the release workflow's smoke test) are kept, and with both in place it
/// does not attach at all. Started from Explorer or a shortcut there is no parent console,
/// and this does nothing; so does a debug build, a console program with a console of its
/// own. Off Windows it does nothing.
///
/// Called only on the way out (command-line output, a startup error), never while the
/// window runs: an attached process gets the terminal's Ctrl-C and closes with it.
fn output_to_terminal() {
    #[cfg(windows)]
    {
        use windows::Win32::System::Console::{
            ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
        };
        // SAFETY: neither call takes a pointer; `GetStdHandle` answers an error for a null
        // or invalid handle.
        unsafe {
            if GetStdHandle(STD_OUTPUT_HANDLE).is_err() || GetStdHandle(STD_ERROR_HANDLE).is_err() {
                // Fails when there is no parent console; then there is nowhere to write.
                let _ = AttachConsole(ATTACH_PARENT_PROCESS);
            }
        }
    }
}

/// Files the process under the client's AppUserModelID (taskbar grouping, pinning), before
/// the window opens.
#[cfg(windows)]
fn set_app_user_model_id() {
    let id = windows::core::HSTRING::from(flaxative_platform::WINDOWS_APP_USER_MODEL_ID);
    // SAFETY: the call only reads the string, which outlives it.
    if let Err(error) =
        unsafe { windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(&id) }
    {
        tracing::warn!(%error, "cannot set the AppUserModelID");
    }
}

/// Windows' preferred hour cycle for the requested locale, including
/// device overrides when there is no account regional format.
#[cfg(windows)]
fn regional_clock(locale: Option<&str>) -> Option<flaxative_core::time::format::Clock> {
    use flaxative_core::time::format::Clock;
    use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_ITIME};
    use windows::core::{HSTRING, PCWSTR};
    let name = locale
        .filter(|name| name.len() <= 85 && !name.contains('\0'))
        .map(HSTRING::from);
    let locale = name.as_ref().map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr()));
    let mut digits = [0u16; 2];
    // SAFETY: null asks for the user's locale. Otherwise the terminated
    // HSTRING lives through the call. The binding passes the slice length.
    if unsafe { GetLocaleInfoEx(locale, LOCALE_ITIME, Some(&mut digits)) } != 2 {
        return None;
    }
    match digits[0] {
        48 => Some(Clock::TwelveHour),
        49 => Some(Clock::TwentyFourHour),
        _ => None,
    }
}

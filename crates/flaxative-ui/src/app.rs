//! The iced application: [`run`] starts it, [`view`] draws a snapshot of the store.
//!
//! The shell owns no application state. It holds the latest snapshot of the client the
//! runtime published ([`ClientSnapshot`]: the machine and every account) and the view-local
//! state ([`Local`]: what is typed into a form and not yet submitted). It shows one account,
//! the one [`ClientSnapshot::shown`] names; the view-local state of the others is kept aside
//! by account ([`AccountUi`], multi-instance plan Task 19). What the user does becomes
//! `ClientEvent::Account(shown, CoreEvent::User(..))` in the runtime's one client event queue
//! (`ClientEvent::Client` for what is done to the accounts themselves), so everything the
//! window sends is reduced in the order it was sent; the runtime answers with the next
//! snapshot. Putting an event into that queue and reading the snapshot channel are the only
//! things this module does besides drawing: no I/O.
//!
//! It also notes when the user last touched the client ([`last_input`]): any keyboard,
//! mouse-button, wheel or pointer-move event in any of its windows. The runtime reads it for
//! the idle time where the system has none to give (Daily use spec §17 Q4).

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use flaxative_core::settings::local::AppFontKind;
use flaxative_core::shell::window::{Launch, opens_at_start, start_placement};
use flaxative_core::shell::{ShellAction, WindowPlacement};
use flaxative_core::theme_css::Part;
use flaxative_core::{
    AccountKey, App, Auth, ClientAction, ClientEvent, ClientSnapshot, CoreEvent, IdentifyStep,
    UserAction, WindowCommand, WindowSettings,
};
use fluxer_proto::Timestamp;
use iced::futures::Stream;
use iced::keyboard::{self, key};
use iced::theme::Mode;
use iced::widget::{container, operation};
use iced::{Size, Subscription, Task, window};
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{mpsc, watch};

use flaxative_video::FrameBus;

use crate::Element;
use crate::account_ui::AccountUi;
use crate::files::{ClipboardImages, Dialogs, FileError, LocalFiles, SoundFileReader};
use crate::images::{ImageLoader, Images};
use crate::keybinds;
use crate::message::{UiMessage, WindowEvent};
use crate::screens::main::rail_model::{RailModel, rail_model};
use crate::screens::{
    entity_settings, login, main, settings, startup, status_notice, storage_notice,
};
use crate::shell::{Host, Lifecycle, LifecycleEvent, WindowHost, WindowOp, WindowSystem, announce};
use crate::theme::fonts::{self, FONT_SANS};
use crate::theme::{Theme, set_main_window_theme, set_view_theme};
use crate::user_theme::{CustomTheme, Surroundings, UserTheme};
use crate::widgets::title_bar::{self, Chrome};
use crate::widgets::video_player::{self, Players};
use crate::widgets::{composer, wallpaper};

/// The shared product display name for this build.
pub use flaxative_core::APP_DISPLAY_NAME as TITLE;
/// Between what is open and the product in the window title.
const TITLE_SEPARATOR: &str = " \u{2014} ";
/// The application id the window carries on Linux: the Wayland `app_id` and the X11
/// `WM_CLASS`, which the desktop file (`flaxative.desktop`, `StartupWMClass=flaxative`) and
/// its icon match. `flaxative_platform::APP_ID` is the same (a test there checks it).
#[cfg(not(feature = "preview"))]
pub const APP_ID: &str = "flaxative";
/// The Preview build's application id (`flaxative-preview.desktop`).
#[cfg(feature = "preview")]
pub const APP_ID: &str = "flaxative-preview";
/// The smallest window: the original's 800 x 600 (`MIN_WINDOW_WIDTH` / `MIN_WINDOW_HEIGHT`,
/// `DC/Constants.ts:43-44`; Charles's decision of 2026-12-03, #939). A restored size below it
/// is opened at it ([`placement_settings`]).
const MIN_WINDOW_SIZE: Size = Size::new(800.0, 600.0);

/// The moment [`last_input`] counts from: the first time anything asked.
fn input_origin() -> Instant {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    *ORIGIN.get_or_init(Instant::now)
}

/// The last input, in microseconds after [`input_origin`] plus one ([`input_stamp`]); 0 is
/// none yet.
static LAST_INPUT_MICROS: AtomicU64 = AtomicU64::new(0);

/// When the user last pressed or released a key or mouse button, turned the wheel, moved the
/// pointer or touched the screen in any window of the client; before any input, the moment
/// the window opened (or this was first asked). Process-wide, as the windows are.
#[must_use]
pub fn last_input() -> Instant {
    stamp_instant(input_origin(), LAST_INPUT_MICROS.load(Ordering::Relaxed))
}

/// What [`LAST_INPUT_MICROS`] keeps for an input `elapsed` after [`input_origin`]: the
/// whole microseconds, rounded down so that it never reads back as later than it happened,
/// plus one, as 0 is "none yet". (Raising a first input's 0 µs to 1 µs instead put it up to a
/// microsecond in the future, #923.)
fn input_stamp(elapsed: Duration) -> u64 {
    u64::try_from(elapsed.as_micros())
        .unwrap_or(u64::MAX)
        .saturating_add(1)
}

/// The moment a [`LAST_INPUT_MICROS`] value stands for; the origin for 0.
fn stamp_instant(origin: Instant, stamp: u64) -> Instant {
    origin + Duration::from_micros(stamp.saturating_sub(1))
}

/// Notes `event` as the last input when it is one (see [`last_input`]); whether it was.
pub fn record_input(event: &iced::Event) -> bool {
    use iced::mouse;
    let input = matches!(
        event,
        iced::Event::Keyboard(
            keyboard::Event::KeyPressed { .. } | keyboard::Event::KeyReleased { .. }
        ) | iced::Event::Mouse(
            mouse::Event::ButtonPressed(_)
                | mouse::Event::ButtonReleased(_)
                | mouse::Event::WheelScrolled { .. }
                | mouse::Event::CursorMoved { .. }
        ) | iced::Event::Touch(_)
    );
    if input {
        mark_input();
    }
    input
}

/// Notes now as the last input.
fn mark_input() {
    // Never backwards.
    LAST_INPUT_MICROS.fetch_max(input_stamp(input_origin().elapsed()), Ordering::Relaxed);
}

/// View state that is not application state: it lives in the window, not in the store.
#[derive(Clone, Debug, Default)]
pub struct Local {
    /// What belongs to the account shown: kept aside per account while it is not
    /// ([`AccountUi`], multi-instance plan Task 19).
    pub account: AccountUi,
    /// Independent message-list view state for tabs currently participating in split view.
    pub split_messages: HashMap<u64, main::messages::State>,
    /// The location tab whose compact action menu is open.
    pub desktop_tab_menu: Option<(u64, iced::Point)>,
    /// The location-tab group whose compact action menu is open.
    pub desktop_tab_group_menu: Option<(u64, iced::Point)>,
    /// What is typed into the login screen.
    pub login: login::Form,
    /// The signed-out account whose "Remove this account" asks for a confirm over its login
    /// screen (review of #1455, finding 1).
    pub removing_account: Option<flaxative_core::AccountKey>,
    /// Picks the start-up screen's quote (`startup::pick`): random once per start, zero (the
    /// first quote) in tests.
    pub startup_quote: usize,
    /// How long the start-up screen has been up (zero when it is not): the shell keeps it,
    /// the connection-issues row shows from `startup::PROBLEMS_DELAY` on.
    pub startup_waited: Duration,
    /// The channel sidebar: whose voice devices are shown, and the connection details.
    pub sidebar: main::SidebarState,
    /// The call view: whether the voice channel's chat is shown under the compact call, the
    /// pinned stream, fullscreen, the picture-in-picture overlay's menu.
    pub call: main::call::State,
    /// The soundboard popout: open or not, the search, the sound menu, the upload dialog.
    pub soundboard: main::soundboard::State,
    /// The expression picker: open or not, its tab, size, searches and scroll.
    pub expressions: main::expressions::State,
    /// The pins and inbox popouts' sizes and a drag of their edges (#395).
    pub popouts: main::popout_resize::State,
    /// The voice participant menu, while it is open.
    pub participant_menu: Option<main::participant_menu::State>,
    /// The stream menu of a stream tile, while it is open.
    pub stream_menu: Option<main::stream_menu::State>,
    /// The hover card of a streaming participant in the sidebar, and its double click.
    pub stream_hover: main::stream_hover::State,
    /// The screen-share controls: the menu of the control bar's caret or the panel's
    /// button, while it is open.
    pub screenshare: main::screenshare::State,
    /// The camera controls: the camera menu while it is open, the camera toast last shown
    /// (Camera plan, Task 14).
    pub camera: main::call::camera_menu::State,
    /// Entity images: the loaded ones, what is hovered, the animation clock.
    pub media: main::media::State,
    /// Where the member list was last reported scrolled to (member cosmetics plan Task 24):
    /// its rows near there are the ones whose images are asked for. Window-wide, as the list's
    /// scrollable is (review of PR #1463, finding 1).
    pub member_list: main::member_list::State,
    /// The "Always trust" box of the external-link warning.
    pub links: main::modals::external_link::State,
    /// The settings screen: whether the encoder controls dialog is open.
    pub settings: settings::State,
    /// The stream spectators popout that is open (Daily use 38).
    pub spectators: main::call::spectators::State,
    /// Where the stream details panel is anchored (#1166).
    pub stream_details: main::call::stream_details::State,
    /// The quick switcher's hovered row and scroll offset (Daily use 35).
    pub switcher: main::quick_switcher::State,
    /// What is typed into the identity check's field, until it is sent (Server
    /// administration 33); its `Debug` shows no text.
    pub sudo: main::modals::sudo::State,
    /// The window's voice keys: the matcher over the bindings of Settings → Keybinds
    /// (Desktop shell Task 35).
    pub voice_keys: keybinds::VoiceKeys,
    /// The member name fonts loaded this run, machine-wide (member cosmetics plan Task 29):
    /// deduplicated by content across accounts, capped per run.
    pub fonts: crate::cosmetic_fonts::LoadedFonts,
}

/// What `apps/flaxative` hands the user interface besides the runtime's channels ([`run`]).
pub struct Services {
    /// Reads the sound files the user picks.
    pub files: Arc<dyn SoundFileReader>,
    /// The system's file dialogs; without them, "Browse…" does nothing.
    pub dialogs: Option<Arc<dyn Dialogs>>,
    /// Loads avatars, icons and banners; without it, they show their placeholders.
    pub images: Option<Arc<dyn ImageLoader>>,
    /// Reads and writes clipboard images.
    pub clipboard: Option<Arc<dyn ClipboardImages>>,
    /// Names dropped files and pasted images for the store; without it, drops and pasted
    /// images are ignored.
    pub local_files: Option<Arc<dyn LocalFiles>>,
    /// Every text the runtime asks to copy (`Effect::Clipboard`;
    /// `desktop_rt::window_clipboard`).
    pub copied: Option<mpsc::UnboundedReceiver<String>>,
    /// Every command the runtime sends the window (`Effect::Window`;
    /// `desktop_rt::window_commands`), carried out by the window lifecycle
    /// ([`crate::shell::Lifecycle::command`]).
    pub window_commands: Option<mpsc::UnboundedReceiver<WindowCommand>>,
    /// Told when the window opens (with its raw handles) and before it closes
    /// ([`crate::shell::WindowHost`]).
    pub window_host: Option<Arc<dyn WindowHost>>,
    /// The runtime's frame bus (`Handle::frame_bus`): the views draw the watched screen
    /// shares, the stream previews, the local capture, the capture thumbnails and video
    /// playback from it.
    pub frames: FrameBus,
    /// How the client was launched: whether the first window opens, and where
    /// (`flaxative_core::shell::window::{opens_at_start, start_placement}`).
    pub launch: Launch,
    /// Names the build at the end of the window title ([`window_title`]) and in the client's
    /// title bar ([`product_title`]).
    pub version: String,
    /// The first line `--debug-info` prints (the version, the channel, the crate version and
    /// the commit): the tooltip of the title bar's version (#1500). Empty: none.
    pub version_line: String,
    /// The desktop's colour scheme and its changes, from a reader outside this crate (spec
    /// §6.3: on Linux, the settings portal's `color-scheme`, which iced does not read here).
    /// Without it, the scheme is iced's own report where iced has one (Windows, macOS:
    /// [`iced::system::theme`] and [`iced::system::theme_changes`]) and unknown on Linux,
    /// where "System" is then Dark. The value the reader holds when the client starts counts
    /// as its first report: create it with what the desktop answered. A `None` in the
    /// channel is a reader that has nothing to report (no portal, no key): no report. See
    /// [`system_schemes`] and [`app_theme`].
    pub system_scheme: Option<watch::Receiver<Option<Mode>>>,
    /// The desktop's reduced-motion setting, from a reader outside this crate (Settings spec
    /// §10.2: the settings portal's `org.gnome.desktop.interface enable-animations` on Linux,
    /// `SPI_GETCLIENTAREAANIMATION` on Windows). iced 0.14 reports none, so without it the
    /// client has no answer: "Reduce motion" decides and the sync switch is shown off and
    /// disabled. A `None` in the channel is a reader the desktop gave nothing: no answer
    /// either. Read at start and whenever the window regains the focus
    /// ([`read_reduced_motion`]).
    pub reduced_motion: Option<watch::Receiver<Option<bool>>>,
    /// Whether the window may have rounded corners under the client's title bar (#1500):
    /// whether the desktop shows a transparent window's alpha. Decided outside this crate
    /// (`flaxative_platform::window_corners::round_corners`): never on Windows (DWM rounds the
    /// window itself), not on an X11 display without a compositing manager, not with
    /// `FLUXER_SQUARE_WINDOW`. `false` here: square, opaque corners.
    pub round_corners: bool,
    /// Called once, when the window draws its first frame (`--time-startup`, #96).
    pub first_frame: Option<FirstFrameCall>,
    /// The user's own CSS theme and where it is kept; without it, Settings → Themes offers
    /// none.
    pub custom_theme: Option<CustomTheme>,
}

impl Services {
    /// The services with only the two every client has; the others are absent, the launch
    /// the default and the version empty.
    #[must_use]
    pub fn new(files: Arc<dyn SoundFileReader>, frames: FrameBus) -> Self {
        Self {
            files,
            dialogs: None,
            images: None,
            clipboard: None,
            local_files: None,
            copied: None,
            window_commands: None,
            window_host: None,
            frames,
            launch: Launch::default(),
            version: String::new(),
            version_line: String::new(),
            system_scheme: None,
            reduced_motion: None,
            round_corners: false,
            first_frame: None,
            custom_theme: None,
        }
    }
}

/// Runs the application as an `iced::daemon` (Desktop shell Task 32) until the store asks it
/// to quit (`WindowCommand::Quit`, which a close request answers without a tray) or the
/// runtime stops. Closing or hiding the window does not end it.
///
/// `snapshots` is the client the runtime publishes and `events` its client event queue
/// (`Handle::client_snapshots` and `Handle::client_events` in `apps/flaxative`); `services` are
/// the rest ([`Services`]). Everything the window sends goes into that one queue, so the
/// runtime reduces it in the order it was sent (a "switch to" and what is typed after it). The first
/// window opens where the store's window rules say, unless the client starts hidden
/// ([`crate::shell`]).
/// Blocks the calling thread, which has to be the main thread on some platforms.
///
/// # Errors
///
/// When the window or the renderer cannot be created.
pub fn run(
    snapshots: watch::Receiver<Arc<ClientSnapshot>>,
    events: mpsc::Sender<ClientEvent>,
    services: Services,
) -> iced::Result {
    let Services {
        files,
        dialogs,
        images,
        clipboard,
        local_files,
        copied,
        window_commands,
        window_host,
        frames,
        launch,
        version,
        version_line,
        system_scheme,
        reduced_motion,
        round_corners,
        first_frame,
        custom_theme,
    } = services;
    let first_frame = FirstFrame::new(first_frame);
    let named = version.clone();
    let copied = Copied(Arc::new(std::sync::Mutex::new(copied)));
    let commands = Commands(Arc::new(std::sync::Mutex::new(window_commands)));
    // Starting counts as the user being there.
    mark_input();
    // Whether the desktop is a tiling window manager, which keeps the system's title bar
    // until the user chooses (#1500); read once, as the window system's guess.
    let tiling = flaxative_core::shell::title_bar::tiling_desktop(
        std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref(),
        std::env::var("XDG_SESSION_DESKTOP").ok().as_deref(),
    );
    let mut daemon = iced::daemon(
        move || {
            Shell::boot(
                snapshots.clone(),
                events.clone(),
                Handed {
                    files: Arc::clone(&files),
                    dialogs: dialogs.clone(),
                    images: images.clone(),
                    clipboard: clipboard.clone(),
                    local_files: local_files.clone(),
                    copied: copied.clone(),
                    commands: commands.clone(),
                    host: window_host.clone(),
                    frames: frames.clone(),
                    launch,
                    system: WindowSystem::guess(),
                    scheme: system_scheme.clone(),
                    motion: reduced_motion.clone(),
                    tiling,
                    round_corners,
                    version: named.clone(),
                    version_line: version_line.clone(),
                    first_frame: first_frame.clone(),
                    custom_theme: custom_theme.clone(),
                },
            )
        },
        Shell::update,
        Shell::view,
    )
    .title(move |shell: &Shell, _window: window::Id| shell.title(&version))
    .theme(|shell: &Shell, _window: window::Id| shell.theme)
    // The zoom: iced applies a changed factor to the open window on its next frame
    // (`iced_winit` `window::State::synchronize`).
    .scale_factor(|shell: &Shell, _window: window::Id| scale_factor(shell.appearance()))
    .subscription(Shell::subscription)
    .default_font(FONT_SANS);
    for font in fonts::load() {
        daemon = daemon.font(font);
    }
    daemon.run()
}

/// The window title (#760): what is open, then the product and the build's version, so a
/// task bar shows the channel first and the build last. `version` is what `apps/flaxative` names
/// the build: the release version (`2026.1116.343`) or, for a development build, `dev` and
/// the commit.
///
/// What is open follows the original's document title (`useFluxerDocumentTitle`,
/// `GuildChannelView.tsx`, `DMChannelView.tsx`): a community's channel is `#general | Forked`
/// (a voice channel without the `#`), a DM `@ada`, a group DM its name. With nothing open, or
/// logged out, the title is the product and version alone. The original puts the product
/// first (`Fluxer | #general | Forked`) and has no version: a deliberate divergence
/// (`docs/parity/dailyuse.md`). While streaming privacy hides personal information, a DM or
/// group DM leaves the product and version alone (Settings plan Task 22).
#[must_use]
pub fn window_title(app: &App, version: &str) -> String {
    let product = product_title(version);
    match open_title(app) {
        Some(open) => format!("{open}{TITLE_SEPARATOR}{product}"),
        None => product,
    }
}

/// What is open, as the original's document title names it; `None` for nothing.
fn open_title(app: &App) -> Option<String> {
    use fluxer_proto::ChannelType;

    if !matches!(app.session.auth, Auth::LoggedIn { .. }) {
        return None;
    }
    let channel = app.channels.by_id.get(&app.ui.selected_channel?)?;
    let name = main::channel_name(app, channel);
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let Some(guild) = channel.guild_id else {
        // While streaming privacy hides personal information, a DM or group DM is not named:
        // its name is its partners' (Settings spec §11; Settings plan Task 22).
        if flaxative_core::settings::streamer::masks(app).personal_information {
            return None;
        }
        return Some(if channel.r#type == ChannelType::Dm {
            format!("@{name}")
        } else {
            name.to_owned()
        });
    };
    let hash = if channel.r#type == ChannelType::GuildVoice {
        ""
    } else {
        "#"
    };
    let guild = app
        .guilds
        .by_id
        .get(&guild)
        .map(|record| record.guild.name.trim())
        .filter(|name| !name.is_empty());
    Some(match guild {
        Some(guild) => format!("{hash}{name} | {guild}"),
        None => format!("{hash}{name}"),
    })
}

/// The window as it was last closed, or the default size, placed by the window manager.
/// On Linux the window carries [`APP_ID`]. [`placement_settings`] is the same for a placement
/// the store's window rules restored; this one is at zoom 100 %.
#[must_use]
pub fn window_settings(saved: Option<WindowSettings>) -> window::Settings {
    let saved = saved.unwrap_or_default();
    placement_settings(
        WindowPlacement {
            size: (saved.w, saved.h),
            position: None,
            maximized: saved.maximized,
        },
        1.0,
    )
}

/// The settings that open the window at `placement`
/// (`flaxative_core::shell::window::restore`) while the application's scale factor (the zoom,
/// [`scale_factor`]) is `scale`: its size (at least `MIN_WINDOW_SIZE`, 800 x 600), its
/// position when one is known, maximised or not. A close request never ends anything on its
/// own: the store decides (`exit_on_close_request: false`).
///
/// The placement is in the monitor's logical pixels (#1214, `shell::Lifecycle::set_zoom`).
/// iced multiplies `Settings::size` by the scale factor when it opens the window
/// (`iced_winit` 0.14.1 `conversion::window_attributes`), so the size is divided by it here;
/// the position and `min_size` it takes as the monitor's logical pixels, unchanged.
#[must_use]
pub fn placement_settings(placement: WindowPlacement, scale: f32) -> window::Settings {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    // Window sizes are far below 2^24, where `f32` stops being exact.
    #[expect(
        clippy::cast_precision_loss,
        reason = "window sizes and positions are small integers"
    )]
    let (size, position) = (
        Size::new(
            (placement.size.0 as f32).max(MIN_WINDOW_SIZE.width) / scale,
            (placement.size.1 as f32).max(MIN_WINDOW_SIZE.height) / scale,
        ),
        placement
            .position
            .map_or(window::Position::Default, |(x, y)| {
                window::Position::Specific(iced::Point::new(x as f32, y as f32))
            }),
    );
    window::Settings {
        size,
        position,
        min_size: Some(MIN_WINDOW_SIZE),
        maximized: placement.maximized,
        exit_on_close_request: false,
        icon: app_window_icon(),
        #[cfg(target_os = "linux")]
        platform_specific: window::settings::PlatformSpecific {
            application_id: APP_ID.to_owned(),
            ..window::settings::PlatformSpecific::default()
        },
        ..window::Settings::default()
    }
}

/// The selected packaged app icon, used by the OS window/title/taskbar; a corrupt
/// embedded image falls back to the OS default rather than preventing startup.
fn app_window_icon() -> Option<window::Icon> {
    const ICON: &[u8] = include_bytes!(
        "../../../packaging/linux/icons/hicolor/256x256/apps/flaxative.png"
    );
    let rgba = ::image::load_from_memory_with_format(ICON, ::image::ImageFormat::Png)
        .ok()?.into_rgba8();
    let (width, height) = rgba.dimensions();
    window::icon::from_rgba(rgba.into_raw(), width, height).ok()
}

/// `settings` with the title bar #1500 gives the window: the system's decorations when
/// `system_title_bar`, else none (the client draws its own, `widgets::title_bar`). On Windows
/// an undecorated window keeps the system's shadow and asks for Windows 11's rounded corners.
/// The window is transparent when it is to have rounded corners ([`opens_transparent`]): its
/// surface then keeps its alpha (winit: an ARGB visual on X11, no opaque region on Wayland),
/// which only window creation can choose. Never on Windows, whose window stays opaque.
#[must_use]
pub fn dressed(
    settings: window::Settings,
    system_title_bar: bool,
    transparent: bool,
) -> window::Settings {
    // Only Windows has settings for an undecorated window.
    #[cfg_attr(not(windows), expect(unused_mut, reason = "set on Windows only"))]
    let mut settings = window::Settings {
        decorations: system_title_bar,
        transparent: transparent && !cfg!(windows),
        ..settings
    };
    #[cfg(windows)]
    {
        settings.platform_specific.undecorated_shadow = true;
        settings.platform_specific.corner_preference =
            window::settings::platform::CornerPreference::Round;
    }
    settings
}

/// Whether a window opened now is transparent, for its rounded corners (#1500): when the
/// desktop shows a transparent window's alpha (`round_corners`, [`Services::round_corners`])
/// and the window opens under the client's bar (not `system_title_bar`). Never on Windows.
/// Transparency is chosen when the window is created: a window opened under the system's bar
/// stays opaque and square until it is opened again (the next start; on Wayland also its
/// reopening from the tray), whatever the setting says meanwhile.
#[must_use]
pub fn opens_transparent(round_corners: bool, system_title_bar: bool) -> bool {
    round_corners && !system_title_bar && !cfg!(windows)
}

/// Whether the window of the store `app` has the system's title bar (#1500): this machine's
/// "Use the system title bar" when chosen, else on under a tiling window manager (`tiling`).
#[must_use]
pub fn system_title_bar(app: &App, tiling: bool) -> bool {
    let stored = app
        .machine
        .settings
        .as_ref()
        .and_then(|settings| settings.appearance.system_title_bar);
    flaxative_core::shell::title_bar::uses_system_title_bar(stored, tiling)
}

/// The product and the build's `version`, as the window title ends ([`window_title`]) and the
/// client's title bar shows it at its left (#1500): `Flaxative 2026.1127.532`, the Preview
/// build's `Flaxative Preview 2026.1127.532`, a development build's `Flaxative dev 5817ae6c`;
/// the product alone without a version.
#[must_use]
pub fn product_title(version: &str) -> String {
    product_named(TITLE, version)
}

/// [`product_title`] for the product `name` ([`TITLE`] of this build or of another).
#[must_use]
pub fn product_named(name: &str, version: &str) -> String {
    if version.is_empty() {
        name.to_owned()
    } else {
        format!("{name} {version}")
    }
}

/// What the client's title bar shows (#1500) for store `app` and its view-local state
/// `local`, of a build named `product` whose `--debug-info` starts with `version_line`:
/// the arrows of the channel history, the build, where the window is, the update button and
/// the inbox. While logged out, the build alone.
#[must_use]
pub fn bar_model(
    app: &App,
    local: &Local,
    product: &str,
    version_line: &str,
) -> title_bar::BarModel {
    use flaxative_core::Dir;
    let mut model = title_bar::BarModel {
        product: product.to_owned(),
        version_line: version_line.to_owned(),
        hints: !flaxative_core::selectors::settings_pages::accessibility(app).hide_keyboard_hints,
        update: flaxative_core::selectors::update_button(app).map(|update| {
            (
                update,
                main::update_button::Spin {
                    elapsed: local.media.elapsed,
                    reduced_motion: main::media::reduced_motion(app),
                },
            )
        }),
        ..title_bar::BarModel::default()
    };
    if app.session.user().is_none() {
        return model;
    }
    // The keys do nothing while the settings are open; neither do the arrows.
    let settings = app.ui.settings.is_some();
    let can = |dir| !settings && flaxative_core::keynav::history_available(app, dir);
    model.history = Some((can(Dir::Previous), can(Dir::Next)));
    model.inbox = Some(title_bar::Inbox {
        open: app.chat.inbox.open.is_some(),
        hints: model.hints,
    });
    model.place = Some(bar_place(app, local));
    model
}

/// Where the window is, for the bar's centre: the community shown, else the DM open (not
/// behind the friends page), else the home ("Direct Messages", as the rail's home item).
fn bar_place(app: &App, local: &Local) -> title_bar::Place {
    use title_bar::{Place, PlaceKind};
    if let Some(guild) = app.ui.selected_guild {
        let name = app
            .guilds
            .by_id
            .get(&guild)
            .map(|record| record.guild.name.clone())
            .unwrap_or_default();
        return Place {
            name,
            kind: PlaceKind::Community(guild),
        };
    }
    let dm = app
        .ui
        .selected_channel
        .filter(|_| !main::friends::shown(app, &local.account.friends))
        .and_then(|channel| {
            let name = flaxative_core::selectors::dm_row(app, channel)?.name;
            Some(Place {
                name,
                kind: PlaceKind::Dm(channel),
            })
        });
    dm.unwrap_or_else(|| Place {
        name: main::DM_LIST_TITLE.to_owned(),
        kind: PlaceKind::Home,
    })
}

/// The small icon of the bar's centre, drawn as the rail draws a community (its icon or
/// initials) and the DM header its picture; the home glyph for the DMs.
fn bar_icon<'a>(
    app: &'a App,
    local: &'a Local,
    kind: title_bar::PlaceKind,
) -> Element<'a, title_bar::Message> {
    use title_bar::{PLACE_ICON, PlaceKind};
    match kind {
        PlaceKind::Community(guild) => {
            main::expressions::emoji_grid::guild_icon_round(app, guild, PLACE_ICON, &local.media)
        }
        PlaceKind::Dm(_) => match main::dms::header_model(app) {
            Some(dm) => main::dms::picture(
                dm.channel_id,
                &dm.avatar,
                None,
                PLACE_ICON,
                crate::theme::view_color(|colors| colors.background_primary),
                &local.media,
                main::media::Animate::No,
            ),
            None => iced::widget::space().width(PLACE_ICON).into(),
        },
        PlaceKind::Home => iced::widget::svg(crate::theme::icons::svg(
            crate::theme::icons::IconName::ChatTeardrop,
        ))
        .width(PLACE_ICON)
        .height(PLACE_ICON)
        .style(|theme: &Theme, _| iced::widget::svg::Style {
            color: Some(theme.colors().text_primary),
        })
        .into(),
    }
}

/// The bar of store `app` ([`bar_model`]), with its centre's icon.
pub fn bar<'a>(
    app: &'a App,
    local: &'a Local,
    product: &str,
    version_line: &str,
) -> title_bar::Bar<'a> {
    let model = bar_model(app, local, product, version_line);
    let icon = model.place.as_ref().map(|place| {
        let kind = place.kind;
        let icon: title_bar::PlaceIcon<'a> = std::rc::Rc::new(move || bar_icon(app, local, kind));
        icon
    });
    title_bar::Bar { model, icon }
}

/// Draws the screen the store's session state calls for: the main screen once logged in (the
/// settings while they are open), the login screen until then. A call that rings for the
/// user puts its prompt over whichever of them is open; the transfer modal and, over
/// everything, the identity check come last.
pub fn view<'a>(app: &'a App, local: &'a Local) -> Element<'a, UiMessage> {
    crate::widgets::round_image::set_view_scale(main::media::banner_scale(app, &local.media));
    iced::widget::scrollable::wheel::set_smooth_wheel(main::media::smooth_scrolling(app));
    view_account(app, &RailModel::solo(app), local)
}

/// Draws the client: the account [`ClientSnapshot::shown`] names, as [`view`] draws a store
/// (multi-instance plan Task 19), with the rail of every account ([`rail_model`], plan Task
/// 20). With one account it draws exactly what [`view`] draws.
///
/// Beside that rail the content area shows (plan Task 21):
/// - while an account is being added and another is listed, the login screen of the one
///   being added, with "Back" ([`main::add_account`]); the rail is the listed accounts',
///   and a press in it gives the adding up before it is done ([`UiMessage::LeaveAdding`]);
/// - with several accounts listed, the shown account when it is not fine (connecting,
///   unreachable, its token refused): its placeholder ([`main::account_state`]);
/// - otherwise the shown account's screens; with several accounts, a call on another account
///   shows its panel in the sidebar, labelled with the owner's group
///   ([`main::voice_panel::elsewhere`], plan Task 30).
///
/// Over it, a call that rings on any account ([`main::calls::incoming::client_model`]): its
/// answer goes to that account, which stays where it is in the rail (plan Task 30).
pub fn view_client<'a>(snapshot: &'a ClientSnapshot, local: &'a Local) -> Element<'a, UiMessage> {
    let (shown, app) = snapshot.shown();
    crate::widgets::round_image::set_view_scale(main::media::banner_scale(app, &local.media));
    iced::widget::scrollable::wheel::set_smooth_wheel(main::media::smooth_scrolling(app));
    let screen = if snapshot.adding.is_some() && !snapshot.accounts.is_empty() {
        main::add_account::view(app, local, &rail_model(snapshot))
    } else if let Some(state) = main::account_state::state(snapshot) {
        main::account_state::view(
            &state,
            app,
            local,
            &main::account_state::rail(snapshot, &state),
        )
    } else {
        screen(
            app,
            Some(snapshot),
            &rail_model(snapshot),
            local,
            main::voice_panel::elsewhere(snapshot),
            split_pane(snapshot, local),
        )
    };
    // The ring of the account shown while it is not listed yet (the one being added) is
    // its own, as on one account.
    let screen = desktop_tabs_view(snapshot, local, screen);
    let ringing = main::calls::incoming::client_model(snapshot)
        .or_else(|| main::calls::incoming::model(app).map(|incoming| (shown, incoming)));
    over_screen(app, local, screen, ringing, shown)
}

/// Builds the right conversation surface for a valid, same-account tab pair.
fn split_pane<'a>(
    snapshot: &'a ClientSnapshot,
    local: &'a Local,
) -> Option<(
    u16,
    flaxative_core::desktop_tabs::DesktopTabSide,
    Element<'a, main::Message>,
)> {
    let tabs = &snapshot.machine.settings.as_ref()?.desktop_tabs;
    if !tabs.enabled {
        return None;
    }
    let split = tabs.shown_split()?;
    let left = tabs.tabs.iter().find(|tab| tab.id == split.left)?;
    let right = tabs.tabs.iter().find(|tab| tab.id == split.right)?;
    if left.account != right.account {
        return None;
    }
    let (_, app) = snapshot.accounts.iter().find(|(key, _)| *key == right.account)?;
    if snapshot.shown().0 != left.account || app.ui.selected_channel != Some(left.channel) {
        return None;
    }
    let channel = app.channels.by_id.get(&right.channel)?;
    if !flaxative_core::selectors::sidebar::can_view(app, channel) {
        return None;
    }
    if !flaxative_core::desktop_tabs::conversation_channel(channel.r#type) {
        return None;
    }
    let right_state = local.split_messages.get(&right.id)?;
    let conversation = main::messages::view_channel_with_list_id(
        app,
        right_state,
        Some(&local.media),
        right.channel,
        &main::composer::options(app, right.channel),
        "desktop-split-right-composer",
        "desktop-split-right-message-list",
    )
    .map(|message| main::Message::SplitMessages {
        tab_id: right.id,
        message,
    });
    let action = |value| main::Message::SplitAction(value);
    let controls = iced::widget::row![
        iced::widget::text(format!("Split · #{}", channel.name.as_deref().unwrap_or("conversation"))).size(14),
        iced::widget::Space::new().width(iced::Length::Fill),
        iced::widget::button(iced::widget::text("Swap"))
            .on_press(action(flaxative_core::desktop_tabs::DesktopTabAction::ReverseSplit)),
        iced::widget::button(iced::widget::text("Focus left"))
            .on_press(action(flaxative_core::desktop_tabs::DesktopTabAction::FocusSplit(
                flaxative_core::desktop_tabs::DesktopTabSide::Left,
            ))),
        iced::widget::button(iced::widget::text("Focus right"))
            .on_press(action(flaxative_core::desktop_tabs::DesktopTabAction::FocusSplit(
                flaxative_core::desktop_tabs::DesktopTabSide::Right,
            ))),
        iced::widget::button(iced::widget::text("Exit split"))
            .on_press(action(flaxative_core::desktop_tabs::DesktopTabAction::ExitSplit)),
    ]
    .spacing(4)
    .padding([5, 8]);
    let pane = iced::widget::column![controls, conversation]
        .width(iced::Length::Fill)
        .height(iced::Length::Fill)
        .into();
    Some((split.ratio, tabs.split_focus, pane))
}

/// The machine-wide channel location strip. It wraps the existing single account view, so
/// each tab reuses that account's composer, unread state, and permissions.
fn desktop_tabs_view<'a>(
    snapshot: &'a ClientSnapshot,
    local: &'a Local,
    screen: Element<'a, UiMessage>,
) -> Element<'a, UiMessage> {
    let (_, shown) = snapshot.shown();
    if window_fullscreen(shown, local) {
        return screen;
    }
    let Some(settings) = snapshot.machine.settings.as_ref() else {
        return screen;
    };
    let tabs = &settings.desktop_tabs;
    // Stable and migrated installs do not reserve a row until the user opts in.
    if !tabs.enabled {
        return screen;
    }
    let mut items: Vec<Element<'a, UiMessage>> = Vec::new();
    items.push(
        iced::widget::button(iced::widget::text("＋ New tab").size(13))
            .on_press(UiMessage::DesktopTabNew)
            .padding([5, 9])
            .style(crate::theme::palette::button::secondary)
            .into(),
    );
    items.push(
        iced::widget::button(iced::widget::text("Group +").size(13))
            .on_press(UiMessage::Client(ClientAction::DesktopTab(
                flaxative_core::desktop_tabs::DesktopTabAction::CreateGroup,
            )))
            .padding([5, 9])
            .style(crate::theme::palette::button::secondary)
            .into(),
    );
    let mut previous_group = None;
    for tab in &tabs.tabs {
        if tab.group != previous_group {
            if let Some(group) = tab.group.and_then(|id| tabs.groups.iter().find(|group| group.id == id)) {
                let chevron = if group.collapsed { "▸" } else { "▾" };
                items.push(
                    iced::widget::button(iced::widget::text(format!("{chevron} {}", group.name)).size(13))
                        .on_press(UiMessage::Client(ClientAction::DesktopTab(
                            flaxative_core::desktop_tabs::DesktopTabAction::ToggleGroup(group.id),
                        )))
                        .padding([5, 8])
                        .style(crate::theme::palette::button::secondary)
                        .into(),
                );
                items.push(
                    crate::widgets::popout::trigger(
                        iced::widget::button(iced::widget::text("⋯").size(16))
                            .padding([4, 7])
                            .style(crate::theme::palette::button::secondary),
                        move |bounds| UiMessage::DesktopTabGroupMenu(Some((group.id,
                            iced::Point::new(bounds.x + bounds.width, bounds.y + bounds.height)))),
                    ),
                );
            }
        }
        previous_group = tab.group;
        if tab.group.is_some_and(|id| tabs.groups.iter().any(|group| group.id == id && group.collapsed)) {
            continue;
        }
        let Some((_, app)) = snapshot.accounts.iter().find(|(key, _)| *key == tab.account) else {
            continue;
        };
        let channel = app.channels.by_id.get(&tab.channel);
        let channel_name = channel
            .map(flaxative_core::channels::name_or_type_label)
            .unwrap_or_else(|| tab.channel.to_string());
        let unread = flaxative_core::read_state::unread(app, tab.channel);
        let mentions = flaxative_core::read_state::mention_count(app, tab.channel);
        let marker = if mentions > 0 { format!(" · {mentions}") } else if unread { " · •".to_owned() } else { String::new() };
        let active = tabs.active == Some(tab.id);
        let label = format!("{} a{} · {}{}", if tab.pinned { "◆ " } else { "" }, tab.account.get(), channel_name, marker);
        let icon = desktop_tab_icon(app, tab.channel, local);
        items.push(
            iced::widget::button(iced::widget::row![icon, iced::widget::text(label).size(13)]
                .spacing(6)
                .align_y(iced::Center))
                .on_press(UiMessage::Client(ClientAction::DesktopTab(
                    flaxative_core::desktop_tabs::DesktopTabAction::Select(tab.id),
                )))
                .padding([5, 9])
                .style(if active { crate::theme::palette::button::primary } else { crate::theme::palette::button::secondary })
                .into(),
        );
        items.push(
            crate::widgets::popout::trigger(
                iced::widget::button(iced::widget::text("⋯").size(16))
                    .padding([4, 7])
                    .style(crate::theme::palette::button::secondary),
                move |bounds| UiMessage::DesktopTabMenu(Some((tab.id,
                    iced::Point::new(bounds.x + bounds.width, bounds.y + bounds.height)))),
            ),
        );
    }
    let strip = iced::widget::scrollable(iced::widget::Row::with_children(items).spacing(4).padding([4, 8]))
        .direction(iced::widget::scrollable::Direction::Horizontal(
            iced::widget::scrollable::Scrollbar::new(),
        ));
    let mut base: Element<'a, UiMessage> = iced::widget::column![strip, screen].spacing(0).into();
    if let Some((id, point)) = local.desktop_tab_menu
        && let Some((index, tab)) = tabs.tabs.iter().enumerate().find(|(_, tab)| tab.id == id)
    {
        use flaxative_core::desktop_tabs::DesktopTabAction as Action;
        use crate::widgets::context_menu::{self, Item, Menu};
        let mut menu_items = vec![
            Item::Action {
                label: if tab.pinned { "Unpin tab" } else { "Pin tab" }.to_owned(),
                on_press: UiMessage::DesktopTabMenuAction(Action::TogglePin(id)),
                danger: false, hint: None, disabled: false, icon: None,
            },
            Item::Action {
                label: "Split to the right".to_owned(),
                on_press: UiMessage::DesktopTabMenuAction(Action::OpenSplit { left: tabs.active.unwrap_or(id), right: id }),
                danger: false, hint: None, disabled: tabs.active == Some(id), icon: None,
            },
            Item::Action {
                label: "Move left".to_owned(),
                on_press: UiMessage::DesktopTabMenuAction(Action::Move { id, right: false }),
                danger: false, hint: None, disabled: index == 0, icon: None,
            },
            Item::Action {
                label: "Move right".to_owned(),
                on_press: UiMessage::DesktopTabMenuAction(Action::Move { id, right: true }),
                danger: false, hint: None, disabled: index + 1 == tabs.tabs.len(), icon: None,
            },
            Item::Action {
                label: "Close tab".to_owned(),
                on_press: UiMessage::DesktopTabMenuAction(Action::Close(id)),
                danger: true, hint: None, disabled: tabs.tabs.len() <= 1 || tab.pinned, icon: None,
            },
        ];
        if tabs.active == Some(id) {
            if tab.group.is_some() {
                menu_items.push(Item::Action {
                    label: "Remove from group".to_owned(),
                    on_press: UiMessage::DesktopTabMenuAction(Action::AssignActive(None)),
                    danger: false, hint: None, disabled: false, icon: None,
                });
            }
            for group in &tabs.groups {
                menu_items.push(Item::Action {
                    label: format!("Move to {}", group.name),
                    on_press: UiMessage::DesktopTabMenuAction(Action::AssignActive(Some(group.id))),
                    danger: false, hint: None, disabled: tab.group == Some(group.id), icon: None,
                });
            }
        }
        // Keep the menu near the tab row without reserving space for its actions.
        let anchor = context_menu::top_right_anchor(point, &menu_items);
        base = context_menu::view(base, Menu {
            items: menu_items,
            anchor,
            open_submenu: None,
            on_submenu: Box::new(|_| UiMessage::DesktopTabMenu(None)),
            on_close: UiMessage::DesktopTabMenu(None),
        });
    }
    if let Some((id, point)) = local.desktop_tab_group_menu
        && tabs.groups.iter().any(|group| group.id == id)
    {
        use flaxative_core::desktop_tabs::DesktopTabAction as Action;
        use crate::widgets::context_menu::{self, Item, Menu};
        let can_close = tabs.can_close_group(id);
        let menu_items = vec![
                Item::Action {
                    label: "Ungroup tabs".to_owned(),
                    on_press: UiMessage::DesktopTabGroupMenuAction(Action::Ungroup(id)),
                    danger: false, hint: None, disabled: false, icon: None,
                },
                Item::Action {
                    label: "Close group".to_owned(),
                    on_press: UiMessage::DesktopTabGroupMenuAction(Action::CloseGroup(id)),
                    danger: true, hint: None, disabled: !can_close, icon: None,
                },
        ];
        let anchor = context_menu::top_right_anchor(point, &menu_items);
        base = context_menu::view(base, Menu {
            items: menu_items,
            anchor,
            open_submenu: None,
            on_submenu: Box::new(|_| UiMessage::DesktopTabGroupMenu(None)),
            on_close: UiMessage::DesktopTabGroupMenu(None),
        });
    }
    base
}

/// A desktop tab uses the same permission check, source URL and cached image as the sidebar.
/// Missing, deleted or inaccessible locations need no independent image fetch.
fn desktop_tab_icon_source(
    app: &App,
    channel_id: fluxer_proto::Snowflake,
) -> Option<flaxative_core::AvatarSource> {
    use flaxative_core::{Avatar, AvatarSource, selectors::DmAvatar};
    if !matches!(app.session.auth, Auth::LoggedIn { .. }) {
        return None;
    }
    let channel = app.channels.by_id.get(&channel_id)?;
    if !flaxative_core::selectors::sidebar::can_view(app, channel) {
        return None;
    }
    if let Some(guild_id) = channel.guild_id {
        let guild = app.guilds.by_id.get(&guild_id)?;
        return flaxative_core::guild_icon(
            app.session.endpoints.as_ref()?,
            guild_id,
            guild.guild.icon.as_deref(),
        )
        .map(|icon| AvatarSource::Url(icon.still));
    }
    let row = flaxative_core::selectors::sidebar::dm_row(app, channel_id)?;
    match row.avatar {
        DmAvatar::User(avatar) => Some(avatar.still()),
        DmAvatar::GroupIcon(image) => Some(AvatarSource::Url(image.still)),
        DmAvatar::Cluster(members) => members
            .iter()
            .find(|avatar| matches!(avatar, Avatar::Remote(_)))
            .or_else(|| members.first())
            .map(Avatar::still),
    }
}

fn desktop_tab_icon_url(app: &App, channel_id: fluxer_proto::Snowflake) -> Option<url::Url> {
    match desktop_tab_icon_source(app, channel_id)? {
        flaxative_core::AvatarSource::Url(url) => Some(url),
        flaxative_core::AvatarSource::Default(_) => None,
    }
}

fn desktop_tab_icon<'a>(
    app: &App,
    channel_id: fluxer_proto::Snowflake,
    local: &'a Local,
) -> Element<'a, UiMessage> {
    let channel = app.channels.by_id.get(&channel_id);
    let handle = match desktop_tab_icon_source(app, channel_id) {
        Some(flaxative_core::AvatarSource::Url(url)) => local.media.images.get(&url).cloned(),
        Some(flaxative_core::AvatarSource::Default(index)) =>
            Some(crate::widgets::avatar::default_avatar(index)),
        None => None,
    };
    if let Some(handle) = handle {
        return iced::widget::container(iced::widget::image(handle).width(18).height(18))
            .width(18)
            .height(18)
            .clip(true)
            .style(|theme: &Theme| iced::widget::container::Style {
                border: iced::border::rounded(4.0)
                    .width(1.0)
                    .color(theme.colors().background_modifier_accent),
                ..iced::widget::container::Style::default()
            })
            .into();
    }
    let fallback = channel
        .filter(|channel| matches!(app.session.auth, Auth::LoggedIn { .. })
            && flaxative_core::selectors::sidebar::can_view(app, channel))
        .and_then(|channel| channel.guild_id.and_then(|id| app.guilds.by_id.get(&id)))
        .and_then(|guild| guild.guild.name.chars().next())
        .map(|initial| initial.to_uppercase().to_string())
        .unwrap_or_else(|| "●".to_owned());
    iced::widget::container(iced::widget::text(fallback).size(13))
        .width(18)
        .height(18)
        .center(iced::Fill)
        .style(|theme: &Theme| iced::widget::container::Style {
            background: Some(theme.colors().background_modifier_accent.into()),
            border: iced::border::rounded(4.0),
            ..iced::widget::container::Style::default()
        })
        .into()
}

/// The banner's media requests and the split must use the same sidebar geometry.
fn main_model(app: &App, local: &Local, theme: Theme) -> main::MainModel {
    let mut model = main::model_with(app, &local.member_list);
    if let Some(skin) = theme.skin().filter(|skin| skin.sizes_sidebar()) {
        let manual = local
            .settings
            .custom_theme
            .as_ref()
            .and_then(|theme| theme.sidebar_width);
        let sidebar = &mut model.sidebar;
        sidebar.width = skin.sidebar_width(sidebar.dms.is_some(), sidebar.width, manual);
    }
    model
}

/// [`view`] with the guild rail `rail`.
fn view_account<'a>(app: &'a App, rail: &RailModel, local: &'a Local) -> Element<'a, UiMessage> {
    let ringing = main::calls::incoming::model(app).map(|incoming| (AccountKey::FIRST, incoming));
    over_screen(
        app,
        local,
        screen(app, None, rail, local, None, None),
        ringing,
        AccountKey::FIRST,
    )
}

/// What shows over `screen`, the screen of store `app` (account `shown`): `ringing`, a call
/// that rings for the user on the account it names, the transfer modal and, over
/// everything, the identity check. The answer to a call on another account than `shown` goes
/// to that account ([`main::Message::ForAccount`]).
fn over_screen<'a>(
    app: &'a App,
    local: &'a Local,
    screen: Element<'a, UiMessage>,
    ringing: Option<(AccountKey, main::calls::incoming::IncomingModel)>,
    shown: AccountKey,
) -> Element<'a, UiMessage> {
    let (account, incoming) = ringing.unzip();
    let elsewhere = account.filter(|account| *account != shown);
    let screen =
        main::calls::incoming::over(screen, incoming.as_ref(), &local.media, move |message| {
            let message = main::Message::Calls(message);
            UiMessage::Main(match elsewhere {
                Some(account) => main::Message::ForAccount(account, Box::new(message)),
                None => message,
            })
        });
    // "Transfer community ownership" (Server administration 33), and the identity check
    // over everything, the settings screens included: the request it holds may come from
    // any of them. Both close on Escape through their backdrop's key handler; over the main
    // screen both are its modal layers (`main::Modal`), so keys typed go to neither the
    // keybinds nor the composer.
    // The recovery kit a sign-up on a username instance offers at once (#1352), over the
    // screen the new account opens on.
    let screen = settings::recovery_kit_modal::over_screen(screen, app, |message| {
        UiMessage::Settings(settings::Message::Account(message))
    });
    let screen = main::modals::transfer_ownership::over(screen, app, UiMessage::Transfer);
    let screen = main::modals::sudo::over(screen, app, &local.sudo, UiMessage::Sudo);
    // A session whose local storage keeps nothing says so above everything (review of
    // #1278, F4).
    storage_notice::over(status_notice::over(screen, app), app)
}

/// The screen of store `app` with the guild rail `rail`, of the client `client` when there is
/// one (its Accounts tab lists the client's accounts, multi-instance plan Task 22);
/// `call_elsewhere` is the panel of a call on another account, which the main screen's sidebar
/// draws when `app` is in none (plan Task 30).
fn screen<'a>(
    app: &'a App,
    client: Option<&ClientSnapshot>,
    rail: &RailModel,
    local: &'a Local,
    call_elsewhere: Option<main::voice_panel::VoicePanelModel>,
    split: Option<(
        u16,
        flaxative_core::desktop_tabs::DesktopTabSide,
        Element<'a, main::Message>,
    )>,
) -> Element<'a, UiMessage> {
    // A saved login is being checked, or the client is not connected yet: never the login
    // form, the start-up screen until connected (#1320).
    if startup::shown(app) {
        return startup::view(
            &startup::model(app, local.startup_quote, local.startup_waited),
            local.media.elapsed,
            main::media::reduced_motion(app),
        )
        .map(UiMessage::Startup);
    }
    match &app.session.auth {
        // Community settings take the whole window (Server administration 23), under the
        // menus' toast ("Community updated", "Roles updated", #1551).
        Auth::LoggedIn { .. }
            if app.ui.settings.is_none()
                && let Some(model) = entity_settings::guild::model(app) =>
        {
            let screen = entity_settings::guild::view(
                app,
                &model,
                &local.account.guild_settings,
                &local.media,
            )
            .map(UiMessage::GuildSettings);
            match local.account.menus.toast(local.account.messages.now_unix) {
                Some(toast) => main::forum::toast_over(screen, toast),
                None => screen,
            }
        }
        // Channel and category settings take the whole window (Server administration 29).
        // Its Invites tab's "Create invite" opens the invite modal over it (Server
        // administration 30).
        Auth::LoggedIn { .. }
            if app.ui.settings.is_none()
                && let Some(model) = entity_settings::channel::model(app) =>
        {
            let screen = entity_settings::channel::view_with(
                app,
                &model,
                &local.account.channel_settings,
                &local.media,
            )
            .map(UiMessage::ChannelSettings);
            let screen = match main::modals::invite::model(app, &local.account.invite) {
                Some(invite) => main::modals::invite::over(
                    screen,
                    &invite,
                    &local.account.invite,
                    app,
                    &local.media,
                    |message| UiMessage::Main(main::Message::Invite(message)),
                ),
                None => screen,
            };
            // The menus' toast ("Channel updated", #1551), over the invite modal too.
            match local.account.menus.toast(local.account.messages.now_unix) {
                Some(toast) => main::forum::toast_over(screen, toast),
                None => screen,
            }
        }
        // A press anywhere, the release and Ctrl+C are the text selection's too (#946).
        Auth::LoggedIn { .. } => {
            let mut model = main_model(app, local, crate::theme::view_theme());
            model.call_elsewhere = call_elsewhere;
            let base = crate::widgets::text_selection::root(
                main::view_with_split(&model, rail, local, app, split),
                main::text_selection_active(local),
                main::Message::TextSelection,
            )
            .map(UiMessage::Main);
            let settings_open = app.ui.settings.is_some();
            let layer = settings_open.then(|| {
                settings::view_client_local(
                    app,
                    client,
                    &local.settings,
                    &local.media,
                    Some(&local.fonts),
                )
                .map(UiMessage::Settings)
            });
            let screen = crate::widgets::settings_shell::over_screen(base, layer);
            // The main view draws its own toast; repeat it over the settings only while open.
            match local
                .account
                .menus
                .toast(local.account.messages.now_unix)
                .filter(|_| settings_open)
            {
                Some(toast) => main::forum::toast_over(screen, toast),
                None => screen,
            }
        }
        Auth::LoggedOut { .. }
        | Auth::Discovering
        | Auth::LoggingIn
        | Auth::AwaitingTotp { .. }
        | Auth::Registering
        | Auth::Recovering
        | Auth::Browser
        | Auth::Identifying => login::view(
            &login::model(app),
            &login::register::model(app, login::today(app)),
            &local.login,
        )
        .map(UiMessage::Login),
    }
}

/// The runtime's snapshot channel as the identity of the snapshot subscription. There is
/// one per application, so every value hashes alike and iced keeps one stream running.
#[derive(Clone)]
struct Snapshots(watch::Receiver<Arc<ClientSnapshot>>);

impl Hash for Snapshots {
    fn hash<H: Hasher>(&self, state: &mut H) {
        "flaxative_ui::app::Snapshots".hash(state);
    }
}

/// Every snapshot published from now on; then, when the runtime is gone, `Close`.
fn snapshots(source: &Snapshots) -> impl Stream<Item = UiMessage> + use<> {
    iced::futures::stream::unfold(Some(source.0.clone()), |receiver| async {
        let mut receiver = receiver?;
        if receiver.changed().await.is_ok() {
            let client = Arc::clone(&receiver.borrow_and_update());
            Some((UiMessage::Snapshot(client), Some(receiver)))
        } else {
            Some((UiMessage::Window(WindowEvent::Close), None))
        }
    })
}

/// The account the window's appearance follows (theme, zoom): the first in rail order
/// (multi-instance plan decision 11), so that bringing another account to the front never
/// changes it (spec §6.5); the one shown while the client lists none (the first being added).
/// Under a client every account reads the same values (`app.machine.appearance`); this
/// choice matters only for a snapshot no client resolved (a test's).
fn appearance_app(client: &ClientSnapshot) -> &App {
    client
        .accounts
        .first()
        .map_or_else(|| client.shown().1, |(_, app)| app)
}

/// Whether `client` has the account `key`, listed or being added.
fn has_account(client: &ClientSnapshot, key: AccountKey) -> bool {
    client.accounts.iter().any(|(listed, _)| *listed == key)
        || client
            .adding
            .as_ref()
            .is_some_and(|(adding, _)| *adding == key)
}

/// The theme the windows draw with for the store `app` (the application's theme function):
/// the chosen theme, "System" resolved from the reported `system` scheme, at the
/// accessibility saturation factor (Settings spec §6.2, §6.3).
///
/// The choice and "System" follow `flaxative-core` (`selectors::settings_pages::theme_choice`
/// and `effective_theme`): the account's `theme` while "Sync theme across devices" is on (the
/// default, and before the local settings are read), else this machine's `local_theme`; a
/// reported dark scheme is Dark, a light one or one with no preference ([`Mode::None`]) Light,
/// as the original. `system` is `None` while nothing has reported a scheme at all (on Linux
/// today, where neither iced nor a reader answers): "System" is then Dark, the account's
/// default, rather than the original's Light for "no preference" (`flaxative-core`'s
/// `SystemScheme` has no "unknown", so the distinction is kept here). The factor is the synced
/// preferences' `saturation_factor` (1 while they are not known).
///
/// Every value is the appearance account's (`settings_pages::appearance`, multi-instance
/// plan decision 11): under a client, `app.machine.appearance`, whichever account `app` is.
#[must_use]
pub fn app_theme(app: &App, system: Option<Mode>) -> Theme {
    use flaxative_core::selectors::settings_pages;
    use flaxative_core::settings::SystemScheme;
    let effective = match (settings_pages::theme_choice(app), system) {
        (fluxer_proto::Theme::System, None) => fluxer_proto::Theme::Dark,
        (_, system) => settings_pages::effective_theme(
            app,
            match system {
                Some(Mode::Dark) => SystemScheme::Dark,
                Some(Mode::Light) => SystemScheme::Light,
                Some(Mode::None) | None => SystemScheme::NoPreference,
            },
        ),
    };
    let saturation = settings_pages::appearance(app).saturation_factor;
    // A factor between 0 and 1: `f32` is plenty.
    #[expect(clippy::cast_possible_truncation, reason = "a factor between 0 and 1")]
    let saturation = saturation as f32;
    // `effective` is never "System": the scheme does not matter here any more.
    Theme::new(
        crate::theme::ThemeId::resolve(effective, Mode::None),
        saturation,
    )
}

/// The application's scale factor for the store `app` (Settings spec §7.3): the zoom of
/// `[appearance] zoom` (100 % before the local settings are read), which iced multiplies by
/// the monitor's own factor. The overlay draws at its own size and does not follow it.
#[must_use]
pub fn scale_factor(app: &App) -> f32 {
    f32::from(zoom_percent(app)) / 100.0
}

/// The app zoom of the store `app` in percent, within the slider's range: [`scale_factor`]
/// in percent.
#[must_use]
pub fn zoom_percent(app: &App) -> u16 {
    use flaxative_core::settings::local::{ZOOM_MAX, ZOOM_MIN};
    flaxative_core::selectors::settings_pages::appearance(app)
        .zoom
        .clamp(ZOOM_MIN, ZOOM_MAX)
}

/// The colour scheme reader's channel as the identity of its subscription (one per
/// application, as [`Snapshots`]).
#[derive(Clone)]
struct Schemes(watch::Receiver<Option<Mode>>);

impl Hash for Schemes {
    fn hash<H: Hasher>(&self, state: &mut H) {
        "flaxative_ui::app::Schemes".hash(state);
    }
}

/// Every colour scheme `source` reports from now on (the value it holds when this starts is
/// read at boot); it ends when the reader is gone. A change to `None` (the reader has nothing
/// to report any more) is no report: the last scheme stays. The reader is handed in
/// ([`Services::system_scheme`]): nothing here asks the desktop.
pub fn system_schemes(source: watch::Receiver<Option<Mode>>) -> impl Stream<Item = Mode> + use<> {
    use iced::futures::StreamExt;
    iced::futures::stream::unfold(source, |mut receiver| async {
        receiver.changed().await.ok()?;
        let mode = *receiver.borrow_and_update();
        Some((mode, receiver))
    })
    .filter_map(|mode| async move { mode })
}

fn scheme_messages(source: &Schemes) -> impl Stream<Item = UiMessage> + use<> {
    use iced::futures::StreamExt;
    system_schemes(source.0.clone()).map(UiMessage::SystemScheme)
}

/// Whether iced reports the desktop's colour scheme on this system. On Linux it does not
/// without its `linux-theme-detection` feature, which the workspace leaves out (zbus 5):
/// winit's X11 window has no theme, and its Wayland window's is the one iced set for the
/// decorations, so the report would only echo the client's own choice.
const ICED_REPORTS_SCHEME: bool = !cfg!(target_os = "linux");

/// What the shell is handed besides the runtime's channels: [`Services`] as the daemon's
/// boot gets them.
struct Handed {
    files: Arc<dyn SoundFileReader>,
    dialogs: Option<Arc<dyn Dialogs>>,
    images: Option<Arc<dyn ImageLoader>>,
    clipboard: Option<Arc<dyn ClipboardImages>>,
    local_files: Option<Arc<dyn LocalFiles>>,
    copied: Copied,
    commands: Commands,
    host: Host,
    /// The runtime's frame bus: the screen shares, their previews, the local capture, the
    /// capture thumbnails and the video players' pictures.
    frames: FrameBus,
    launch: Launch,
    system: WindowSystem,
    /// The desktop's colour scheme ([`Services::system_scheme`]).
    scheme: Option<watch::Receiver<Option<Mode>>>,
    /// The desktop's reduced-motion setting ([`Services::reduced_motion`]).
    motion: Option<watch::Receiver<Option<bool>>>,
    /// Whether the desktop is a tiling window manager
    /// (`flaxative_core::shell::title_bar::tiling_desktop`): the system's title bar until the user
    /// chooses (#1500).
    tiling: bool,
    /// Whether the window may have rounded corners ([`Services::round_corners`]).
    round_corners: bool,
    /// The build's name ([`Services::version`]) and `--debug-info` version line
    /// ([`Services::version_line`]), for the title bar.
    version: String,
    version_line: String,
    /// [`Services::first_frame`].
    first_frame: FirstFrame,
    /// [`Services::custom_theme`].
    custom_theme: Option<CustomTheme>,
}

/// What [`Services::first_frame`] holds.
pub type FirstFrameCall = Box<dyn FnOnce() + Send>;

/// [`Services::first_frame`], called by the first [`Shell::draw_window`].
#[derive(Clone, Default)]
struct FirstFrame(Arc<std::sync::Mutex<Option<FirstFrameCall>>>);

impl FirstFrame {
    fn new(call: Option<FirstFrameCall>) -> Self {
        Self(Arc::new(std::sync::Mutex::new(call)))
    }

    /// Calls it, the first time only.
    fn fire(&self) {
        let call = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(call) = call {
            call();
        }
    }
}

/// The desktop's reduced-motion setting as `source` holds it now; `None` without a source or
/// while the source has no answer. Nothing here asks the desktop: the source is a reader
/// outside this crate, or a test's.
#[must_use]
pub fn read_reduced_motion(source: Option<&watch::Receiver<Option<bool>>>) -> Option<bool> {
    source.and_then(|source| *source.borrow())
}

/// Whether a video the call view shows has no frame on the bus yet: a watched screen share
/// (until its first frame, and again after a republish under a new sid) or the own capture
/// of a share that is starting.
///
/// The video widget keeps redrawing once its key has a frame, but a frame arriving on the
/// bus wakes nothing: if the snapshot that shows the tile came before the first frame and
/// no other event follows, the tile would stay empty. The shell's clock runs meanwhile, so
/// the first frame is drawn on the next display frame after it lands.
fn awaits_first_frame(app: &App, frames: &FrameBus) -> bool {
    use flaxative_core::voice::stream::{GoLive, RemoteStreamState};
    use flaxative_video::VideoKey;
    let streams = &app.voice.streams;
    let remote = streams.remote.values().any(|stream| {
        matches!(
            stream.state,
            RemoteStreamState::Waiting
                | RemoteStreamState::Buffering
                | RemoteStreamState::Playing { .. }
        ) && frames
            .generation(&VideoKey::Remote {
                sid: stream.sid.clone(),
            })
            .is_none()
    });
    let own = matches!(
        streams.outgoing,
        GoLive::Starting { .. } | GoLive::Live { .. }
    ) && frames.generation(&VideoKey::LocalCapture).is_none();
    remote || own || camera_awaits_first_frame(app, frames)
}

/// Whether a camera tile the call view shows has no frame on the bus yet (Camera plan,
/// Task 13): the own camera's picture, or a shown remote camera the store says plays; or
/// "Camera preview" shows its picture without a frame yet (Task 14), also the one the
/// settings draw (Task 15).
fn camera_awaits_first_frame(app: &App, frames: &FrameBus) -> bool {
    use flaxative_core::voice::camera::{OwnCapture, TileCamera, tile_camera};
    let camera = &app.voice.camera;
    let call_preview = matches!(
        main::camera_preview::model(app, false).map(|preview| preview.picture),
        Some(main::camera_preview::Picture::Video { .. })
    );
    let settings_preview =
        camera.preview_open() && matches!(camera.capture(), OwnCapture::Open { .. });
    if (call_preview || settings_preview)
        && frames
            .generation(&flaxative_video::VideoKey::LocalCamera)
            .is_none()
    {
        return true;
    }
    let own = app.voice.connection.connection_id();
    own.into_iter()
        .chain(app.voice.camera.remote.shown())
        .any(|connection| match tile_camera(app, connection) {
            TileCamera::Video { key, .. } => frames
                .generation(&main::call::tile::video_key(&key))
                .is_none(),
            _ => false,
        })
}

/// The texts the runtime asks to copy, as the identity of their subscription (one per
/// application, as [`Snapshots`]). The receiver is taken by the first stream that runs.
#[derive(Clone)]
struct Copied(Arc<std::sync::Mutex<Option<mpsc::UnboundedReceiver<String>>>>);

impl Hash for Copied {
    fn hash<H: Hasher>(&self, state: &mut H) {
        "flaxative_ui::app::Copied".hash(state);
    }
}

/// Every text the runtime asks to copy.
fn copied(source: &Copied) -> impl Stream<Item = UiMessage> + use<> {
    let receiver = source
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    iced::futures::stream::unfold(receiver, |receiver| async {
        let mut receiver = receiver?;
        let text = receiver.recv().await?;
        Some((UiMessage::Copy(text), Some(receiver)))
    })
}

/// The window commands the runtime sends, as the identity of their subscription (one per
/// application, as [`Copied`]).
#[derive(Clone)]
struct Commands(Arc<std::sync::Mutex<Option<mpsc::UnboundedReceiver<WindowCommand>>>>);

impl Hash for Commands {
    fn hash<H: Hasher>(&self, state: &mut H) {
        "flaxative_ui::app::Commands".hash(state);
    }
}

/// Every window command the runtime sends.
fn window_commands(source: &Commands) -> impl Stream<Item = UiMessage> + use<> {
    let receiver = source
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    iced::futures::stream::unfold(receiver, |receiver| async {
        let mut receiver = receiver?;
        let command = receiver.recv().await?;
        Some((UiMessage::WindowCommand(command), Some(receiver)))
    })
}

/// The window's events the lifecycle follows; redraws are left to `window::frames()` (a
/// message per redraw would keep the window redrawing).
fn lifecycle_message((id, event): (window::Id, window::Event)) -> Option<UiMessage> {
    match event {
        window::Event::RedrawRequested(_) => None,
        event => Some(UiMessage::WindowLifecycle(LifecycleEvent::Window(
            id, event,
        ))),
    }
}

/// When the timeout shown over the open channel's (or the thread side panel's) composer
/// ends, as the identity of its timer: the timer runs while that bar shows.
#[derive(Clone, Copy, Hash)]
struct CountdownUntil(Timestamp);

/// A [`UiMessage::BarrierTick`] each time the countdown's shown second changes, the last one
/// when the timeout is over. As [`retry_due`], a thread sleeps (the executor has no timer); it
/// stops once the timeout is over or the subscription dropped its receiver.
fn countdown_ticks(until: &CountdownUntil) -> impl Stream<Item = UiMessage> + use<> {
    let until = until.0;
    let (sender, receiver) = iced::futures::channel::mpsc::unbounded();
    let _ = std::thread::Builder::new()
        .name("barrier-countdown".to_owned())
        .spawn(move || {
            loop {
                let now = flaxative_core::notif_settings::Clock::System.now();
                let left = u64::try_from(until.unix_millis().saturating_sub(now.unix_millis()))
                    .unwrap_or(0);
                // A little past the second, so the bar never wakes just before it.
                std::thread::sleep(
                    main::composer::barrier::until_next_second(left) + Duration::from_millis(5),
                );
                if sender.unbounded_send(()).is_err() || left <= 1000 {
                    break;
                }
            }
        });
    iced::futures::StreamExt::map(receiver, |()| UiMessage::BarrierTick)
}

/// The game activity's one-second clock, as the identity of its timer: it runs while the
/// subscription is kept, that is while a counter is on screen.
#[derive(Clone, Copy, Hash)]
struct ActivityClock;

/// A [`UiMessage::ActivityTick`] at every turn of the store's clock's second. As
/// [`countdown_ticks`], a thread sleeps (the executor has no timer); it stops once the
/// subscription dropped its receiver.
fn activity_ticks(_: &ActivityClock) -> impl Stream<Item = UiMessage> + use<> {
    let (sender, receiver) = iced::futures::channel::mpsc::unbounded();
    let _ = std::thread::Builder::new()
        .name("activity-clock".to_owned())
        .spawn(move || {
            loop {
                let now = flaxative_core::notif_settings::Clock::System.now();
                let into_second = u64::try_from(now.unix_millis().rem_euclid(1000)).unwrap_or(0);
                // A little past the second, so the counter never lags behind it.
                std::thread::sleep(Duration::from_millis(1000 - into_second + 5));
                if sender.unbounded_send(()).is_err() {
                    break;
                }
            }
        });
    iced::futures::StreamExt::map(receiver, |()| UiMessage::ActivityTick)
}

/// Code blocks are highlighted on a worker thread while this runs (#539): one
/// [`UiMessage::Highlighted`] per block done, so the screen draws its tokens.
fn highlights() -> impl Stream<Item = UiMessage> + use<> {
    let (sender, receiver) = iced::futures::channel::mpsc::unbounded();
    crate::widgets::rich_text::highlight::in_background(move || {
        let _ = sender.unbounded_send(());
    });
    iced::futures::StreamExt::map(receiver, |()| UiMessage::Highlighted)
}

/// When the next failed image is due again, as the identity of its timer: a new moment
/// starts a new timer.
#[derive(Clone, Copy, Hash)]
struct RetryAt(Instant);

/// One [`UiMessage::ImagesDue`] at the moment. iced runs on its thread-pool executor, which
/// has no timer, so a short-lived thread sleeps until then; a timer replaced before it fires
/// only finds its receiver gone.
fn retry_due(at: &RetryAt) -> impl Stream<Item = UiMessage> + use<> {
    let at = at.0;
    let (sender, receiver) = iced::futures::channel::oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name("image-retry".to_owned())
        .spawn(move || {
            std::thread::sleep(at.saturating_duration_since(Instant::now()));
            let _ = sender.send(());
        });
    iced::futures::stream::once(async move {
        if spawned.is_ok() {
            let _ = receiver.await;
        }
        UiMessage::ImagesDue
    })
}

/// When the hovered member list row's banner animation is due, as the identity of its timer.
#[derive(Clone, Copy, Hash)]
struct DwellAt(Instant);

/// One [`UiMessage::BannerDwell`] at the moment, on a short-lived thread as [`retry_due`]'s.
fn dwell_due(at: &DwellAt) -> impl Stream<Item = UiMessage> + use<> {
    let at = at.0;
    let (sender, receiver) = iced::futures::channel::oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name("banner-dwell".to_owned())
        .spawn(move || {
            std::thread::sleep(at.saturating_duration_since(Instant::now()));
            let _ = sender.send(());
        });
    iced::futures::stream::once(async move {
        if spawned.is_ok() {
            let _ = receiver.await;
        }
        UiMessage::BannerDwell
    })
}

/// When the hovered status row's expiry submenu opens, as the identity of its timer.
#[derive(Clone, Copy, Hash)]
struct ExpiryAt(Instant);

/// One [`main::status_popout::Message::ExpiryDue`] at the moment, on a short-lived thread
/// as [`retry_due`]'s.
fn expiry_due(at: &ExpiryAt) -> impl Stream<Item = UiMessage> + use<> {
    let at = at.0;
    let (sender, receiver) = iced::futures::channel::oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name("status-expiry".to_owned())
        .spawn(move || {
            std::thread::sleep(at.saturating_duration_since(Instant::now()));
            let _ = sender.send(());
        });
    iced::futures::stream::once(async move {
        if spawned.is_ok() {
            let _ = receiver.await;
        }
        UiMessage::Main(main::Message::StatusPopout(
            main::status_popout::Message::ExpiryDue,
        ))
    })
}

/// When the start-up screen's connection-issues row is due, as the identity of its timer.
#[derive(Clone, Copy, Hash)]
struct StartupDueAt(Instant);

/// One [`UiMessage::StartupDue`] at the moment, on a short-lived thread as [`retry_due`]'s.
fn startup_due(at: &StartupDueAt) -> impl Stream<Item = UiMessage> + use<> {
    let at = at.0;
    let (sender, receiver) = iced::futures::channel::oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name("startup-due".to_owned())
        .spawn(move || {
            std::thread::sleep(at.saturating_duration_since(Instant::now()));
            let _ = sender.send(());
        });
    iced::futures::stream::once(async move {
        if spawned.is_ok() {
            let _ = receiver.await;
        }
        UiMessage::StartupDue
    })
}

/// When the menus' toast goes (Unix seconds), as the identity of its timer.
#[derive(Clone, Copy, Hash)]
struct ToastAt(i64);

/// One [`UiMessage::ToastDue`] once the clock reaches the moment, on a short-lived thread as
/// [`retry_due`]'s.
fn toast_due(at: &ToastAt) -> impl Stream<Item = UiMessage> + use<> {
    let at = UNIX_EPOCH + std::time::Duration::from_secs(u64::try_from(at.0).unwrap_or(0));
    let (sender, receiver) = iced::futures::channel::oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name("toast-due".to_owned())
        .spawn(move || {
            if let Ok(wait) = at.duration_since(SystemTime::now()) {
                std::thread::sleep(wait);
            }
            let _ = sender.send(());
        });
    iced::futures::stream::once(async move {
        if spawned.is_ok() {
            let _ = receiver.await;
        }
        UiMessage::ToastDue
    })
}

/// `work` run on a short-lived thread of its own, its answer awaited: what must not run on
/// the UI thread (a picture's decode, UI review finding 9). `None` when no thread could be
/// started.
pub(crate) async fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> Option<T> + Send + 'static,
) -> Option<T> {
    let (sender, receiver) = iced::futures::channel::oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name("off-thread".to_owned())
        .spawn(move || {
            let _ = sender.send(work());
        });
    if spawned.is_err() {
        return None;
    }
    receiver.await.ok().flatten()
}

/// Resolves once `after` has passed, on a short-lived thread as [`toast_due`]'s (the settings
/// search's mark, #1252).
pub(crate) async fn later(after: std::time::Duration) {
    let (sender, receiver) = iced::futures::channel::oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name("settings-later".to_owned())
        .spawn(move || {
            std::thread::sleep(after);
            let _ = sender.send(());
        });
    if spawned.is_ok() {
        let _ = receiver.await;
    }
}

/// Window focus, Tab and Escape, wherever the keyboard focus is. Every input (taken by a
/// widget or not) is noted as the last one first ([`record_input`]).
#[doc(hidden)]
pub fn window_event(
    event: iced::Event,
    status: iced::event::Status,
    _window: window::Id,
) -> Option<UiMessage> {
    record_input(&event);
    // A key a widget took (typing, the shortcut recorder) is that widget's.
    let free = status == iced::event::Status::Ignored;
    let event = match event {
        iced::Event::Window(window::Event::Focused) => WindowEvent::Focused,
        iced::Event::Window(window::Event::Unfocused) => WindowEvent::Unfocused,
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(key::Named::Tab),
            modifiers,
            ..
        }) if !modifiers.control() && !modifiers.alt() => {
            if modifiers.shift() {
                WindowEvent::FocusPrevious
            } else {
                WindowEvent::FocusNext
            }
        }
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(key::Named::Escape),
            modifiers,
            ..
        }) if free && !modifiers.shift() => WindowEvent::Escape,
        // The mouse's back and forward buttons are Alt+← and Alt+→ (#1500).
        iced::Event::Mouse(iced::mouse::Event::ButtonPressed(button))
            if let Some(chord) = keybinds::mouse_chord(button) =>
        {
            WindowEvent::Chord {
                chord,
                captured: false,
                code: None,
                text: None,
            }
        }
        iced::Event::Window(window::Event::FileDropped(path)) => WindowEvent::FileDropped(path),
        iced::Event::Window(window::Event::FileHovered(_)) => WindowEvent::FileHovered,
        iced::Event::Window(window::Event::FilesHoveredLeft) => WindowEvent::FilesHoveredLeft,
        // Shift held makes a drop send at once and keeps the expression picker open on a pick.
        iced::Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
            WindowEvent::Modifiers(modifiers)
        }
        // Ctrl+E, Ctrl+G and Ctrl+S open the expression picker on its emoji, GIF or sticker
        // tab.
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Character(character),
            modifiers,
            ..
        }) if free
            && modifiers.command()
            && !modifiers.shift()
            && !modifiers.alt()
            && matches!(character.to_lowercase().as_str(), "e" | "g" | "s") =>
        {
            let tab = match character.to_lowercase().as_str() {
                "e" => main::expressions::Tab::Emojis,
                "g" => main::expressions::Tab::Gifs,
                _ => main::expressions::Tab::Stickers,
            };
            return Some(UiMessage::Main(main::Message::Expressions(
                main::expressions::Message::Shortcut(tab),
            )));
        }
        // The keybind table and the quick switcher's keys (Daily use 35), taken by a widget
        // or not.
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            physical_key,
            modifiers,
            text,
            ..
        }) if keybinds::chord(&key, physical_key, modifiers).is_some_and(keybinds::is_routed) => {
            WindowEvent::Chord {
                chord: keybinds::chord(&key, physical_key, modifiers)?,
                captured: !free,
                code: match physical_key {
                    key::Physical::Code(code) => Some(code),
                    key::Physical::Unidentified(_) => None,
                },
                text: text
                    .filter(|_| !(modifiers.control() || modifiers.alt() || modifiers.logo()))
                    .map(|text| text.to_string())
                    .filter(|text| !text.is_empty() && !text.chars().any(char::is_control)),
            }
        }
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            physical_key: key::Physical::Code(code),
            modifiers,
            text,
            ..
        }) if free => WindowEvent::Key {
            code,
            pressed: true,
            text: text
                .filter(|_| !(modifiers.control() || modifiers.alt() || modifiers.logo()))
                .map(|text| text.to_string())
                .filter(|text| !text.is_empty() && !text.chars().any(char::is_control)),
        },
        iced::Event::Keyboard(keyboard::Event::KeyReleased {
            physical_key: key::Physical::Code(code),
            ..
        }) => WindowEvent::Key {
            code,
            pressed: false,
            text: None,
        },
        _ => return None,
    };
    Some(UiMessage::Window(event))
}

/// [`window_event`], with the voice keys first (Desktop shell Task 35): a key or mouse
/// button going down or up becomes [`WindowEvent::Input`], carrying what [`window_event`]
/// makes of it.
#[doc(hidden)]
pub fn window_input(
    event: iced::Event,
    status: iced::event::Status,
    window: window::Id,
) -> Option<UiMessage> {
    let input = keybinds::shortcut_input(&event);
    let captured = status == iced::event::Status::Captured;
    let then = window_event(event, status, window);
    match (input, then) {
        (Some(input), None) => Some(UiMessage::Window(WindowEvent::Input {
            input,
            captured,
            then: None,
        })),
        (Some(input), Some(UiMessage::Window(then))) => {
            Some(UiMessage::Window(WindowEvent::Input {
                input,
                captured,
                then: Some(crate::message::Then(Box::new(then))),
            }))
        }
        // The expression picker's own chords.
        (_, then) => then,
    }
}

/// What waits for its account to be shown ([`Shell::follow_front`]): `message`, done in the
/// rail group of account `key`, which only the view does.
struct AfterFront {
    key: AccountKey,
    message: main::Message,
    /// The account being added that the press gave up ([`Shell::leave_adding`]): while a
    /// snapshot still shows it, the message waits.
    leaving: Option<AccountKey>,
}

/// The state of the iced application.
struct Shell {
    /// The client as the runtime last published it.
    client: Arc<ClientSnapshot>,
    /// The account on screen: `client.shown().1`.
    app: Arc<App>,
    /// Its key: `client.shown().0`. What the window sends is for it.
    shown: AccountKey,
    /// The view-local state of every other account of the client, kept aside while it is not
    /// shown ([`AccountUi`]); the shown one's is `local.account`.
    parked: HashMap<AccountKey, AccountUi>,
    /// What was done in the rail group of an account not in front that only the view can
    /// do (a menu, "Create or join a community"): done once that account is shown
    /// ([`Shell::in_account`], multi-instance plan Task 20; [`Shell::leave_adding`], Task 21).
    after_front: Option<AfterFront>,
    /// The account the shell last asked to bring to the front
    /// ([`ClientAction::BringToFront`]), until a snapshot has it there: a press in a rail
    /// group is compared with it, not with the snapshot's front, which lags a frame behind
    /// (#1387).
    asked_front: Option<AccountKey>,
    local: Local,
    /// The runtime's client event queue: everything the window sends, in order.
    events: mpsc::Sender<ClientEvent>,
    snapshots: Snapshots,
    files: Arc<dyn SoundFileReader>,
    dialogs: Option<Arc<dyn Dialogs>>,
    /// Clipboard images; the composer's paste reads them.
    clipboard: Option<Arc<dyn ClipboardImages>>,
    /// Names dropped files and pasted images for the store.
    local_files: Option<Arc<dyn LocalFiles>>,
    copied: Copied,
    commands: Commands,
    /// When the shell started: the origin of the animation clock.
    started: Instant,
    /// Since when the start-up screen is up, while it is (its connection-issues timer).
    startup_since: Option<Instant>,
    /// The Escape ladder runs for Shift+Escape: its last rung marks the guild read.
    escape_guild: bool,
    /// The window: open or not, shown or hidden, where it is (Desktop shell Task 32).
    lifecycle: Lifecycle,
    /// Whether the store was last told the window is visible (`UserAction::WindowVisible`;
    /// the store starts with a visible one). Hidden or minimised is not visible (#420).
    visible_told: bool,
    /// Whether the store was last told that the window wears the user's CSS theme.
    theme_told: bool,
    /// Told when the window opens and before it closes.
    host: Host,
    /// The window operations performed, kept only for [`TestDaemon`].
    recorded: Option<Vec<WindowOp>>,
    /// The desktop's colour scheme as last reported; `None` before any report.
    system: Option<Mode>,
    /// Where the reports come from ([`Services::system_scheme`]); `None`: iced's own.
    schemes: Option<Schemes>,
    /// What the windows draw with: [`app_theme`] of the store and [`Self::system`], under the
    /// user's own CSS theme.
    theme: Theme,
    user_theme: Option<UserTheme>,
    /// Font choice applied when the optional custom-theme service is unavailable.
    font_without_theme: AppFontKind,
    /// The window's size in logical pixels, as last reported.
    window_size: Size,
    /// Where the reduced-motion setting is read from ([`Services::reduced_motion`]).
    motion: Option<watch::Receiver<Option<bool>>>,
    /// Whether the desktop is a tiling window manager ([`Handed::tiling`]).
    tiling: bool,
    /// The title bar's pointer: a press, a move, a double click (#1500).
    gesture: title_bar::Gesture,
    /// Whether the window was given the system's decorations (opened with them, or turned on
    /// since); `None` before the first window. "Use the system title bar" applies to the open
    /// window when it no longer agrees ([`Shell::follow_title_bar`]).
    decorated: Option<bool>,
    /// Whether the desktop shows a transparent window's alpha ([`Services::round_corners`]).
    round_corners: bool,
    /// Whether the open window was opened transparent, for its rounded corners
    /// ([`opens_transparent`]); `None` before the first window.
    transparent: Option<bool>,
    /// The build as the title bar names it ([`product_title`]) and its `--debug-info` version
    /// line, the name's tooltip.
    product: String,
    version_line: String,
    /// [`Services::first_frame`].
    first_frame: FirstFrame,
}

impl Shell {
    fn boot(
        snapshots: watch::Receiver<Arc<ClientSnapshot>>,
        events: mpsc::Sender<ClientEvent>,
        handed: Handed,
    ) -> (Self, Task<UiMessage>) {
        Self::boot_recording(snapshots, events, handed, false)
    }

    fn boot_recording(
        snapshots: watch::Receiver<Arc<ClientSnapshot>>,
        events: mpsc::Sender<ClientEvent>,
        handed: Handed,
        record: bool,
    ) -> (Self, Task<UiMessage>) {
        let Handed {
            files,
            dialogs,
            images,
            clipboard,
            local_files,
            copied,
            commands,
            host,
            frames,
            launch,
            system,
            scheme,
            motion,
            tiling,
            round_corners,
            version,
            version_line,
            first_frame,
            custom_theme,
        } = handed;
        // `borrow` does not mark the value as seen: a snapshot published between here and
        // the start of the subscription is delivered by it.
        let client = Arc::clone(&snapshots.borrow());
        let (shown, app) = client.shown();
        let app = Arc::clone(app);
        let focus = focus_for(&app);
        // The first window, where the store's rules say; none when starting hidden.
        let (lifecycle, ops) = Lifecycle::start(
            system,
            start_placement(&app, &launch),
            opens_at_start(&app, &launch),
        );
        let mut local = Local {
            startup_quote: random_seed(),
            ..Local::default()
        };
        match files.custom_notification_sounds() {
            Ok(sounds) => {
                local.settings.custom_notification_sounds = sounds
                    .into_iter()
                    .map(|sound| (sound.sound, sound.file_name))
                    .collect();
            }
            Err(_) => {
                local.settings.custom_notification_sound_error =
                    Some("Custom sound storage could not be loaded.".into());
            }
        }
        local.account.messages.now_unix = now_unix();
        local.account.messages.sync(&app);
        local.account.threads.sync(&app, &local.account.messages);
        main::account_state::prefill(&client, &mut local.login);
        if let Some(loader) = images {
            local.media.images = Images::new(loader);
        }
        local.screenshare.picker.frames = Some(frames.clone());
        local.stream_hover.frames = Some(frames.clone());
        local.media.frames = frames;
        // A reader's value at boot is its first report.
        let reported = scheme.as_ref().and_then(|source| *source.borrow());
        let theme = app_theme(appearance_app(&client), reported);
        // The reduced-motion setting, read at start (Settings plan Task 19).
        main::media::set_system_reduced_motion(read_reduced_motion(motion.as_ref()));
        // Until the first window says its own.
        let window_size = window_settings(None).size;
        let user_theme = custom_theme.map(|custom| {
            let over = Surroundings {
                base: theme,
                reduced_motion: main::media::reduced_motion(appearance_app(&client)),
                viewport: window_size,
                app_font: flaxative_core::selectors::settings_pages::app_font(appearance_app(
                    &client,
                )),
            };
            UserTheme::new(custom, over)
        });
        // What "Use the system title bar" shows while the user has not chosen (#1500).
        title_bar::set_tiling_desktop(tiling);
        let mut shell = Self {
            client,
            app,
            shown,
            parked: HashMap::new(),
            after_front: None,
            asked_front: None,
            local,
            events,
            snapshots: Snapshots(snapshots),
            files,
            dialogs,
            clipboard,
            local_files,
            copied,
            commands,
            started: Instant::now(),
            startup_since: None,
            escape_guild: false,
            lifecycle,
            visible_told: true,
            theme_told: false,
            host,
            recorded: record.then(Vec::new),
            system: reported,
            schemes: scheme.map(Schemes),
            theme,
            user_theme,
            font_without_theme: AppFontKind::default(),
            window_size,
            motion,
            tiling,
            gesture: title_bar::Gesture::default(),
            decorated: None,
            round_corners,
            transparent: None,
            product: product_title(&version),
            version_line,
            first_frame,
        };
        let window = shell.perform(ops);
        let load = shell.request_images();
        // Where iced reports the scheme, its current value; later changes come through the
        // subscription.
        let scheme = if shell.schemes.is_none() && ICED_REPORTS_SCHEME {
            iced::system::theme().map(UiMessage::SystemScheme)
        } else {
            Task::none()
        };
        // The store's GIFV playback follows the same reduced-motion answer (#1228).
        let reduced = shell.send(CoreEvent::User(UserAction::SystemReducedMotion(
            main::media::system_reduced_motion(),
        )));
        let theme = shell.refresh_theme();
        let tasks = [window, focus, load, scheme, reduced, theme];
        (shell, Task::batch(tasks))
    }

    /// Takes the client `client` as the one to draw. When it shows another account than
    /// before, the view-local state of the one leaving the screen is kept aside under its key
    /// and the one coming is given back its own (a fresh one the first time). The state kept
    /// for an account the client no longer has is dropped.
    fn show(&mut self, client: Arc<ClientSnapshot>) {
        let (shown, app) = client.shown();
        let app = Arc::clone(app);
        if shown != self.shown {
            // What was typed into a login screen is that account's: it never shows on
            // another's (plan Task 21; the account being added, a refused one). The one
            // exception is the only account logged out: the client then adds one under a new
            // key, and the login field keeps what was typed, as with one account before
            // (PR #1385 review).
            let only_one_gone = client.accounts.is_empty() && !has_account(&client, self.shown);
            if !only_one_gone {
                self.local.login = login::Form::default();
            }
            // The member list's row window was told to the account leaving; the one coming
            // is told its own (member list ranges, #195).
            self.local.member_list.forget_report();
            let coming = self.parked.remove(&shown).unwrap_or_default();
            let leaving = std::mem::replace(&mut self.local.account, coming);
            leaving.park();
            self.parked.insert(self.shown, leaving);
            self.shown = shown;
        }
        // The front asked for is there, or the account is gone: presses follow the snapshot
        // again.
        if self
            .asked_front
            .is_some_and(|asked| client.front == Some(asked) || !has_account(&client, asked))
        {
            self.asked_front = None;
        }
        self.parked.retain(|key, _| has_account(&client, *key));
        self.client = client;
        self.app = app;
        self.sync_split_messages();
    }

    fn sync_split_messages(&mut self) {
        let pair = self
            .client
            .machine
            .settings
            .as_ref()
            .filter(|settings| settings.desktop_tabs.enabled)
            .and_then(|settings| settings.desktop_tabs.split)
            .map(|split| (split.left, split.right));
        let Some((_left, right)) = pair else {
            let live_tabs: std::collections::HashSet<u64> = self
                .client
                .machine
                .settings
                .as_ref()
                .map(|settings| settings.desktop_tabs.tabs.iter().map(|tab| tab.id).collect())
                .unwrap_or_default();
            self.local.split_messages.retain(|id, _| live_tabs.contains(id));
            return;
        };
        let tabs = self
            .client
            .machine
            .settings
            .as_ref()
            .map(|settings| settings.desktop_tabs.tabs.clone())
            .unwrap_or_default();
        let right_tab = tabs.iter().find(|tab| tab.id == right);
        if let Some(tab) = right_tab {
            self.local.split_messages.entry(right).or_default();
            if let Some(app) = self
                .client
                .accounts
                .iter()
                .find(|(key, _)| *key == tab.account)
                .map(|(_, app)| app)
                && let Some(state) = self.local.split_messages.get_mut(&right)
            {
                state.sync_to(app, Some(tab.channel));
            }
        }
        let live_tabs: std::collections::HashSet<u64> = tabs.iter().map(|tab| tab.id).collect();
        self.local.split_messages.retain(|id, _| live_tabs.contains(id));
    }

    /// The account the window's appearance follows: the first in rail order (multi-instance
    /// plan decision 11), whichever is shown.
    fn appearance(&self) -> &App {
        appearance_app(&self.client)
    }

    /// The window title ([`window_title`]): what the account shown has open.
    fn title(&self, version: &str) -> String {
        window_title(&self.app, version)
    }

    fn update(&mut self, message: UiMessage) -> Task<UiMessage> {
        // The renderer reads the bus on redraw. This pure wake needs no model, theme, image,
        // camera, or preview invalidation.
        if matches!(message, UiMessage::WallpaperFrame) {
            return Task::none();
        }
        // A task's answer is for the account shown when the task started.
        if let UiMessage::ForAccount(key, message) = message {
            return match *message {
                UiMessage::Core(event) => self.send_client(ClientEvent::Account(key, event)),
                message if key == self.shown => self.update(message),
                // Discard a background picker result and release only its original pending slot.
                UiMessage::Main(main::Message::Inbox(main::inbox::Message::Favorites(action))) => {
                    use flaxative_core::chat::favorites::Action;
                    let Action::ArchivePicked(_, ticket, _) = *action else {
                        return Task::none();
                    };
                    self.send_client(ClientEvent::Account(
                        key,
                        CoreEvent::User(UserAction::Favorites(Box::new(Action::CancelArchive(
                            ticket,
                        )))),
                    ))
                }
                _ => Task::none(),
            };
        }
        // Reject old image/font generations before any shell side effects: cover fallback,
        // font registration/refusal, banner clock changes, or follow-up image scans.
        if let UiMessage::Images(completion) = &message
            && !self.local.media.images.accepts(completion)
        {
            return Task::none();
        }
        // What the screen shows can change with a snapshot, a hover and the window focus;
        // the images it then wants are asked for after the message is handled (and again when
        // a failed one's retry is due, or focus woke them).
        // A game's cover that failed or was refused (#1523) makes its tile want the icon at
        // once, not at the next unrelated message (a refusal schedules no retry).
        let game_picture_failed = matches!(
            &message,
            UiMessage::Images(crate::images::Message::Loaded { url, result: Err(_), .. })
                if url.path().contains("/game-icons/")
        );
        // DM hover only changes one animated avatar. Keep the normal channel
        // dwell actions, but skip the whole-window image and camera scans.
        let dm_hover = match &message {
            UiMessage::Main(main::Message::Hover(target) | main::Message::Unhover(target))
                if matches!(
                    target,
                    main::media::Hovered::Dm(_) | main::media::Hovered::RailDm(_)
                ) && matches!(
                    self.local.media.hovered,
                    None | Some(main::media::Hovered::Dm(_) | main::media::Hovered::RailDm(_))
                ) =>
            {
                Some(self.local.media.hovered)
            }
            _ => None,
        };
        let main_scan = match &message {
            UiMessage::Main(event) => Some(main::media::requires_scan(
                self.local.media.hovered,
                event,
            )),
            _ => None,
        };
        let images_may_change = game_picture_failed
            || main_scan.unwrap_or_else(|| {
                matches!(
                    message,
                    UiMessage::Snapshot(_)
                        | UiMessage::Window(_)
                        | UiMessage::ImagesDue
                        | UiMessage::BannerDwell
                        // A flag's raster arrived: whether it waves, and the next jobs.
                        | UiMessage::FlagRastered(_)
                        // The "Name style" card's picks (its preview plays the banner picked) and
                        // tiles in view.
                        | UiMessage::Settings(settings::Message::Profile(
                            settings::profile::Message::NameStyle(_)
                        ))
                        // The Banners tab's pictures, and the one under the pointer (member
                        // cosmetics plan Task 31).
                        | UiMessage::GuildSettings(entity_settings::guild::Message::Banners(_))
                        // Banners are decoded for the monitor's scale factor.
                        | UiMessage::WindowLifecycle(LifecycleEvent::Window(
                            _,
                            window::Event::Rescaled(_)
                        ))
                )
            });
        // Whether the call view can still be on screen (Camera spec §9).
        let call_view_may_change = main_scan != Some(false) && matches!(
            message,
            UiMessage::Snapshot(_)
                | UiMessage::Main(_)
                | UiMessage::Window(_)
                | UiMessage::WindowLifecycle(_)
        );
        // Whether the window can have been shown, hidden, minimised or restored.
        let visibility_may_change = matches!(
            message,
            UiMessage::WindowLifecycle(_) | UiMessage::WindowCommand(_)
        );
        self.local.call.on_screen = self.lifecycle.shown();
        let snapshot = matches!(message, UiMessage::Snapshot(_));
        let task = self.handle(message);
        if let Some(previous) = dm_hover {
            return Task::batch([task, self.follow_dm_avatar(previous)]);
        }
        let task = if snapshot {
            Task::batch([task, self.follow_front(), self.follow_title_bar()])
        } else {
            task
        };
        self.follow_startup();
        let watched = self.visible() && self.app.machine.ui.window_focused;
        if let Some(user_theme) = &mut self.user_theme {
            user_theme.watch(watched);
        }
        let task = Task::batch([task, self.follow_theme_worn()]);
        let task = if call_view_may_change {
            Task::batch([task, self.follow_cameras()])
        } else {
            task
        };
        let task = if visibility_may_change {
            Task::batch([task, self.follow_visibility()])
        } else {
            task
        };
        if images_may_change {
            Task::batch([task, self.request_images(), self.request_previews()])
        } else {
            task
        }
    }

    /// Recomputes the theme from the store and the reported scheme ([`app_theme`]), publishes
    /// it for the overlay, and puts the user's own CSS theme over it for the window. The next
    /// frame draws with it.
    fn refresh_theme(&mut self) -> Task<UiMessage> {
        let base = app_theme(self.appearance(), self.system);
        set_main_window_theme(base);
        let over = Surroundings {
            base,
            reduced_motion: main::media::reduced_motion(self.appearance()),
            viewport: self.window_size,
            app_font: flaxative_core::selectors::settings_pages::app_font(self.appearance()),
        };
        let Some(user_theme) = &mut self.user_theme else {
            self.theme = base;
            if self.font_without_theme != over.app_font {
                self.font_without_theme = over.app_font;
                if over.app_font == AppFontKind::System {
                    crate::theme::user_fonts::wear(&[], &[], &[], 400, false, over.app_font);
                } else {
                    crate::theme::user_fonts::take_off();
                }
            }
            return Task::none();
        };
        self.theme = user_theme.follow(over);
        let pictures = user_theme.prepare_pictures();
        self.local.settings.custom_theme = Some(user_theme.model());
        pictures.map(|message| UiMessage::Settings(settings::Message::CustomTheme(message)))
    }

    /// Settings → Themes → "Custom theme", and the answers for it.
    fn custom_theme(&mut self, message: settings::custom_theme::Message) -> Task<UiMessage> {
        if matches!(&message, settings::custom_theme::Message::ResetOptions) {
            self.local.call.voice_chat_width = None;
        }
        let Some(user_theme) = &mut self.user_theme else {
            return Task::none();
        };
        let answer = user_theme
            .update(message, &self.files, self.dialogs.as_deref())
            .map(|message| UiMessage::Settings(settings::Message::CustomTheme(message)));
        Task::batch([answer, self.refresh_theme()])
    }

    /// Tells the store when the window becomes hidden or minimised, or visible again, so that
    /// playing videos are held while nobody can see them (`useHiddenPlaybackGuard.ts`,
    /// #420). Wayland does not report minimising: there only hiding counts.
    fn follow_visibility(&mut self) -> Task<UiMessage> {
        let visible = self.visible();
        if visible == self.visible_told {
            return Task::none();
        }
        self.visible_told = visible;
        self.send(CoreEvent::User(UserAction::WindowVisible(visible)))
    }

    /// Tells the store when the user's CSS theme goes on or off: the tray offers to turn off
    /// the one worn.
    fn follow_theme_worn(&mut self) -> Task<UiMessage> {
        let worn = self.user_theme.as_ref().is_some_and(UserTheme::is_worn);
        if worn == self.theme_told {
            return Task::none();
        }
        self.theme_told = worn;
        self.send(CoreEvent::User(UserAction::Shell(
            ShellAction::CustomTheme(worn),
        )))
    }

    fn visible(&self) -> bool {
        self.lifecycle.shown() && !self.lifecycle.minimized()
    }

    /// The call view's camera tiles are gone from the screen (another channel, the chat over
    /// the call, a settings screen, a hidden window): the store hears that none is shown,
    /// once (Camera spec §9). While the call view is on screen it reports for itself.
    fn follow_cameras(&mut self) -> Task<UiMessage> {
        self.local.call.on_screen = self.lifecycle.shown();
        match main::call::hide_cameras(&mut self.local.call, &self.app) {
            Some(action) => self.send(CoreEvent::User(action)),
            None => Task::none(),
        }
    }

    /// Asks `LocalFiles` for the pictures of the image files new in the upload trays
    /// (#782), each once.
    fn request_previews(&mut self) -> Task<UiMessage> {
        use main::composer::attachments::{PREVIEW_COVER, PREVIEW_MAX_BYTES};
        let Some(files) = &self.local_files else {
            return Task::none();
        };
        let wanted = self.local.media.previews.wanted(&self.app);
        Task::batch(wanted.into_iter().map(|file| {
            let file_id = file.id;
            Task::perform(
                files.preview(file, PREVIEW_MAX_BYTES, PREVIEW_COVER),
                move |picture| UiMessage::Preview { file_id, picture },
            )
        }))
    }

    fn follow_dm_avatar(&mut self, previous: Option<main::media::Hovered>) -> Task<UiMessage> {
        use main::media::Hovered;
        let media = &mut self.local.media;
        if previous == media.hovered {
            return Task::none();
        }
        let animated = |target| {
            let Some(Hovered::Dm(id) | Hovered::RailDm(id)) = target else {
                return None;
            };
            let row = flaxative_core::selectors::sidebar::dm_row(&self.app, id)?;
            match row.avatar {
                flaxative_core::selectors::DmAvatar::User(flaxative_core::Avatar::Remote(
                    image,
                )) => image.animated,
                _ => None,
            }
        };
        // Remove just one occurrence. Another surface may play the same URL.
        if let Some(old) = animated(previous)
            && let Some(index) = media.playing.iter().position(|url| *url == old)
        {
            media.playing.swap_remove(index);
        }
        let Some(url) = animated(media.hovered) else {
            return Task::none();
        };
        let request = media.images.request(&url);
        media.playing.push(url);
        request.map(UiMessage::Images)
    }

    /// Asks for every image the screen wants now ([`main::media::wanted`]), and those of the
    /// rail groups of the other accounts ([`main::media::rail_group_wanted`], review of PR
    /// #1383); the store of images loads each URL once. Only the main screen shows entity
    /// images. It also tells the core the member list's row window when it changed
    /// ([`main::member_list::report_shown`]), from the same model.
    fn request_images(&mut self) -> Task<UiMessage> {
        // The window's zoom and monitor factor for the name checks, before anything else:
        // a name is drawn in its font only once it passed at the zoom times every factor the
        // window may be redrawn at (second re-check, should-fix 6).
        self.local
            .fonts
            .set_window_scale(scale_factor(&self.app), self.local.media.monitor_scale);
        // Entity pictures at the window's density, as the web app asks for them at its
        // device pixel ratio (#213): 320 px avatars and icons on a 2x display.
        let density = main::media::banner_scale(&self.app, &self.local.media);
        self.local.media.images.set_density(density);
        // With one account its group is the shown one; while one is being added, every
        // listed account's group is beside it.
        let mut others: Vec<url::Url> = rail_model(&self.client)
            .groups
            .iter()
            .filter(|group| group.key != self.shown)
            .flat_map(main::media::rail_group_wanted)
            .collect();
        // A call that rings on another account shows its caller's picture (plan Task 30).
        if let Some((_, incoming)) =
            main::calls::incoming::client_model(&self.client).filter(|(key, _)| *key != self.shown)
            && let flaxative_core::Avatar::Remote(image) = incoming.avatar
        {
            others.push(image.still);
        }
        if !matches!(self.app.session.auth, Auth::LoggedIn { .. }) {
            self.local.media.playing.clear();
            self.local.member_list.forget_report();
            if others.is_empty() {
                return Task::none();
            }
            return Task::batch(
                self.local
                    .media
                    .images
                    .request_all(others.iter())
                    .into_iter()
                    .map(|task| task.map(UiMessage::Images)),
            );
        }
        let model = main_model(&self.app, &self.local, self.theme);
        // The rows the community's member list shows, told to the core when they changed
        // (member list ranges spec §5.3, #195): its ranges follow them. From this pass, which
        // follows every message that can move the list (a scroll, a resize, "Show all", a
        // snapshot that changes the list or the channel), never from a view.
        let report = main::member_list::report_shown(
            &self.app,
            model.members.as_ref(),
            &mut self.local.member_list,
        )
        .map_or_else(Task::none, |action| self.send(CoreEvent::User(action)));
        let (mut still, mut animated) = main::media::wanted(&model, &self.app, &self.local);
        if !window_fullscreen(&self.app, &self.local)
            && let Some(tabs) = self
                .client
                .machine
                .settings
                .as_ref()
                .map(|settings| &settings.desktop_tabs)
                .filter(|tabs| tabs.enabled)
        {
            for tab in &tabs.tabs {
                if tab.group.is_some_and(|id| {
                    tabs.groups.iter().any(|group| group.id == id && group.collapsed)
                }) {
                    continue;
                }
                if let Some((_, account)) = self
                    .client
                    .accounts
                    .iter()
                    .find(|(key, _)| *key == tab.account)
                    && let Some(url) = desktop_tab_icon_url(account, tab.channel)
                {
                    still.push(url);
                }
            }
        }
        if !window_fullscreen(&self.app, &self.local)
            && let Some((channel, state)) = self
                .client
                .machine
                .settings
                .as_ref()
                .and_then(|settings| {
                    let tabs = &settings.desktop_tabs;
                    if !main::media::split_right_visible(tabs) {
                        return None;
                    }
                    let split = tabs.split?;
                    let left = tabs.tabs.iter().find(|tab| tab.id == split.left)?;
                    let right = tabs.tabs.iter().find(|tab| tab.id == split.right)?;
                    if left.account != right.account || right.account != self.shown {
                        return None;
                    }
                    let channel = self.app.channels.by_id.get(&right.channel)?;
                    if !matches!(
                        channel.r#type,
                        fluxer_proto::ChannelType::GuildText
                            | fluxer_proto::ChannelType::GuildAnnouncement
                            | fluxer_proto::ChannelType::AnnouncementThread
                            | fluxer_proto::ChannelType::PublicThread
                            | fluxer_proto::ChannelType::PrivateThread
                            | fluxer_proto::ChannelType::Dm
                            | fluxer_proto::ChannelType::GroupDm
                            | fluxer_proto::ChannelType::DmPersonalNotes
                    ) {
                        return None;
                    }
                    Some((right.channel, self.local.split_messages.get(&right.id)?))
                })
        {
            let (split_still, split_animated) =
                main::media::split_messages_wanted(&self.app, channel, state, true);
            still.extend(split_still);
            // These enter the same cache sweep as the main pane, so repeated URLs share the
            // existing decoded owner and the loading message is never requested separately.
            animated.extend(split_animated);
        }
        still.extend(others);
        // Settings → Accounts shows every account's avatar (multi-instance plan Task 22).
        if self.app.ui.settings == Some(flaxative_core::SettingsTab::Accounts) {
            still.extend(settings::accounts::wanted(&settings::accounts::model(
                &self.client,
            )));
        }
        // The whole set at once: these are the images in view, which no load evicts.
        let mut tasks: Vec<Task<UiMessage>> = self
            .local
            .media
            .images
            .request_all(still.iter().chain(&animated))
            .into_iter()
            .map(|task| task.map(UiMessage::Images))
            .collect();
        tasks.push(report);
        // The soundboard's animations no longer shown are dropped at once (#1525).
        let sounds = main::media::soundboard_animations(&self.app, &self.local);
        self.local.media.retain_soundboard_animations(&sounds);
        // The banners, from the accounts' media hosts only (member cosmetics plan): the open
        // Banners tab's (Task 31), the cosmetics picker's (Task 30) and the member list's
        // (Task 26) still pictures, in view as well, since asked for after the set above;
        // those no longer asked for are dropped.
        let (banners, banner_animation) =
            main::media::banners_to_request(&model, &self.app, &self.local);
        tasks.extend(
            main::media::request_banners(&mut self.local.media.images, &banners)
                .into_iter()
                .map(|task| task.map(UiMessage::Images)),
        );
        // The hovered banner's animation, the tab picture's or the member-list row's
        // (Task 27), through the restricted loader as well: one at a time, dropped once the
        // pointer has left it; it ticks the clock while it is loaded.
        tasks.push(
            main::media::request_banner_animation(
                &mut self.local.media.images,
                banner_animation.as_ref(),
            )
            .map(UiMessage::Images),
        );
        // The game icons of the member list's rows near its viewport (game icons client
        // plan Task 6), through the restricted loader: only on a server with game icons (no
        // row has a slot otherwise), each once; a refused one is never asked again.
        let game_icons = main::media::game_pictures_wanted(&model, &self.app, &self.local);
        tasks.extend(
            main::media::request_game_pictures(&mut self.local.media.images, &game_icons)
                .into_iter()
                .map(|task| task.map(UiMessage::Images)),
        );
        // The open cosmetics picker's preview plays from its first frame when it starts, at
        // the window's clock read then (it stands still while nothing plays).
        let started = self.started;
        self.local.media.follow_preview(
            main::media::picker_animation_wanted(&self.app, &self.local),
            || started.elapsed(),
        );
        // The flags' rasters from the art loaded so far (flag banners, #1528), whether one
        // waves (the clock runs only then), and the picker's preview's start.
        tasks.extend(
            main::media::prepare_flags(&model, &self.app, &mut self.local)
                .into_iter()
                .map(|job| job.task().map(UiMessage::FlagRastered)),
        );
        let preview_flag = main::media::picker_flag(&self.app, &self.local).filter(|_| {
            crate::screens::entity_settings::guild::banners::animation_allowed(&self.app)
        });
        self.local
            .media
            .follow_flag_preview(preview_flag, || started.elapsed());
        self.local.media.flag_waving = main::media::flag_waving(&model, &self.app, &self.local);
        // The hovered row's banner waiting for the pointer to rest: the shell wakes then.
        self.local.media.dwell_due = main::media::banner_dwell_due(&model, &self.app, &self.local);
        let mut animated = animated;
        animated.extend(banner_animation);
        self.local.media.playing = animated;
        // The name fonts of the member list's rows near its viewport, through the restricted
        // loader (member cosmetics plan Task 29), and the cosmetics picker's while it shows
        // (Task 30): every one, a few on their way at a time, those shown first (no cap:
        // Charles, 2026-11-27). Each arrival is an update, and so a frame asking for the next.
        for font in main::media::fonts_to_request(&model, &self.app, &self.local) {
            self.local.fonts.asked(&font);
            tasks.push(
                self.local
                    .media
                    .images
                    .request_restricted(&font.url, crate::images::RestrictedKind::Font)
                    .map(UiMessage::Images),
            );
        }
        // Each name drawn in a name font is first checked in it by the loader, off the UI
        // thread (hostile-server review, finding 2): the member list's rows near the viewport
        // and the user's own name in the open picker.
        // At the window's scale (the zoom times the monitor's factor), which is what the size
        // a name is drawn at depends on; a change asks every name again (cosmetics re-check,
        // finding 5).
        let mut names = main::media::wanted_names(&model, &self.local);
        names.extend(main::media::picker_wanted_names(&self.app, &self.local));
        for (font, name) in names {
            while let Some((bytes, asked, scale)) = self.local.fonts.name_to_check(&font, &name) {
                tasks.push(
                    self.local
                        .media
                        .images
                        .check_font_text(bytes, asked, scale)
                        .map(UiMessage::Fonts),
                );
            }
        }
        Task::batch(tasks)
    }

    fn handle(&mut self, message: UiMessage) -> Task<UiMessage> {
        match message {
            UiMessage::Images(message) => {
                // A member name font's bytes go on to the font registry (Task 29); a font held
                // back after crashes is said once (cosmetics re-check, finding 3).
                let font = match &message {
                    crate::images::Message::FontLoaded {
                        url,
                        result: Ok(bytes),
                        ..
                    } => Some((url.clone(), bytes.clone())),
                    crate::images::Message::FontLoaded {
                        result: Err(error), ..
                    } => {
                        main::media::font_refused(&mut self.local, error);
                        None
                    }
                    _ => None,
                };
                // A banner animation that arrives plays from its first frame from now, not
                // from the hover's start (spec §5.9; PR #1489 review).
                let banner = match &message {
                    crate::images::Message::Loaded { url, result: Ok(_), .. }
                        if self.local.media.images.is_animated_banner(url) =>
                    {
                        Some(url.clone())
                    }
                    _ => None,
                };
                self.local.media.images.update(message);
                if let Some(url) = banner {
                    self.local.media.elapsed = self.started.elapsed();
                    self.local.media.banner_arrived(url);
                }
                font.and_then(|(url, bytes)| self.local.fonts.arrived(&url, bytes))
                    .map_or_else(Task::none, |task| task.map(UiMessage::Fonts))
            }
            UiMessage::Fonts(message) => {
                self.local.fonts.update(message);
                Task::none()
            }
            UiMessage::Preview { file_id, picture } => {
                self.local.media.previews.loaded(file_id, picture);
                Task::none()
            }
            UiMessage::ImagesDue
            | UiMessage::BarrierTick
            | UiMessage::ActivityTick
            | UiMessage::WallpaperFrame
            | UiMessage::Highlighted
            | UiMessage::StartupDue => Task::none(),
            UiMessage::ToastDue => {
                self.local.account.messages.now_unix = now_unix();
                self.local
                    .account
                    .menus
                    .sync(self.local.account.messages.now_unix);
                self.local
                    .account
                    .invite
                    .sync_clock(self.local.account.messages.now_unix);
                Task::none()
            }
            UiMessage::FlagRastered(done) => {
                self.local.media.flags.finish(done);
                Task::none()
            }
            UiMessage::BannerDwell => {
                self.local.media.elapsed = self.started.elapsed();
                self.local.media.videos.now = self.local.media.elapsed;
                Task::none()
            }
            UiMessage::Tick(now) => {
                self.local.media.elapsed = now.saturating_duration_since(self.started);
                self.local.media.videos.now = self.local.media.elapsed;
                Task::none()
            }
            UiMessage::Copy(text) => iced::clipboard::write(text),
            UiMessage::WindowCommand(WindowCommand::TurnOffTheme) => {
                self.custom_theme(settings::custom_theme::Message::Enable(false))
            }
            UiMessage::WindowCommand(command) => {
                let ops = self.lifecycle.command(&command);
                self.perform(ops)
            }
            UiMessage::SystemScheme(mode) => {
                self.system = Some(mode);
                self.refresh_theme()
            }
            UiMessage::WindowSystem(id, system) => {
                if let Some(system) = system
                    && self.lifecycle.window() == Some(id)
                {
                    self.lifecycle.set_system(system);
                }
                Task::none()
            }
            UiMessage::WindowLifecycle(event) => {
                // The monitor's scale factor, for the size banners are decoded at (member
                // cosmetics spec §7): reported when it changes, asked when the window opens.
                // The window's height, for the guild banner's cap (#208).
                let mut resized = Task::none();
                let mut activity_images = Task::none();
                if let LifecycleEvent::Window(
                    _,
                    window::Event::Opened { size, .. } | window::Event::Resized(size),
                ) = &event
                    && size.height > 0.0
                {
                    let previous_width = self.local.media.window_width;
                    self.local.media.window_height = Some(size.height);
                    self.local.media.window_width = Some(size.width);
                    let activity_visible = |width| {
                        main::friends::active_now_visible(
                            &self.app,
                            &self.local.account.friends,
                            width,
                        )
                    };
                    if activity_visible(Some(size.width)) && !activity_visible(previous_width) {
                        activity_images = self.request_images();
                    }
                    self.window_size = *size;
                    if let Some(user_theme) = &mut self.user_theme {
                        resized = user_theme.resized(*size).map(|message| {
                            UiMessage::Settings(settings::Message::CustomTheme(message))
                        });
                    }
                }
                let scale = match &event {
                    LifecycleEvent::Window(_, window::Event::Rescaled(scale)) => {
                        self.local.media.monitor_scale = Some(*scale);
                        // Before the next view: a name is drawn in its font only once it
                        // passed at this factor too (second re-check, should-fix 6).
                        self.local
                            .fonts
                            .set_window_scale(scale_factor(&self.app), Some(*scale));
                        Task::none()
                    }
                    LifecycleEvent::Window(id, window::Event::Opened { .. }) => {
                        let id = *id;
                        window::scale_factor(id).map(move |scale| {
                            UiMessage::WindowLifecycle(LifecycleEvent::Window(
                                id,
                                window::Event::Rescaled(scale),
                            ))
                        })
                    }
                    _ => Task::none(),
                };
                let reopened = matches!(
                    event,
                    LifecycleEvent::Window(_, window::Event::Opened { .. })
                ) && self.lifecycle.opening();
                // iced measures the window in the zoom's pixels: the lifecycle turns them
                // into the window's own (#1214).
                self.lifecycle.set_zoom(scale_factor(self.appearance()));
                let ops = self.lifecycle.event(event);
                let ops = self.perform(ops);
                if reopened {
                    // A new window's widgets start afresh: the keyboard focus goes where
                    // typing starts, as at the first start.
                    Task::batch([ops, focus_for(&self.app), scale, resized, activity_images])
                } else {
                    Task::batch([ops, scale, resized, activity_images])
                }
            }
            UiMessage::TitleBar(message) => self.title_bar(message),
            UiMessage::Core(event) => self.send(event),
            // Unwrapped at the top of `update`.
            UiMessage::ForAccount(..) => Task::none(),
            UiMessage::Client(action) => self.send_client(ClientEvent::Client(action)),
            UiMessage::Main(main::Message::SplitAction(action)) => self.send_client(
                ClientEvent::Client(ClientAction::DesktopTab(action)),
            ),
            UiMessage::Main(main::Message::SplitMessages { tab_id, message }) => {
                self.split_message(tab_id, message)
            }
            UiMessage::DesktopTabNew => self.new_desktop_tab(),
            UiMessage::DesktopTabMenu(id) => {
                self.local.desktop_tab_menu = id;
                self.local.desktop_tab_group_menu = None;
                Task::none()
            }
            UiMessage::DesktopTabMenuAction(action) => {
                self.local.desktop_tab_menu = None;
                self.local.desktop_tab_group_menu = None;
                self.send_client(ClientEvent::Client(ClientAction::DesktopTab(action)))
            }
            UiMessage::DesktopTabGroupMenu(id) => {
                self.local.desktop_tab_menu = None;
                self.local.desktop_tab_group_menu = id;
                Task::none()
            }
            UiMessage::DesktopTabGroupMenuAction(action) => {
                self.local.desktop_tab_menu = None;
                self.local.desktop_tab_group_menu = None;
                self.send_client(ClientEvent::Client(ClientAction::DesktopTab(action)))
            }
            UiMessage::AccountRemoval(message) => {
                use settings::accounts::Message as Removal;
                match message {
                    Removal::Remove(key) => {
                        self.local.removing_account = Some(key);
                        Task::none()
                    }
                    Removal::ConfirmRemove(key) => {
                        self.local.removing_account = None;
                        self.send_client(ClientEvent::Client(ClientAction::Remove(key)))
                    }
                    Removal::CancelRemove
                    | Removal::SwitchTo(_)
                    | Removal::Move { .. }
                    | Removal::LogOut(_)
                    | Removal::AddAccount => {
                        self.local.removing_account = None;
                        Task::none()
                    }
                }
            }
            // A press in the rail beside the account being added: the adding is given up,
            // then the press goes to the rail's account (plan Task 21).
            UiMessage::LeaveAdding { then } => self.leave_adding(then),
            UiMessage::Snapshot(client) => {
                let step_before = Step::of(&self.app);
                let channel_before = self.local.account.messages.channel();
                let editing_before = self.local.account.messages.composer.editing();
                let shown_before = self.shown;
                let tab_notice_before = self.client.machine.ui.ordinary_tab_notice;
                let previous_call = main::call::pip::call_channel(&self.app);
                self.show(client);
                let ordinary_notice = self.client.machine.ui.ordinary_tab_notice
                    .filter(|notice| Some(*notice) != tab_notice_before && notice.0 == self.shown)
                    .map(|(_, _, notice)| notice);
                use flaxative_core::desktop_tabs::OrdinaryRouteNotice;
                if ordinary_notice == Some(OrdinaryRouteNotice::CapRefused) {
                    self.show_toast("You can have up to 9 tabs open. Close one to open another.");
                }
                let ordinary_focus = ordinary_notice == Some(OrdinaryRouteNotice::FocusComposer);
                // The window-wide drafts of the account that left go with it (#1379).
                let left = if self.shown == shown_before {
                    Task::none()
                } else {
                    let mut actions = self.local.settings.leave_account();
                    actions.extend(self.local.soundboard.leave_account());
                    // Community settings' Soundboard tab of the account that left: its
                    // dialogs close with the answers they wait for, which the shell drops
                    // (#1573 review).
                    if let Some(left) = self.parked.get_mut(&shown_before) {
                        actions.extend(left.guild_settings.soundboard.leave_account());
                    }
                    Task::batch(actions.into_iter().map(|action| {
                        self.send_client(ClientEvent::Account(
                            shown_before,
                            CoreEvent::User(action),
                        ))
                    }))
                };
                let themed = self.refresh_theme();
                self.local.media.videos.now = self.started.elapsed();
                self.local.media.videos.sync(&self.app);
                // A replaced or removed member's own banner the image cache forgot
                // (`Effect::ForgetMedia`) leaves the UI's pixels too.
                self.local.media.images.sync_forgotten();
                self.local.login.sync(&self.app);
                main::account_state::prefill(&self.client, &mut self.local.login);
                // The confirm of "Remove this account" lasts while that account's login
                // screen is shown.
                if !matches!(
                    main::account_state::state(&self.client),
                    Some(main::account_state::AccountState::Rejected { key, .. })
                        if self.local.removing_account == Some(key)
                ) {
                    self.local.removing_account = None;
                }
                self.local.account.messages.now_unix = now_unix();
                // A new camera toast joins the menus' toast before its clock starts.
                main::sync_camera(&mut self.local, &self.app);
                self.local
                    .account
                    .menus
                    .sync(self.local.account.messages.now_unix);
                // The invite modal's "Copied" (#604).
                self.local
                    .account
                    .invite
                    .sync_clock(self.local.account.messages.now_unix);
                self.local.account.messages.sync(&self.app);
                self.local
                    .account
                    .threads
                    .sync(&self.app, &self.local.account.messages);
                // The picker of a thread panel's composer closes with the panel.
                if self.local.expressions.is_open()
                    && !main::expressions::shown(&self.app, &self.local.expressions)
                {
                    self.local.expressions.close();
                    main::expression_buttons(&mut self.local);
                }
                // A voice key held whose action is no longer armed or available lets go
                // now, not on the next input (Desktop shell Task 35).
                let ring_elsewhere = self.ring_elsewhere().is_some();
                self.local.voice_keys.set_ring_elsewhere(ring_elsewhere);
                let released = self.local.voice_keys.sync(&self.app);
                let voice_released = Task::batch(self.voice_events(released));
                if self.shown != shown_before {
                    self.local.call.reset_stage();
                }
                let joined_chat = (self.shown == shown_before)
                    .then(|| main::joined_voice_chat(&mut self.local, &self.app, previous_call))
                    .flatten()
                    .map(|action| self.send(CoreEvent::User(action)));
                self.local.call.sync(&self.app);
                self.local.soundboard.sync(&self.app);
                self.local.account.friends.sync(&self.app);
                // Opening Moderation asks for the names of the banners it blocks.
                let settings_told: Vec<Task<UiMessage>> = self
                    .local
                    .account
                    .guild_settings
                    .sync(&self.app)
                    .into_iter()
                    .map(|action| self.send(CoreEvent::User(action)))
                    .collect();
                // The sheet goes for good once its community or the capability does; while it
                // shows, its "Your banner" card asks for what it lists (personal name banners).
                let sheet_told: Vec<Task<UiMessage>> = main::modals::community_profile::sync(
                    &mut self.local.account.community_profile,
                    &self.app,
                )
                .into_iter()
                .map(|action| self.send(CoreEvent::User(action)))
                .collect();
                // The card's hover ends once no picker shows.
                let picker_open = main::media::picker_open(&self.app, &self.local).is_some();
                main::personal_banner::sync_hover(&mut self.local.media, picker_open);
                // A Banners tab picture's hover ends with the tab (review of PR #1487).
                entity_settings::guild::banners::sync_hover(&mut self.local.media, &self.app);
                // The identity check's field takes the keyboard when it opens (Server
                // administration 33), so a password typed never reaches the composer.
                let sudo_focus = self.local.sudo.sync(&self.app).map(operation::focus);
                // Account → "Change password": its first field takes the keyboard when the
                // modal opens (Settings plan, Task 15).
                let password_focus =
                    settings::account::focus(&mut self.local.settings.account, &self.app)
                        .map(operation::focus);
                // The username modal's field takes the keyboard, its text selected, when the
                // modal opens (Profile plan, Task 10).
                let username_focus = self
                    .local
                    .settings
                    .username
                    .sync(&self.app)
                    .map(|id| operation::focus(id).chain(operation::select_all(id)));
                self.local.account.duplicate_channel.sync(&self.app);
                // "Add note": the full profile's note takes the keyboard once known (#629).
                let note_focus = self
                    .local
                    .account
                    .profile_modal
                    .sync(&self.app)
                    .map(operation::focus);
                // The picked group icon's preview (#383).
                let icon = self
                    .local
                    .account
                    .dms
                    .take_icon_request(&self.app)
                    .map(|request| self.for_shown(read_group_icon(self.files.as_ref(), request)));
                // The new community's picked icon, for its preview (Daily use 34b).
                let guild_icon = self
                    .local
                    .account
                    .add_guild
                    .take_icon_request(&self.app)
                    .map(|request| self.for_shown(read_guild_icon(self.files.as_ref(), request)));
                // The forum's cards on screen, for their previews and unread counts.
                let visible = self
                    .local
                    .account
                    .forum
                    .sync(&self.app, self.local.account.messages.now_unix)
                    .map(|action| self.send(CoreEvent::User(action)));
                let told: Vec<Task<UiMessage>> = settings::sync(&mut self.local.settings, &self.app)
                        .into_iter()
                        // The invite cards the message view can show, asked for once
                        // (Daily use 34a).
                        .chain(crate::widgets::message_content::invite::unresolved(&self.app))
                        // The texts of the text files the message view previews (#377).
                        .chain(crate::widgets::message_content::text_preview::wanted(&self.app))
                        .map(|action| self.send(CoreEvent::User(action)))
                        .collect();
                let fullscreen = self.follow_fullscreen();
                // A row picked in the settings search's results, once its tab is open (#1252).
                let reveal = settings::search::take_reveal(
                    &mut self.local.settings.search,
                    &self.app,
                )
                .map(|target| {
                    settings::search::reveal(target)
                        .map(|message| UiMessage::Settings(settings::Message::Search(message)))
                });
                let window = Task::batch(
                    told.into_iter()
                        .chain(settings_told)
                        .chain(sheet_told)
                        .chain([fullscreen, themed])
                        .chain(reveal),
                );
                let focus = if Step::of(&self.app) != step_before {
                    focus_for(&self.app)
                } else if self.local.account.messages.channel() != channel_before {
                    // Another channel: the expression picker of the last one closes, and
                    // typing goes to its composer.
                    self.local.expressions.close();
                    main::expression_buttons(&mut self.local);
                    if ordinary_focus {
                        keybinds::composer_editor(&self.app, &self.local).map_or(Task::none(), operation::focus)
                    } else {
                        operation::focus(composer::EDITOR_ID)
                    }
                } else if ordinary_focus {
                    keybinds::composer_editor(&self.app, &self.local).map_or(Task::none(), operation::focus)
                } else if self.local.account.messages.composer.editing() != editing_before {
                    // An inline edit opened (typing goes to its box) or closed (back to the
                    // composer).
                    if self.local.account.messages.composer.editing().is_some() {
                        operation::focus(composer::EDIT_EDITOR_ID)
                    } else {
                        operation::focus(composer::EDITOR_ID)
                    }
                } else {
                    Task::none()
                };
                // The quick switcher's search field takes the keyboard when it opens; the
                // composer gets it back when it closes; its results follow the selection.
                let switcher = self.local.switcher.sync(&self.app);
                let switcher_focus = switcher.focus.and_then(|focus| match focus {
                    main::quick_switcher::Focus::Input => {
                        Some(operation::focus(main::quick_switcher::INPUT_ID))
                    }
                    // The composer in use, while it takes text.
                    main::quick_switcher::Focus::Composer => {
                        keybinds::composer_editor(&self.app, &self.local).map(operation::focus)
                    }
                });
                let switcher_scroll = switcher.scroll.map(|y| {
                    operation::scroll_to(
                        main::quick_switcher::LIST_ID,
                        main::quick_switcher::scroll_offset(y),
                    )
                });
                // A new-post composer that opened takes the keyboard into its title.
                let forum_focus = self
                    .local
                    .account
                    .forum
                    .composer
                    .take_focus()
                    .map(operation::focus);
                // Files pasted, dropped or picked into a composer: Enter is to send them, so
                // it takes the keyboard (#661). Not while a modal (the alert about refused
                // files) is over it.
                let attachment_focus = main::take_attachment_focus(&mut self.local)
                    .filter(|_| main::open_modals(&self.local, &self.app).is_empty())
                    .map(|at| operation::focus(at.editor_id()));
                Task::batch(
                    [left, voice_released, window, focus]
                        .into_iter()
                        .chain(joined_chat)
                        .chain(attachment_focus)
                        .chain(switcher_focus)
                        .chain(switcher_scroll)
                        .chain(visible)
                        .chain(forum_focus)
                        .chain(icon)
                        .chain(guild_icon)
                        .chain(sudo_focus)
                        .chain(username_focus)
                        .chain(password_focus)
                        .chain(note_focus),
                )
            }
            UiMessage::Startup(message) => Task::batch(
                startup::update(message)
                    .into_iter()
                    .map(|action| self.send(CoreEvent::User(action))),
            ),
            UiMessage::Login(login::Message::Forgot(message))
                if let Some(key) = login::forgot::copy_text(&message, &self.app) =>
            {
                // The new key's "Copy" (#1350): read on the press only, cleared later (#1469).
                self.copy_secret(key)
            }
            UiMessage::Login(message) => {
                let today = login::today(&self.app);
                let actions = login::update(&mut self.local.login, message, &self.app, today);
                // Login actions are ordered: SetInstance must reach the runtime before
                // Identify, browser sign-in or a registration/recovery request. When the
                // queue is full, defer the remaining actions together, not in separate tasks.
                self.send_all(
                    actions
                        .into_iter()
                        .map(|action| ClientEvent::Account(self.shown, CoreEvent::User(action)))
                        .collect(),
                )
            }
            UiMessage::Main(main::Message::Voice(main::voice_panel::Message::CopyEndpoint(
                endpoint,
            ))) => iced::clipboard::write(endpoint),
            // The participant menu's "Copy device ID" (Settings plan Task 20); it closes.
            UiMessage::Main(main::Message::ParticipantMenu(
                main::participant_menu::Message::CopyDeviceId(connection),
            )) => {
                self.local.participant_menu = None;
                iced::clipboard::write(connection)
            }
            // The stream details panel's "Copy" (#1166): its rows as plain text.
            UiMessage::Main(main::Message::StreamDetails(
                main::call::stream_details::Message::Copy,
            )) => match main::call::stream_details::copy_text(&self.app) {
                Some(text) => iced::clipboard::write(text),
                None => Task::none(),
            },
            // The thread menu's "Copy link" and "Copy thread ID" (Text chat 44); the menu
            // closes.
            UiMessage::Main(main::Message::Threads(main::threads::Message::Menu(
                main::threads::menu::Message::Copy(text),
            ))) => {
                self.local.account.threads.menu = None;
                iced::clipboard::write(text)
            }
            // Ctrl+C with message text selected (#946).
            UiMessage::Main(main::Message::TextSelection(
                crate::widgets::text_selection::Root::Copy,
            )) => match main::selected_text(&self.local, &self.app) {
                Some(text) => iced::clipboard::write(text.into_string()),
                None => Task::none(),
            },
            // The message menu's "Copy": the text selected when it opened; the menu closes.
            UiMessage::Main(
                main::Message::Messages(main::messages::Message::Actions(
                    main::message_actions::Message::CopySelection,
                ))
                | main::Message::Threads(main::threads::Message::Panel(
                    main::threads::panel::Message::Chat(main::messages::Message::Actions(
                        main::message_actions::Message::CopySelection,
                    )),
                )),
            ) => match self
                .local
                .account
                .messages
                .actions
                .menu
                .take()
                .and_then(|menu| menu.copy)
            {
                Some(text) => iced::clipboard::write(text.into_string()),
                None => Task::none(),
            },
            // The lightbox's "Copy link" (Text chat 22), with the original's toast
            // (`copyMediaLinkToClipboard`, `MediaViewerModal.tsx:583-586`, #638).
            UiMessage::Main(main::Message::MediaViewer(main::media_viewer::Message::CopyLink(
                url,
            ))) => {
                self.show_toast(flaxative_core::chat::attachment_actions::LINK_COPIED);
                iced::clipboard::write(url)
            }
            UiMessage::Main(main::Message::InAccount(key, message)) => {
                self.in_account(key, *message)
            }
            UiMessage::Main(main::Message::ForAccount(key, message)) => {
                self.for_account(key, *message)
            }
            UiMessage::Main(main::Message::AddAccount) => self.add_account(),
            // #1576: kept by the client with the account's record; nothing comes forward.
            UiMessage::Main(main::Message::SetRailCollapsed { key, collapsed }) => self
                .send_client(ClientEvent::Client(ClientAction::SetCollapsed {
                    key,
                    collapsed,
                })),
            UiMessage::Main(main::Message::Inbox(main::inbox::Message::PasteFavorites(view))) => {
                self.for_shown(iced::clipboard::read().map(move |text| {
                    let action = flaxative_core::chat::favorites::Action::Links(
                        view,
                        text.unwrap_or_default(),
                    );
                    UiMessage::Main(main::Message::Inbox(main::inbox::Message::Favorites(
                        Box::new(action),
                    )))
                }))
            }
            UiMessage::Main(main::Message::Inbox(main::inbox::Message::PickArchive(
                view,
                actor,
            ))) => {
                use flaxative_core::chat::favorites::{Action, ArchiveTicket};
                if !actor.matches(&self.app)
                    || !self.app.chat.inbox.favorites.can_pick_archive(view)
                {
                    return Task::none();
                }
                let ticket = ArchiveTicket::default();
                let begin = Action::BeginArchive(view, ticket.clone());
                let picked = main::inbox::favorites::archive::pick(
                    view,
                    ticket,
                    self.dialogs.as_deref(),
                    Arc::clone(&self.files),
                );
                self.send(CoreEvent::User(UserAction::Favorites(Box::new(begin))))
                    .chain(
                        self.for_shown(
                            picked.map(|msg| UiMessage::Main(main::Message::Inbox(msg))),
                        ),
                    )
            }
            UiMessage::Main(main::Message::Inbox(main::inbox::Message::PickFavorites(view))) => {
                let limit = flaxative_core::chat::limits(&self.app).max_attachment_size;
                self.for_shown(
                    main::inbox::favorites::pick(
                        view,
                        self.dialogs.as_deref(),
                        Arc::clone(&self.files),
                        limit,
                    )
                    .map(|msg| UiMessage::Main(main::Message::Inbox(msg))),
                )
            }
            UiMessage::Main(main::Message::VoiceChatResized(width))
                if self.local.call.server_voice_chat_open
                    && main::voice_chat::uses_server_chat(
                        &self.app,
                        self.local.account.voice_chat_preview,
                    ) =>
            {
                let _ = main::update(
                    &mut self.local,
                    main::Message::VoiceChatResized(width),
                    &self.app,
                );
                self.custom_theme(settings::custom_theme::Message::VoiceChatResized(width))
            }
            UiMessage::Main(main::Message::SidebarResized(width))
                if self.theme.skin().is_some_and(|skin| skin.sizes_sidebar()) =>
            {
                self.custom_theme(settings::custom_theme::Message::SidebarResized(width))
            }
            UiMessage::Main(message) => {
                // The animation clock moves only on a frame, and stands still while nothing
                // plays: a hover is stamped with the window's clock read now, so what it
                // starts plays from its first frame (PR #1489 review).
                self.local.media.elapsed = self.started.elapsed();
                self.local.media.videos.now = self.local.media.elapsed;
                let previous = self.local.media.hovered;
                // Only this explicit ordinary UI origin can acquire the shared tab intent.
                // The same UserAction emitted by search, voice, notification or history is not it.
                let ordinary_channel = match &message {
                    main::Message::SelectChannel(channel) => Some(*channel),
                    _ => None,
                }.filter(|_| self.client.machine.settings.as_ref().is_some_and(|settings|
                    settings.desktop_tabs.enabled && !settings.desktop_tabs.pending_new_tab));
                let actions = main::update(&mut self.local, message, &self.app);
                if previous != self.local.media.hovered {
                    self.local
                        .media
                        .transition_guild(previous, main::media::reduced_motion(&self.app));
                }
                let card_files: Vec<Task<UiMessage>> = self
                    .personal_banner_files()
                    .into_iter()
                    .map(|task| self.for_shown(task))
                    .collect();
                // A cropped group icon is named for the store (Daily use 37a).
                if let Some(png) = main::dms::group_settings::take_crop_output(
                    &mut self.local.account.dms.settings,
                ) && let Some(files) = &self.local_files
                {
                    let file = files.keep_pasted(png.as_ref().clone());
                    let _ = main::dms::update(
                        &mut self.local.account.dms,
                        main::dms::Message::Settings(main::dms::group_settings::Message::Cropped(
                            file,
                        )),
                        &self.app,
                    );
                }
                let window = self.follow_fullscreen();
                // The upload dialog's file work answers the account that asked (#1379).
                let read = self.local.soundboard.take_file_request().map(|request| {
                    self.for_shown(read_sound_file(self.files.as_ref(), request, to_popout))
                });
                let pick = self
                    .local
                    .soundboard
                    .take_pick_request()
                    .and_then(|request| {
                        self.dialogs.as_deref().map(|dialogs| {
                            self.for_shown(pick_sound_file(dialogs, request, to_popout))
                        })
                    });
                let outline = self.local.soundboard.take_outline_request().map(|request| {
                    self.for_shown(outline_sound(self.files.as_ref(), request, to_popout))
                });
                let trim = self.local.soundboard.take_trim_request().map(|request| {
                    self.for_shown(trim_sound(self.files.as_ref(), request, to_popout))
                });
                let paste = main::take_paste_request(&mut self.local)
                    .map(|at| self.for_shown(self.paste(at)));
                // A new community's picked icon is read for its crop step, and the cropped
                // icon named for the store (#604).
                let guild_icon_read = self
                    .local
                    .account
                    .add_guild
                    .take_icon_request(&self.app)
                    .map(|request| self.for_shown(read_guild_icon(self.files.as_ref(), request)));
                let guild_icon_cropped = self
                    .local
                    .account
                    .add_guild
                    .take_crop_output()
                    .zip(self.local_files.as_ref())
                    .map(|(png, files)| {
                        let file = files.keep_pasted(png.as_ref().clone());
                        Task::done(UiMessage::Main(main::Message::AddGuild(
                            main::modals::add_guild::Message::Cropped(file),
                        )))
                    });
                // "Upload icon" of a new community (Daily use 34b).
                let guild_icon = if self.local.account.add_guild.take_pick_request() {
                    match (self.dialogs.as_deref(), &self.local_files) {
                        (Some(dialogs), Some(files)) => {
                            Some(self.for_shown(pick_guild_icon(dialogs, files.clone())))
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                // "Paste from clipboard" of a template import (#1533): the document is read
                // whole and goes straight to the store, never into a text field.
                let template_paste = self.local.account.add_guild.take_paste_request().then(|| {
                    self.for_shown(iced::clipboard::read().map(|text| {
                        UiMessage::Main(main::Message::AddGuild(
                            main::modals::add_guild::Message::DocumentPasted(text),
                        ))
                    }))
                });
                // The expression picker's rail scrolls its list; an opened picker takes
                // the keyboard focus into its search field.
                let scroll = self.local.expressions.take_scroll().map(|(id, y)| {
                    operation::scroll_to(
                        id,
                        iced::widget::scrollable::AbsoluteOffset {
                            x: None,
                            y: Some(y),
                        },
                    )
                });
                let focus = self
                    .local
                    .expressions
                    .take_focus()
                    .then(|| operation::focus(main::expressions::SEARCH_ID));
                // Enter in the new post's title moves to its body (Text chat 46).
                let forum_focus = self
                    .local
                    .account
                    .forum
                    .composer
                    .take_focus()
                    .map(operation::focus);
                // A community members page's "…" opens its page-number field (#777 item 1).
                let jump_focus = self
                    .local
                    .account
                    .members_page
                    .take_focus()
                    .then(|| operation::focus(main::members_page::JUMP_ID));
                // A search results' "…" opens its page-number field (#395).
                let search_jump_focus = self
                    .local
                    .account
                    .search
                    .take_focus()
                    .then(|| operation::focus(main::search::results::JUMP_ID));
                // A click on the full profile's note edits it (Daily use 38).
                let note_focus = self
                    .local
                    .account
                    .profile_modal
                    .take_focus()
                    .map(operation::focus);
                Task::batch(
                    actions
                        .into_iter()
                        .map(|action| match action {
                            UserAction::SelectChannel(channel) if ordinary_channel == Some(channel) => {
                                self.send_client(ClientEvent::Client(ClientAction::DesktopTab(
                                    flaxative_core::desktop_tabs::DesktopTabAction::NavigateOrdinary {
                                        account: self.shown,
                                        channel,
                                    },
                                )))
                            }
                            other => self.send(CoreEvent::User(other)),
                        })
                        .chain(read)
                        .chain(pick)
                        .chain(outline)
                        .chain(trim)
                        .chain(paste)
                        .chain(guild_icon)
                        .chain(guild_icon_read)
                        .chain(guild_icon_cropped)
                        .chain(template_paste)
                        .chain(scroll)
                        .chain(focus)
                        .chain(forum_focus)
                        .chain(note_focus)
                        .chain(jump_focus)
                        .chain(search_jump_focus)
                        .chain(card_files)
                        .chain([window]),
                )
            }
            UiMessage::GuildSettings(message) => {
                // A banner's picture under the pointer plays (member cosmetics plan Task 31).
                if let entity_settings::guild::Message::Banners(
                    entity_settings::guild::banners::Message::Hover(id, entered),
                ) = &message
                {
                    let target = main::media::Hovered::Nameplate(*id);
                    // The clock stands still while nothing plays: the hover is stamped with
                    // the window's clock read now, as on the main screen (UI review
                    // finding 3).
                    self.local.media.elapsed = self.started.elapsed();
                    if *entered {
                        self.local.media.hover(target);
                    } else {
                        self.local.media.unhover(target);
                    }
                }
                let actions = entity_settings::guild::update(
                    &mut self.local.account.guild_settings,
                    message,
                    &self.app,
                );
                let files: Vec<Task<UiMessage>> = self
                    .guild_settings_files()
                    .into_iter()
                    .map(|task| self.for_shown(task))
                    .collect();
                Task::batch(
                    actions
                        .into_iter()
                        .map(|action| self.send(CoreEvent::User(action)))
                        .chain(files),
                )
            }
            UiMessage::Sudo(message) => {
                let actions = main::modals::sudo::update(&mut self.local.sudo, message, &self.app);
                Task::batch(
                    actions
                        .into_iter()
                        .map(|action| self.send(CoreEvent::User(action))),
                )
            }
            UiMessage::Transfer(message) => {
                let actions = main::modals::transfer_ownership::update(message, &self.app);
                Task::batch(
                    actions
                        .into_iter()
                        .map(|action| self.send(CoreEvent::User(action))),
                )
            }
            UiMessage::ChannelSettings(message) => {
                let actions = entity_settings::channel::update_with(
                    &mut self.local.account.channel_settings,
                    message,
                    &self.app,
                );
                // "Create invite" opens the invite modal afresh (Server administration 30).
                main::modals::invite::open_on(&mut self.local.account.invite, &actions);
                // "Add override" focuses its popout's search (Server administration 31).
                let focus = self
                    .local
                    .account
                    .channel_settings
                    .permissions
                    .take_focus()
                    .then(|| operation::focus(entity_settings::channel::add_override::SEARCH_ID));
                Task::batch(
                    actions
                        .into_iter()
                        .map(|action| self.send(CoreEvent::User(action)))
                        .chain(focus),
                )
            }
            UiMessage::Settings(settings::Message::CustomTheme(message)) => {
                self.custom_theme(message)
            }
            UiMessage::Settings(message) => {
                // The "Your banner" card's picture under the pointer plays (personal name
                // banners), stamped with the window's clock read now.
                if let settings::Message::Profile(settings::profile::Message::YourBanner(
                    main::personal_banner::Message::Hover(entered),
                )) = &message
                {
                    self.local.media.elapsed = self.started.elapsed();
                    if *entered {
                        self.local.media.hover(main::media::Hovered::PersonalBanner);
                    } else {
                        self.local
                            .media
                            .unhover(main::media::Hovered::PersonalBanner);
                    }
                }
                settings::apply_local(&mut self.local.settings, &message);
                let outcome = settings::update_with(&mut self.local.settings, message, &self.app);
                // The answers of its file work are for the account shown now (#1379).
                let outcome = self.settings_outcome(outcome);
                let files: Vec<Task<UiMessage>> = self
                    .personal_banner_files()
                    .into_iter()
                    .map(|task| self.for_shown(task))
                    .collect();
                Task::batch([outcome].into_iter().chain(files))
            }
            UiMessage::Window(event) => match event {
                WindowEvent::Focused => {
                    // Failed images load again on focus, at most once per 15 s
                    // (`wakeRecoveriesOnAttention`); `update` requests them after this.
                    self.local.media.images.wake_on_focus();
                    // The reduced-motion setting is read again (Settings spec §10.2).
                    main::media::set_system_reduced_motion(read_reduced_motion(
                        self.motion.as_ref(),
                    ));
                    // And the store's GIFV playback with it (#1228).
                    Task::batch([
                        self.send(CoreEvent::User(UserAction::SystemReducedMotion(
                            main::media::system_reduced_motion(),
                        ))),
                        self.send(CoreEvent::User(UserAction::WindowFocus(true))),
                        self.refresh_theme(),
                    ])
                }
                WindowEvent::Unfocused => {
                    // Nothing counts as hovered behind another window (`useHover.ts:56-75`),
                    // unless "Stay fully interactive when unfocused" (Settings plan Task 19).
                    if !main::media::playback_allowed_unfocused(&self.app) {
                        self.local.media.unhover_all();
                    }
                    // The voice keys held let go (`KeybindManager.ts:889-893`).
                    let released = self.local.voice_keys.release_all();
                    let mut tasks = self.voice_events(released);
                    tasks.push(self.send(CoreEvent::User(UserAction::WindowFocus(false))));
                    Task::batch(tasks)
                }
                // The voice keys first; a press they took (or its key repeat) goes no
                // further.
                WindowEvent::Input {
                    input,
                    captured,
                    then,
                } => {
                    let ring_elsewhere = self.ring_elsewhere().is_some();
                    self.local.voice_keys.set_ring_elsewhere(ring_elsewhere);
                    let keybinds::Fed { events, took } =
                        self.local.voice_keys.feed(&self.app, input, captured);
                    let mut tasks = self.voice_events(events);
                    if !took && let Some(crate::message::Then(then)) = then {
                        tasks.push(self.update(UiMessage::Window(*then)));
                    }
                    Task::batch(tasks)
                }
                // Tab: the composer takes the focus when no widget has it (Daily use 35).
                // While Settings → Keybinds records, its recorder has every key (Desktop
                // shell 36): Tab moves no focus and no chord runs.
                WindowEvent::FocusNext | WindowEvent::FocusPrevious | WindowEvent::Chord { .. }
                    if self.app.machine.shell.recording.is_some() =>
                {
                    Task::none()
                }
                WindowEvent::FocusNext => self.tab(),
                WindowEvent::TabFocused(focus) => {
                    let context = keybinds::context(&self.app, &self.local, focus, false);
                    // The composer in use (the channel's or the thread panel's), unless a
                    // barrier stands in its place.
                    let editor = keybinds::composer_editor(&self.app, &self.local);
                    match (keybinds::tab(&context, editor.is_some()), editor) {
                        (keybinds::Tab::Composer, Some(editor)) => operation::focus(editor),
                        _ => operation::focus_next(),
                    }
                }
                // Which widget has the keyboard decides what a chord does (Daily use 35).
                WindowEvent::Chord {
                    chord,
                    captured,
                    code,
                    text,
                } => iced::advanced::widget::operate(keybinds::focused()).map(move |focus| {
                    UiMessage::Window(WindowEvent::ChordIn {
                        chord,
                        captured,
                        code,
                        text: text.clone(),
                        focus,
                    })
                }),
                WindowEvent::ChordIn {
                    chord,
                    captured,
                    code,
                    text,
                    focus,
                } => {
                    let context = keybinds::context(&self.app, &self.local, focus, captured);
                    match keybinds::route(chord, &context, code, text) {
                        keybinds::Route::Command(command) => self.keybind(command),
                        // A key no widget took and no keybind wants goes on as before.
                        keybinds::Route::Key { code, text } => {
                            self.update(UiMessage::Window(WindowEvent::Key {
                                code,
                                pressed: true,
                                text,
                            }))
                        }
                        keybinds::Route::Drop => Task::none(),
                    }
                }
                // A removal's confirm is over everything else (review of #1455, findings 1
                // and 3): Escape gives it up, and leaves the settings open.
                // The voice message modal: Escape is its Cancel (voice messages spec §5.2).
                WindowEvent::Escape
                    if flaxative_core::selectors::voice_note::voice_modal(&self.app).is_some() =>
                {
                    self.send(CoreEvent::User(UserAction::VoiceNote(
                        flaxative_core::chat::voice_note::VoiceNoteAction::CloseModal,
                    )))
                }
                WindowEvent::Escape if self.local.removing_account.is_some() => {
                    self.local.removing_account = None;
                    Task::none()
                }
                WindowEvent::Escape
                    if self.app.ui.settings.is_some()
                        && self.local.settings.removing_account.is_some() =>
                {
                    self.local.settings.removing_account = None;
                    Task::none()
                }
                // The quick switcher is over the screen (Daily use 35).
                WindowEvent::Escape if self.app.switcher.open => self.send(CoreEvent::User(
                    UserAction::Switcher(flaxative_core::SwitcherAction::Close),
                )),
                // Escape hides the drop overlay first (`UploadManager.tsx`).
                WindowEvent::Escape if self.local.account.messages.composer.drop.escape() => {
                    Task::none()
                }
                WindowEvent::FocusPrevious => operation::focus_previous(),
                WindowEvent::Escape if self.local.participant_menu.is_some() => {
                    self.local.participant_menu = None;
                    Task::none()
                }
                WindowEvent::Escape if self.local.account.menus.close() => Task::none(),
                WindowEvent::Escape if self.local.account.members_page.close() => Task::none(),
                WindowEvent::Escape if self.local.account.add_guild.menu.take().is_some() => {
                    Task::none()
                }
                // "Crop community icon" over "Create a community" (#604).
                WindowEvent::Escape if self.local.account.add_guild.close_crop() => Task::none(),
                // "Voice connection confirmation" (#1539): Escape is "Do nothing".
                WindowEvent::Escape
                    if flaxative_core::voice::connection_confirm(&self.app).is_some() =>
                {
                    self.send(CoreEvent::User(UserAction::ConfirmVoiceConnection(
                        flaxative_core::voice::VoiceConnectionChoice::Cancel,
                    )))
                }
                // A developer-mode "Debug …" dialog (#1243).
                WindowEvent::Escape if self.app.record_debug.is_some() => {
                    self.send(CoreEvent::User(UserAction::CloseRecordDebug))
                }
                // The voice refusal and moderation failure alerts (Daily use 36).
                WindowEvent::Escape
                    if flaxative_core::voice::voice_refusal(&self.app).is_some() =>
                {
                    self.send(CoreEvent::User(UserAction::DismissVoiceError))
                }
                WindowEvent::Escape
                    if flaxative_core::voice::moderation_failure(&self.app).is_some() =>
                {
                    self.send(CoreEvent::User(UserAction::DismissModerationFailure))
                }
                // The camera's notice modal, then "Camera preview" under it, then the camera
                // menu (Camera plan, Task 14).
                WindowEvent::Escape if main::camera_preview::notice_modal(&self.app).is_some() => {
                    self.send(CoreEvent::User(UserAction::DismissVoiceError))
                }
                WindowEvent::Escape if self.app.voice.camera.preview_open() => {
                    self.send(CoreEvent::User(UserAction::Camera(
                        flaxative_core::voice::camera::CameraAction::ClosePreview,
                    )))
                }
                WindowEvent::Escape if self.local.camera.menu.is_some() => {
                    self.local.camera.menu = None;
                    Task::none()
                }
                WindowEvent::Escape if self.local.stream_menu.is_some() => {
                    self.local.stream_menu = None;
                    Task::none()
                }
                // A stream's spectators popout (Daily use 38).
                WindowEvent::Escape if self.local.spectators.escape() => Task::none(),
                // The stream details panel (#1166).
                WindowEvent::Escape if self.app.voice.details.is_open() => {
                    self.send(CoreEvent::User(UserAction::CloseStreamDetails))
                }
                WindowEvent::Escape if self.local.screenshare.menu.is_some() => {
                    self.local.screenshare.menu = None;
                    Task::none()
                }
                WindowEvent::Escape if self.local.account.messages.composer.close_menu() => {
                    Task::none()
                }
                WindowEvent::Escape
                    if self.local.account.threads.panel.chat.composer.close_menu() =>
                {
                    Task::none()
                }
                WindowEvent::Escape if self.local.expressions.close() => {
                    main::expression_buttons(&mut self.local);
                    match main::active_composer(&self.app, &self.local) {
                        Some(main::ComposerAt::Panel) => {
                            operation::focus(main::threads::panel::EDITOR_ID)
                        }
                        _ => operation::focus(composer::EDITOR_ID),
                    }
                }
                // The custom status modal, then the status popout (Daily use 32).
                WindowEvent::Escape if self.local.account.status.close_modal() => Task::none(),
                WindowEvent::Escape if self.app.presence.popout_open => {
                    self.update(UiMessage::Main(main::Message::StatusPopout(
                        main::status_popout::Message::Close,
                    )))
                }
                WindowEvent::Escape if self.local.call.pip_menu.is_some() => {
                    self.local.call.pip_menu = None;
                    Task::none()
                }
                // Escape leaves a video's fullscreen (Text chat 67), then the call's, as the
                // browser's does.
                WindowEvent::Escape if Players::escape(&self.app).is_some() => {
                    match Players::escape(&self.app) {
                        Some(action) => self.send(CoreEvent::User(action)),
                        None => Task::none(),
                    }
                }
                WindowEvent::Escape if self.local.call.escape() => self.follow_fullscreen(),
                // `LayerManager.ts:38-53`: Escape closes the top popout.
                // The settings' dialog closes before the settings do.
                WindowEvent::Escape
                    if self.app.ui.settings.is_some() && self.local.settings.encoder_controls =>
                {
                    self.local.settings.encoder_controls = false;
                    Task::none()
                }
                WindowEvent::Escape
                    if self.app.ui.settings.is_some()
                        && self.local.settings.chat_group.is_some() =>
                {
                    self.local.settings.chat_group = None;
                    Task::none()
                }
                // The lightbox is over everything: Escape closes it first.
                WindowEvent::Escape if self.app.chat.media.lightbox.is_some() => {
                    self.send(CoreEvent::User(UserAction::CloseMedia))
                }
                WindowEvent::Escape if self.app.profiles.open.is_some() => {
                    self.send(CoreEvent::User(UserAction::CloseProfile))
                }
                // The DM modals (#383): "Crop group icon" over the group settings, the group
                // settings, then "Select friends".
                WindowEvent::Escape if self.local.account.dms.settings.is_some() => {
                    let cropping = self
                        .local
                        .account
                        .dms
                        .settings
                        .as_ref()
                        .is_some_and(|form| form.crop.is_some());
                    let message = if cropping {
                        main::dms::group_settings::Message::CropCancel
                    } else {
                        main::dms::group_settings::Message::Cancel
                    };
                    self.update(UiMessage::Main(main::Message::Dms(
                        main::dms::Message::Settings(message),
                    )))
                }
                WindowEvent::Escape
                    if main::dms::friend_picker::model(
                        &self.app,
                        &self.local.account.dms.query,
                    )
                    .is_some() =>
                {
                    self.update(UiMessage::Main(main::Message::Dms(
                        main::dms::Message::Picker(main::dms::friend_picker::Message::Cancel),
                    )))
                }
                // Community settings: the crop step and the image alert close first, then
                // the screen (the store flashes the bar instead while it is dirty). The user
                // settings, when open, are drawn over them (`screen`) and close first.
                WindowEvent::Escape
                    if self.app.admin.guild_settings.is_some()
                        && self.app.ui.settings.is_none() =>
                {
                    let actions = entity_settings::guild::escape(
                        &mut self.local.account.guild_settings,
                        &self.app,
                    )
                    .unwrap_or_else(|| {
                        vec![UserAction::Admin(
                            flaxative_core::AdminAction::CloseSettings,
                        )]
                    });
                    Task::batch(
                        actions
                            .into_iter()
                            .map(|action| self.send(CoreEvent::User(action))),
                    )
                }
                // Channel settings: the confirm over them closes first, then the screen
                // (Server administration 29).
                WindowEvent::Escape
                    if self.app.admin.channel_settings.is_some()
                        && self.app.ui.settings.is_none() =>
                {
                    // The invite modal over them closes first (Server administration 30).
                    if main::modals::invite::model(&self.app, &self.local.account.invite).is_some()
                    {
                        let actions = main::modals::invite::update(
                            &mut self.local.account.invite,
                            main::modals::invite::Message::Close,
                            &self.app,
                        );
                        return Task::batch(
                            actions
                                .into_iter()
                                .map(|action| self.send(CoreEvent::User(action))),
                        );
                    }
                    let actions = entity_settings::channel::escape_with(
                        &mut self.local.account.channel_settings,
                        &self.app,
                    );
                    Task::batch(
                        actions
                            .into_iter()
                            .map(|action| self.send(CoreEvent::User(action))),
                    )
                }
                // Settings → Profile: the crop step, then the refused-image alert, close
                // before the settings (Profile plan, Task 9).
                WindowEvent::Escape
                    if self.app.ui.settings.is_some()
                        && settings::profile::takes_escape(
                            &self.local.settings.profile,
                            &self.app,
                        ) =>
                {
                    let actions =
                        settings::profile::escape(&mut self.local.settings.profile, &self.app)
                            .unwrap_or_default();
                    Task::batch(
                        actions
                            .into_iter()
                            .map(|action| self.send(CoreEvent::User(action))),
                    )
                }
                // The settings search's query goes before the settings (#1252).
                WindowEvent::Escape
                    if self.app.ui.settings.is_some() && self.local.settings.search.clearable() =>
                {
                    settings::search::clear(&mut self.local.settings.search);
                    Task::none()
                }
                WindowEvent::Escape if self.app.ui.settings.is_some() => {
                    self.send(CoreEvent::User(UserAction::CloseSettings))
                }
                // Selected message text (#946).
                WindowEvent::Escape if main::clear_text_selection(&mut self.local) => Task::none(),
                // Last, the soundboard closes, else the channel is marked read (Daily use
                // 35).
                WindowEvent::Escape => {
                    let actions =
                        keybinds::escape_last(&mut self.local, &self.app, self.escape_guild);
                    Task::batch(
                        actions
                            .into_iter()
                            .map(|action| self.send(CoreEvent::User(action))),
                    )
                }
                // Community settings → Soundboard takes a dropped file (#1573).
                WindowEvent::FileDropped(path)
                    if self.app.ui.settings.is_none()
                        && entity_settings::guild::soundboard::open_guild(&self.app).is_some() =>
                {
                    use entity_settings::guild::{Message, soundboard};
                    let taken = self.update(UiMessage::GuildSettings(Message::Soundboard(
                        soundboard::Message::Dropped(path),
                    )));
                    // The rest of this drop's files arrive before this: only the first is
                    // taken.
                    Task::batch([
                        taken,
                        Task::done(UiMessage::GuildSettings(Message::Soundboard(
                            soundboard::Message::DropEnded,
                        ))),
                    ])
                }
                WindowEvent::FileDropped(path) if self.local.soundboard.upload.is_some() => self
                    .update(UiMessage::Main(main::Message::Soundboard(
                        main::soundboard::Message::Upload(
                            main::soundboard::upload::Message::Dropped(path),
                        ),
                    ))),
                WindowEvent::FileDropped(path) => {
                    let taken = self.app.ui.settings.is_none()
                        && self.local.account.messages.channel().is_some();
                    let drop = &mut self.local.account.messages.composer.drop;
                    if !taken {
                        // No composer takes it, but the drag is over all the same: the
                        // overlay must not come up with the next channel.
                        drop.left();
                        Task::none()
                    } else if drop.dropped(path) {
                        // The rest of this drop's files arrive before this.
                        Task::done(UiMessage::Window(WindowEvent::DropsEnded))
                    } else {
                        Task::none()
                    }
                }
                // The Soundboard tab's drop zone lights up (#1573).
                WindowEvent::FileHovered
                    if self.app.ui.settings.is_none()
                        && entity_settings::guild::soundboard::open_guild(&self.app).is_some() =>
                {
                    self.local.account.guild_settings.soundboard.dragging = true;
                    Task::none()
                }
                WindowEvent::FileHovered => {
                    if self.app.ui.settings.is_none() && self.local.soundboard.upload.is_none() {
                        self.local.account.messages.composer.drop.hover();
                    }
                    Task::none()
                }
                WindowEvent::FilesHoveredLeft => {
                    self.local.account.guild_settings.soundboard.dragging = false;
                    self.local.account.messages.composer.drop.left();
                    Task::none()
                }
                WindowEvent::Modifiers(modifiers) => {
                    self.local.voice_keys.set_modifiers(modifiers);
                    // Shift skips the Unblock confirm of Settings → Blocked users.
                    self.local.settings.shift = modifiers.shift();
                    self.local
                        .account
                        .messages
                        .composer
                        .drop
                        .modifiers(modifiers.shift());
                    self.update(UiMessage::Main(main::Message::Expressions(
                        main::expressions::Message::Modifiers(modifiers),
                    )))
                }
                WindowEvent::DropsEnded => {
                    let drop = self.drop_files();
                    self.for_shown(drop)
                }
                WindowEvent::Key {
                    code,
                    pressed,
                    text,
                } => {
                    if pressed
                        && self.app.ui.settings.is_none()
                        && let Some(action) =
                            self.local
                                .media
                                .videos
                                .key(&self.app, code, text.as_deref())
                    {
                        // The video player under the pointer (or in fullscreen) takes its keys.
                        self.send(CoreEvent::User(action))
                    } else if pressed
                        && self.app.ui.settings.is_none()
                        && let Some(action) = self.local.media.audio.key(&self.app, code)
                    {
                        // The audio card under the pointer takes ← and → (Daily use 37a).
                        self.send(CoreEvent::User(action))
                    } else if let Some(text) = text
                        && self.app.ui.settings.is_none()
                        && let Some(at) = main::typing_target(&self.app, &self.local)
                    {
                        // A printable key while no composer is focused starts a message in
                        // the one in use (the channel's, or the thread panel's), unless a
                        // barrier stands in its place (Daily use 37b).
                        let (view, editor) = match at {
                            main::ComposerAt::Channel => {
                                (&mut self.local.account.messages, composer::EDITOR_ID)
                            }
                            main::ComposerAt::Panel => (
                                &mut self.local.account.threads.panel.chat,
                                main::threads::panel::EDITOR_ID,
                            ),
                        };
                        // While a message is edited inline, the edit box takes it (#400).
                        let editor = view.composer.typing_editor(editor);
                        let actions = view
                            .channel()
                            .map(|channel| view.composer.type_text(&text, channel))
                            .unwrap_or_default();
                        Task::batch(
                            actions
                                .into_iter()
                                .map(|action| self.send(CoreEvent::User(action)))
                                .chain([operation::focus(editor)]),
                        )
                    } else {
                        Task::none()
                    }
                }
                // The runtime is gone: the daemon ends.
                WindowEvent::Close => {
                    let ops = self.lifecycle.quit();
                    self.perform(ops)
                }
            },
        }
    }

    fn view(&self, _window: window::Id) -> Element<'_, UiMessage> {
        // What the view fixes when it is built is drawn with this frame's theme.
        set_view_theme(self.theme);
        crate::theme::set_view_scheme(self.system);
        self.draw_window()
    }

    /// What the window draws: the client, through [`view_client`] (multi-instance plan
    /// Task 19). [`TestDaemon::view`] draws the same.
    /// The channel header keeps its update and inbox buttons here, as under the system's
    /// title bar ([`title_bar::bar_drawn`]).
    fn draw(&self) -> Element<'_, UiMessage> {
        title_bar::set_bar_drawn(false);
        self.with_pictures(view_client(&self.client, &self.local))
    }

    /// `window` on the theme's colour for the whole client, between the pictures of the user's
    /// CSS theme: its wallpaper behind and its texture over them.
    fn with_pictures<'a>(&self, window: Element<'a, UiMessage>) -> Element<'a, UiMessage> {
        let window = container(window)
            .style(crate::theme::skin::surface(Part::App, |_| {
                container::Style::default()
            }))
            .into();
        match self.user_theme.as_ref().and_then(UserTheme::pictures) {
            Some(pictures) => {
                let moving = self.user_theme.as_ref().is_some_and(UserTheme::moving);
                wallpaper::around(window, pictures, &self.local.media.frames, moving)
            }
            None => window,
        }
    }

    /// [`Shell::draw`] dressed as [`Shell::chrome`] says: under the client's title bar, with
    /// its resize band (#1500); the bar then holds the update and inbox buttons, which the
    /// header leaves out. [`TestDaemon::view_window`] draws the same.
    fn draw_window(&self) -> Element<'_, UiMessage> {
        // The first frame (`--time-startup`, #96): this view is drawn right after.
        self.first_frame.fire();
        let chrome = self.chrome();
        title_bar::set_bar_drawn(chrome.bar());
        self.with_pictures(title_bar::chrome(
            view_client(&self.client, &self.local),
            chrome,
            bar(&self.app, &self.local, &self.product, &self.version_line),
            UiMessage::TitleBar,
        ))
    }

    /// Whether the window has the system's title bar: "Use the system title bar" as chosen,
    /// else as the desktop decides ([`Handed::tiling`]).
    fn system_title_bar(&self) -> bool {
        system_title_bar(&self.app, self.tiling)
    }

    /// How the window is dressed now (#1500). The system's title bar is the one the window
    /// has ([`Shell::decorated`]) once it is open: a change of the setting that could not be
    /// applied does not take the client's bar away.
    fn chrome(&self) -> Chrome {
        Chrome {
            system_title_bar: self.decorated.unwrap_or_else(|| self.system_title_bar()),
            maximized: self.lifecycle.maximized(),
            fullscreen: window_fullscreen(&self.app, &self.local),
            transparent: self
                .transparent
                .unwrap_or_else(|| opens_transparent(self.round_corners, self.system_title_bar())),
            zoom: zoom_percent(self.appearance()),
        }
    }

    /// Applies "Use the system title bar" to the open window when it changed: its decorations
    /// are turned on or off (iced 0.14 can, `window::toggle_decorations`).
    fn follow_title_bar(&mut self) -> Task<UiMessage> {
        let (Some(id), Some(decorated)) = (self.lifecycle.window(), self.decorated) else {
            return Task::none();
        };
        let wanted = self.system_title_bar();
        if wanted == decorated {
            return Task::none();
        }
        self.decorated = Some(wanted);
        self.perform(vec![WindowOp::ToggleDecorations(id)])
    }

    /// What the title bar or the resize band asked (#1500), for the open window.
    fn title_bar(&mut self, message: title_bar::Message) -> Task<UiMessage> {
        use flaxative_core::{Dir, NavAction};
        // The bar's own buttons do what their keys and the header's buttons do.
        match message {
            title_bar::Message::Back => {
                return self.keybind(keybinds::Command::Navigate(NavAction::History(
                    Dir::Previous,
                )));
            }
            title_bar::Message::Forward => {
                return self.keybind(keybinds::Command::Navigate(NavAction::History(Dir::Next)));
            }
            title_bar::Message::Inbox => {
                return self.update(UiMessage::Main(main::Message::ToggleInbox));
            }
            title_bar::Message::Update => {
                return self.update(UiMessage::Main(main::Message::Update(
                    flaxative_core::update::UpdateAction::ButtonClicked,
                )));
            }
            _ => {}
        }
        let Some(id) = self.lifecycle.window() else {
            return Task::none();
        };
        let op = match message {
            title_bar::Message::Minimize => WindowOp::Minimize(id),
            title_bar::Message::ToggleMaximize => WindowOp::ToggleMaximize(id),
            // As the system's close button: the store's rules say what a close does.
            title_bar::Message::Close => {
                return self.update(UiMessage::WindowLifecycle(LifecycleEvent::Window(
                    id,
                    window::Event::CloseRequested,
                )));
            }
            title_bar::Message::Resize(edge) => WindowOp::DragResize(id, edge),
            title_bar::Message::Back
            | title_bar::Message::Forward
            | title_bar::Message::Inbox
            | title_bar::Message::Update => return Task::none(),
            gesture => match self.gesture.update(gesture, Instant::now()) {
                Some(title_bar::Action::Drag) => WindowOp::Drag(id),
                Some(title_bar::Action::ToggleMaximize) => WindowOp::ToggleMaximize(id),
                Some(title_bar::Action::ShowMenu) => WindowOp::ShowSystemMenu(id),
                None => return Task::none(),
            },
        };
        self.perform(vec![op])
    }

    /// Whether the animation clock (`window::frames()`) runs: only while the window is visible
    /// (not hidden or known to be minimised), and an animation that is shown has loaded,
    /// a video needs it, or the update button spins.
    fn clock_running(&self) -> bool {
        let media = &self.local.media;
        self.visible()
            && (media.images.any_animated(media.playing.iter())
                || media.guild_animating()
                || media.flag_waving
                || media.videos.needs_clock(&self.app)
                || main::update_button::spinning(&self.app)
                || (startup::shown(&self.app) && !main::media::reduced_motion(&self.app))
                || awaits_first_frame(&self.app, &media.frames)
                // The voice message modal's playhead.
                || matches!(
                    flaxative_core::selectors::voice_note::voice_modal(&self.app),
                    Some(flaxative_core::selectors::voice_note::VoiceModalModel::Reviewing {
                        playing: true,
                        ..
                    })
                ))
    }

    /// Starts, advances or ends the start-up screen's connection-issues timer.
    fn follow_startup(&mut self) {
        if startup::shown(&self.app) {
            let now = Instant::now();
            let since = *self.startup_since.get_or_insert(now);
            self.local.startup_waited = now.saturating_duration_since(since);
        } else {
            self.startup_since = None;
            self.local.startup_waited = Duration::ZERO;
        }
    }

    /// The window follows the call view's or a video's fullscreen.
    fn follow_fullscreen(&mut self) -> Task<UiMessage> {
        let ops = self
            .lifecycle
            .fullscreen(window_fullscreen(&self.app, &self.local));
        self.perform(ops)
    }

    /// Carries out the lifecycle's decisions, in order.
    fn perform(&mut self, ops: Vec<WindowOp>) -> Task<UiMessage> {
        if let Some(recorded) = &mut self.recorded {
            recorded.extend(ops.iter().cloned());
        }
        Task::batch(ops.into_iter().map(|op| self.perform_one(op)))
    }

    fn perform_one(&mut self, op: WindowOp) -> Task<UiMessage> {
        match op {
            WindowOp::Open(placement) => {
                let system = self.system_title_bar();
                let transparent = opens_transparent(self.round_corners, system);
                self.decorated = Some(system);
                self.transparent = Some(transparent);
                window::open(dressed(
                    placement_settings(placement, scale_factor(&self.app)),
                    system,
                    transparent,
                ))
                .1
                .discard()
            }
            WindowOp::Minimize(id) => window::minimize(id, true),
            WindowOp::ToggleMaximize(id) => window::toggle_maximize(id),
            WindowOp::Drag(id) => window::drag(id),
            WindowOp::DragResize(id, edge) => window::drag_resize(id, edge.direction()),
            WindowOp::ShowSystemMenu(id) => window::show_system_menu(id),
            WindowOp::ToggleDecorations(id) => window::toggle_decorations(id),
            WindowOp::SetMode(id, mode) => {
                #[cfg(windows)]
                if mode != window::Mode::Hidden
                    && let Some(host) = self.host.clone()
                {
                    let fullscreen = mode == window::Mode::Fullscreen;
                    let before = host.clone();
                    return window::run(id, move |_| {
                        if fullscreen {
                            before.before_fullscreen();
                        }
                    })
                    .discard()
                    .chain(window::set_mode(id, mode))
                    .chain(window::run(id, move |_| host.after_fullscreen(fullscreen)).discard());
                }
                window::set_mode(id, mode)
            }
            WindowOp::Close(id) => window::close(id),
            WindowOp::Focus(id) => window::gain_focus(id),
            WindowOp::Restore(id) => window::minimize(id, false),
            WindowOp::Maximize(id, maximized) => window::maximize(id, maximized),
            WindowOp::Attention(id, on) => window::request_user_attention(
                id,
                on.then_some(window::UserAttention::Informational),
            ),
            WindowOp::QueryState(id) => window::is_maximized(id).then(move |maximized| {
                window::is_minimized(id).map(move |minimized| {
                    UiMessage::WindowLifecycle(LifecycleEvent::State {
                        id,
                        maximized,
                        minimized,
                    })
                })
            }),
            WindowOp::Announce(id) => {
                let host = self.host.clone();
                window::run(id, move |window| {
                    let system = window
                        .window_handle()
                        .ok()
                        .and_then(|handle| WindowSystem::of(&handle.as_raw()));
                    if let Some(host) = host {
                        announce(host.as_ref(), window);
                    }
                    system
                })
                .map(move |system| UiMessage::WindowSystem(id, system))
            }
            WindowOp::HostClosed => {
                if let Some(host) = &self.host {
                    host.closed();
                }
                Task::none()
            }
            WindowOp::Report(request) => self.send(CoreEvent::User(UserAction::Shell(
                ShellAction::Window(request),
            ))),
            WindowOp::Exit => iced::exit(),
        }
    }

    /// Whether the game activity's one-second clock runs: a counter or an Activity card's clock
    /// is on screen (`main::ticks_every_second`) and the window is shown and not minimised
    /// (#1415). Wayland does not report minimising, so there a minimised window still ticks.
    fn activity_clock_runs(&self) -> bool {
        self.visible() && main::ticks_every_second(&self.app)
    }

    fn subscription(&self) -> Subscription<UiMessage> {
        let media = &self.local.media;
        // The clock runs only while an animation that is shown has loaded, a video needs it,
        // or the update button spins.
        let animating = self.clock_running();
        Subscription::batch([
            Subscription::run_with(self.snapshots.clone(), snapshots),
            Subscription::run_with(self.copied.clone(), copied),
            Subscription::run_with(self.commands.clone(), window_commands),
            match &self.schemes {
                Some(source) => Subscription::run_with(source.clone(), scheme_messages),
                None if ICED_REPORTS_SCHEME => {
                    iced::system::theme_changes().map(UiMessage::SystemScheme)
                }
                None => Subscription::none(),
            },
            iced::event::listen_with(window_input),
            window::events().filter_map(lifecycle_message),
            Subscription::run(highlights),
            match media.images.next_retry() {
                Some(at) => Subscription::run_with(RetryAt(at), retry_due),
                None => Subscription::none(),
            },
            // A member list row's banner animation, once the pointer has rested on it.
            match media.dwell_due {
                Some(due) => Subscription::run_with(DwellAt(self.started + due), dwell_due),
                None => Subscription::none(),
            },
            // The status popout's expiry submenu, once the pointer has rested on its row
            // (#598).
            match self.local.account.status.expiry_due() {
                Some(due) => Subscription::run_with(ExpiryAt(due), expiry_due),
                None => Subscription::none(),
            },
            // The start-up screen's connection-issues row: once, when its timer is up.
            match self
                .startup_since
                .filter(|_| self.local.startup_waited < startup::PROBLEMS_DELAY)
            {
                Some(since) => Subscription::run_with(
                    StartupDueAt(since + startup::PROBLEMS_DELAY),
                    startup_due,
                ),
                None => Subscription::none(),
            },
            match self.local.account.menus.toast_until() {
                Some(until) => Subscription::run_with(ToastAt(until), toast_due),
                None => Subscription::none(),
            },
            // The invite modal's "Copied" going back to "Copy" (#604).
            match self.local.account.invite.copied_until() {
                Some(until) => Subscription::run_with(ToastAt(until), toast_due),
                None => Subscription::none(),
            },
            // The open channel's timeout bar, else the thread side panel's (#602).
            match self
                .local
                .account
                .messages
                .channel()
                .and_then(|channel| main::composer::barrier::countdown(&self.app, channel))
                .or_else(|| main::threads::panel::countdown(&self.app))
            {
                Some(until) => Subscription::run_with(CountdownUntil(until), countdown_ticks),
                None => Subscription::none(),
            },
            // The game activity's time (Game activity spec §9.1, §9.3; the member list's
            // clocks, #1413): once a second, only while a counter is on screen.
            if self.activity_clock_runs() {
                Subscription::run_with(ActivityClock, activity_ticks)
            } else {
                Subscription::none()
            },
            if self.visible()
                && wallpaper::shows_video()
                && self.user_theme.as_ref().is_some_and(UserTheme::moving_video)
            {
                crate::widgets::video::polled_redraw_subscription(
                    &media.frames,
                    [flaxative_video::VideoKey::Wallpaper],
                    wallpaper::MOVING,
                )
                .map(|()| UiMessage::WallpaperFrame)
            } else {
                Subscription::none()
            },
            if animating {
                window::frames().map(UiMessage::Tick)
            } else {
                Subscription::none()
            },
        ])
    }

    /// The "Your banner" card's upload (personal name banners client plan Task 8), in the
    /// sheet and on the Profile card: the open dialog, the naming of the picked file, its
    /// read and decode for the 5:1 preview (the Banners tab's flow, `banner_upload`).
    fn personal_banner_files(&mut self) -> Vec<Task<UiMessage>> {
        use main::personal_banner::Message as Card;
        fn sheet(message: Card) -> UiMessage {
            UiMessage::Main(main::Message::CommunityProfile(
                main::modals::community_profile::Message::Card(message),
            ))
        }
        fn profile(message: Card) -> UiMessage {
            profile_message(settings::profile::Message::YourBanner(message))
        }
        type Host<'a> = (&'a mut main::personal_banner::State, fn(Card) -> UiMessage);
        let mut tasks = Vec::new();
        let hosts: [Host<'_>; 2] = [
            (&mut self.local.account.community_profile.card, sheet),
            (&mut self.local.settings.profile.your_banner, profile),
        ];
        for (state, answer) in hosts {
            if state.take_pick_request()
                && let (Some(dialogs), Some(files)) = (self.dialogs.as_deref(), &self.local_files)
            {
                let pick = dialogs.pick_filtered(false, main::banner_upload::IMAGE_FILTER);
                let files = files.clone();
                tasks.push(Task::perform(
                    async move {
                        match pick.await.into_iter().next() {
                            Some(picked) => {
                                files.describe(vec![picked.path]).await.into_iter().next()
                            }
                            None => None,
                        }
                    },
                    move |file| answer(Card::Picked(file)),
                ));
            }
            if let Some(request) = state.take_read_request() {
                let read = self.files.read(request.path, request.max);
                let file = request.file;
                tasks.push(Task::perform(
                    async move {
                        match read.await {
                            Ok(bytes) => {
                                off_thread(move || {
                                    main::banner_upload::decode_preview(bytes.as_slice())
                                })
                                .await
                            }
                            Err(_) => None,
                        }
                    },
                    move |preview| {
                        answer(Card::Read {
                            file: Box::new(file),
                            preview,
                        })
                    },
                ));
            }
        }
        tasks
    }

    /// The community settings' file work: the open dialog of an image field, the read of a
    /// picked file, the naming of a cropped icon (Server administration 23).
    fn guild_settings_files(&mut self) -> Vec<Task<UiMessage>> {
        use entity_settings::guild::{Message, banners, overview};
        let state = &mut self.local.account.guild_settings.overview;
        let mut tasks = Vec::new();
        if let Some(png) = state.take_crop_output()
            && let Some(files) = &self.local_files
        {
            let file = files.keep_pasted(png.as_ref().clone());
            tasks.push(Task::done(UiMessage::GuildSettings(Message::Overview(
                overview::Message::Cropped(file),
            ))));
        }
        if let Some(slot) = state.take_pick_request()
            && let (Some(dialogs), Some(files)) = (self.dialogs.as_deref(), &self.local_files)
        {
            let pick = dialogs.pick_files(false);
            let files = files.clone();
            tasks.push(Task::perform(
                async move {
                    match pick.await.into_iter().next() {
                        Some(picked) => files.describe(vec![picked.path]).await.into_iter().next(),
                        None => None,
                    }
                },
                move |file| {
                    UiMessage::GuildSettings(Message::Overview(overview::Message::Picked(
                        slot, file,
                    )))
                },
            ));
        }
        // A GIF chosen in "Choose a GIF" (#1568): its first file that comes whole from the
        // media host, kept as a file and read as a picked one.
        if let Some(request) = state.take_download_request() {
            let to_overview = |message| UiMessage::GuildSettings(Message::Overview(message));
            match (self.local.media.images.loader(), self.local_files.clone()) {
                (Some(loader), Some(files)) => {
                    let overview::DownloadRequest {
                        slot,
                        urls,
                        name,
                        max,
                    } = request;
                    tasks.push(Task::perform(
                        async move {
                            for url in urls {
                                if let Ok(bytes) = loader.download(url, max).await
                                    && !bytes.is_empty()
                                {
                                    return Some(bytes);
                                }
                            }
                            None
                        },
                        move |bytes| {
                            let kept = bytes.and_then(|bytes| {
                                let shared = Arc::new(bytes.clone());
                                files
                                    .keep_downloaded(bytes, name.clone(), "image/gif".to_owned())
                                    .map(|file| (file, shared))
                            });
                            to_overview(match kept {
                                Some((file, bytes)) => overview::Message::Read {
                                    slot,
                                    file,
                                    bytes: Some(bytes),
                                },
                                None => overview::Message::GifFailed,
                            })
                        },
                    ));
                }
                _ => tasks.push(Task::done(to_overview(overview::Message::GifFailed))),
            }
        }
        if let Some(request) = state.take_read_request() {
            let read = self.files.read(request.path, request.max);
            let (slot, file) = (request.slot, request.file);
            tasks.push(Task::perform(read, move |result| {
                UiMessage::GuildSettings(Message::Overview(overview::Message::Read {
                    slot,
                    file,
                    bytes: result.ok().map(|bytes| Arc::new(bytes.as_slice().to_vec())),
                }))
            }));
        }
        // The Soundboard tab's "Upload sound" (#1573): the open dialog, then the upload
        // dialog with the picked file.
        if let Some(guild_id) = self
            .local
            .account
            .guild_settings
            .soundboard
            .take_pick_request()
            && let Some(picker) = self.dialogs.as_deref()
        {
            tasks.push(Task::perform(picker.pick_files(false), move |files| {
                let path = files.into_iter().next().map(|file| file.path);
                UiMessage::GuildSettings(entity_settings::guild::Message::Soundboard(
                    entity_settings::guild::soundboard::Message::Picked { guild_id, path },
                ))
            }));
        }
        // The Soundboard tab's upload dialog and trimmer (#1573): as the popout's.
        let dialogs = &mut self.local.account.guild_settings.soundboard.dialogs;
        if let Some(request) = dialogs.take_file_request() {
            tasks.push(read_sound_file(
                self.files.as_ref(),
                request,
                to_soundboard_tab,
            ));
        }
        if let Some(request) = dialogs.take_pick_request()
            && let Some(picker) = self.dialogs.as_deref()
        {
            tasks.push(pick_sound_file(picker, request, to_soundboard_tab));
        }
        if let Some(request) = dialogs.take_outline_request() {
            tasks.push(outline_sound(
                self.files.as_ref(),
                request,
                to_soundboard_tab,
            ));
        }
        if let Some(request) = dialogs.take_trim_request() {
            tasks.push(trim_sound(self.files.as_ref(), request, to_soundboard_tab));
        }
        // The Banners tab's upload (member cosmetics plan Task 31): the open dialog, the
        // naming of the picked file, its read for the 5:1 preview.
        let state = &mut self.local.account.guild_settings.banners;
        if state.take_pick_request()
            && let (Some(dialogs), Some(files)) = (self.dialogs.as_deref(), &self.local_files)
        {
            let pick = dialogs.pick_filtered(false, main::banner_upload::IMAGE_FILTER);
            let files = files.clone();
            tasks.push(Task::perform(
                async move {
                    match pick.await.into_iter().next() {
                        Some(picked) => files.describe(vec![picked.path]).await.into_iter().next(),
                        None => None,
                    }
                },
                |file| UiMessage::GuildSettings(Message::Banners(banners::Message::Picked(file))),
            ));
        }
        if let Some(request) = state.take_read_request() {
            let read = self.files.read(request.path, request.max);
            let file = request.file;
            tasks.push(Task::perform(
                async move {
                    match read.await {
                        Ok(bytes) => {
                            off_thread(move || {
                                main::banner_upload::decode_preview(bytes.as_slice())
                            })
                            .await
                        }
                        Err(_) => None,
                    }
                },
                move |preview| {
                    UiMessage::GuildSettings(Message::Banners(banners::Message::Read {
                        file,
                        preview,
                    }))
                },
            ));
        }
        tasks
    }

    /// Puts `secret` (a recovery key, backup codes) on the clipboard, and clears it after
    /// [`crate::files::SECRET_CLEAR_AFTER`] if the clipboard still holds it (#1469). Without
    /// the platform's clipboard (tests), the copy only.
    fn copy_secret(&self, secret: secrecy::SecretString) -> Task<UiMessage> {
        use secrecy::ExposeSecret;
        let copy = iced::clipboard::write(secret.expose_secret().to_owned());
        let Some(clipboard) = self.clipboard.clone() else {
            return copy;
        };
        let clear = Task::perform(
            async move {
                later(crate::files::SECRET_CLEAR_AFTER).await;
                clipboard.clear_text_if(secret).await
            },
            |_cleared: bool| (),
        )
        .discard();
        Task::batch([copy, clear])
    }

    /// Does what the settings screen asked for.
    fn settings_outcome(&mut self, outcome: settings::Outcome) -> Task<UiMessage> {
        match outcome {
            settings::Outcome::Action(action) => self.send(CoreEvent::User(action)),
            settings::Outcome::Actions(actions) => Task::batch(
                actions
                    .into_iter()
                    .map(|action| self.send(CoreEvent::User(action))),
            ),
            settings::Outcome::Copy(text) => iced::clipboard::write(text),
            settings::Outcome::CopySecret(secret) => self.copy_secret(secret),
            settings::Outcome::None => Task::none(),
            // Settings → Accounts (multi-instance plan Task 22): about the accounts
            // themselves; "Switch to" and "Add an account" take the rail's ways in.
            settings::Outcome::Client(ClientAction::BringToFront(key)) => self.switch_to(key),
            settings::Outcome::Client(action) => self.send_client(ClientEvent::Client(action)),
            settings::Outcome::AddAccount => self.add_account(),
            // The settings search (#1252): a row scrolled in and marked, the mark's end.
            settings::Outcome::Reveal(target) => settings::search::reveal(target)
                .map(|message| UiMessage::Settings(settings::Message::Search(message))),
            settings::Outcome::JumpToSection(id) => settings::nav::scroll_to_section(id),
            settings::Outcome::Later(after, message) => {
                Task::perform(later(after), move |()| UiMessage::Settings(message))
            }
            // Settings → Profile's pictures (Profile plan, Task 9): the open dialog and the
            // naming of the picked file, its read, the naming of the cropped avatar.
            settings::Outcome::PickProfileImage(slot) => {
                let (Some(dialogs), Some(files)) = (self.dialogs.as_deref(), &self.local_files)
                else {
                    return Task::none();
                };
                let pick = dialogs.pick_files(false);
                let files = Arc::clone(files);
                let task = Task::perform(
                    async move {
                        match pick.await.into_iter().next() {
                            Some(picked) => {
                                files.describe(vec![picked.path]).await.into_iter().next()
                            }
                            None => None,
                        }
                    },
                    move |file| profile_message(settings::profile::Message::Picked(slot, file)),
                );
                self.for_shown(task)
            }
            settings::Outcome::ReadProfileImage(request) => {
                let read = self.files.read(request.path, request.max);
                let (slot, file) = (request.slot, request.file);
                self.for_shown(Task::perform(read, move |result| {
                    profile_message(settings::profile::Message::Read {
                        slot,
                        file,
                        bytes: result.ok().map(|bytes| Arc::new(bytes.as_slice().to_vec())),
                    })
                }))
            }
            // A GIF chosen as the avatar or banner (#1097): its first file that comes whole
            // from the media host, kept as a file and read as a picked one.
            settings::Outcome::DownloadProfileGif(request) => {
                let settings::profile::GifDownload {
                    slot,
                    urls,
                    name,
                    max,
                } = request;
                let failed = profile_message(settings::profile::Message::GifFailed(slot));
                match (self.local.media.images.loader(), self.local_files.clone()) {
                    (Some(loader), Some(files)) => self.for_shown(Task::perform(
                        async move {
                            for url in urls {
                                if let Ok(bytes) = loader.download(url, max).await
                                    && !bytes.is_empty()
                                {
                                    return Some(bytes);
                                }
                            }
                            None
                        },
                        move |bytes| {
                            let kept = bytes.and_then(|bytes| {
                                let shared = Arc::new(bytes.clone());
                                files
                                    .keep_downloaded(bytes, name.clone(), "image/gif".to_owned())
                                    .map(|file| (file, shared))
                            });
                            match kept {
                                Some((file, bytes)) => {
                                    profile_message(settings::profile::Message::Read {
                                        slot,
                                        file,
                                        bytes: Some(bytes),
                                    })
                                }
                                None => {
                                    profile_message(settings::profile::Message::GifFailed(slot))
                                }
                            }
                        },
                    )),
                    _ => Task::done(failed),
                }
            }
            // An animated pick cropped frame by frame on its own thread (#1096), then its GIF
            // named as a downloaded file is.
            settings::Outcome::CropAnimatedProfileImage { file_id, job } => {
                self.for_shown(Task::run(
                    crate::screens::main::dms::animated_crop::run(job),
                    move |progress| {
                        profile_message(settings::profile::Message::CropProgress {
                            file_id,
                            progress,
                        })
                    },
                ))
            }
            settings::Outcome::KeepCroppedGif { gif, name } => match &self.local_files {
                Some(files) => {
                    match files.keep_downloaded(gif.as_ref().clone(), name, "image/gif".to_owned())
                    {
                        Some(file) => self.for_shown(Task::done(profile_message(
                            settings::profile::Message::Cropped(file),
                        ))),
                        None => Task::none(),
                    }
                }
                None => Task::none(),
            },
            settings::Outcome::KeepCroppedAvatar(png) => match &self.local_files {
                Some(files) => {
                    let file = files.keep_pasted(png.as_ref().clone());
                    self.for_shown(Task::done(profile_message(
                        settings::profile::Message::Cropped(file),
                    )))
                }
                None => Task::none(),
            },
            settings::Outcome::PickSoundFile(request) => match self.dialogs.as_deref() {
                Some(dialogs) => self
                    .for_shown(Task::perform(dialogs.pick_files(false), move |files| {
                        entrance_message(request.answer(files.into_iter().next()))
                    })),
                None => Task::none(),
            },
            settings::Outcome::ReadSoundFile(request) => {
                let read = self.files.read(request.path.clone(), request.max_bytes);
                self.for_shown(Task::perform(read, move |result| {
                    entrance_message(request.answer(result))
                }))
            }
            settings::Outcome::PickCustomNotificationSound(sound) => {
                let Some(dialogs) = self.dialogs.as_deref() else {
                    return self.for_shown(Task::done(UiMessage::Settings(
                        settings::Message::CustomNotificationSoundPicked { sound, file: None },
                    )));
                };
                let picked = dialogs.pick_filtered(
                    false,
                    crate::files::FileFilter {
                        name: "Audio",
                        extensions: &["mp3", "wav", "ogg", "m4a", "aac", "flac", "opus", "webm"],
                    },
                );
                self.for_shown(Task::perform(picked, move |files| {
                    UiMessage::Settings(settings::Message::CustomNotificationSoundPicked {
                        sound,
                        file: files.into_iter().next(),
                    })
                }))
            }
            settings::Outcome::ReadCustomNotificationSound { sound, file } => {
                let name = file.name;
                let content_type = file.content_type;
                let read = self.files.read(
                    file.path,
                    crate::files::MAX_CUSTOM_NOTIFICATION_SOUND_BYTES,
                );
                self.for_shown(Task::perform(read, move |result| {
                    UiMessage::Settings(settings::Message::CustomNotificationSoundRead {
                        sound,
                        file_name: name,
                        content_type,
                        result,
                    })
                }))
            }
            settings::Outcome::SaveCustomNotificationSound {
                sound,
                file_name,
                content_type,
                bytes,
            } => {
                let saved_file_name = file_name.clone();
                let save = self.files.save_custom_notification_sound(
                    sound,
                    file_name,
                    content_type,
                    bytes,
                );
                self.for_shown(Task::perform(save, move |result| {
                    UiMessage::Settings(settings::Message::CustomNotificationSoundSaveFinished {
                        sound,
                        file_name: Some(saved_file_name),
                        result,
                    })
                }))
            }
            settings::Outcome::DeleteCustomNotificationSound(sound) => {
                let delete = self.files.delete_custom_notification_sound(sound);
                self.for_shown(Task::perform(delete, move |result| {
                    UiMessage::Settings(settings::Message::CustomNotificationSoundSaveFinished {
                        sound,
                        file_name: None,
                        result,
                    })
                }))
            }
            settings::Outcome::OutlineSound(request) => {
                let outline = self
                    .files
                    .outline(request.bytes.clone(), request.content_type.clone());
                self.for_shown(Task::perform(outline, move |result| {
                    entrance_message(settings::voice_video::entrance::Message::Trimmer(
                        request.answer(result),
                    ))
                }))
            }
            settings::Outcome::TrimSound(request) => {
                let trim = self.files.trim(
                    request.bytes.clone(),
                    request.content_type.clone(),
                    request.range.clone(),
                    request.mono,
                );
                self.for_shown(Task::perform(trim, move |result| {
                    entrance_message(settings::voice_video::entrance::Message::Trimmer(
                        request.answer(result),
                    ))
                }))
            }
        }
    }

    /// Reads the clipboard for the Ctrl+V of the composer `at` (the channel's or the thread
    /// panel's, #621) and hands it back there: an image first (kept by the runtime, named
    /// by `LocalFiles`), else text.
    fn paste(&self, at: main::ComposerAt) -> Task<UiMessage> {
        let pasted = move |pasted: main::composer::Pasted| {
            UiMessage::Main(at.message(main::composer::Message::Pasted(pasted)))
        };
        let text = move || {
            iced::clipboard::read().map(move |text| pasted(main::composer::Pasted::Text(text)))
        };
        let (Some(clipboard), Some(files)) = (&self.clipboard, &self.local_files) else {
            return text();
        };
        let files = Arc::clone(files);
        Task::future(clipboard.read_image()).then(move |png| match png {
            Some(png) => Task::done(pasted(main::composer::Pasted::Files(vec![
                files.keep_pasted(png),
            ]))),
            None => text(),
        })
    }

    /// Hands the files of a drop to the composer in use (the open channel's, or the thread
    /// panel's, #621), as `LocalFiles` names them.
    fn drop_files(&mut self) -> Task<UiMessage> {
        let Some(channel) = main::drop_target(&self.app, &self.local) else {
            return Task::none();
        };
        let Some((purpose, paths)) = self
            .local
            .account
            .messages
            .composer
            .drop
            .take(&self.app, channel)
        else {
            return Task::none();
        };
        // Without the service (tests), drops are ignored.
        let Some(files) = &self.local_files else {
            return Task::none();
        };
        Task::future(files.describe(paths)).then(move |files| {
            if files.is_empty() {
                Task::none()
            } else {
                Task::done(UiMessage::Core(CoreEvent::Files(
                    flaxative_core::chat::FilesPicked { purpose, files },
                )))
            }
        })
    }

    /// Tab: which widget has the keyboard focus decides ([`WindowEvent::TabFocused`]).
    fn tab(&self) -> Task<UiMessage> {
        iced::advanced::widget::operate(keybinds::focused())
            .map(|focus| UiMessage::Window(WindowEvent::TabFocused(focus)))
    }

    /// Puts up `text` as the menus' toast with its clock started now: a copy the shell makes
    /// itself brings no snapshot to start it (#638).
    fn show_toast(&mut self, text: &str) {
        self.local.account.messages.now_unix = now_unix();
        let menus = &mut self.local.account.menus;
        menus.show_toast(text);
        menus.sync(self.local.account.messages.now_unix);
    }

    /// Carries out a keybind (Daily use 35).
    fn keybind(&mut self, command: keybinds::Command) -> Task<UiMessage> {
        use keybinds::Command;
        let to_main = UiMessage::Main;
        match command {
            Command::Switcher(action) => {
                // A key moves the highlight from where the store has it.
                if matches!(
                    action,
                    flaxative_core::SwitcherAction::Up | flaxative_core::SwitcherAction::Down
                ) {
                    self.local.switcher.keyed();
                }
                self.send(CoreEvent::User(UserAction::Switcher(action)))
            }
            // Shift+Escape closes what Escape closes first, and marks the guild read last
            // (Daily use 35).
            Command::Navigate(flaxative_core::NavAction::MarkGuildRead) => {
                self.escape_guild = true;
                let task = self.update(UiMessage::Window(WindowEvent::Escape));
                self.escape_guild = false;
                task
            }
            // Ctrl+Shift+L: `TextCopyCommands.copy` toasts "Copied to clipboard"
            // (`defaultHandlers.ts:293-301`), when there is a channel to copy (#638).
            Command::Navigate(action @ flaxative_core::NavAction::CopyChannelLink) => {
                if self
                    .app
                    .ui
                    .selected_channel
                    .and_then(|channel| {
                        flaxative_core::menus::channel::channel_link(&self.app, channel)
                    })
                    .is_some()
                {
                    self.show_toast(main::menus::guild::COPIED_TO_CLIPBOARD);
                }
                self.send(CoreEvent::User(UserAction::Navigate(action)))
            }
            Command::Navigate(action @ flaxative_core::NavAction::MarkChannelRead) => {
                keybinds::split_focused_channel(&self.app).map_or_else(
                    || self.send(CoreEvent::User(UserAction::Navigate(action))),
                    |(_, channel)| self.send(CoreEvent::User(UserAction::MarkRead(channel))),
                )
            }
            Command::Navigate(action @ flaxative_core::NavAction::JumpOldestUnread) => {
                keybinds::split_focused_channel(&self.app).map_or_else(
                    || self.send(CoreEvent::User(UserAction::Navigate(action))),
                    |(_, channel)| {
                        flaxative_core::keynav::oldest_unread_message(&self.app, channel)
                            .map_or(Task::none(), |message_id| {
                                self.send(CoreEvent::User(UserAction::JumpToMessage {
                                    channel_id: channel,
                                    message_id,
                                }))
                            })
                    },
                )
            }
            Command::Navigate(action) => self.send(CoreEvent::User(UserAction::Navigate(action))),
            Command::NewDesktopTab => self.new_desktop_tab(),
            Command::CloseDesktopTab => {
                let active = self
                    .client
                    .machine
                    .settings
                    .as_ref()
                    .and_then(|settings| settings.desktop_tabs.active);
                active.map_or(Task::none(), |id| {
                    self.send_client(ClientEvent::Client(ClientAction::DesktopTab(
                        flaxative_core::desktop_tabs::DesktopTabAction::Close(id),
                    )))
                })
            }
            Command::DesktopTabSlot(slot) => self
                .client
                .machine
                .settings
                .as_ref()
                .and_then(|settings| settings.desktop_tabs.tabs.get(usize::from(slot - 1)))
                .map_or(Task::none(), |tab| {
                    self.send_client(ClientEvent::Client(ClientAction::DesktopTab(
                        flaxative_core::desktop_tabs::DesktopTabAction::Select(tab.id),
                    )))
                }),
            Command::ToggleDesktopSplit => self.send_client(ClientEvent::Client(
                ClientAction::DesktopTab(
                    flaxative_core::desktop_tabs::DesktopTabAction::ToggleSplit,
                ),
            )),
            Command::TogglePins => self.update(to_main(main::Message::TogglePins)),
            Command::ToggleInbox => self.update(to_main(main::Message::ToggleInbox)),
            Command::ToggleMembers => self.update(to_main(main::Message::ToggleMembers)),
            Command::ToggleSettings if self.app.ui.settings.is_some() => {
                self.send(CoreEvent::User(UserAction::CloseSettings))
            }
            Command::ToggleSettings => self.update(to_main(main::Message::OpenSettings)),
            // In the settings, their search field (#1252).
            Command::FocusSearch if self.app.ui.settings.is_some() => {
                operation::focus(settings::search::INPUT_ID)
            }
            Command::FocusSearch => operation::focus(main::search::bar::INPUT_ID),
            // The list lays out again with the next message, at its new offset.
            Command::ScrollPage(dir) => {
                let list_id = if keybinds::split_focused_channel(&self.app).is_some() {
                    "desktop-split-right-message-list"
                } else {
                    crate::widgets::message_list::ID
                };
                iced::advanced::widget::operate(keybinds::scroll_page_in::<UiMessage>(
                    dir, list_id,
                ))
                    .chain(Task::done(UiMessage::ImagesDue))
            }
            Command::FocusComposer => self.tab(),
            Command::Upload => match keybinds::upload(&self.app, &self.local) {
                Some(action) => self.send(CoreEvent::User(action)),
                None => Task::none(),
            },
            Command::SendVoiceMessage => {
                match keybinds::send_voice_message(&self.app, &self.local) {
                    Some(action) => self.send(CoreEvent::User(action)),
                    None => Task::none(),
                }
            }
            Command::SavedMedia => self.update(to_main(main::Message::Expressions(
                main::expressions::Message::Shortcut(main::expressions::Tab::Media),
            ))),
            // Settings → Keybinds (Desktop shell 36).
            Command::OpenKeybinds => self.send(CoreEvent::User(settings::keybinds::open_page())),
            // The store steps the zoom; the window follows its scale factor (`scale_factor`).
            Command::Zoom(zoom) => self.send(CoreEvent::User(zoom.action())),
            // The settings search's selection (#1279).
            Command::SettingsSearch(dir) => self.update(UiMessage::Settings(
                settings::Message::Search(settings::search::Message::Move(dir)),
            )),
        }
    }

    fn new_desktop_tab(&mut self) -> Task<UiMessage> {
        if !self
            .client
            .machine
            .settings
            .as_ref()
            .is_some_and(|settings| settings.desktop_tabs.enabled)
        {
            return Task::none();
        }
        let count = self
            .client
            .machine
            .settings
            .as_ref()
            .map_or(0, |settings| settings.desktop_tabs.tabs.len());
        if count >= flaxative_core::desktop_tabs::MAX_DESKTOP_TABS {
            self.show_toast("You can have up to 9 tabs open. Close one to open another.");
            Task::none()
        } else {
            self.send_client(ClientEvent::Client(ClientAction::DesktopTab(
                flaxative_core::desktop_tabs::DesktopTabAction::BeginNew,
            )))
        }
    }

    /// Apply a message or composer event to the split tab's independent view state and its
    /// owning account, preserving the regular account reducer and per-channel draft model.
    fn split_message(
        &mut self,
        tab_id: u64,
        message: main::messages::Message,
    ) -> Task<UiMessage> {
        let target = self
            .client
            .machine
            .settings
            .as_ref()
            .filter(|settings| settings.desktop_tabs.enabled)
            .and_then(|settings| {
                settings
                    .desktop_tabs
                    .tabs
                    .iter()
                    .find(|tab| tab.id == tab_id)
                    .map(|tab| (tab.account, tab.channel))
            });
        let Some((account, channel)) = target else {
            return Task::none();
        };
        let Some(app) = self
            .client
            .accounts
            .iter()
            .find(|(key, _)| *key == account)
            .map(|(_, app)| Arc::clone(app))
        else {
            return Task::none();
        };
        let Some(state) = self.local.split_messages.get_mut(&tab_id) else {
            return Task::none();
        };
        let at_present = app.messages.by_channel.get(&channel).is_some_and(|history| {
            history.is_loaded() && !history.away_from_present && history.loading_around.is_none()
        });
        let report_at_bottom = matches!(&message, main::messages::Message::AtBottom(true));
        let mut actions = main::messages::update_in(state, message, &app, channel);
        // The right pane is only updated while visible by the responsive split widget.
        // Fluxer auto-acks both visible panes at the present, regardless of keyboard focus.
        if report_at_bottom && at_present {
            actions.push(UserAction::MarkRead(channel));
        }
        Task::batch(actions.into_iter().map(|action| {
            self.send_client(ClientEvent::Account(account, CoreEvent::User(action)))
        }))
    }

    /// The voice keys' presses and releases carried out ([`keybinds::voice_actions`]).
    fn voice_events(
        &mut self,
        events: Vec<flaxative_core::shell::ShortcutEvent>,
    ) -> Vec<Task<UiMessage>> {
        let mut tasks = Vec::new();
        for event in events {
            // The answer and decline keys of a call that rings on another account (its card
            // shows, plan Task 30) answer it there; the front account stays in front.
            let call_key = matches!(
                event.action,
                flaxative_core::shell::ShortcutAction::AnswerCall
                    | flaxative_core::shell::ShortcutAction::DeclineCall
            );
            let elsewhere = self.ring_elsewhere().filter(|_| call_key).and_then(|key| {
                let app = self
                    .client
                    .accounts
                    .iter()
                    .find(|(k, _)| *k == key)?
                    .1
                    .clone();
                Some((key, app))
            });
            if let Some((key, app)) = elsewhere {
                for core in keybinds::voice_actions(&app, &mut self.local, event) {
                    tasks.push(self.send_client(ClientEvent::Account(key, core)));
                }
                continue;
            }
            for core in keybinds::voice_actions(&self.app, &mut self.local, event) {
                tasks.push(self.send(core));
            }
        }
        tasks
    }

    /// The account, not the shown one, on which the call whose card shows rings
    /// ([`main::calls::incoming::client_model`], plan Task 30); `None` when no call rings or
    /// it rings on the shown account.
    fn ring_elsewhere(&self) -> Option<AccountKey> {
        main::calls::incoming::client_model(&self.client)
            .map(|(key, _)| key)
            .filter(|key| *key != self.shown)
    }

    /// `message`, done in the rail group of account `key` (multi-instance spec §6.1, plan
    /// Task 20): that account comes to the front, then the message is done there. What the
    /// store does (open a guild, a DM) is sent for that account right after
    /// [`ClientAction::BringToFront`]; what only the view does (a menu, a dialog) waits until
    /// the account is shown ([`Shell::follow_front`]). The pointer over another account's
    /// item changes nothing: what is hovered is the shown account's view state.
    ///
    /// Every group's presses come here, the front one's too (#1387): a press in the group
    /// of the account shown is that account's, as with one account, unless the shell has
    /// just asked for another account to come to the front (a press in another group, a
    /// frame ago): then it brings this one back first, so the last press wins.
    fn in_account(&mut self, key: AccountKey, message: main::Message) -> Task<UiMessage> {
        // A stale Favorites press must not bring a known-hidden account forward.
        if matches!(
            &message,
            main::Message::SelectFavorites | main::Message::SelectFavoriteChannel(_)
        ) && self.client.accounts.iter()
            .find(|(listed, _)| *listed == key)
            .is_some_and(|(_, app)| !main::rail_model::show_favorites(app))
        {
            return Task::none();
        }
        let in_front = key == self.shown && self.asked_front.is_none_or(|asked| asked == key);
        match message {
            main::Message::Hover(_) | main::Message::Unhover(_) if key == self.shown => {
                self.update(UiMessage::Main(message))
            }
            main::Message::Hover(_) | main::Message::Unhover(_) => Task::none(),
            main::Message::InAccount(_, message) => self.in_account(key, *message),
            // Beside the account being added (another account's call panel, from a view drawn
            // before the adding started): as a press in the rail there, the adding is given
            // up first and nothing reaches the account being added.
            message if self.client.adding.is_some() && key != self.shown => {
                self.leave_adding(Some((key, message)))
            }
            message if in_front => self.update(UiMessage::Main(message)),
            message => {
                let mut events = vec![ClientEvent::Client(ClientAction::BringToFront(key))];
                self.asked_front = Some(key);
                self.after_front = None;
                // What changes the view too (the soundboard popout of a call on another
                // account, plan Task 30) waits as well; done there, it tells the store.
                let action = Some(message.clone())
                    .filter(|message| !message.changes_view_too())
                    .and_then(main::Message::into_action);
                match action {
                    Some(action) => events.push(ClientEvent::Account(key, CoreEvent::User(action))),
                    None => {
                        self.after_front = Some(AfterFront {
                            key,
                            message,
                            leaving: None,
                        });
                    }
                }
                self.send_all(events)
            }
        }
    }

    /// "Add an account" (the rail's ⊕, Settings → Accounts; spec §6.3): the client starts
    /// adding one, the instance field on the front account's instance. While one is being
    /// added its screen shows already, and what was typed there stays: nothing is sent.
    fn add_account(&self) -> Task<UiMessage> {
        if self.client.adding.is_some() {
            return Task::none();
        }
        let instance = self
            .client
            .front_app()
            .map(|app| app.session.instance.clone());
        self.send_client(ClientEvent::Client(ClientAction::StartAdding { instance }))
    }

    /// Settings → Accounts' "Switch to" (multi-instance plan Task 22): account `key` comes to
    /// the front as a press in its rail group brings it there ([`Shell::in_account`], and
    /// [`Shell::leave_adding`] while an account is being added): the adding is given up
    /// first ([`ClientAction::CancelAdding`]), what waited for another account to come to
    /// the front is dropped, and nothing is sent for the account in front already. The
    /// tray's account rows do the same in `flaxative-core` (`Client::tray_accounts`).
    fn switch_to(&mut self, key: AccountKey) -> Task<UiMessage> {
        self.after_front = None;
        let mut events = Vec::new();
        if self.client.adding.is_some() {
            events.push(ClientEvent::Client(ClientAction::CancelAdding));
        }
        if self.client.front != Some(key) || self.asked_front.is_some_and(|asked| asked != key) {
            events.push(ClientEvent::Client(ClientAction::BringToFront(key)));
            self.asked_front = Some(key);
        }
        self.send_all(events)
    }

    /// `message`, said to account `key` where it stands (multi-instance plan Task 30): the
    /// call panel of a call on another account, the answer to a ring on another account. What
    /// it asks of the store goes to that account; the front account stays in front. What only
    /// the view does is not done: the view shown is another account's. For the account shown
    /// it is that account's message, as with one account.
    ///
    /// Beside the account being added (the card of a call that rings on a listed account
    /// shows over its login screen) it follows the rule of a press in the rail there: the
    /// adding is given up first ([`Shell::leave_adding_keeping_front`]), and nothing reaches
    /// the account being added.
    fn for_account(&mut self, key: AccountKey, message: main::Message) -> Task<UiMessage> {
        if self.client.adding.is_some() && key != self.shown {
            return self.leave_adding_keeping_front(key, message);
        }
        if key == self.shown {
            return self.update(UiMessage::Main(message));
        }
        match message.into_action() {
            Some(action) => self.send_client(ClientEvent::Account(key, CoreEvent::User(action))),
            None => Task::none(),
        }
    }

    /// A press in the rail beside the account being added (multi-instance plan Task 21):
    /// the adding is given up ([`ClientAction::CancelAdding`]), then `then`'s message is
    /// done in its account's group as a press there would be, the adding gone. An account
    /// not in front comes to the front first ([`ClientAction::BringToFront`]); what the store
    /// does goes to that account right after, in order; what only the view does (the "+"
    /// dialog, a menu) waits until a snapshot shows the account, the adding gone
    /// ([`Shell::follow_front`]).
    ///
    /// What changes the view too ([`main::Message::changes_view_too`], the soundboard of
    /// another account's call panel, plan Task 30) waits as a whole, as in
    /// [`Shell::in_account`].
    fn leave_adding(&mut self, then: Option<(AccountKey, main::Message)>) -> Task<UiMessage> {
        self.leave_adding_then(then, true)
    }

    /// [`main::Message::ForAccount`] beside the account being added ([`Shell::for_account`]):
    /// the adding is given up as by a press in the rail ([`Shell::leave_adding`]), then
    /// `message` is done for account `key` as it would be once the adding is gone, but the
    /// front stays where it is (answering a call on another account does not bring it
    /// forward, spec §6.2): what it asks of the store goes to `key`; what only the view does
    /// waits for `key` to show when it is the front account, and is not done otherwise.
    fn leave_adding_keeping_front(
        &mut self,
        key: AccountKey,
        message: main::Message,
    ) -> Task<UiMessage> {
        self.leave_adding_then(Some((key, message)), false)
    }

    /// [`Shell::leave_adding`]; `bring` brings `then`'s account to the front.
    fn leave_adding_then(
        &mut self,
        then: Option<(AccountKey, main::Message)>,
        bring: bool,
    ) -> Task<UiMessage> {
        let leaving = self.client.adding.as_ref().map(|(key, _)| *key);
        let mut events = vec![ClientEvent::Client(ClientAction::CancelAdding)];
        self.after_front = None;
        if let Some((key, message)) = then {
            let in_front = self.client.front == Some(key);
            if bring && !in_front {
                events.push(ClientEvent::Client(ClientAction::BringToFront(key)));
                self.asked_front = Some(key);
            }
            // Whether `key` shows once the adding is gone.
            let shows = bring || in_front;
            let action = Some(message.clone())
                .filter(|message| !(shows && message.changes_view_too()))
                .and_then(main::Message::into_action);
            match action {
                Some(action) => events.push(ClientEvent::Account(key, CoreEvent::User(action))),
                None if shows => {
                    self.after_front = Some(AfterFront {
                        key,
                        message,
                        leaving,
                    });
                }
                // Only the view of an account that is not shown: nothing, as in
                // [`Shell::for_account`].
                None => {}
            }
        }
        self.send_all(events)
    }

    /// Does what waits for its account to come to the front ([`Shell::in_account`]) once a
    /// snapshot has it there: when that account is shown; dropped when another one is shown
    /// instead (an account being added).
    fn follow_front(&mut self) -> Task<UiMessage> {
        let Some(after) = &self.after_front else {
            return Task::none();
        };
        if self.client.front != Some(after.key) {
            return Task::none();
        }
        // A snapshot from before the adding was given up: it still shows the account being
        // added.
        if after.leaving.is_some()
            && self.client.adding.as_ref().map(|(key, _)| *key) == after.leaving
        {
            return Task::none();
        }
        match self.after_front.take() {
            Some(after) if after.key == self.shown => self.update(UiMessage::Main(after.message)),
            _ => Task::none(),
        }
    }

    /// Puts `events` into the runtime's queue, in this order ([`Shell::send_client`]).
    fn send_all(&self, events: Vec<ClientEvent>) -> Task<UiMessage> {
        let mut events = events.into_iter();
        while let Some(event) = events.next() {
            match self.events.try_send(event) {
                Ok(()) => {}
                Err(TrySendError::Closed(_)) => return iced::exit(),
                Err(TrySendError::Full(event)) => {
                    // The rest follow this one, in order.
                    let rest: Vec<ClientEvent> = std::iter::once(event).chain(events).collect();
                    let queue = self.events.clone();
                    return Task::future(async move {
                        for event in rest {
                            if queue.send(event).await.is_err() {
                                return false;
                            }
                        }
                        true
                    })
                    .then(|sent| if sent { Task::none() } else { iced::exit() });
                }
            }
        }
        Task::none()
    }

    /// `task`'s answers, for the account shown now ([`UiMessage::ForAccount`]): when they
    /// come, another account may be shown (review of PR #1378).
    fn for_shown(&self, task: Task<UiMessage>) -> Task<UiMessage> {
        let key = self.shown;
        task.map(move |message| UiMessage::ForAccount(key, Box::new(message)))
    }

    /// Puts `event` into the runtime's queue for the account shown
    /// (`ClientEvent::Account(shown, event)`): what the user did on screen is for the account
    /// on screen when they did it.
    fn send(&self, event: CoreEvent) -> Task<UiMessage> {
        self.send_client(ClientEvent::Account(self.shown, event))
    }

    /// Puts `event` into the runtime's queue, in order. A full queue is waited for (in
    /// order of arrival; the runtime drains 1024 slots far faster than a user fills them);
    /// a closed one means the runtime has stopped, and so does the application.
    fn send_client(&self, event: ClientEvent) -> Task<UiMessage> {
        match self.events.try_send(event) {
            Ok(()) => Task::none(),
            Err(TrySendError::Closed(_)) => iced::exit(),
            Err(TrySendError::Full(event)) => {
                let events = self.events.clone();
                Task::future(async move { events.send(event).await.is_ok() })
                    .then(|sent| if sent { Task::none() } else { iced::exit() })
            }
        }
    }
}

/// A message of Settings → Profile (Profile plan, Task 9).
fn profile_message(message: settings::profile::Message) -> UiMessage {
    UiMessage::Settings(settings::Message::Profile(message))
}

/// A message of the settings' entrance sound section.
fn entrance_message(message: settings::voice_video::entrance::Message) -> UiMessage {
    UiMessage::Settings(settings::Message::Entrance(message))
}

/// Has `files` read the group icon picked in the group settings and hands its picture back
/// for the preview (#383); a file over the icon limit or unreadable has none.
fn read_group_icon(
    files: &dyn SoundFileReader,
    request: main::dms::IconRequest,
) -> Task<UiMessage> {
    let max = usize::try_from(flaxative_core::chat::dms::GROUP_ICON_MAX_SIZE).unwrap_or(usize::MAX);
    let read = files.read(request.path, max);
    let file_id = request.file_id;
    Task::perform(read, move |result| {
        let bytes = result
            .ok()
            .map(|bytes| std::sync::Arc::new(bytes.as_slice().to_vec()));
        UiMessage::Main(main::Message::Dms(main::dms::Message::IconRead {
            file_id,
            bytes,
        }))
    })
}

/// Has `files` read the new community's picked icon for its crop step (#604) or its round
/// preview (Daily use 34b); a file larger than the server takes is not read.
fn read_guild_icon(
    files: &dyn SoundFileReader,
    request: main::dms::IconRequest,
) -> Task<UiMessage> {
    use main::modals::add_guild::Message;
    let max = usize::try_from(flaxative_core::invites::GUILD_ICON_MAX_SIZE).unwrap_or(usize::MAX);
    let read = files.read(request.path, max);
    let file_id = request.file_id;
    Task::perform(read, move |result| {
        let bytes = result
            .ok()
            .map(|bytes| std::sync::Arc::new(bytes.as_slice().to_vec()));
        UiMessage::Main(main::Message::AddGuild(Message::IconRead {
            file_id,
            bytes,
        }))
    })
}

/// Shows the open dialog for a new community's icon ("Upload icon") and hands the picked
/// file, as `files` names it, back to the modal (Daily use 34b).
fn pick_guild_icon(dialogs: &dyn Dialogs, files: Arc<dyn LocalFiles>) -> Task<UiMessage> {
    use main::modals::add_guild::Message;
    let pick = dialogs.pick_files(false);
    Task::perform(
        async move {
            match pick.await.into_iter().next() {
                Some(picked) => files.describe(vec![picked.path]).await.into_iter().next(),
                None => None,
            }
        },
        |file| UiMessage::Main(main::Message::AddGuild(Message::IconPicked(file))),
    )
}

/// Where a soundboard dialog's answers go: the popout's ([`to_popout`]) or community
/// settings' Soundboard tab's (#1573).
type ToSoundboard = fn(main::soundboard::Message) -> UiMessage;

/// The popout's dialogs.
fn to_popout(message: main::soundboard::Message) -> UiMessage {
    UiMessage::Main(main::Message::Soundboard(message))
}

/// Community settings' Soundboard tab's dialogs (#1573).
fn to_soundboard_tab(message: main::soundboard::Message) -> UiMessage {
    UiMessage::GuildSettings(entity_settings::guild::Message::Soundboard(
        entity_settings::guild::soundboard::Message::Dialog(message),
    ))
}

/// Has `files` read the sound file a soundboard upload dialog asked for and hands it
/// back to that dialog (through `to`). A file larger than the server takes is not read.
fn read_sound_file(
    files: &dyn SoundFileReader,
    request: main::soundboard::upload::FileRequest,
    to: ToSoundboard,
) -> Task<UiMessage> {
    use main::soundboard::{Message, upload};
    let read = files.read(request.path.clone(), flaxative_core::voice::MAX_SOUND_BYTES);
    Task::perform(read, move |result| {
        let result = result.map_err(|error| match error {
            FileError::TooLarge => {
                upload::upload_error(&flaxative_core::voice::UploadError::TooLarge)
            }
            FileError::Io(message) => message,
            FileError::Unsupported => {
                upload::upload_error(&flaxative_core::voice::UploadError::UnsupportedFormat)
            }
        });
        to(Message::Upload(request.answer(result)))
    })
}

/// Has `files` outline the sound a soundboard trimmer asked for and hands the outline
/// back to that trimmer.
fn outline_sound(
    files: &dyn SoundFileReader,
    request: main::soundboard::trimmer::OutlineRequest,
    to: ToSoundboard,
) -> Task<UiMessage> {
    use main::soundboard::{Message, upload};
    let outline = files.outline(request.bytes.clone(), request.content_type.clone());
    Task::perform(outline, move |result| {
        to(Message::Upload(upload::Message::Trimmer(
            request.answer(result),
        )))
    })
}

/// Has `files` trim the selection a soundboard trimmer asked for and hands the WAV file
/// back to that trimmer.
fn trim_sound(
    files: &dyn SoundFileReader,
    request: main::soundboard::trimmer::TrimRequest,
    to: ToSoundboard,
) -> Task<UiMessage> {
    use main::soundboard::{Message, upload};
    let trim = files.trim(
        request.bytes.clone(),
        request.content_type.clone(),
        request.range.clone(),
        request.mono,
    );
    Task::perform(trim, move |result| {
        to(Message::Upload(upload::Message::Trimmer(
            request.answer(result),
        )))
    })
}

/// Shows the open dialog a soundboard upload dialog asked for ("Browse…") and hands the
/// picked path back to it.
fn pick_sound_file(
    dialogs: &dyn Dialogs,
    request: main::soundboard::upload::PickRequest,
    to: ToSoundboard,
) -> Task<UiMessage> {
    use main::soundboard::Message;
    Task::perform(dialogs.pick_files(false), move |files| {
        let path = files.into_iter().next().map(|file| file.path);
        to(Message::Upload(request.answer(path)))
    })
}

/// The current time in Unix seconds; 0 when the clock is before 1970.
fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .unwrap_or(0)
}

/// A seed that differs from one start to the next (the start-up screen's quote, as the
/// original's `Math.random()`): the clock's sub-second part.
fn random_seed() -> usize {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.subsec_nanos() as usize)
}

/// Whether the window is fullscreen: the call's fullscreen, or a video's (Text chat 67).
#[must_use]
pub fn window_fullscreen(app: &App, local: &Local) -> bool {
    local.call.fullscreen || video_player::fullscreen(app).is_some()
}

/// The shell without a display, for the window lifecycle's tests
/// (`tests/window_lifecycle.rs`): booted as [`run`] boots it, updated with synthetic
/// messages; the tasks it answers are dropped and the window operations it performed are
/// kept ([`TestDaemon::take_ops`]).
#[doc(hidden)]
pub struct TestDaemon {
    shell: Shell,
}

impl TestDaemon {
    /// The shell as [`run`] boots it, on `system`, on a desktop that is no tiling window
    /// manager.
    #[must_use]
    pub fn boot(
        snapshots: watch::Receiver<Arc<ClientSnapshot>>,
        events: mpsc::Sender<ClientEvent>,
        services: Services,
        system: WindowSystem,
    ) -> Self {
        Self::boot_on(snapshots, events, services, system, false)
    }

    /// [`TestDaemon::boot`] on a desktop that is a tiling window manager (`tiling`) or not
    /// (#1500: the system's title bar until the user chooses).
    #[must_use]
    pub fn boot_on(
        snapshots: watch::Receiver<Arc<ClientSnapshot>>,
        events: mpsc::Sender<ClientEvent>,
        services: Services,
        system: WindowSystem,
        tiling: bool,
    ) -> Self {
        let handed = Handed {
            files: services.files,
            dialogs: services.dialogs,
            images: services.images,
            clipboard: services.clipboard,
            local_files: services.local_files,
            copied: Copied(Arc::new(std::sync::Mutex::new(services.copied))),
            commands: Commands(Arc::new(std::sync::Mutex::new(services.window_commands))),
            host: services.window_host,
            frames: services.frames,
            launch: services.launch,
            system,
            scheme: services.system_scheme,
            motion: services.reduced_motion,
            tiling,
            round_corners: services.round_corners,
            version: services.version,
            version_line: services.version_line,
            first_frame: FirstFrame::new(services.first_frame),
            custom_theme: services.custom_theme,
        };
        let (shell, _) = Shell::boot_recording(snapshots, events, handed, true);
        Self { shell }
    }

    /// Handles `message`; the tasks it answers are dropped.
    pub fn update(&mut self, message: UiMessage) {
        let _ = self.shell.update(message);
    }

    /// The window operations performed since the last call, in order.
    pub fn take_ops(&mut self) -> Vec<WindowOp> {
        self.shell
            .recorded
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    #[must_use]
    pub fn lifecycle(&self) -> &Lifecycle {
        &self.shell.lifecycle
    }

    /// The store of the account shown.
    #[must_use]
    pub fn app(&self) -> &Arc<App> {
        &self.shell.app
    }

    /// The client as the shell last took it.
    #[must_use]
    pub fn client(&self) -> &Arc<ClientSnapshot> {
        &self.shell.client
    }

    /// The key of the account shown: what the window sends is for it.
    #[must_use]
    pub fn shown(&self) -> AccountKey {
        self.shell.shown
    }

    /// The keys whose view-local state is kept aside, in key order.
    #[must_use]
    pub fn parked(&self) -> Vec<AccountKey> {
        let mut keys: Vec<AccountKey> = self.shell.parked.keys().copied().collect();
        keys.sort_unstable();
        keys
    }

    /// The window title the application's title function returns for a build named
    /// `version` ([`window_title`]).
    #[must_use]
    pub fn title(&self, version: &str) -> String {
        self.shell.title(version)
    }

    /// What the window draws ([`view_client`] for the shell's client and view-local state),
    /// through the same path as the window's view function, without the client's title bar
    /// (#1500; [`TestDaemon::view_window`] has it), as the screenshot suite draws the client.
    #[must_use]
    pub fn view(&self) -> Element<'_, UiMessage> {
        self.shell.draw()
    }

    /// What the window's view function returns: [`TestDaemon::view`] under the client's title
    /// bar and with its resize band, as [`TestDaemon::chrome`] says (#1500).
    #[must_use]
    pub fn view_window(&self) -> Element<'_, UiMessage> {
        self.shell.draw_window()
    }

    /// How the window is dressed: whose title bar, maximised, fullscreen (#1500).
    #[must_use]
    pub fn chrome(&self) -> Chrome {
        self.shell.chrome()
    }

    #[must_use]
    pub fn local(&self) -> &Local {
        &self.shell.local
    }

    pub fn local_mut(&mut self) -> &mut Local {
        &mut self.shell.local
    }

    /// `by` passes on the window's clock without a frame (the animation clock stopped): the
    /// shell's start moves back by `by`, as if it had started that much earlier.
    pub fn advance_clock(&mut self, by: Duration) {
        self.shell.started = self
            .shell
            .started
            .checked_sub(by)
            .expect("an instant that far back");
    }

    /// Whether the animation clock (`window::frames()`) is subscribed.
    #[must_use]
    pub fn clock_running(&self) -> bool {
        self.shell.clock_running()
    }

    /// The theme the application's theme function returns: what the next frame draws with.
    #[must_use]
    pub fn theme(&self) -> Theme {
        self.shell.theme
    }

    /// The scale factor the application's scale factor function returns ([`scale_factor`]).
    #[must_use]
    pub fn scale_factor(&self) -> f32 {
        scale_factor(self.shell.appearance())
    }
}

/// Which screen (and step of it) a store is on, as far as keyboard focus is concerned.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Credentials,
    /// The password after the login field, on an instance asked how a login signs in.
    Password,
    /// "Email me a code" for a new account: nothing to type.
    NewAccount,
    /// The emailed code.
    SignInCode,
    Totp,
    /// "Sign in with your browser"'s waiting card (#1534): nothing to type.
    Browser,
    /// The registration form (#1349).
    Registration,
    /// A recovery page or step (#1350); the new key's card is `None`.
    Recovery(
        Option<flaxative_core::recovery::Page>,
        flaxative_core::recovery::LinkStep,
    ),
    LoggedIn,
}

impl Step {
    fn of(app: &App) -> Self {
        let recovery = &app.session.recovery;
        match app.session.auth {
            Auth::LoggedOut { .. } | Auth::Discovering | Auth::Recovering if recovery.open => {
                let page = recovery
                    .page(app.session.username_sign_in)
                    .filter(|_| recovery.new_kit.is_none());
                Self::Recovery(page, recovery.link_step)
            }
            Auth::LoggedOut { .. }
            | Auth::Discovering
            | Auth::LoggingIn
            | Auth::Registering
            | Auth::Recovering
                if app.session.registration.open =>
            {
                Self::Registration
            }
            Auth::LoggedOut { .. } | Auth::LoggingIn | Auth::Identifying
                if app.session.identifier_first =>
            {
                match app.session.identify.step {
                    IdentifyStep::Entry => Self::Credentials,
                    IdentifyStep::Password => Self::Password,
                    IdentifyStep::NewAccount { .. } => Self::NewAccount,
                    IdentifyStep::Code { .. } => Self::SignInCode,
                }
            }
            Auth::LoggedOut { .. }
            | Auth::Discovering
            | Auth::LoggingIn
            | Auth::Registering
            | Auth::Recovering
            | Auth::Identifying => Self::Credentials,
            Auth::AwaitingTotp { .. } => Self::Totp,
            Auth::Browser => Self::Browser,
            Auth::LoggedIn { .. } => Self::LoggedIn,
        }
    }
}

/// Puts the keyboard focus where typing starts on the step `app` is on.
fn focus_for(app: &App) -> Task<UiMessage> {
    match Step::of(app) {
        Step::Credentials => operation::focus(login::LOGIN_INPUT),
        Step::Password => operation::focus(login::PASSWORD_INPUT),
        Step::SignInCode => operation::focus(login::SIGN_IN_CODE_INPUT),
        Step::Totp => operation::focus(login::CODE_INPUT),
        Step::Registration => operation::focus(login::register::FIRST_INPUT),
        Step::Recovery(Some(_), _) => operation::focus(login::forgot::FIRST_INPUT),
        Step::Recovery(None, _) | Step::NewAccount | Step::Browser | Step::LoggedIn => Task::none(),
    }
}

#[cfg(test)]
mod tests {
    /// #923: an input reads back as no later than it happened, also in the first
    /// microsecond after the origin (an input that is the first thing to ask for it), and no
    /// more than a microsecond earlier.
    #[test]
    fn an_input_reads_back_no_later_than_it_happened() {
        use std::time::{Duration, Instant};

        use super::{input_stamp, stamp_instant};

        let origin = Instant::now();
        for elapsed in [
            Duration::ZERO,
            Duration::from_nanos(1),
            Duration::from_nanos(999),
            Duration::from_micros(1),
            Duration::from_nanos(1_500),
            Duration::from_secs(3600),
        ] {
            let input = origin + elapsed;
            let stamp = input_stamp(elapsed);
            assert_ne!(stamp, 0, "0 reads as no input yet");
            let read = stamp_instant(origin, stamp);
            assert!(read <= input, "{elapsed:?}: read back after the input");
            assert!(
                read + Duration::from_micros(1) > input,
                "{elapsed:?}: read back more than a microsecond early"
            );
        }
        assert_eq!(stamp_instant(origin, 0), origin, "no input yet: the origin");
    }

    use flaxative_video::VideoKey;
    use flaxative_video::pattern::TestPattern;
    use iced::futures::future::BoxFuture;

    use super::*;
    use flaxative_core::CoreConfig;
    use flaxative_core::voice::SoundBytes;

    struct NoFiles;

    impl SoundFileReader for NoFiles {
        fn read(
            &self,
            _path: std::path::PathBuf,
            _max_bytes: usize,
        ) -> BoxFuture<'static, Result<SoundBytes, FileError>> {
            Box::pin(async { Err(FileError::Unsupported) })
        }
    }

    fn boot(frames: FrameBus) -> Shell {
        let (_, snapshots) = watch::channel(crate::testing::solo(App::new(CoreConfig::new(
            url::Url::parse("https://fluxer.test").expect("a URL"),
        ))));
        let (events, _) = mpsc::channel(1);
        let services = Handed {
            files: Arc::new(NoFiles),
            dialogs: None,
            images: None,
            clipboard: None,
            local_files: None,
            copied: Copied(Arc::new(std::sync::Mutex::new(None))),
            commands: Commands(Arc::new(std::sync::Mutex::new(None))),
            host: None,
            frames,
            launch: Launch::default(),
            system: WindowSystem::X11,
            scheme: None,
            motion: None,
            tiling: false,
            round_corners: false,
            version: String::new(),
            version_line: String::new(),
            first_frame: FirstFrame::default(),
            custom_theme: None,
        };
        Shell::boot(snapshots, events, services).0
    }

    /// With the user settings opened over the community settings (Ctrl+, while they show),
    /// the user settings are what `screen` draws, so Escape closes them, not the community
    /// settings hidden under them.
    #[test]
    fn escape_closes_the_user_settings_drawn_over_the_community_settings() {
        use flaxative_core::admin::guild::{GuildSettings, GuildTab};
        use flaxative_core::event::SettingsTab;

        let mut shell = boot(FrameBus::new());
        let (events, mut received) = mpsc::channel(8);
        shell.events = events;
        let mut app = App::new(CoreConfig::new(
            url::Url::parse("https://fluxer.test").expect("a URL"),
        ));
        app.admin.guild_settings = Some(GuildSettings::new(
            fluxer_proto::Snowflake(1),
            GuildTab::Overview,
        ));
        app.ui.settings = Some(SettingsTab::MyProfile);
        shell.app = Arc::new(app);
        let _ = shell.update(UiMessage::Window(WindowEvent::Escape));
        assert!(
            matches!(
                received.try_recv(),
                Ok(ClientEvent::Account(
                    AccountKey::FIRST,
                    CoreEvent::User(UserAction::CloseSettings)
                ))
            ),
            "Escape closes the user settings on top"
        );
        assert!(received.try_recv().is_err(), "and nothing else");
    }

    /// Logged in to the basic scenario's READY with #general and its member list open, the
    /// store's clock at 2026-11-21 19:00; with ada playing "Example Quest" since 18:30
    /// (`playing`), or with nobody playing.
    fn member_list_app(playing: bool) -> App {
        use flaxative_core::{ApiResult, LocalSettings, PersistResult};
        use fluxer_proto::{GatewayEvent, Snowflake};
        const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
        const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
        const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
        const PLAYING: &str =
            include_str!("../../../fixtures/gateway/presence_update_activity.json");
        fn dispatch(frame: &str) -> GatewayEvent {
            let frame: serde_json::Value = serde_json::from_str(frame).expect("fixture frame");
            let name = frame["t"].as_str().expect("dispatch name");
            GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("a dispatch")
        }
        let mut app = App::new(CoreConfig::new(
            url::Url::parse("https://fluxer.example/").expect("instance URL"),
        ));
        app.apply(CoreEvent::Persisted(PersistResult::Loaded {
            token: None,
            settings: LocalSettings::new(uuid::Uuid::from_u128(7), "status-token".to_owned()),
            cached_ready: None,
        }));
        app.apply(CoreEvent::User(UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: secrecy::SecretString::from("demo"),
        }));
        app.apply(CoreEvent::Api(ApiResult::Discover(
            serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
        )));
        app.apply(CoreEvent::Api(ApiResult::Login(
            serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
        )));
        app.apply(CoreEvent::Gateway(dispatch(READY)));
        app.apply(CoreEvent::User(UserAction::SelectGuild(Some(Snowflake(
            1_554_245_914_976_059_392,
        )))));
        app.apply(CoreEvent::User(UserAction::SelectChannel(Snowflake(
            1_554_245_923_565_993_984,
        ))));
        app.notif_settings
            .set_clock(flaxative_core::notif_settings::Clock::Fixed(
                Timestamp::from_unix_millis(1_795_287_600_000).expect("a timestamp"),
            ));
        if playing {
            app.apply(CoreEvent::Gateway(dispatch(PLAYING)));
        }
        app
    }

    #[test]
    fn desktop_tab_icons_share_sidebar_sources_and_fail_closed() {
        use flaxative_core::{AvatarSource, selectors::DmAvatar};
        use fluxer_proto::Snowflake;
        let mut app = member_list_app(false);
        let guild_id = Snowflake(1_554_245_914_976_059_392);
        let channel_id = Snowflake(1_554_245_923_565_993_984);
        let dm_id = Snowflake(1_554_246_065_299_914_752);
        let guild = &app.guilds.by_id[&guild_id].guild;
        let expected = flaxative_core::guild_icon(app.session.endpoints.as_ref().expect("endpoints"), guild_id, guild.icon.as_deref()).expect("fixture guild icon").still;
        assert_eq!(desktop_tab_icon_url(&app, channel_id), Some(expected));
        let row = flaxative_core::selectors::sidebar::dm_row(&app, dm_id).expect("fixture direct message");
        let DmAvatar::User(avatar) = row.avatar else { panic!("direct message avatar") };
        assert_eq!(desktop_tab_icon_source(&app, dm_id), Some(avatar.still()));
        // A DM without a recipient still gets the bundled default and no remote request.
        app.channels.by_id.get_mut(&dm_id).expect("fixture DM").recipients.clear();
        assert_eq!(desktop_tab_icon_source(&app, dm_id), Some(AvatarSource::Default(0)));
        assert_eq!(desktop_tab_icon_url(&app, dm_id), None);
        // Removing the guild invalidates its channel permission even if the channel is cached.
        app.guilds.by_id.remove(&guild_id);
        assert_eq!(desktop_tab_icon_source(&app, channel_id), None);
        assert_eq!(desktop_tab_icon_source(&app, Snowflake(1)), None);
    }

    /// The number of subscriptions the shell runs.
    fn subscriptions(shell: &Shell) -> usize {
        iced::advanced::subscription::into_recipes(shell.subscription()).len()
    }

    /// The status popout's expiry submenu (#598): one more subscription, its timer, only
    /// while the pointer rests on a status row whose submenu is not open yet.
    #[test]
    fn the_status_expiry_timer_runs_only_while_a_row_waits() {
        let mut shell = boot(FrameBus::new());
        let idle = subscriptions(&shell);
        shell.local.account.status.expiry_hover =
            Some((2, Instant::now() + main::status_popout::EXPIRY_HOVER_DELAY));
        assert_eq!(subscriptions(&shell), idle + 1, "the hover timer");
        shell.local.account.status.expiry_hover = None;
        assert_eq!(subscriptions(&shell), idle);
    }

    /// The member list's clock (#1413) as the shell wires it (#1415 review, findings 2 and
    /// 7): one more subscription, the one-second clock, while a member row with a clock is
    /// drawn in a shown window, and not while the window is minimised or hidden.
    #[test]
    fn the_member_rows_clock_ticks_only_in_a_window_on_screen() {
        let mut shell = boot(FrameBus::new());
        let id = window::Id::unique();
        let _ = shell.lifecycle.event(LifecycleEvent::Window(
            id,
            window::Event::Opened {
                position: None,
                size: iced::Size::new(1280.0, 800.0),
            },
        ));
        assert!(shell.lifecycle.shown(), "the window is open");
        shell.app = Arc::new(member_list_app(false));
        assert!(!shell.activity_clock_runs());
        let idle = subscriptions(&shell);
        shell.app = Arc::new(member_list_app(true));
        assert!(shell.activity_clock_runs());
        assert_eq!(subscriptions(&shell), idle + 1, "the one-second clock");
        // Minimised (X11, Windows): no clock.
        let _ = shell.lifecycle.event(LifecycleEvent::State {
            id,
            maximized: false,
            minimized: Some(true),
        });
        assert!(shell.lifecycle.minimized());
        assert!(!shell.activity_clock_runs());
        assert_eq!(subscriptions(&shell), idle);
        // Restored: it runs again.
        let _ = shell.lifecycle.event(LifecycleEvent::State {
            id,
            maximized: false,
            minimized: Some(false),
        });
        assert!(shell.activity_clock_runs());
        assert_eq!(subscriptions(&shell), idle + 1);
        // Wayland does not say (`None`): the window counts as not minimised.
        let _ = shell.lifecycle.event(LifecycleEvent::State {
            id,
            maximized: false,
            minimized: None,
        });
        assert!(shell.activity_clock_runs());
    }

    /// The views read the runtime's bus: a frame the runtime publishes (a watched screen
    /// share's, a capture thumbnail, a stream preview) is what the stream tile, the source
    /// picker and the hover card draw. Before, the shell kept a bus of its own that nothing
    /// ever wrote to, and every watched stream was black.
    #[test]
    fn the_views_read_the_runtimes_frame_bus() {
        let runtime_bus = FrameBus::new();
        let shell = boot(runtime_bus.clone());
        let remote = VideoKey::Remote {
            sid: "TR_screen".to_owned(),
        };
        runtime_bus.publish(remote.clone(), TestPattern::new(64, 36).frame(0));
        assert!(
            shell.local.media.frames.get(&remote).is_some(),
            "the stream tiles' bus is the runtime's"
        );
        for (what, bus) in [
            ("the source picker", &shell.local.screenshare.picker.frames),
            ("the stream hover card", &shell.local.stream_hover.frames),
        ] {
            assert!(
                bus.as_ref().is_some_and(|bus| bus.get(&remote).is_some()),
                "{what} reads the runtime's bus"
            );
        }
    }

    /// While a shown video has no frame yet, the shell's clock runs, so the first frame is
    /// drawn as soon as it lands on the bus; once there is one, the widget redraws itself
    /// and the clock stops.
    #[test]
    fn the_clock_runs_until_the_own_capture_has_a_frame() {
        use flaxative_core::voice::stream::GoLive;
        use flaxative_core::voice::{
            Degradation, EncodeParams, EncoderBackend, SourceChoice, VideoCodec,
        };

        let bus = FrameBus::new();
        let mut app = App::new(CoreConfig::new(
            url::Url::parse("https://fluxer.test").expect("a URL"),
        ));
        assert!(!awaits_first_frame(&app, &bus), "nothing is shown");
        app.voice.streams.outgoing = GoLive::Live {
            source: SourceChoice::SystemPicker,
            video_sid: None,
            audio_sid: None,
            codec: VideoCodec::Vp8,
            params: EncodeParams {
                width: 1280,
                height: 720,
                fps: 30,
                max_bitrate: 2_500_000,
                degradation: Degradation::MaintainResolution,
                scalability_mode: None,
                backend: EncoderBackend::Auto,
                encoder_gpu: None,
                motion: false,
            },
        };
        assert!(awaits_first_frame(&app, &bus), "the own tile waits");
        bus.publish(VideoKey::LocalCapture, TestPattern::new(64, 36).frame(0));
        assert!(!awaits_first_frame(&app, &bus), "the widget takes over");
    }

    /// Image files in the upload tray get their picture (#782): the shell asks `LocalFiles`
    /// for each new one once, a pasted image included, and the tray's store keeps the
    /// answer. Before, nothing asked, and every tile showed the file icon.
    #[test]
    fn the_shell_asks_for_the_previews_of_tray_images() {
        use flaxative_core::chat::{Draft, FileRef, FileSource, PendingAttachment};
        use image::{Rgba, RgbaImage};

        #[derive(Default)]
        struct Previewing(std::sync::Mutex<Vec<u64>>);

        impl LocalFiles for Previewing {
            fn describe(
                &self,
                _paths: Vec<std::path::PathBuf>,
            ) -> BoxFuture<'static, Vec<FileRef>> {
                Box::pin(async { Vec::new() })
            }

            fn keep_pasted(&self, _png: crate::files::PngBytes) -> FileRef {
                unreachable!("nothing is pasted here")
            }

            fn preview(
                &self,
                file: FileRef,
                max_bytes: u64,
                cover: (u32, u32),
            ) -> BoxFuture<'static, Option<RgbaImage>> {
                assert_eq!(max_bytes, 10 * 1024 * 1024);
                assert_eq!(cover, main::composer::attachments::PREVIEW_COVER);
                self.0.lock().expect("lock").push(file.id);
                Box::pin(async { Some(RgbaImage::from_pixel(4, 3, Rgba([255, 0, 0, 255]))) })
            }
        }

        let previewing = Arc::new(Previewing::default());
        let (_, snapshots) = watch::channel(crate::testing::solo(App::new(CoreConfig::new(
            url::Url::parse("https://fluxer.test").expect("a URL"),
        ))));
        let (events, _) = mpsc::channel(1);
        let services = Handed {
            files: Arc::new(NoFiles),
            dialogs: None,
            images: None,
            clipboard: None,
            local_files: Some(Arc::clone(&previewing) as Arc<dyn LocalFiles>),
            copied: Copied(Arc::new(std::sync::Mutex::new(None))),
            commands: Commands(Arc::new(std::sync::Mutex::new(None))),
            host: None,
            frames: FrameBus::new(),
            launch: Launch::default(),
            system: WindowSystem::X11,
            scheme: None,
            motion: None,
            tiling: false,
            round_corners: false,
            version: String::new(),
            version_line: String::new(),
            first_frame: FirstFrame::default(),
            custom_theme: None,
        };
        let mut shell = Shell::boot(snapshots, events, services).0;

        let file =
            |id: u64, source: FileSource, name: &str, content_type: &str| PendingAttachment {
                file: FileRef {
                    id,
                    source,
                    name: name.to_owned(),
                    size: 2048,
                    content_type: content_type.to_owned(),
                },
                filename: name.to_owned(),
                description: None,
                spoiler: false,
            };
        let mut app = App::new(CoreConfig::new(
            url::Url::parse("https://fluxer.test").expect("a URL"),
        ));
        let channel = fluxer_proto::Snowflake(5);
        app.chat.composer.by_channel.insert(
            channel,
            Draft {
                channel_id: channel,
                attachments: vec![
                    file(7, FileSource::Clipboard(1), "image.png", "image/png"),
                    file(
                        8,
                        FileSource::Text("hello".to_owned()),
                        "message.txt",
                        "text/plain",
                    ),
                ],
                ..Draft::default()
            },
        );
        shell.app = Arc::new(app);
        let _ = shell.update(UiMessage::ImagesDue);
        assert_eq!(*previewing.0.lock().expect("lock"), [7], "the pasted image");
        let _ = shell.update(UiMessage::ImagesDue);
        assert_eq!(*previewing.0.lock().expect("lock"), [7], "once");
        assert!(shell.local.media.previews.get(7).is_none());
        let _ = shell.update(UiMessage::Preview {
            file_id: 7,
            picture: Some(RgbaImage::from_pixel(4, 3, Rgba([255, 0, 0, 255]))),
        });
        assert!(
            shell.local.media.previews.get(7).is_some(),
            "the tile's picture"
        );
    }
}

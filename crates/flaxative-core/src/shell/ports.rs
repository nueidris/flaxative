//! The desktop shell's ports (Desktop shell plan, Task 6; spec §5): what the UI asks
//! ([`ShellAction`]), what the platform reports ([`ShellEvent`]) and what the store asks the
//! runtime to do ([`ShellCommand`]), with the types they carry in their final shapes.
//!
//! The tasks that fill a group give it its behaviour; until then the reducer ignores it.
//! Registries are append-only (plan, Global Constraints): a new variant goes at the end, and
//! every `ALL` array has its exhaustiveness test in `tests/shell_ports.rs`.
//!
//! Key data never reaches a log (spec §12): the `Debug` of [`KeyCombo`], [`ShortcutInput`],
//! [`ActivationToken`], [`InstanceMessage::OpenUrl`] and [`ShellAction::Link`] prints `…` in place of the value.

use std::fmt;

use fluxer_proto::UserStatus;

use crate::client::AccountKey;

use super::notif_prefs::NotificationPrefsAction;
use super::settings::ShellSettingChange;
use super::system_shortcuts::Env;

/// Writes `Name(…)`: the type is named, its value is not.
fn redacted(f: &mut fmt::Formatter<'_>, name: &str) -> fmt::Result {
    write!(f, "{name}(…)")
}

// ---------------------------------------------------------------------------------------
// Actions (the UI, the tray and the window ask)
// ---------------------------------------------------------------------------------------

/// Something the user did that the desktop shell handles, carried by
/// [`UserAction::Shell`](crate::UserAction::Shell). Its `Debug` leaves a link's text out.
#[derive(Clone, PartialEq, Eq)]
pub enum ShellAction {
    /// A switch of Settings → Desktop (or of the system-wide shortcuts section) changed.
    SetSetting(ShellSettingChange),
    /// A tray menu row or the tray icon (Task 8).
    Tray(TrayAction),
    /// The window moved, was resized, maximised, shown or hidden (Task 9).
    Window(WindowRequest),
    /// A `fluxer://` or `flaxative://` link to open (Task 10). Never logged.
    Link(String),
    /// A task of the launcher (`--task`, the Windows jump list; Task 10).
    Task(ShellTask),
    /// Settings → Keybinds (Task 11).
    Keybind(KeybindAction),
    /// The "System-wide shortcuts" section (Task 12).
    SystemShortcuts(SystemShortcutsAction),
    /// Settings → Notifications: the inactive timeout, the mention preference and the sounds
    /// (Task 14).
    NotificationPrefs(NotificationPrefsAction),
    /// The window puts the user's CSS theme on (`true`) or takes it off.
    CustomTheme(bool),
}

impl fmt::Debug for ShellAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SetSetting(change) => f.debug_tuple("SetSetting").field(change).finish(),
            Self::Tray(action) => f.debug_tuple("Tray").field(action).finish(),
            Self::Window(request) => f.debug_tuple("Window").field(request).finish(),
            Self::Link(_) => redacted(f, "Link"),
            Self::Task(task) => f.debug_tuple("Task").field(task).finish(),
            Self::Keybind(action) => f.debug_tuple("Keybind").field(action).finish(),
            Self::SystemShortcuts(action) => {
                f.debug_tuple("SystemShortcuts").field(action).finish()
            }
            Self::NotificationPrefs(action) => {
                f.debug_tuple("NotificationPrefs").field(action).finish()
            }
            Self::CustomTheme(worn) => f.debug_tuple("CustomTheme").field(worn).finish(),
        }
    }
}

/// A tray menu row (`D/DesktopTray.ts`, the `tray-action` values that apply; spec §6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayAction {
    /// The icon was clicked: hide when shown, not minimised and in front (focused, or it lost
    /// the focus to the click), else show and raise (#1545).
    ToggleWindow,
    /// "Show Flaxative" (and a double click on Windows).
    ShowWindow,
    /// "Open settings".
    OpenSettings,
    /// A row of the "Status" submenu.
    SetStatus(UserStatus),
    /// "Mute / Unmute microphone".
    ToggleMute,
    /// "Deafen / Undeafen".
    ToggleDeafen,
    /// "Disconnect from {channel}" / "Disconnect from voice".
    DisconnectVoice,
    /// "Update Flaxative now".
    UpdateNow,
    /// "Check for updates".
    CheckForUpdates,
    /// "Copy build info".
    CopyBuildInfo,
    /// "Restart Flaxative".
    Restart,
    /// "Quit Flaxative".
    Quit,
    /// "Turn off camera": shown while the camera is on (Camera spec §12, §16 D9).
    TurnOffCamera,
    /// "Stream <game>": shown while quick share is offered (Game activity spec §10).
    StreamGame,
    /// A row of "Accounts ▸": bring this account to the front (multi-instance spec §7, plan
    /// Task 28). Not in [`TrayAction::ALL`], which lists the actions without data.
    Account(AccountKey),
    /// "Accounts ▸" → "Add an account" (multi-instance spec §7, plan Task 28).
    AddAccount,
    /// "Hide Flaxative": hide the window, whether in front or not (#1545; the row was
    /// [`TrayAction::ToggleWindow`] before, which raises a window behind others now).
    HideWindow,
    /// "Turn off custom theme": shown while the window wears the user's CSS theme.
    TurnOffTheme,
}

impl TrayAction {
    /// Every action, in the menu's order; the status submenu's rows in the original's order
    /// (`D/DesktopTray.ts:458-463`).
    /// The list is append-only (the platform tray's ids are places in it): rows added later
    /// come last.
    pub const ALL: [Self; 20] = [
        Self::ToggleWindow,
        Self::ShowWindow,
        Self::OpenSettings,
        Self::SetStatus(UserStatus::Online),
        Self::SetStatus(UserStatus::Idle),
        Self::SetStatus(UserStatus::Dnd),
        Self::SetStatus(UserStatus::Invisible),
        Self::ToggleMute,
        Self::ToggleDeafen,
        Self::DisconnectVoice,
        Self::UpdateNow,
        Self::CheckForUpdates,
        Self::CopyBuildInfo,
        Self::Restart,
        Self::Quit,
        Self::TurnOffCamera,
        Self::StreamGame,
        Self::AddAccount,
        Self::HideWindow,
        Self::TurnOffTheme,
    ];
}

/// What the window reports about itself ([`window`](super::window) decides what each does). Positions and sizes
/// are the monitor's logical pixels, not the app's zoomed ones (#1214), as
/// [`WindowSettings`](crate::WindowSettings) stores them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowRequest {
    /// The window moved; only where the platform reports positions.
    Moved {
        x: i32,
        y: i32,
    },
    /// The content area was resized.
    Resized {
        width: u32,
        height: u32,
    },
    /// The window was maximised (`true`) or restored (`false`).
    Maximized(bool),
    Shown,
    Hidden,
    // Task 9, appended.
    /// The user asked to close the window (its close button, Alt+F4): the store answers
    /// with [`WindowCommand::Hide`](crate::WindowCommand::Hide) or
    /// [`WindowCommand::Quit`](crate::WindowCommand::Quit).
    CloseRequested,
    /// The window was minimised: "Minimize to tray" may hide it.
    Minimized,
    /// The window entered (`true`) or left full screen, which is never saved.
    Fullscreen(bool),
}

/// A task the launcher can ask of the running client (`--task`; Task 10).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShellTask {
    /// `--task open-settings`.
    OpenSettings,
    /// `--task new-dm`: the friend picker of a new direct message.
    NewDirectMessage,
}

impl ShellTask {
    /// Every task, in the order of the original's jump list (`D/JumpList.ts`).
    pub const ALL: [Self; 2] = [Self::OpenSettings, Self::NewDirectMessage];
}

/// Settings → Keybinds (spec §8.5; Task 11).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeybindAction {
    /// Open the recorder for a new combo of the action.
    Record(ShortcutAction),
    /// The recorder caught a combo.
    Captured(KeyCombo),
    /// Remove the action's combo at this index.
    Clear(ShortcutAction, usize),
    /// The "Global shortcut" switch of the action's combo at this index.
    SetGlobal(ShortcutAction, usize, bool),
    /// Back to the action's default combos.
    ResetDefaults(ShortcutAction),
    /// Escape in the recorder.
    CancelRecord,
}

/// The "System-wide shortcuts" section (spec §8.3, §8.5; Task 12): its buttons. The direct
/// input switch is a setting ([`ShellSettingChange::DirectInput`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SystemShortcutsAction {
    /// "Set up" and "Try again": ask the desktop to bind the shortcuts (the portal's dialog).
    SetUp,
    /// "Check again": probe the portal again after it said it has no shortcuts.
    CheckAgain,
    /// "Change in system settings": the portal's `ConfigureShortcuts` (version 2).
    Configure,
}

// ---------------------------------------------------------------------------------------
// Events (the platform reports)
// ---------------------------------------------------------------------------------------

/// What the platform side of the shell reports, carried by
/// [`CoreEvent::Shell`](crate::CoreEvent::Shell).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellEvent {
    /// Whether a tray host shows the icon (Tasks 8, 21, 22).
    TrayAvailability(TrayAvailability),
    /// A second launch's message (Tasks 10, 17).
    Instance(InstanceMessage),
    /// What the system's autostart entry says (Tasks 16, 19).
    Autostart(AutostartState),
    /// The displays' work areas (Tasks 9, 23, 24); empty when unknown (Wayland).
    Displays(Vec<Rect>),
    /// A global shortcut fired: from the matcher, or straight from the portal (Task 11).
    Shortcut(ShortcutEvent),
    /// A raw input from a back end, for the matcher or the open recorder (Task 11).
    ShortcutInput(ShortcutInput),
    /// A shortcut back end started, stopped or failed (Tasks 12, 34).
    Backend(BackendStatus),
    /// Whether the system lets the client play notification sounds (Task 13).
    SoundAllowed(bool),
    /// The session was locked, unlocked or is about to suspend (Tasks 11, 34).
    Session(SessionEvent),
    /// The status API cannot listen because another program holds its port, `Some(port)`;
    /// `None` once it listens or is switched off (Task 15, spec §11).
    StatusApiPortInUse(Option<u16>),
    // Task 12, appended.
    /// What the runtime found about the desktop: OS, session, desktop, portal, whether a
    /// keyboard can be read (Task 34 builds it; sent at start and when it changes).
    Environment(Env),
    /// What the `GlobalShortcuts` portal answered (Task 28 talks to it, Task 12 decides).
    Portal(PortalUpdate),
    /// Local storage runs read-only this session, and why; `None`: it does not (review of
    /// #1278, F4). Sent by the runtime once storage is loaded.
    StorageProblem(Option<StorageProblem>),
}

/// Why local storage keeps nothing this session (review of #1278, F4). Nothing on disk is
/// lost either way; the next start tries again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageProblem {
    /// The upgrade of a one-account profile to the per-account layout failed (a full or
    /// read-only disk, a file another program holds), or its `settings.toml` could not be
    /// read: the old files are read and nothing is written; a sign-in lasts the session.
    UpgradeFailed,
    /// `settings.toml` is there but could not be read: it is kept as it is and not written
    /// this session; settings and account list changes are not saved, and an account added
    /// now is not kept.
    SettingsUnreadable,
    /// One account's `account.toml` could not be read: that account's drafts and
    /// preferences are not saved this session; everything else is.
    AccountFileUnreadable,
}

/// What the `GlobalShortcuts` portal back end reports (`D/LinuxGlobalShortcutsPortal.ts`:
/// the open result, the bind outcome and the portal's events); [`system_shortcuts`]
/// decides what each does. Triggers are the desktop's names of keys: never logged.
///
/// [`system_shortcuts`]: super::system_shortcuts
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortalUpdate {
    /// The session is open (after `ShortcutsCommand::Start(Portal)`): the portal's version,
    /// whether the app id was registered, and the shortcuts the desktop already lists.
    Opened {
        version: u32,
        registered: bool,
        listed: Vec<PortalShortcut>,
    },
    /// The session could not be opened.
    OpenFailed(PortalOpenFailure),
    /// The answer to `ShortcutsCommand::PortalBind`.
    Bind(PortalBindOutcome),
    /// `ConfigureShortcuts` is not offered after all (`unsupported:version`).
    ConfigureUnsupported,
    /// `ShortcutsChanged`: the desktop changed the triggers (the back end releases what changed).
    Triggers(Vec<PortalShortcut>),
    /// The session was lost.
    SessionLost(PortalLoss),
    /// The portal appeared on the bus.
    Available,
}

/// A shortcut as the desktop lists it: the action and the desktop's name of its trigger
/// (`None`: not assigned). Its `Debug` leaves the trigger out.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct PortalShortcut {
    pub action: ShortcutAction,
    pub trigger: Option<String>,
}

impl fmt::Debug for PortalShortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PortalShortcut")
            .field("action", &self.action)
            .field("trigger", &self.trigger.as_ref().map(|_| "…"))
            .finish()
    }
}

/// Why the portal session could not be opened (`classifyOpenFailure`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PortalOpenFailure {
    /// No portal, or no `GlobalShortcuts` interface (`unsupported:no-portal`).
    NoPortal,
    /// Another `unsupported:` answer.
    Unsupported,
    /// The app id was refused (`identity:`).
    Identity,
    Timeout,
    Failed,
}

/// The answer to `BindShortcuts` (`PortalBindOutcome`); a call that threw is `Failed`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortalBindOutcome {
    Bound(Vec<PortalShortcut>),
    Cancelled,
    Denied,
    Failed,
}

/// Why the portal session went away (`PortalSessionLostReason`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PortalLoss {
    Closed,
    PortalRestarted,
    BusError,
}

/// Whether the tray icon can be shown (spec §6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TrayAvailability {
    Available,
    /// A watcher, but no host shows items.
    NoHost,
    /// No `org.kde.StatusNotifierWatcher` on the session bus.
    NoWatcher,
    /// "Show tray icon" is off, or `--no-tray`.
    Disabled,
}

/// A message from a second launch to the running client (spec §7.2; Task 10 gives the codec).
#[derive(Clone, PartialEq, Eq)]
pub enum InstanceMessage {
    /// Show and focus the window; `token` is the launcher's `XDG_ACTIVATION_TOKEN`, if any.
    Activate { token: Option<ActivationToken> },
    /// Open a link. Its text is never logged.
    OpenUrl(String),
    /// Run a launcher task.
    Task(ShellTask),
    /// The updater's new process is about to take over (#754).
    UpdateRelaunch,
}

impl fmt::Debug for InstanceMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Activate { token } => f.debug_struct("Activate").field("token", token).finish(),
            Self::OpenUrl(_) => redacted(f, "OpenUrl"),
            Self::Task(task) => f.debug_tuple("Task").field(task).finish(),
            Self::UpdateRelaunch => f.write_str("UpdateRelaunch"),
        }
    }
}

/// What the system's autostart entry says (spec §7.3; Task 16).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AutostartState {
    Off,
    On,
    /// The entry exists but its command moved (the AppImage was moved).
    Stale,
    /// Turned off in the system's settings (Windows "Startup apps"; on Linux an entry with
    /// `Hidden=true` or `X-GNOME-Autostart-enabled=false`), the entry still there:
    /// left alone and shown while the switch is on, removed when it is turned off.
    DisabledBySystem,
    /// Not offered for this build.
    Unavailable(AutostartUnavailable),
}

/// Why autostart is not offered (spec §7.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AutostartUnavailable {
    DevelopmentBuild,
    /// An executable outside an install or an AppImage.
    NotInstalled,
}

/// A display's work area, in the platform's desktop coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// A global shortcut pressed or released (spec §8.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ShortcutEvent {
    pub action: ShortcutAction,
    pub pressed: bool,
}

/// The four modifiers, as an input reports them held.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "the four modifier flags of the original's hook events"
)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

impl fmt::Debug for Modifiers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        redacted(f, "Modifiers")
    }
}

/// One raw input from a back end (`HookKeyEvent` / `HookMouseEvent` of
/// `D/GlobalShortcutMatcher.ts`). Never logged: its `Debug` prints `ShortcutInput(…)`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ShortcutInput {
    /// The key by DOM `code`; `None` for a mouse button or a key without one.
    pub code: Option<String>,
    /// The key by the keyboard layout (`key`), for single printable characters.
    pub layout_key: Option<String>,
    /// The back end's own code of the key, which a release is matched on (`rawKeycode`).
    pub raw_code: u32,
    /// A mouse button (3 = back, 4 = forward); `None` for a key.
    pub mouse_button: Option<u8>,
    /// The modifiers held.
    pub modifiers: Modifiers,
    /// Modifier keys held that the event's flags do not show (`unflaggedModifierCodes`).
    pub unflagged_modifiers: Vec<String>,
    /// Pressed (`true`) or released.
    pub pressed: bool,
}

impl fmt::Debug for ShortcutInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        redacted(f, "ShortcutInput")
    }
}

/// A bound combo (`ShortcutComboInput` of `D/GlobalShortcutMatcher.ts`, plus whether it is
/// global; spec §8.2). Never logged: its `Debug` prints `KeyCombo(…)`.
#[derive(Clone, Default, PartialEq, Eq, Hash)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "the original's combo fields, as the settings file stores them"
)]
pub struct KeyCombo {
    /// The key by DOM `code`; `None` derives it from `key` on a US layout.
    pub code: Option<String>,
    /// The key by name, as the recorder saw it.
    pub key: String,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
    /// A mouse button in place of a key (3 = back, 4 = forward; 1 from native capture).
    pub mouse_button: Option<u8>,
    /// The modifiers alone are the trigger.
    pub modifier_only: bool,
    /// With `modifier_only` and one modifier: both sides of it held.
    pub both_sides: bool,
    /// Works while the window is not focused.
    pub global: bool,
}

impl fmt::Debug for KeyCombo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        redacted(f, "KeyCombo")
    }
}

/// An action a shortcut can trigger (spec §8.1). The registry is append-only: a new action
/// goes at the end of [`ShortcutAction::ALL`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ShortcutAction {
    ToggleMute,
    ToggleDeafen,
    PushToTalk,
    PushToMute,
    ToggleVoiceActivity,
    Disconnect,
    AnswerCall,
    DeclineCall,
    ToggleSoundboard,
    ToggleCompactCallView,
    /// "Toggle camera" (Camera spec §12).
    VoiceToggleCamera,
    /// "Toggle voice overlay" (Overlay spec §5.1, §9).
    ToggleOverlay,
    /// "Stream the game I'm playing" (Game activity spec §10).
    QuickShareGame,
}

impl ShortcutAction {
    /// Every action, in the order of spec §8.1.
    pub const ALL: [Self; 13] = [
        Self::ToggleMute,
        Self::ToggleDeafen,
        Self::PushToTalk,
        Self::PushToMute,
        Self::ToggleVoiceActivity,
        Self::Disconnect,
        Self::AnswerCall,
        Self::DeclineCall,
        Self::ToggleSoundboard,
        Self::ToggleCompactCallView,
        Self::VoiceToggleCamera,
        Self::ToggleOverlay,
        Self::QuickShareGame,
    ];
}

/// Which back end reads global shortcuts (spec §8.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BackendKind {
    /// None: shortcuts work while the window is focused.
    #[default]
    None,
    /// Low-level hooks (Windows).
    HookWindows,
    /// XRecord (pure X11 sessions).
    XRecord,
    /// The `GlobalShortcuts` portal (Wayland).
    Portal,
    /// Direct input device access (Linux, opt-in).
    Evdev,
}

/// Why a back end could not run (spec §8.3: `permission` / `start-failed`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BackendFailure {
    Permission,
    StartFailed,
    Unsupported,
}

/// What a back end reports about itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BackendStatus {
    Started(BackendKind),
    /// Stopped, or lost: every hold is released.
    Stopped,
    Failed {
        kind: BackendKind,
        failure: BackendFailure,
    },
}

/// The session's lock and suspend (Tasks 11, 34): held actions are released.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SessionEvent {
    Locked,
    Unlocked,
    Suspending,
}

/// A Wayland activation token (`xdg_activation_v1`): from `XDG_ACTIVATION_TOKEN`, a
/// notification or the tray. Never logged: its `Debug` prints `ActivationToken(…)`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ActivationToken(String);

impl ActivationToken {
    #[must_use]
    pub fn new(token: impl Into<String>) -> Self {
        Self(token.into())
    }

    /// The token, for the compositor only.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ActivationToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        redacted(f, "ActivationToken")
    }
}

// ---------------------------------------------------------------------------------------
// Commands (the store asks the runtime)
// ---------------------------------------------------------------------------------------

/// What the store asks of the shell runtime, carried by
/// [`Effect::Shell`](crate::Effect::Shell).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellCommand {
    /// Show the tray icon with this model, or update it (Task 8).
    Tray(TrayModel),
    /// Remove the tray icon.
    RemoveTray,
    /// Turn the system's autostart entry on or off (Task 16). Off deletes our entry even when
    /// the system's settings have it turned off (`DisabledBySystem`).
    SetAutostart(bool),
    /// The task bar badge (Task 13).
    SetBadge(BadgeState),
    /// Tell the shortcut back ends something (Task 12).
    Shortcuts(ShortcutsCommand),
    /// Install the desktop entry and the URL scheme (Task 18).
    InstallDesktopEntry,
    /// Relaunch the client (the updater's relaunch path, without `--autostart`).
    Restart,
    /// Quit: the existing shutdown.
    Quit,
}

/// The tray icon and its menu (spec §6; Task 8 computes it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayModel {
    pub tooltip: String,
    /// The red dot: the badge is not empty.
    pub indicator: bool,
    pub appearance: TrayAppearance,
    pub menu: Vec<TrayItem>,
    /// The accounts "Accounts ▸" lists, in rail order (multi-instance spec §7, plan Task 28).
    pub accounts: Vec<TrayAccount>,
}

/// An account of the tray's "Accounts ▸" (multi-instance spec §7, plan Task 28).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayAccount {
    pub key: AccountKey,
    /// What the rail calls it ([`AccountBrief::label`](crate::machine::AccountBrief::label)).
    pub label: String,
    /// It is the front account.
    pub front: bool,
}

/// The tray icon's colours ("Use colored tray icon"); coloured by default, as the setting
/// (#1538).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TrayAppearance {
    #[default]
    Colored,
    Mono,
}

/// A row of the tray menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayItem {
    Action {
        label: String,
        action: TrayAction,
        enabled: bool,
    },
    Radio {
        label: String,
        action: TrayAction,
        checked: bool,
    },
    Submenu {
        label: String,
        items: Vec<TrayItem>,
    },
    Separator,
}

/// The app badge (spec §9; Task 13 computes it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BadgeState {
    #[default]
    None,
    /// Unread messages and "Enable unread message badge".
    Dot,
    /// Mentions and incoming friend requests.
    Count(u32),
}

/// What the store asks of the shortcut back ends (spec §8.3; Task 12 decides when).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShortcutsCommand {
    Start(BackendKind),
    Stop,
    /// The global bindings (the portal's; the other back ends report raw input).
    SetBindings(Vec<(ShortcutAction, KeyCombo)>),
    /// The portal's `BindShortcuts`, after the user pressed "Set up".
    PortalBind,
    /// The portal's `ConfigureShortcuts` (version 2).
    PortalConfigure,
    /// The recorder is open (`true`) or closed: raw inputs go to it.
    Capture(bool),
}

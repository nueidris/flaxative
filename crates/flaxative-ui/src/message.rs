//! [`UiMessage`]: everything the application shell reacts to.

use std::sync::Arc;

use flaxative_core::{AccountKey, ClientAction, ClientSnapshot, CoreEvent};

use crate::screens::{login, main, settings};

/// A message of the iced application.
///
/// `Core` goes to the runtime unchanged, for the account shown; `Snapshot` is the runtime's
/// answer, the new state of the client to draw. The others belong to one screen each and are turned into `UserAction`s (or into
/// changes of the view-local state) by that screen's `update`.
#[derive(Clone, Debug)]
pub enum UiMessage {
    /// An event for the store, sent to the runtime as it is.
    Core(CoreEvent),
    /// The runtime published a new state of the client.
    Snapshot(Arc<ClientSnapshot>),
    /// Something done to the accounts themselves (a rail click, the Accounts tab), sent to
    /// the runtime as `ClientEvent::Client` (multi-instance plan Task 19).
    Client(ClientAction),
    /// Start the native tab target picker, subject to the shipped tab limit.
    DesktopTabNew,
    /// Open or dismiss a saved location's compact actions menu.
    DesktopTabMenu(Option<(u64, iced::Point)>),
    /// A location-tab context-menu action, with the menu dismissed first.
    DesktopTabMenuAction(flaxative_core::desktop_tabs::DesktopTabAction),
    /// Open or dismiss a saved tab group's compact actions menu.
    DesktopTabGroupMenu(Option<(u64, iced::Point)>),
    /// A tab-group context-menu action, with the menu dismissed first.
    DesktopTabGroupMenuAction(flaxative_core::desktop_tabs::DesktopTabAction),
    /// The login screen's "Remove this account" of a signed-out account and its confirm
    /// (review of #1455, finding 1): `Remove` asks ([`crate::app::Local::removing_account`]),
    /// `CancelRemove` gives it up, `ConfirmRemove` sends `ClientAction::Remove`.
    AccountRemoval(settings::accounts::Message),
    /// The answer of a task the window started (the files of a drop, a picked or read file,
    /// a pasted image) for the account shown when it started (review of PR #1378). A `Core`
    /// event inside goes to that account, shown or not; any other message is handled only
    /// while that account is shown, and dropped otherwise (the view-local state it was for
    /// is kept aside with the account).
    ForAccount(AccountKey, Box<UiMessage>),
    /// A press in the guild rail drawn beside the account being added (multi-instance plan
    /// Task 21): the adding is given up (`ClientAction::CancelAdding`), then `then`, when
    /// there is one, is done in the rail group of the account it names, as a press there
    /// would be once the adding is gone (that account brought to the front first when it is
    /// not; plan Task 20).
    LeaveAdding {
        then: Option<(AccountKey, main::Message)>,
    },
    Login(login::Message),
    /// The start-up screen's (#1320).
    Startup(crate::screens::startup::Message),
    Main(main::Message),
    Settings(settings::Message),
    /// The community settings screen (Server administration 23).
    GuildSettings(crate::screens::entity_settings::guild::Message),
    /// The identity check, over every screen (Server administration 33).
    Sudo(crate::screens::main::modals::sudo::Message),
    /// "Transfer community ownership" (Server administration 33).
    Transfer(crate::screens::main::modals::transfer_ownership::Message),
    /// The channel and category settings screen (Server administration 29).
    ChannelSettings(crate::screens::entity_settings::channel::Message),
    Window(WindowEvent),
    /// An image finished loading (or failed).
    Images(crate::images::Message),
    /// iced registered a member name font, or failed to (member cosmetics plan Task 29).
    Fonts(crate::cosmetic_fonts::Message),
    /// `LocalFiles::preview` answered for the upload tray's file `file_id` (#782).
    Preview {
        file_id: u64,
        picture: Option<image::RgbaImage>,
    },
    /// A failed image's retry is due ([`crate::images::Images::next_retry`]): the shown
    /// images are requested again.
    ImagesDue,
    /// The pointer has rested on a member list row long enough for its banner's animation
    /// (`media::banner_dwell_due`, UI review finding 4): the clock is read and the shown
    /// images are requested again.
    BannerDwell,
    /// A flag banner's raster was made off the UI thread (`flag_banner::raster::Job::task`).
    FlagRastered(crate::widgets::flag_banner::raster::Done),
    /// The menus' copy toast is over ([`crate::screens::main::menus::State::toast_until`]):
    /// the screen's clock moves on and the toast goes.
    ToastDue,
    /// The start-up screen's connection-issues timer is up (#1320); the shell's update
    /// advances the time the screen has waited.
    StartupDue,
    /// The composer's timeout bar counts a second down, or the timeout ended
    /// (`main::composer::barrier::countdown`): the screen is drawn again.
    BarrierTick,
    /// A second passed while a game activity's time is on screen
    /// (`main::ticks_every_second`: the own line or a profile card,
    /// `main::user_area::counter_shown`, or an Activity card's clock,
    /// `main::member_list::clock_shown`, #1413): the screen is drawn again.
    ActivityTick,
    /// A code block was highlighted in the background (#539): the screen is drawn again.
    Highlighted,
    /// A new/removed video wallpaper frame; the draw reads its newest bus generation directly.
    WallpaperFrame,
    /// A frame of the display while an animation plays: the animation clock.
    Tick(std::time::Instant),
    /// The runtime asks for this text on the clipboard (`Effect::Clipboard`; "Copy Text",
    /// "Copy Message Link", "Copy ID").
    Copy(String),
    /// The runtime asks something of the window (`Effect::Window`; a notification click
    /// raises it).
    WindowCommand(flaxative_core::WindowCommand),
    /// What happened to the daemon's window, for its lifecycle (Desktop shell Task 32).
    WindowLifecycle(crate::shell::LifecycleEvent),
    /// The client's title bar or resize band (#1500, `widgets::title_bar`).
    TitleBar(crate::widgets::title_bar::Message),
    /// The windowing system the open window's raw handle names (`None`: one the client does
    /// not know), read when the window opened.
    WindowSystem(iced::window::Id, Option<crate::shell::WindowSystem>),
    /// The desktop's colour scheme, as its source reports it (`Services::system_scheme`, or
    /// iced's own report where it has one): "System" follows it (Settings spec §6.3).
    SystemScheme(iced::theme::Mode),
}

/// What happened to the window, as far as the shell cares. Its `Debug` prints no key code,
/// key name or typed text (desktop shell spec §12, #919).
#[derive(Clone, PartialEq, Eq)]
pub enum WindowEvent {
    /// The window gained keyboard focus.
    Focused,
    /// The window lost keyboard focus.
    Unfocused,
    /// Tab: move the keyboard focus to the next widget.
    FocusNext,
    /// Shift+Tab: move the keyboard focus to the previous widget.
    FocusPrevious,
    /// Escape: close what is open on top of the main screen (a context menu, the settings,
    /// the soundboard).
    Escape,
    /// A file was dropped onto the window (the soundboard's upload dialog takes it, else
    /// the open channel's composer).
    FileDropped(std::path::PathBuf),
    /// Files are dragged over the window: the drop overlay shows.
    FileHovered,
    /// They left without being dropped.
    FilesHoveredLeft,
    /// The keyboard's modifiers changed: Shift makes a drop send at once and keeps the
    /// expression picker open on a pick.
    Modifiers(iced::keyboard::Modifiers),
    /// The window's events of a drop are handled: the dropped files go to the composer.
    DropsEnded,
    /// A key went down or up and no widget took it: the push-to-talk key, if it is that one;
    /// else, when it types `text`, the start of a message (Text chat spec §3.2: a printable
    /// key while the composer is not focused focuses it).
    Key {
        code: iced::keyboard::key::Code,
        pressed: bool,
        /// What the key types, without Ctrl, Alt or the logo key held; `None` for a release.
        text: Option<String>,
    },
    /// A key of the keybind table or of the quick switcher went down (Daily use 35):
    /// [`crate::keybinds::resolve`] decides what it does. `captured` when a widget (a text
    /// input) took it; `code` and `text` are the key as [`WindowEvent::Key`] has them, for a
    /// chord that does nothing where it was pressed and that no widget took.
    Chord {
        chord: crate::keybinds::Chord,
        captured: bool,
        code: Option<iced::keyboard::key::Code>,
        text: Option<String>,
    },
    /// The chord of [`WindowEvent::Chord`] with the widget that had the keyboard focus.
    ChordIn {
        chord: crate::keybinds::Chord,
        captured: bool,
        code: Option<iced::keyboard::key::Code>,
        text: Option<String>,
        focus: crate::keybinds::Focus,
    },
    /// Which widget had the keyboard focus when Tab was pressed: without one, the composer
    /// takes it (Daily use 35); with one, the focus moves on.
    TabFocused(crate::keybinds::Focus),
    /// The runtime has stopped (it logged why); there is nothing left to show, so the window
    /// closes and [`run`](crate::run) returns.
    Close,
    /// A key or mouse button went down or up (Desktop shell Task 35): the voice keys
    /// ([`crate::keybinds::VoiceKeys`]) see it first; `then` is what the window does with it
    /// otherwise, unless a voice key's press took it. `captured` when a widget took it.
    Input {
        input: flaxative_core::shell::ShortcutInput,
        captured: bool,
        then: Option<Then>,
    },
}

impl std::fmt::Debug for WindowEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Whether there was a code or a text, never which.
        let redacted = |present: bool| present.then_some(flaxative_core::shell::REDACTED_KEY);
        match self {
            Self::Focused => f.write_str("Focused"),
            Self::Unfocused => f.write_str("Unfocused"),
            Self::FocusNext => f.write_str("FocusNext"),
            Self::FocusPrevious => f.write_str("FocusPrevious"),
            Self::Escape => f.write_str("Escape"),
            Self::FileDropped(path) => f.debug_tuple("FileDropped").field(path).finish(),
            Self::FileHovered => f.write_str("FileHovered"),
            Self::FilesHoveredLeft => f.write_str("FilesHoveredLeft"),
            Self::Modifiers(modifiers) => f.debug_tuple("Modifiers").field(modifiers).finish(),
            Self::DropsEnded => f.write_str("DropsEnded"),
            Self::Key {
                code: _,
                pressed,
                text,
            } => f
                .debug_struct("Key")
                .field("code", &flaxative_core::shell::REDACTED_KEY)
                .field("pressed", pressed)
                .field("text", &redacted(text.is_some()))
                .finish(),
            Self::Chord {
                chord,
                captured,
                code,
                text,
            } => f
                .debug_struct("Chord")
                .field("chord", chord)
                .field("captured", captured)
                .field("code", &redacted(code.is_some()))
                .field("text", &redacted(text.is_some()))
                .finish(),
            Self::ChordIn {
                chord,
                captured,
                code,
                text,
                focus,
            } => f
                .debug_struct("ChordIn")
                .field("chord", chord)
                .field("captured", captured)
                .field("code", &redacted(code.is_some()))
                .field("text", &redacted(text.is_some()))
                .field("focus", focus)
                .finish(),
            Self::TabFocused(focus) => f.debug_tuple("TabFocused").field(focus).finish(),
            Self::Close => f.write_str("Close"),
            Self::Input {
                input,
                captured,
                then,
            } => f
                .debug_struct("Input")
                .field("input", input)
                .field("captured", captured)
                .field("then", then)
                .finish(),
        }
    }
}

/// What the window does with an input the voice keys did not take ([`WindowEvent::Input`]):
/// a key event, with its code and text. Its `Debug` prints neither (spec §12): `Then(…)`.
#[derive(Clone, PartialEq, Eq)]
pub struct Then(pub Box<WindowEvent>);

impl std::fmt::Debug for Then {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Then(…)")
    }
}

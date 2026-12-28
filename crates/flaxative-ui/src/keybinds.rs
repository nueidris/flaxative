//! The fixed keybind table (Daily use spec §3.7; the original's defaults,
//! `fork:fluxer_app/src/features/input/state/InputKeybind.ts:268-920`, carried out as
//! `feat/app/keybindings/KeybindManager.ts:296-425` and
//! `keybind_manager/handlers/defaultHandlers.ts:130-545` do). Not rebindable.
//!
//! The ten voice actions of Desktop shell spec §8.1 are not in this table: they come from the
//! bindings of `app.machine.shell.keybinds` through the core matcher ([`VoiceKeys`], spec §8.4), see
//! "Voice keys" below.
//!
//! - [`chord`] names a key press ([`Chord`]): the key, as the latin letter of its physical key
//!   when the layout has none (as the composer's shortcuts read it), and Ctrl (Cmd on macOS),
//!   Alt and Shift.
//! - [`table`] is every keybind of the spec's table marked "built": the chord, what it does
//!   ([`Command`]: a [`NavAction`], a [`SwitcherAction`] or an existing action of the main
//!   screen) and the original's label.
//! - [`resolve`] decides what a chord does where it was pressed ([`Context`]): while the quick
//!   switcher is open only its keys work (↑/↓, Ctrl+N/Ctrl+P, Enter, Escape, Ctrl+K); in the
//!   settings only Ctrl+, (which closes them), Ctrl+/ / Ctrl+Shift+H (Keybinds) and Ctrl+F (their
//!   search field, #1252); over a modal layer
//!   ([`crate::screens::main::open_modals`]) nothing. With a text input focused ([`focused`])
//!   it follows the original's `editableFocusBehavior` and `ignoreWhileTyping` ([`Typing`]):
//!   from a composer (the channel's text area, or the thread side panel's) `allow` keybinds
//!   work, `allow_when_empty` ones when nothing is typed in it, the rest only with Ctrl or Alt; from any other input only chords
//!   with Ctrl or Alt that are not `ignoreWhileTyping`. The original's keybinds listen in the
//!   capture phase, before the text area's shortcuts (`KeybindManager.ts`
//!   `refreshLocalKeyboardShortcutListener`): Ctrl+U is the member list's from the composer
//!   too, which binds no underline key (#642), and Ctrl+I the inbox's from a composer with
//!   nothing but white space in it, which then binds no italic (#641); with text, Ctrl+I is
//!   the composer's italic. [`route`] adds where an unused key goes.
//! - "Disable built-ins" of Settings → Keybinds turns the whole table off
//!   (`KeybindManager.ts:267-280`). What is no keybind there stays: the open quick switcher's
//!   keys, the settings' Ctrl+F and what Escape closes.
//!
//! Escape alone is not routed here: it keeps the shell's ladder (menus, popouts and modals
//! close first) and marks the channel read last ([`escape_last`]); Shift+Escape, once
//! [`resolve`] allows it, runs the same ladder and marks the guild read last. Tab focuses
//! the composer in use ([`composer_editor`]: none behind a composer barrier) only when no
//! widget has the keyboard focus ([`tab`]); otherwise it moves the focus as before. PageUp/PageDown scroll the message list one page ([`scroll_page`]).

use flaxative_core::shell::{
    BackendKind, BackendStatus, KeyCombo, Matcher, ShellEvent, ShortcutAction, ShortcutEvent,
    ShortcutInput, ShortcutKind,
};
use flaxative_core::{App, CoreEvent, Dir, NavAction, SwitcherAction, UserAction};
use iced::advanced::widget::operation::{Focusable, Operation, Outcome, Scrollable};
use iced::keyboard::{self, Modifiers, key};
use iced::{Rectangle, Vector};

use crate::app::Local;
use crate::screens::main::Modal;

/// A key press: the key and the modifiers held. Its `Debug` prints the modifiers, never
/// the key (desktop shell spec §12, #919).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Chord {
    pub key: Key,
    /// Ctrl, or Cmd on macOS (`ctrlOrMeta`).
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl Chord {
    /// `key` alone.
    #[must_use]
    pub const fn new(key: Key) -> Self {
        Self {
            key,
            ctrl: false,
            alt: false,
            shift: false,
        }
    }

    /// The same with Ctrl.
    #[must_use]
    pub const fn ctrl(self) -> Self {
        Self { ctrl: true, ..self }
    }

    /// The same with Alt.
    #[must_use]
    pub const fn alt(self) -> Self {
        Self { alt: true, ..self }
    }

    /// The same with Shift.
    #[must_use]
    pub const fn shift(self) -> Self {
        Self {
            shift: true,
            ..self
        }
    }
}

impl std::fmt::Debug for Chord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Chord")
            .field("key", &self.key)
            .field("ctrl", &self.ctrl)
            .field("alt", &self.alt)
            .field("shift", &self.shift)
            .finish()
    }
}

/// The keys of the table. Its `Debug` names no key (desktop shell spec §12, #919): `Key(…)`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    /// A letter, digit or punctuation key, lowercase.
    Char(char),
    Up,
    Down,
    Left,
    Right,
    Tab,
    Escape,
    Enter,
    PageUp,
    PageDown,
}

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Key")
            .field(&format_args!("{}", flaxative_core::shell::REDACTED_KEY))
            .finish()
    }
}

/// The chord of a key press; `None` for keys the table has no use for and while the logo
/// key (other than Cmd on macOS) is held.
#[must_use]
pub fn chord(key: &keyboard::Key, physical: key::Physical, modifiers: Modifiers) -> Option<Chord> {
    if modifiers.logo() && !cfg!(target_os = "macos") {
        return None;
    }
    let key = match key.as_ref() {
        keyboard::Key::Named(key::Named::ArrowUp) => Key::Up,
        keyboard::Key::Named(key::Named::ArrowDown) => Key::Down,
        keyboard::Key::Named(key::Named::ArrowLeft) => Key::Left,
        keyboard::Key::Named(key::Named::ArrowRight) => Key::Right,
        keyboard::Key::Named(key::Named::Tab) => Key::Tab,
        keyboard::Key::Named(key::Named::Escape) => Key::Escape,
        keyboard::Key::Named(key::Named::Enter) => Key::Enter,
        keyboard::Key::Named(key::Named::PageUp) => Key::PageUp,
        keyboard::Key::Named(key::Named::PageDown) => Key::PageDown,
        keyboard::Key::Character(_) => Key::Char(key.to_latin(physical)?.to_ascii_lowercase()),
        _ => return None,
    };
    Some(Chord {
        key,
        ctrl: modifiers.command(),
        alt: modifiers.alt(),
        shift: modifiers.shift(),
    })
}

/// What a keybind does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// The quick switcher's keys.
    Switcher(SwitcherAction),
    /// Keyboard navigation (`UserAction::Navigate`).
    Navigate(NavAction),
    /// Ctrl+P: the header's pins button.
    TogglePins,
    /// Ctrl+I: the header's inbox button.
    ToggleInbox,
    /// Ctrl+U: the header's member list button.
    ToggleMembers,
    /// Ctrl+,: the settings open (they close when open).
    ToggleSettings,
    /// Ctrl+F: the keyboard focus goes into the header's search bar.
    FocusSearch,
    /// Ctrl+T: open the tab target in the quick switcher.
    NewDesktopTab,
    /// Ctrl+W: close the active desktop location tab.
    CloseDesktopTab,
    /// Shift+1 through Shift+9: select a tab by position.
    DesktopTabSlot(u8),
    /// Ctrl+Shift+Backslash: toggle split view for the active tab and a nearby eligible tab.
    ToggleDesktopSplit,
    /// PageUp / PageDown: the message list scrolls one page.
    ScrollPage(Dir),
    /// Tab: the composer takes the focus when no widget has it.
    FocusComposer,
    /// Ctrl+Shift+U: the composer's file picker.
    Upload,
    /// Ctrl+Alt+V: the voice message modal (voice messages spec §5.3).
    SendVoiceMessage,
    /// Ctrl+M: the expression picker on its saved-media tab.
    SavedMedia,
    /// Ctrl+/ and Ctrl+Shift+H: the settings open on Keybinds (Desktop shell 36; the
    /// original's shortcuts list and help).
    OpenKeybinds,
    /// Ctrl +, Ctrl − and Ctrl 0: the window's zoom (Settings spec §7.3).
    Zoom(Zoom),
    /// ↑ and ↓ in the settings search field while it holds a query: the selection moves
    /// through the rows found (#1279).
    SettingsSearch(Dir),
}

/// What a zoom key does (`system_zoom_in`, `system_zoom_out`, `system_zoom_reset`,
/// `defaultHandlers.ts:547-558`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zoom {
    /// 10 % up, to the next multiple of 10 (`Accessibility.adjustZoom(1)`).
    In,
    /// 10 % down.
    Out,
    /// Back to 100 %.
    Reset,
}

impl Zoom {
    /// The store's action for it.
    #[must_use]
    pub const fn action(self) -> UserAction {
        use flaxative_core::settings::SettingsAction;
        use flaxative_core::settings::appearance::AppearanceAction;
        UserAction::Settings(SettingsAction::Appearance(match self {
            Self::In => AppearanceAction::ZoomIn,
            Self::Out => AppearanceAction::ZoomOut,
            Self::Reset => AppearanceAction::ZoomReset,
        }))
    }
}

/// Whether a keybind works while a text input has the keyboard focus
/// (`editableFocusBehavior` and `ignoreWhileTyping`, `KeybindManager.shouldIgnoreLocalShortcutEvent`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Typing {
    /// From the composer (the channel text area).
    pub composer: Editable,
    /// `ignoreWhileTyping`: never from another text input, even with Ctrl or Alt.
    pub ignore_while_typing: bool,
}

/// `editableFocusBehavior`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Editable {
    /// `allow`.
    Allow,
    /// `allow_when_empty`: when the composer has no text.
    AllowWhenEmpty,
    /// Unset: as from any text input, only a chord with Ctrl or Alt.
    Default,
}

/// No `editableFocusBehavior`, no `ignoreWhileTyping`.
pub const DEFAULT: Typing = Typing {
    composer: Editable::Default,
    ignore_while_typing: false,
};
/// `editableFocusBehavior: 'allow'`.
pub const ALLOW: Typing = Typing {
    composer: Editable::Allow,
    ignore_while_typing: false,
};
/// `editableFocusBehavior: 'allow_when_empty'`.
pub const WHEN_EMPTY: Typing = Typing {
    composer: Editable::AllowWhenEmpty,
    ignore_while_typing: false,
};
/// `ignoreWhileTyping` with `editableFocusBehavior: 'allow'` (history).
pub const IGNORE_ALLOW: Typing = Typing {
    composer: Editable::Allow,
    ignore_while_typing: true,
};
/// `ignoreWhileTyping` with `editableFocusBehavior: 'allow_when_empty'` (the inbox).
pub const IGNORE_WHEN_EMPTY: Typing = Typing {
    composer: Editable::AllowWhenEmpty,
    ignore_while_typing: true,
};

/// Which widget has the keyboard focus ([`focused`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Focus {
    #[default]
    Nothing,
    /// The channel's composer ([`crate::widgets::composer::EDITOR_ID`]).
    Composer,
    /// The thread side panel's composer ([`crate::screens::main::threads::panel::EDITOR_ID`],
    /// #621): a composer as the channel's.
    PanelComposer,
    /// Another text input or editor (the search bar, the inline edit box, …).
    Input,
}

/// One row of the table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keybind {
    pub chord: Chord,
    pub command: Command,
    /// The original's label (`InputKeybind.ts`).
    pub label: &'static str,
    pub typing: Typing,
}

const fn bind(chord: Chord, command: Command, label: &'static str, typing: Typing) -> Keybind {
    Keybind {
        chord,
        command,
        label,
        typing,
    }
}

const fn ch(c: char) -> Chord {
    Chord::new(Key::Char(c))
}

/// The labels of Ctrl+1 … Ctrl+9.
const SLOT_LABELS: [&str; 9] = [
    "Go to direct messages",
    "Go to first community",
    "Go to second community",
    "Go to third community",
    "Go to fourth community",
    "Go to fifth community",
    "Go to sixth community",
    "Go to seventh community",
    "Go to eighth community",
];

/// The keybinds of spec §3.7 marked built, in the original's order.
#[must_use]
pub fn table() -> Vec<Keybind> {
    use Command::{Navigate as Nav, Switcher};
    let up = Chord::new(Key::Up);
    let down = Chord::new(Key::Down);
    let mut table = vec![
        bind(
            up.ctrl().alt(),
            Nav(NavAction::Guild(Dir::Previous)),
            "Switch between communities",
            DEFAULT,
        ),
        bind(
            down.ctrl().alt(),
            Nav(NavAction::Guild(Dir::Next)),
            "Switch between communities",
            DEFAULT,
        ),
        bind(
            up.alt(),
            Nav(NavAction::Channel(Dir::Previous)),
            "Switch between channels",
            DEFAULT,
        ),
        bind(
            down.alt(),
            Nav(NavAction::Channel(Dir::Next)),
            "Switch between channels",
            DEFAULT,
        ),
        bind(
            Chord::new(Key::Left).alt(),
            Nav(NavAction::History(Dir::Previous)),
            "Move back through viewed channel history",
            IGNORE_ALLOW,
        ),
        bind(
            Chord::new(Key::Right).alt(),
            Nav(NavAction::History(Dir::Next)),
            "Move forward through viewed channel history",
            IGNORE_ALLOW,
        ),
        bind(
            up.alt().shift(),
            Nav(NavAction::Unread(Dir::Previous)),
            "Jump between unread channels",
            DEFAULT,
        ),
        bind(
            down.alt().shift(),
            Nav(NavAction::Unread(Dir::Next)),
            "Jump between unread channels",
            DEFAULT,
        ),
        bind(
            up.ctrl().alt().shift(),
            Nav(NavAction::Mention(Dir::Previous)),
            "Jump between unread channels with mentions",
            DEFAULT,
        ),
        bind(
            down.ctrl().alt().shift(),
            Nav(NavAction::Mention(Dir::Next)),
            "Jump between unread channels with mentions",
            DEFAULT,
        ),
        bind(
            ch('v').ctrl().alt().shift(),
            Nav(NavAction::CurrentCall),
            "Jump to the current call",
            DEFAULT,
        ),
        bind(
            Chord::new(Key::Right).ctrl().alt(),
            Nav(NavAction::ToggleGuildDms),
            "Toggle between last community and DMs",
            DEFAULT,
        ),
        bind(
            Chord::new(Key::Tab).ctrl().shift(),
            Nav(NavAction::Guild(Dir::Previous)),
            "Switch to previous community or DMs",
            DEFAULT,
        ),
        bind(
            Chord::new(Key::Tab).ctrl(),
            Nav(NavAction::Guild(Dir::Next)),
            "Switch to next community or DMs",
            DEFAULT,
        ),
    ];
    for slot in 1u8..=9 {
        table.push(bind(
            ch(char::from(b'0' + slot)).shift(),
            Command::DesktopTabSlot(slot),
            "Switch to tab",
            DEFAULT,
        ));
    }
    for (slot, label) in (1u8..=9).zip(SLOT_LABELS) {
        table.push(bind(
            ch(char::from(b'0' + slot)).ctrl(),
            Nav(NavAction::GuildSlot(slot)),
            label,
            DEFAULT,
        ));
    }
    table.extend([
        bind(
            ch('k').ctrl(),
            Switcher(SwitcherAction::Toggle),
            "Toggle quick switcher",
            DEFAULT,
        ),
        bind(
            ch('n').ctrl().shift(),
            Nav(NavAction::AddGuild),
            "Create or join a community",
            DEFAULT,
        ),
        bind(
            Chord::new(Key::Escape).shift(),
            Nav(NavAction::MarkGuildRead),
            "Mark community as read",
            ALLOW,
        ),
        bind(
            Chord::new(Key::Escape),
            Nav(NavAction::MarkChannelRead),
            "Mark channel as read",
            DEFAULT,
        ),
        bind(
            ch('t').ctrl().shift(),
            Nav(NavAction::StartGroupDm),
            "Start a group DM",
            DEFAULT,
        ),
        bind(
            ch('p').ctrl(),
            Command::TogglePins,
            "Toggle pinned messages",
            DEFAULT,
        ),
        bind(
            ch('i').ctrl(),
            Command::ToggleInbox,
            "Toggle the inbox",
            IGNORE_WHEN_EMPTY,
        ),
        bind(
            ch('e').ctrl().shift(),
            Nav(NavAction::MarkTopInboxRead),
            "Mark top inbox channel as read",
            DEFAULT,
        ),
        bind(
            ch('u').ctrl(),
            Command::ToggleMembers,
            "Toggle the member list or voice chat",
            ALLOW,
        ),
        bind(
            Chord::new(Key::PageUp),
            Command::ScrollPage(Dir::Previous),
            "Scroll chat up",
            WHEN_EMPTY,
        ),
        bind(
            Chord::new(Key::PageDown),
            Command::ScrollPage(Dir::Next),
            "Scroll chat down",
            WHEN_EMPTY,
        ),
        bind(
            Chord::new(Key::PageUp).shift(),
            Nav(NavAction::JumpOldestUnread),
            "Jump to the oldest unread message",
            ALLOW,
        ),
        bind(
            Chord::new(Key::Tab),
            Command::FocusComposer,
            "Focus the text area",
            DEFAULT,
        ),
        bind(
            ch('u').ctrl().shift(),
            Command::Upload,
            "Upload a file",
            ALLOW,
        ),
        // `chat_send_voice_message` (`InputKeybind.ts:844-851`): works while typing.
        bind(
            ch('v').ctrl().alt(),
            Command::SendVoiceMessage,
            "Send voice message",
            ALLOW,
        ),
        bind(
            ch('l').ctrl().shift(),
            Nav(NavAction::CopyChannelLink),
            "Copy channel link",
            DEFAULT,
        ),
        bind(
            ch('f').ctrl(),
            Command::FocusSearch,
            "Search messages",
            DEFAULT,
        ),
        bind(
            ch('t').ctrl(),
            Command::NewDesktopTab,
            "Open a new tab",
            DEFAULT,
        ),
        bind(
            ch('w').ctrl(),
            Command::CloseDesktopTab,
            "Close tab",
            DEFAULT,
        ),
        bind(
            ch('\\').ctrl().shift(),
            Command::ToggleDesktopSplit,
            "Toggle split view",
            DEFAULT,
        ),
        bind(
            ch(',').ctrl(),
            Command::ToggleSettings,
            "Open your settings",
            DEFAULT,
        ),
        bind(
            ch('m').ctrl(),
            Command::SavedMedia,
            "Toggle saved media",
            DEFAULT,
        ),
        // `system_toggle_shortcuts_overlay` and `misc_help` (`InputKeybind.ts:268-273,
        // 729-737`): here both open Settings → Keybinds (Desktop shell 36).
        bind(
            ch('/').ctrl(),
            Command::OpenKeybinds,
            "Show keyboard shortcuts list",
            DEFAULT,
        ),
        bind(
            ch('h').ctrl().shift(),
            Command::OpenKeybinds,
            "Open help",
            DEFAULT,
        ),
        // `system_zoom_in`, `system_zoom_out`, `system_zoom_reset` (`InputKeybind.ts:840-860`,
        // hidden from the shortcuts list there as here): Ctrl+= and, as the original's
        // `ZOOM_IN_KEYS`, the `+` it shares a key with or the keypad's.
        bind(ch('=').ctrl(), Command::Zoom(Zoom::In), ZOOM_IN, DEFAULT),
        bind(
            ch('+').ctrl().shift(),
            Command::Zoom(Zoom::In),
            ZOOM_IN,
            DEFAULT,
        ),
        bind(ch('+').ctrl(), Command::Zoom(Zoom::In), ZOOM_IN, DEFAULT),
        bind(
            ch('-').ctrl(),
            Command::Zoom(Zoom::Out),
            "Zoom out",
            DEFAULT,
        ),
        bind(
            ch('0').ctrl(),
            Command::Zoom(Zoom::Reset),
            "Reset zoom",
            DEFAULT,
        ),
    ]);
    table
}

/// `ZOOM_IN_DESCRIPTOR` (`input_keybind/shared.ts:290-293`).
const ZOOM_IN: &str = "Zoom in";

/// The row of `chord`, if the table has one.
#[must_use]
pub fn lookup(chord: Chord) -> Option<Keybind> {
    table().into_iter().find(|keybind| keybind.chord == chord)
}

/// Whether the shell hands `chord` to [`resolve`]: a chord of the table or a key of the
/// quick switcher. (The shell's own paths for Escape and Tab that no widget took come
/// first.)
#[must_use]
pub fn is_routed(chord: Chord) -> bool {
    switcher_key(chord).is_some() || lookup(chord).is_some()
}

/// Where a chord was pressed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent facts about the window"
)]
pub struct Context {
    /// Logged in, on the main screen.
    pub main: bool,
    pub switcher_open: bool,
    pub settings_open: bool,
    /// The modal layer over the main screen, if any ([`crate::screens::main::open_modals`]).
    pub modal: Option<Modal>,
    /// Which widget has the keyboard focus.
    pub focus: Focus,
    /// A widget took the key.
    pub captured: bool,
    /// The composer has no text.
    pub composer_empty: bool,
    /// The settings search holds a query: its results are the page (#1279).
    pub settings_search: bool,
    /// "Disable built-ins" of Settings → Keybinds is on.
    pub builtins_disabled: bool,
}

/// What `chord` does in `ctx`; `None` when it does nothing there (the key then goes on as
/// before: typing, push-to-talk, the players' keys).
///
/// From a text input it follows `shouldIgnoreLocalShortcutEvent`: from the composer (the
/// channel text area) an `allow` keybind always works and an `allow_when_empty` one when
/// nothing is typed; otherwise, and from any other input, only a chord with Ctrl or Alt
/// that is not `ignoreWhileTyping` (Ctrl+I, the inbox, is the composer's italic while it has
/// text). With no input focused, a key another widget took is that widget's.
#[must_use]
pub fn resolve(chord: Chord, ctx: &Context) -> Option<Command> {
    if !ctx.main {
        return None;
    }
    if ctx.switcher_open {
        return switcher_key(chord).map(Command::Switcher);
    }
    // ↑ and ↓ in the settings search field move through its results (#1279; a Flaxative
    // addition: the original's results are reached with Tab). While it holds a query the
    // page is the results, so the one input there is the field.
    if ctx.settings_open && ctx.settings_search && ctx.focus == Focus::Input {
        let plain = !chord.ctrl && !chord.alt && !chord.shift;
        match chord.key {
            Key::Up if plain => return Some(Command::SettingsSearch(Dir::Previous)),
            Key::Down if plain => return Some(Command::SettingsSearch(Dir::Next)),
            _ => {}
        }
    }
    let keybind = lookup(chord)?;
    // Ctrl+F there is their search field's (`SettingsSearch.tsx:50-60`, #1252).
    if ctx.settings_open {
        let works = match keybind.command {
            Command::FocusSearch => true,
            Command::ToggleSettings | Command::OpenKeybinds => !ctx.builtins_disabled,
            _ => false,
        };
        return works.then_some(keybind.command);
    }
    if ctx.builtins_disabled || ctx.modal.is_some() {
        return None;
    }
    let with_modifier = (chord.ctrl || chord.alt) && !keybind.typing.ignore_while_typing;
    let allowed = match ctx.focus {
        Focus::Nothing => !ctx.captured,
        Focus::Composer | Focus::PanelComposer => match keybind.typing.composer {
            Editable::Allow => true,
            Editable::AllowWhenEmpty => ctx.composer_empty,
            Editable::Default => with_modifier,
        },
        Focus::Input => with_modifier,
    };
    allowed.then_some(keybind.command)
}

/// What the shell does with a chord.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    /// A keybind.
    Command(Command),
    /// Nothing wants it and no widget took it: the key goes on to the window's `Key`
    /// path (push-to-talk, the players' keys, typing into the composer).
    Key {
        code: key::Code,
        text: Option<String>,
    },
    /// Nothing.
    Drop,
}

/// Where a chord goes in `ctx`: its keybind, else (no widget took it) the old key path.
#[must_use]
pub fn route(chord: Chord, ctx: &Context, code: Option<key::Code>, text: Option<String>) -> Route {
    match resolve(chord, ctx) {
        Some(command) => Route::Command(command),
        None => match code.filter(|_| !ctx.captured) {
            Some(code) => Route::Key { code, text },
            None => Route::Drop,
        },
    }
}

/// Where Tab puts the keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    /// Into the composer (`chat_focus_textarea`).
    Composer,
    /// On to the next widget, as before.
    Next,
}

/// Where Tab goes in `ctx`: the composer when nothing has the focus and a channel's
/// composer is there, else the next widget.
#[must_use]
pub fn tab(ctx: &Context, has_composer: bool) -> Tab {
    if has_composer && resolve(Chord::new(Key::Tab), ctx) == Some(Command::FocusComposer) {
        Tab::Composer
    } else {
        Tab::Next
    }
}

/// The quick switcher's keys (`QuickSwitcherModal.handleKeyDown`): ↑/↓ and Ctrl+N/Ctrl+P
/// move, Enter opens, Escape closes, Ctrl+K closes.
fn switcher_key(chord: Chord) -> Option<SwitcherAction> {
    let plain = !chord.ctrl && !chord.alt && !chord.shift;
    let ctrl_only = chord.ctrl && !chord.alt && !chord.shift;
    match chord.key {
        Key::Up if plain => Some(SwitcherAction::Up),
        Key::Down if plain => Some(SwitcherAction::Down),
        Key::Char('p') if ctrl_only => Some(SwitcherAction::Up),
        Key::Char('n') if ctrl_only => Some(SwitcherAction::Down),
        Key::Char('k') if ctrl_only => Some(SwitcherAction::Toggle),
        Key::Enter if plain => Some(SwitcherAction::Select(None)),
        Key::Escape if plain => Some(SwitcherAction::Close),
        _ => None,
    }
}

/// The context of a key press on the window showing `app` and `local`, with `focus` the
/// widget that has the keyboard focus and `captured` when a widget took the key.
#[must_use]
pub fn context(app: &App, local: &Local, focus: Focus, captured: bool) -> Context {
    Context {
        main: app.session.user().is_some(),
        switcher_open: app.switcher.open,
        settings_open: app.ui.settings.is_some(),
        modal: crate::screens::main::open_modals(local, app)
            .first()
            .copied(),
        focus,
        captured,
        // The text of the composer that has the focus.
        composer_empty: match focus {
            Focus::PanelComposer => &local.account.threads.panel.chat.composer,
            _ => &local.account.messages.composer,
        }
        .text()
        .trim()
        .is_empty(),
        settings_search: local.settings.search.active(),
        builtins_disabled: app.machine.shell.keybinds.builtins_disabled,
    }
}

/// The text box Tab puts the keyboard focus into, and the quick switcher gives it back to:
/// the [composer in use](crate::screens::main::active_composer)'s (the channel's or the
/// thread side panel's, #621) while it takes text ([`crate::screens::main::typing_target`]:
/// none behind a composer barrier, Daily use 37b).
#[must_use]
pub fn composer_editor(app: &App, local: &Local) -> Option<&'static str> {
    if let Some((tab_id, _channel)) = split_focused_channel(app)
        && local.split_messages.contains_key(&tab_id)
    {
        return Some("desktop-split-right-composer");
    }
    crate::screens::main::typing_target(app, local).map(crate::screens::main::ComposerAt::editor_id)
}

/// The right-hand conversation when that split pane owns keyboard focus.
#[must_use]
pub fn split_focused_channel(app: &App) -> Option<(u64, fluxer_proto::Snowflake)> {
    let settings = app.machine.settings.as_ref()?;
    if !settings.desktop_tabs.enabled {
        return None;
    }
    if settings.desktop_tabs.split_focus != flaxative_core::desktop_tabs::DesktopTabSide::Right {
        return None;
    }
    let split = settings.desktop_tabs.shown_split()?;
    let left = settings.desktop_tabs.tabs.iter().find(|tab| tab.id == split.left)?;
    let tab = settings.desktop_tabs.tabs.iter().find(|tab| tab.id == split.right)?;
    (app.machine.front == Some(tab.account) && app.ui.selected_channel == Some(left.channel)
        && app.channels.by_id.get(&tab.channel).is_some_and(|channel|
            flaxative_core::selectors::sidebar::can_view(app, channel)
                && flaxative_core::desktop_tabs::conversation_channel(channel.r#type)))
        .then_some((tab.id, tab.channel))
}

/// Ctrl+Shift+U ("Upload a file"): the file picker of the composer in use (the thread side
/// panel's when it is, #621), when it may attach and send and no barrier stands in its
/// place (Daily use 37b).
#[must_use]
pub fn upload(app: &App, local: &Local) -> Option<UserAction> {
    use crate::screens::main::composer;
    if let Some((_, channel_id)) = split_focused_channel(app) {
        let view = composer::model(app, channel_id, &composer::options(app, channel_id));
        return (view.can_attach && view.can_send).then_some(UserAction::OpenFileDialog(
            flaxative_core::chat::FileDialog::Attach { channel_id },
        ));
    }
    crate::screens::main::typing_target(app, local)?;
    let channel_id = crate::screens::main::drop_target(app, local)?;
    let view = composer::model(app, channel_id, &composer::options(app, channel_id));
    (view.can_attach && view.can_send).then_some(UserAction::OpenFileDialog(
        flaxative_core::chat::FileDialog::Attach { channel_id },
    ))
}

/// Ctrl+Alt+V ("Send voice message", voice messages spec §5.3): the voice message modal for
/// the channel of the composer in use, when the user may send and attach there, it is not a
/// draft (a forum's new post) and no recording runs (`voice_message_allowed`). Unlike the
/// original's composer path, `ATTACH_FILES` is checked here too.
#[must_use]
pub fn send_voice_message(app: &App, local: &Local) -> Option<UserAction> {
    use crate::screens::main::composer;
    if let Some((_, channel)) = split_focused_channel(app) {
        let view = composer::model(app, channel, &composer::options(app, channel));
        return (view.can_attach
            && view.can_send
            && !view.draft
            && flaxative_core::selectors::voice_note::voice_message_allowed(app, channel))
        .then_some(UserAction::VoiceNote(
            flaxative_core::chat::voice_note::VoiceNoteAction::OpenModal { channel },
        ));
    }
    crate::screens::main::typing_target(app, local)?;
    let channel = crate::screens::main::drop_target(app, local)?;
    let view = composer::model(app, channel, &composer::options(app, channel));
    (view.can_attach
        && view.can_send
        && !view.draft
        && flaxative_core::selectors::voice_note::voice_message_allowed(app, channel))
    .then_some(UserAction::VoiceNote(
        flaxative_core::chat::voice_note::VoiceNoteAction::OpenModal { channel },
    ))
}

/// The end of the shell's Escape ladder, once nothing above the screen took the key: the
/// soundboard closes when it is open, else the channel is marked read (the store does it only
/// when the channel is unread, `chat_mark_channel_read`), or with Shift the guild
/// (`chat_mark_guild_read`). Marking read is a keybind: "Disable built-ins" turns it off.
pub fn escape_last(local: &mut Local, app: &App, guild: bool) -> Vec<UserAction> {
    if local.soundboard.open {
        return local.soundboard.escape();
    }
    if app.machine.shell.keybinds.builtins_disabled {
        return Vec::new();
    }
    if guild {
        return if app.ui.selected_guild.is_some() {
            vec![UserAction::Navigate(NavAction::MarkGuildRead)]
        } else {
            Vec::new()
        };
    }
    if let Some((_, channel)) = split_focused_channel(app) {
        return vec![UserAction::MarkRead(channel)];
    }
    if app.ui.selected_channel.is_some() {
        vec![UserAction::Navigate(NavAction::MarkChannelRead)]
    } else {
        Vec::new()
    }
}

/// An operation that scrolls the message list
/// ([`crate::widgets::message_list::ID`]) one page towards `dir` (`SCROLL_PAGE_UP`,
/// `SCROLL_PAGE_DOWN`): by the height of its viewport.
#[must_use]
pub fn scroll_page<T: 'static>(dir: Dir) -> impl Operation<T> {
    scroll_page_in(dir, crate::widgets::message_list::ID)
}

/// The same operation for a particular message-list surface (the split pane has its own id).
#[must_use]
pub fn scroll_page_in<T: 'static>(dir: Dir, id: &'static str) -> impl Operation<T> {
    struct Page {
        target: &'static str,
        dir: Dir,
    }

    impl<T> Operation<T> for Page {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<T>)) {
            operate(self);
        }

        fn scrollable(
            &mut self,
            id: Option<&iced::widget::Id>,
            bounds: Rectangle,
            content_bounds: Rectangle,
            _translation: Vector,
            state: &mut dyn Scrollable,
        ) {
            if id.is_some_and(|id| id == &iced::widget::Id::new(self.target)) {
                let y = match self.dir {
                    Dir::Previous => -bounds.height,
                    Dir::Next => bounds.height,
                };
                state.scroll_by(
                    iced::advanced::widget::operation::scrollable::AbsoluteOffset { x: 0.0, y },
                    bounds,
                    content_bounds,
                );
            }
        }
    }

    Page {
        target: id,
        dir,
    }
}

/// An operation that finds which widget has the keyboard focus ([`Focus`]).
#[must_use]
pub fn focused() -> impl Operation<Focus> {
    struct Focused(Focus);

    impl Operation<Focus> for Focused {
        fn focusable(
            &mut self,
            id: Option<&iced::widget::Id>,
            _bounds: Rectangle,
            state: &mut dyn Focusable,
        ) {
            // A button the keyboard reaches (a rail group's label, #1576) is no text input:
            // the shortcuts without a modifier stay on, as with nothing focused.
            if state.is_focused() && !id.is_some_and(crate::widgets::key_press::is_key_press) {
                let composer = iced::widget::Id::new(crate::widgets::composer::EDITOR_ID);
                let panel = iced::widget::Id::new(crate::screens::main::threads::panel::EDITOR_ID);
                self.0 = if id == Some(&composer) {
                    Focus::Composer
                } else if id == Some(&panel) {
                    Focus::PanelComposer
                } else {
                    Focus::Input
                };
            }
        }

        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<Focus>)) {
            operate(self);
        }

        fn finish(&self) -> Outcome<Focus> {
            Outcome::Some(self.0)
        }
    }

    Focused(Focus::Nothing)
}

// ---------------------------------------------------------------------------------------
// Voice keys (Desktop shell spec §8.4, plan Task 35)
// ---------------------------------------------------------------------------------------

/// The DOM `code` of a physical key (`KeyboardEvent.code`), as the core matcher and the
/// stored combos name keys: the one table from iced's key codes. iced names its codes as the
/// UI Events spec does, except the logo keys (`Super…`, the spec's `Meta…`).
#[must_use]
pub fn dom_code(code: key::Code) -> String {
    match code {
        key::Code::SuperLeft => "MetaLeft".to_owned(),
        key::Code::SuperRight => "MetaRight".to_owned(),
        code => format!("{code:?}"),
    }
}

/// The DOM number of a mouse button (`MouseEvent.button`, as combos store it: 1 middle,
/// 3 back, 4 forward); `None` for the left and right buttons, which are never a shortcut,
/// and for the others: winit numbers them by the platform's own indices, not as the DOM
/// does, and the recorder binds only these three.
#[must_use]
pub fn mouse_button_number(button: iced::mouse::Button) -> Option<u8> {
    use iced::mouse::Button;
    match button {
        Button::Left | Button::Right => None,
        Button::Middle => Some(1),
        Button::Back => Some(3),
        Button::Forward => Some(4),
        Button::Other(_) => None,
    }
}

/// The chord the mouse's back and forward buttons stand for: Alt+← and Alt+→, the channel
/// history (#1500, as a browser's and Discord's); `None` for the other buttons.
#[must_use]
pub fn mouse_chord(button: iced::mouse::Button) -> Option<Chord> {
    match button {
        iced::mouse::Button::Back => Some(Chord::new(Key::Left).alt()),
        iced::mouse::Button::Forward => Some(Chord::new(Key::Right).alt()),
        _ => None,
    }
}

/// The key the matcher releases a press on: a hash of the DOM code (FNV-1a), stable for a
/// key.
fn raw_code(code: &str) -> u32 {
    code.bytes().fold(0x811c_9dc5, |hash: u32, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    })
}

/// The four modifiers as the matcher takes them.
fn held(modifiers: Modifiers) -> flaxative_core::shell::Modifiers {
    flaxative_core::shell::Modifiers {
        ctrl: modifiers.control(),
        alt: modifiers.alt(),
        shift: modifiers.shift(),
        meta: modifiers.logo(),
    }
}

/// A key or mouse button of `event` going down or up, as the core matcher takes it; `None`
/// for any other event, for a key without a physical code, and for the left and right
/// buttons. A mouse input carries no modifiers: [`VoiceKeys`] adds the last ones it saw.
#[must_use]
pub fn shortcut_input(event: &iced::Event) -> Option<ShortcutInput> {
    use iced::mouse;
    let (key, physical, modifiers, pressed) = match event {
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            physical_key,
            modifiers,
            ..
        }) => (key, *physical_key, *modifiers, true),
        iced::Event::Keyboard(keyboard::Event::KeyReleased {
            key,
            physical_key,
            modifiers,
            ..
        }) => (key, *physical_key, *modifiers, false),
        iced::Event::Mouse(
            mouse::Event::ButtonPressed(button) | mouse::Event::ButtonReleased(button),
        ) => {
            return Some(ShortcutInput {
                code: None,
                layout_key: None,
                raw_code: 0,
                mouse_button: Some(mouse_button_number(*button)?),
                modifiers: flaxative_core::shell::Modifiers::default(),
                unflagged_modifiers: Vec::new(),
                pressed: matches!(event, iced::Event::Mouse(mouse::Event::ButtonPressed(_))),
            });
        }
        _ => return None,
    };
    let key::Physical::Code(code) = physical else {
        return None;
    };
    let code = dom_code(code);
    // The layout's key, for a single printable character (`event.key`).
    let layout_key = match key.as_ref() {
        keyboard::Key::Character(text) if text.chars().count() == 1 => Some(text.to_owned()),
        _ => None,
    };
    Some(ShortcutInput {
        raw_code: raw_code(&code),
        code: Some(code),
        layout_key,
        mouse_button: None,
        modifiers: held(modifiers),
        unflagged_modifiers: Vec::new(),
        pressed,
    })
}

/// Whether the action is pressed from a text input as from anywhere else: the original lets
/// every keybind of its `voice_and_video` section through from an editable element and keeps
/// the element's default (`KeybindManager.ts` `shouldAllowLocalShortcutFromEditable`,
/// `shouldPreserveEditableDefaultForShortcut`; the section, `InputKeybind.ts:679-728,
/// 851-922`), so a bare push-to-talk key talks while typing and Escape in the composer
/// declines a ringing call. The text input has taken the key first, so the character is
/// still typed. The overlay and quick-share keys are this client's own, not in that section:
/// from a text input they count only with Ctrl or Alt ([`typing_allows`]).
#[must_use]
pub const fn voice_from_text_input(action: ShortcutAction) -> bool {
    !matches!(
        action,
        ShortcutAction::ToggleOverlay | ShortcutAction::QuickShareGame
    )
}

/// Whether a press of an action with `typing` counts where it was made: a key a widget took
/// stands for a text input having the focus, from which only a chord with Ctrl or Alt
/// works (as [`resolve`] from an input), never an `ignoreWhileTyping` one.
fn typing_allows(
    typing: Typing,
    captured: bool,
    modifiers: flaxative_core::shell::Modifiers,
) -> bool {
    !captured || ((modifiers.ctrl || modifiers.alt) && !typing.ignore_while_typing)
}

/// Whether the shortcut back end delivers this combo of the action, so the window must not
/// fire it too: a back end runs ([`BackendStatus::Started`]), the action can be global and
/// the combo's "Global shortcut" switch is on. The portal delivers only once bound, and
/// only the actions the desktop gave a trigger (not set up, declined, binding, recovering
/// or in error, it delivers nothing). On the portal the window keeps a hold whose trigger
/// has modifiers (spec §8.4): the trigger the desktop assigned, read as the original reads
/// it (`triggerHasModifiers`, `SystemShortcutsSection.tsx:269-271`: longer than one
/// character and with a `+`), not the combo's own modifiers; the desktop may assign
/// another trigger than the one asked for.
#[must_use]
pub fn delivered_by_backend(app: &App, action: ShortcutAction, combo: &KeyCombo) -> bool {
    let Some(BackendStatus::Started(kind)) = app.machine.shell.backend else {
        return false;
    };
    if kind == BackendKind::None || !action.global_capable() || !combo.global {
        return false;
    }
    if kind != BackendKind::Portal {
        return true;
    }
    match app
        .machine
        .shell
        .system_shortcuts
        .portal
        .triggers()
        .and_then(|triggers| triggers.get(action))
    {
        None => false,
        Some(trigger) => action.kind() != ShortcutKind::Hold || !trigger_has_modifiers(trigger),
    }
}

/// Whether a trigger the desktop assigned has modifiers (`triggerHasModifiers`,
/// `SystemShortcutsSection.tsx:269-271`).
fn trigger_has_modifiers(trigger: &str) -> bool {
    trigger.chars().count() > 1 && trigger.contains('+')
}

/// Whether the voice connection is in a channel or on its way there.
fn in_voice(app: &App) -> bool {
    !matches!(
        app.voice.connection,
        flaxative_core::voice::VoiceConnection::Failed { .. }
    ) && app.voice.connection.target().is_some()
}

/// Whether the action has something to do now: answering and declining while a call rings
/// for the user (`isActionAvailableForLocalShortcut`), the soundboard in voice on an
/// instance that has it (#1407), the compact call view in voice; the others always.
#[must_use]
pub fn available(app: &App, action: ShortcutAction) -> bool {
    match action {
        ShortcutAction::AnswerCall | ShortcutAction::DeclineCall => {
            app.voice.calls.incoming.is_some()
        }
        ShortcutAction::ToggleSoundboard => in_voice(app) && app.session.soundboard.is_supported(),
        ShortcutAction::ToggleCompactCallView => in_voice(app),
        _ => true,
    }
}

/// What the window's matcher matches: logged in, every combo of the armed actions
/// ([`flaxative_core::shell::keybinds::armed`]: the press actions and the transmit mode's hold)
/// that have something to do ([`available`]) and that no back end delivers.
#[must_use]
pub fn window_bindings(app: &App) -> Vec<(ShortcutAction, KeyCombo)> {
    client_window_bindings(app, false)
}

/// [`window_bindings`] of the shown store `app` in a client whose call rings on another
/// account when `ring_elsewhere` (multi-instance plan Task 30): the shell shows that ring's
/// card, so answering and declining have something to do too, and the shell sends them to
/// that account ([`VoiceKeys::set_ring_elsewhere`]).
#[must_use]
pub fn client_window_bindings(app: &App, ring_elsewhere: bool) -> Vec<(ShortcutAction, KeyCombo)> {
    if app.session.user().is_none() {
        return Vec::new();
    }
    let ringing = |action: ShortcutAction| {
        ring_elsewhere
            && matches!(
                action,
                ShortcutAction::AnswerCall | ShortcutAction::DeclineCall
            )
    };
    flaxative_core::shell::keybinds::armed(app)
        .into_iter()
        .filter(|action| ringing(*action) || available(app, *action))
        .flat_map(|action| {
            app.machine
                .shell
                .keybinds
                .effective(action)
                .into_iter()
                .filter(move |combo| !delivered_by_backend(app, action, combo))
                .map(move |combo| (action, combo))
        })
        .collect()
}

/// The window's voice keys: the core matcher over [`window_bindings`], fed with the
/// window's key and mouse-button events. Holds are let go when the window loses the focus
/// (`KeybindManager.ts:889-893`). Its `Debug` prints no key (spec §12): the matcher's
/// redacted one and how many inputs it took, not which.
#[derive(Clone, Default)]
pub struct VoiceKeys {
    matcher: Matcher,
    /// The modifiers last seen held, for the mouse buttons (whose events carry none).
    modifiers: flaxative_core::shell::Modifiers,
    /// Actions pressed where they do not count ([`voice_from_text_input`]): their release is dropped
    /// too.
    suppressed: Vec<ShortcutAction>,
    /// The keys and buttons whose press the voice keys took, until they go up: their key
    /// repeats are taken too, so a held bare push-to-talk key does not type.
    taken: Vec<(u32, Option<u8>)>,
    /// A call rings on another account than the one shown, whose card the shell shows
    /// ([`client_window_bindings`]).
    ring_elsewhere: bool,
}

impl std::fmt::Debug for VoiceKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoiceKeys")
            .field("matcher", &self.matcher)
            .field("suppressed", &self.suppressed)
            .field("taken", &self.taken.len())
            .field("ring_elsewhere", &self.ring_elsewhere)
            .finish_non_exhaustive()
    }
}

/// What [`VoiceKeys::feed`] made of an input.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fed {
    /// The presses and releases, the bindings' own changes first.
    pub events: Vec<ShortcutEvent>,
    /// The voice keys took the input (a press of theirs, or a key repeat of a key whose
    /// press they took): it goes no further.
    pub took: bool,
}

impl VoiceKeys {
    /// Whether a call rings on another account than the one shown (multi-instance plan Task
    /// 30): the answer and decline keys are armed for it. Takes effect on the next
    /// [`VoiceKeys::sync`] or [`VoiceKeys::feed`].
    pub fn set_ring_elsewhere(&mut self, ring_elsewhere: bool) {
        self.ring_elsewhere = ring_elsewhere;
    }

    /// The keyboard's modifiers changed.
    pub fn set_modifiers(&mut self, modifiers: Modifiers) {
        self.modifiers = held(modifiers);
    }

    /// One input; `captured` when a widget took it (a text input has the focus). The
    /// presses and releases it leads to, and whether it was the voice keys'.
    pub fn feed(&mut self, app: &App, mut input: ShortcutInput, captured: bool) -> Fed {
        let mut events = self.sync(app);
        if input.mouse_button.is_some() {
            input.modifiers = self.modifiers;
        } else {
            self.modifiers = input.modifiers;
        }
        // A mouse button is never typing.
        let captured = captured && input.mouse_button.is_none();
        for event in self.matcher.feed(&input) {
            if event.pressed {
                if voice_from_text_input(event.action)
                    || typing_allows(DEFAULT, captured, input.modifiers)
                {
                    events.push(event);
                } else if !self.suppressed.contains(&event.action) {
                    self.suppressed.push(event.action);
                }
            } else if let Some(at) = self.suppressed.iter().position(|a| *a == event.action) {
                self.suppressed.remove(at);
            } else {
                events.push(event);
            }
        }
        let id = (input.raw_code, input.mouse_button);
        let held = self.taken.iter().position(|taken| *taken == id);
        let took = if input.pressed {
            let pressed = events.iter().any(|event| event.pressed);
            if pressed && held.is_none() {
                self.taken.push(id);
            }
            pressed || held.is_some()
        } else {
            if let Some(at) = held {
                self.taken.remove(at);
            }
            false
        };
        Fed { events, took }
    }

    /// Whether the action is held through the window.
    #[must_use]
    pub fn is_held(&self, action: ShortcutAction) -> bool {
        self.matcher.is_held(action)
    }

    /// Lets go of everything held (the window lost the focus).
    pub fn release_all(&mut self) -> Vec<ShortcutEvent> {
        self.taken.clear();
        let suppressed = std::mem::take(&mut self.suppressed);
        self.matcher
            .reset()
            .into_iter()
            .filter(|event| !suppressed.contains(&event.action))
            .collect()
    }

    /// The matcher takes the bindings of now; paused while Settings → Keybinds records. A
    /// hold whose binding is no longer armed (the transmit mode changed, the ringing call
    /// ended) is released here, so the shell calls it with every new state, not only on the
    /// next input. Pure and cheap: the matcher ignores a set of bindings it already has.
    pub fn sync(&mut self, app: &App) -> Vec<ShortcutEvent> {
        self.matcher
            .set_paused(app.machine.shell.recording.is_some());
        let suppressed = &mut self.suppressed;
        self.matcher
            .set_bindings(&client_window_bindings(app, self.ring_elsewhere))
            .into_iter()
            .filter(
                |event| match suppressed.iter().position(|a| *a == event.action) {
                    Some(at) => {
                        suppressed.remove(at);
                        false
                    }
                    None => true,
                },
            )
            .collect()
    }
}

/// What a voice key's press or release does: the store's events, and the view's own
/// changes in `local` (the soundboard popout, the compact call's chat). Push-to-talk is the
/// window's hold source ([`UserAction::PttKey`]); push-to-mute goes as a shortcut event,
/// which [`VoiceKeys::release_all`] lets go on a focus loss. A press runs the action as the
/// original's handlers (`defaultHandlers.ts:156-283`); a release of a press action does
/// nothing.
pub fn voice_actions(app: &App, local: &mut Local, event: ShortcutEvent) -> Vec<CoreEvent> {
    use flaxative_core::voice::{TransmitMode, VoiceSettingChange};
    let ShortcutEvent { action, pressed } = event;
    let user = match action {
        ShortcutAction::PushToTalk => UserAction::PttKey { down: pressed },
        ShortcutAction::PushToMute => {
            return vec![CoreEvent::Shell(ShellEvent::Shortcut(event))];
        }
        _ if !pressed => return Vec::new(),
        ShortcutAction::ToggleMute => UserAction::ToggleSelfMute,
        ShortcutAction::ToggleDeafen => UserAction::ToggleSelfDeaf,
        ShortcutAction::Disconnect => UserAction::LeaveVoice,
        ShortcutAction::ToggleVoiceActivity => {
            let mode = match app.machine.voice.settings.transmit_mode {
                TransmitMode::PushToTalk => TransmitMode::VoiceActivity,
                TransmitMode::VoiceActivity => TransmitMode::PushToTalk,
            };
            UserAction::SetVoiceSetting(VoiceSettingChange::TransmitMode(mode))
        }
        ShortcutAction::AnswerCall => match app.voice.calls.incoming {
            Some(channel_id) => UserAction::AcceptCall(channel_id),
            None => return Vec::new(),
        },
        ShortcutAction::DeclineCall => match app.voice.calls.incoming {
            Some(channel_id) => UserAction::DeclineCall(channel_id),
            None => return Vec::new(),
        },
        // `defaultHandlers.ts:248-253`: on → off, off → on without the preview; the store
        // ignores it while the camera cannot be turned on.
        ShortcutAction::VoiceToggleCamera => {
            UserAction::Camera(flaxative_core::voice::camera::CameraAction::Toggle)
        }
        // Does nothing while the overlay is disabled (Overlay spec §5.1).
        ShortcutAction::ToggleOverlay => {
            UserAction::Overlay(flaxative_core::overlay::OverlayAction::ToggleHidden)
        }
        // The stream button's action (Game activity spec §10).
        ShortcutAction::QuickShareGame => UserAction::QuickShareGame,
        // Nothing on an instance without the soundboard (#1407), whichever back end
        // delivered the key.
        ShortcutAction::ToggleSoundboard if !app.session.soundboard.is_supported() => {
            return Vec::new();
        }
        ShortcutAction::ToggleSoundboard => {
            return crate::screens::main::soundboard::toggle(&mut local.soundboard)
                .into_iter()
                .map(CoreEvent::User)
                .collect();
        }
        // `COMPACT_VOICE_CALL_EXPANSION_TOGGLE`: the header's chat button.
        // Only on the open voice channel's call (`GuildChannelView.tsx:263-271`, for the
        // current channel); the compact call has no chat toggle elsewhere.
        ShortcutAction::ToggleCompactCallView => {
            if matches!(
                crate::screens::main::call::model(app),
                Some(crate::screens::main::call::CallViewModel::Call(_))
            ) {
                let server_voice = crate::screens::main::voice_chat::selected_kind(app)
                    == Some(fluxer_proto::ChannelType::GuildVoice);
                local.call.toggle_chat(server_voice);
            }
            return Vec::new();
        }
    };
    vec![CoreEvent::User(user)]
}

#[cfg(test)]
mod desktop_tab_tests {
    use super::*;

    #[test]
    fn desktop_tab_shortcuts_match_the_desktop_strip() {
        assert_eq!(
            lookup(ch('t').ctrl()).map(|binding| binding.command),
            Some(Command::NewDesktopTab)
        );
        assert_eq!(
            lookup(ch('w').ctrl()).map(|binding| binding.command),
            Some(Command::CloseDesktopTab)
        );
        assert_eq!(
            lookup(ch('1').shift()).map(|binding| binding.command),
            Some(Command::DesktopTabSlot(1))
        );
        assert_eq!(
            lookup(ch('\\').ctrl().shift()).map(|binding| binding.command),
            Some(Command::ToggleDesktopSplit)
        );
    }
}

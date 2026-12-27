//! Settings → Keybinds (Desktop shell plan, Task 36; spec §8.5), after the original's
//! `fork:fluxer_app/src/features/user/components/modals/tabs/KeybindsTab.tsx` and
//! `keybinds_tab/*`:
//!
//! - "Custom shortcuts" ([`model`], [`view`]): a row per action of `ShortcutAction::ALL`, its
//!   combos as key caps (`formatKeyComboParts`, `KeybindUtils.ts`), each with its "Global
//!   shortcut" switch where the action can be global and the back end is not the portal
//!   (`CustomKeybindRow.tsx:77`: the desktop assigns the keys there) and a delete button;
//!   "Add shortcut" opens the recorder ([`crate::widgets::keybind_recorder`]) in the row,
//!   "Reset to defaults" where the user changed the action, "Conflicts with {label}" where
//!   another action has the same combo (`combosLooseEqual`). The rows edit the store's
//!   `app.machine.shell.keybinds` (`KeybindAction`); push-to-talk's first combo is the Voice & video
//!   push-to-talk key, the same binding.
//! - "Default shortcuts" ([`defaults_model`], [`defaults_view`]): the fixed table of
//!   `crate::keybinds` as a read-only list, in the original's sections and order
//!   (`DefaultKeybindsList.tsx`, `keybinds_tab/shared.ts`: `SECTION_DISPLAY_ORDER`, the
//!   prev/next pairs on one row); "Open your settings" is `hideFromDefaults`.
//!
//! Above both, "Search keybinds…" filters the two lists ([`Query`]), not the system-wide
//! section (`KeybindsTab.tsx`). "Disable built-ins" (`CustomKeybindsList.tsx`) leaves only the
//! custom shortcuts working; the list of defaults stays as it is.
//!
//! The original's custom list is of entries with an action picker; here each action has its
//! row and its combos, as the core's `Keybinds` holds them (one list per action). Ctrl+/ and
//! Ctrl+Shift+H open the page ([`open_page`]).
//!
//! On the portal back end each global-capable row has the system-wide hint under it
//! (`SystemShortcutRowHint`, Desktop shell 37: [`super::system_shortcuts::hint_view`]).
//!
//! Keys are never logged (spec §12): the models carry key caps for drawing only, and their
//! `Debug` prints none.

use std::fmt;

use flaxative_core::shell::system_shortcuts::{HintPlace, RowHint, row_hint, wanted_backend};
use flaxative_core::shell::{
    BackendKind, KeyCombo, KeybindAction, ShellAction, ShellSettingChange, ShortcutAction,
    keybinds::conflicts,
};
use flaxative_core::{App, SettingsTab, UserAction};
use iced::widget::{Column, Row, button, column, container, row, space, svg, text, toggler};
use iced::{Border, Center, Fill, Length, Padding, Pixels, Shadow};

use crate::Element;
use crate::keybinds::{Chord, Command, Key, table};
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme, palette};
use crate::widgets::button as form_button;
use crate::widgets::keybind_recorder;

/// `CUSTOM_SHORTCUTS_DESCRIPTOR`.
pub const CUSTOM_TITLE: &str = "Custom shortcuts";
/// Remaining controls in canonical KeybindsTab/CustomKeybindsList, not the built lists.
pub const MISSING_CONTROLS: &str = "Sync shortcuts across devices";
/// `SHORTCUTS_ARE_PAUSED_WHILE_RECORDING_DESCRIPTOR`.
pub const CUSTOM_SUBTITLE: &str = "Shortcuts are paused while recording.";
/// The custom list's "Add shortcut".
pub const ADD: &str = "Add shortcut";
/// `RESET_TO_DEFAULTS_DESCRIPTOR`.
pub const RESET: &str = "Reset to defaults";
/// `NO_SHORTCUT_SET_DESCRIPTOR`: an action without a combo.
pub const NO_SHORTCUT: &str = "No shortcut set";
/// The row menu's "Global shortcut".
pub const GLOBAL: &str = "Global shortcut";
/// The recorder's title, "Edit shortcut".
pub const RECORDER_TITLE: &str = "Edit shortcut";
/// The recorder's hint, without the original's gamepad clause (spec §8.5).
pub const RECORDER_HINT: &str = "Press a key or mouse button to bind. Escape cancels.";
/// The recorder while it waits, "Press a shortcut…".
pub const RECORDING: &str = "Press a shortcut…";
/// The recorder's "Done", which stops it.
pub const DONE: &str = "Done";
/// The page's search field.
pub const SEARCH_PLACEHOLDER: &str = "Search keybinds…";
/// The custom list's option that turns every default shortcut off.
pub const DISABLE_BUILTINS: &str = "Disable built-ins";
/// The custom list when the search finds nothing in it.
pub const NO_CUSTOM_MATCH: &str = "No custom keybinds match that search.";
/// The defaults when the search finds nothing in them.
pub const NO_DEFAULT_MATCH: &str = "No keybinds match that search.";

/// "Conflicts with {label}".
#[must_use]
pub fn conflict_text(label: &str) -> String {
    format!("Conflicts with {label}")
}

/// What Ctrl+/ and Ctrl+Shift+H do: open the settings on this page.
#[must_use]
pub const fn open_page() -> UserAction {
    UserAction::OpenSettings(Some(SettingsTab::Keybinds))
}

/// What the page's search field holds. Its `Debug` prints none of it.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Query(String);

impl Query {
    #[must_use]
    pub const fn new(text: String) -> Self {
        Self(text)
    }

    /// The text to look for (`normalizeQuery`, `keybinds_tab/shared.ts`).
    fn normalized(&self) -> String {
        self.0.trim().to_lowercase()
    }
}

impl fmt::Debug for Query {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Query(…)")
    }
}

/// What the user did on the page.
#[derive(Clone, PartialEq, Eq)]
pub enum Message {
    /// The "Disable built-ins" switch.
    DisableBuiltins(bool),
    /// "Add shortcut" of the action's row: the recorder opens for it.
    Record(ShortcutAction),
    /// The recorder caught a combo.
    Captured(KeyCombo),
    /// Escape, a click, or "Done" while the recorder waits.
    CancelRecord,
    /// The delete button of the action's combo at this index.
    Clear(ShortcutAction, usize),
    /// The "Global shortcut" switch of the action's combo at this index.
    SetGlobal(ShortcutAction, usize, bool),
    /// "Reset to defaults" of the action's row.
    ResetDefaults(ShortcutAction),
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DisableBuiltins(on) => f.debug_tuple("DisableBuiltins").field(on).finish(),
            Self::Record(action) => f.debug_tuple("Record").field(action).finish(),
            Self::Captured(_) => f.write_str("Captured(…)"),
            Self::CancelRecord => f.write_str("CancelRecord"),
            Self::Clear(action, index) => {
                f.debug_tuple("Clear").field(action).field(index).finish()
            }
            Self::SetGlobal(action, index, on) => f
                .debug_tuple("SetGlobal")
                .field(action)
                .field(index)
                .field(on)
                .finish(),
            Self::ResetDefaults(action) => f.debug_tuple("ResetDefaults").field(action).finish(),
        }
    }
}

/// The store's action for `message`.
#[must_use]
pub fn update(message: Message) -> UserAction {
    let action = match message {
        Message::DisableBuiltins(on) => {
            return UserAction::Shell(ShellAction::SetSetting(
                ShellSettingChange::DisableBuiltinKeybinds(on),
            ));
        }
        Message::Record(action) => KeybindAction::Record(action),
        Message::Captured(combo) => KeybindAction::Captured(combo),
        Message::CancelRecord => KeybindAction::CancelRecord,
        Message::Clear(action, index) => KeybindAction::Clear(action, index),
        Message::SetGlobal(action, index, on) => KeybindAction::SetGlobal(action, index, on),
        Message::ResetDefaults(action) => KeybindAction::ResetDefaults(action),
    };
    UserAction::Shell(ShellAction::Keybind(action))
}

/// The action that stops the recorder, when it is recording: leaving the page does.
#[must_use]
pub fn stop_recording(app: &App) -> Option<UserAction> {
    app.machine
        .shell
        .recording
        .is_some()
        .then(|| update(Message::CancelRecord))
}

/// "Custom shortcuts".
#[derive(Clone, PartialEq, Eq)]
pub struct KeybindsModel {
    /// One row per action, in the order of `ShortcutAction::ALL`.
    pub rows: Vec<KeybindRow>,
    /// The action the recorder is open for.
    pub recording: Option<ShortcutAction>,
    /// "Disable built-ins" is on.
    pub builtins_disabled: bool,
}

impl fmt::Debug for KeybindsModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeybindsModel")
            .field("rows", &self.rows)
            .field("recording", &self.recording)
            .field("builtins_disabled", &self.builtins_disabled)
            .finish()
    }
}

impl KeybindsModel {
    /// The rows `query` finds, by label, by a combo as it reads ("Ctrl + Shift + M") or by
    /// its key's name.
    #[must_use]
    pub fn matching(&self, query: &Query) -> Self {
        let query = query.normalized();
        let found = |text: &str| text.to_lowercase().contains(&query);
        Self {
            rows: self
                .rows
                .iter()
                .filter(|row| {
                    found(row.label)
                        || row
                            .combos
                            .iter()
                            .any(|combo| found(&combo.caps.join(" + ")) || found(&combo.key))
                })
                .cloned()
                .collect(),
            recording: self.recording,
            builtins_disabled: self.builtins_disabled,
        }
    }
}

/// An action's row.
#[derive(Clone, PartialEq, Eq)]
pub struct KeybindRow {
    pub action: ShortcutAction,
    /// The original's label (`ShortcutAction::label`).
    pub label: &'static str,
    /// Its combos, in order.
    pub combos: Vec<ComboView>,
    /// The recorder is open for it.
    pub recording: bool,
    /// The user changed its combos: "Reset to defaults" is offered.
    pub custom: bool,
    /// "Conflicts with {label}" of the first other action with one of its combos.
    pub conflict: Option<String>,
    /// The system-wide hint under the row, on the portal back end (Desktop shell 37).
    pub hint: Option<RowHint>,
    /// A note under the row: "Stream the game I'm playing" where a share opens the system's
    /// dialog (Game activity spec §10).
    pub note: Option<&'static str>,
}

impl fmt::Debug for KeybindRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeybindRow")
            .field("action", &self.action)
            .field("combos", &self.combos.len())
            .field(
                "globals",
                &self.combos.iter().map(|c| c.global).collect::<Vec<_>>(),
            )
            .field("recording", &self.recording)
            .field("custom", &self.custom)
            .field("conflict", &self.conflict.is_some())
            .field("hint", &self.hint)
            .field("note", &self.note)
            .finish()
    }
}

/// A combo of a row.
#[derive(Clone, PartialEq, Eq)]
pub struct ComboView {
    /// Its key caps.
    pub caps: Vec<String>,
    /// Its key's own name, for the search ("ArrowUp" where the cap is an arrow).
    pub key: String,
    /// Its "Global shortcut" switch; `None` where the switch is not shown.
    pub global: Option<bool>,
}

impl fmt::Debug for ComboView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ComboView")
            .field("global", &self.global)
            .finish_non_exhaustive()
    }
}

/// Whether the session's back end is the portal (`GlobalShortcuts.isPortalBackend`): the
/// desktop assigns the keys, so no combo has a "Global shortcut" switch.
fn portal_backend(app: &App) -> bool {
    app.machine.shell.system_shortcuts.running == BackendKind::Portal
        || wanted_backend(app) == BackendKind::Portal
}

/// The note under `action`'s row: on a backend without an in-app picker, "Stream the game
/// I'm playing" brings the system's dialog up, over the game (Game activity spec §10).
fn note(app: &App, action: ShortcutAction) -> Option<&'static str> {
    (action == ShortcutAction::QuickShareGame
        && crate::screens::main::screenshare::system_dialog(app))
    .then_some(crate::screens::main::screenshare::STREAM_SYSTEM_DIALOG)
}

/// "Custom shortcuts" for the store.
#[must_use]
pub fn model(app: &App) -> KeybindsModel {
    let keybinds = &app.machine.shell.keybinds;
    let pairs = conflicts(keybinds);
    let portal = portal_backend(app);
    let rows = ShortcutAction::ALL
        .into_iter()
        .map(|action| {
            let switch = action.global_capable() && !portal;
            let conflict = pairs.iter().find_map(|(first, second)| {
                if *first == action {
                    Some(*second)
                } else if *second == action {
                    Some(*first)
                } else {
                    None
                }
            });
            KeybindRow {
                action,
                label: action.label(),
                combos: keybinds
                    .effective(action)
                    .iter()
                    .map(|combo| ComboView {
                        caps: combo_caps(combo),
                        key: combo.key.clone(),
                        global: switch.then_some(combo.global),
                    })
                    .collect(),
                recording: app.machine.shell.recording == Some(action),
                custom: keybinds.custom.contains_key(&action),
                conflict: conflict.map(|other| conflict_text(other.label())),
                hint: row_hint(app, action, HintPlace::Row),
                note: note(app, action),
            }
        })
        .collect();
    KeybindsModel {
        rows,
        recording: app.machine.shell.recording,
        builtins_disabled: keybinds.builtins_disabled,
    }
}

// ---------------------------------------------------------------------------------------
// Key caps (`formatKeyComboParts`, `formatPrimaryKeySymbol` of `KeybindUtils.ts`)
// ---------------------------------------------------------------------------------------

/// The key caps of a combo (`formatKeyComboParts`, not on macOS): Ctrl, Win, Shift, Alt,
/// then the key or the mouse button; "Left Shift", "Right Shift" for both sides of one
/// modifier.
#[must_use]
pub fn combo_caps(combo: &KeyCombo) -> Vec<String> {
    let mut caps: Vec<String> = Vec::new();
    if combo.modifier_only && combo.both_sides {
        let name = if combo.shift {
            Some("Shift")
        } else if combo.ctrl {
            Some("Ctrl")
        } else if combo.alt {
            Some("Alt")
        } else if combo.meta {
            Some("Win")
        } else {
            None
        };
        if let Some(name) = name {
            return vec![format!("Left {name}"), format!("Right {name}")];
        }
    }
    for (on, name) in [
        (combo.ctrl, "Ctrl"),
        (combo.meta, "Win"),
        (combo.shift, "Shift"),
        (combo.alt, "Alt"),
    ] {
        if on {
            caps.push(name.to_owned());
        }
    }
    if let Some(button) = combo.mouse_button {
        caps.push(mouse_button_name(button));
        return caps;
    }
    let code = combo.code.as_deref().unwrap_or("");
    // A numpad key by its code (`formatNumpadKey`), else the key's name, else its code.
    let raw = if code.starts_with("Numpad") || combo.key.is_empty() {
        code
    } else {
        combo.key.as_str()
    };
    if raw.is_empty() || represented_by_modifier(raw, combo) {
        return caps;
    }
    if combo.modifier_only && modifier_name(raw).is_some() && !caps.is_empty() {
        return caps;
    }
    caps.push(primary_key_symbol(raw));
    caps
}

/// The key caps of a chord of the fixed table.
#[must_use]
pub fn chord_caps(chord: Chord) -> Vec<String> {
    let mut caps = Vec::new();
    for (on, name) in [
        (chord.ctrl, "Ctrl"),
        (chord.shift, "Shift"),
        (chord.alt, "Alt"),
    ] {
        if on {
            caps.push(name.to_owned());
        }
    }
    let key = match chord.key {
        Key::Char(c) => primary_key_symbol(&c.to_string()),
        Key::Up => primary_key_symbol("ArrowUp"),
        Key::Down => primary_key_symbol("ArrowDown"),
        Key::Left => primary_key_symbol("ArrowLeft"),
        Key::Right => primary_key_symbol("ArrowRight"),
        Key::Tab => primary_key_symbol("Tab"),
        Key::Escape => primary_key_symbol("Escape"),
        Key::Enter => primary_key_symbol("Enter"),
        Key::PageUp => primary_key_symbol("PageUp"),
        Key::PageDown => primary_key_symbol("PageDown"),
    };
    caps.push(key);
    caps
}

/// `MOUSE_BUTTON_DESCRIPTORS`.
fn mouse_button_name(button: u8) -> String {
    match button {
        0 => "Left mouse button".to_owned(),
        1 => "Middle mouse button".to_owned(),
        2 => "Right mouse button".to_owned(),
        3 => "Mouse back button".to_owned(),
        4 => "Mouse forward button".to_owned(),
        other => format!("Mouse button {other}"),
    }
}

/// The modifier a key name stands for, as its cap.
fn modifier_name(key: &str) -> Option<&'static str> {
    Some(match key {
        "Shift" | "ShiftLeft" | "ShiftRight" => "Shift",
        "Control" | "ControlLeft" | "ControlRight" => "Ctrl",
        "Alt" | "AltLeft" | "AltRight" => "Alt",
        "Meta" | "MetaLeft" | "MetaRight" => "Win",
        _ => return None,
    })
}

/// `isPrimaryKeyAlreadyRepresentedByModifier`.
fn represented_by_modifier(raw: &str, combo: &KeyCombo) -> bool {
    match modifier_name(raw) {
        Some("Shift") => combo.shift,
        Some("Ctrl") => combo.ctrl,
        Some("Alt") => combo.alt,
        Some("Win") => combo.meta,
        _ => false,
    }
}

/// `KEY_DESCRIPTORS`.
fn described_key(raw: &str) -> Option<&'static str> {
    Some(match raw {
        "PageUp" => "Page up",
        "PageDown" => "Page down",
        "PrintScreen" => "Print screen",
        "ScrollLock" => "Scroll lock",
        "Pause" | "Break" => "Pause / Break",
        "NumLock" => "Num lock",
        "ContextMenu" => "Menu",
        "Home" => "Home",
        "End" => "End",
        "Insert" => "Insert",
        "Delete" => "Delete",
        "AudioVolumeMute" => "Volume mute",
        "AudioVolumeDown" => "Volume down",
        "AudioVolumeUp" => "Volume up",
        "MediaTrackNext" => "Media next",
        "MediaTrackPrevious" => "Media previous",
        "MediaStop" => "Media stop",
        "MediaPlayPause" => "Media play/pause",
        "BrowserBack" => "Browser back",
        "BrowserForward" => "Browser forward",
        "BrowserRefresh" => "Browser refresh",
        "BrowserStop" => "Browser stop",
        "BrowserSearch" => "Browser search",
        "BrowserFavorites" => "Browser favorites",
        "BrowserHome" => "Browser home",
        "LaunchMail" => "Launch mail",
        "LaunchMediaPlayer" => "Launch media",
        "Power" => "Power",
        "Sleep" => "Sleep",
        "WakeUp" => "Wake up",
        "Convert" => "Convert",
        "NonConvert" => "Non-convert",
        "KanaMode" => "Kana",
        _ => return None,
    })
}

/// `formatNumpadKey`.
fn numpad_key(raw: &str) -> Option<String> {
    let rest = raw.strip_prefix("Numpad")?;
    let name = match rest {
        "Enter" => "Enter",
        "Decimal" => ".",
        "Add" => "+",
        "Subtract" => "-",
        "Multiply" => "*",
        "Divide" => "/",
        "Equal" => "=",
        "Comma" => ",",
        digit if digit.len() == 1 && digit.chars().all(|c| c.is_ascii_digit()) => digit,
        _ => return None,
    };
    Some(format!("Numpad {name}"))
}

/// `formatPrimaryKeySymbol`, not on macOS.
fn primary_key_symbol(raw: &str) -> String {
    if let Some(name) = modifier_name(raw) {
        return name.to_owned();
    }
    let fixed = match raw {
        " " | "Spacebar" | "Space" => Some("Space"),
        "ArrowUp" => Some("▲"),
        "ArrowDown" => Some("▼"),
        "ArrowLeft" => Some("◀"),
        "ArrowRight" => Some("▶"),
        "Escape" => Some("Esc"),
        "Backspace" => Some("⌫"),
        "Enter" | "Return" => Some("Enter"),
        "Tab" => Some("Tab"),
        "Backquote" | "`" => Some("`"),
        "Quote" => Some("'"),
        "[" | "BracketLeft" => Some("["),
        "]" | "BracketRight" => Some("]"),
        "IntlBackslash" => Some("Intl \\"),
        "IntlRo" => Some("Intl Ro"),
        "IntlYen" => Some("Intl Yen"),
        _ => None,
    };
    if let Some(fixed) = fixed {
        return fixed.to_owned();
    }
    if let Some(letter) = raw.strip_prefix("Key")
        && letter.len() == 1
        && letter.chars().all(|c| c.is_ascii_uppercase())
    {
        return letter.to_owned();
    }
    if let Some(digit) = raw.strip_prefix("Digit")
        && digit.len() == 1
        && digit.chars().all(|c| c.is_ascii_digit())
    {
        return digit.to_owned();
    }
    if let Some(numpad) = numpad_key(raw) {
        return numpad;
    }
    if let Some(app) = raw.strip_prefix("LaunchApp")
        && matches!(app, "1" | "2")
    {
        return format!("Launch app {app}");
    }
    if let Some(described) = described_key(raw) {
        return described.to_owned();
    }
    if raw.chars().count() == 1 {
        return raw.to_uppercase();
    }
    raw.to_owned()
}

// ---------------------------------------------------------------------------------------
// Default shortcuts
// ---------------------------------------------------------------------------------------

/// "Default shortcuts": the fixed table in the original's sections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultsModel {
    /// The sections with a row, in the original's order (`DEFAULT_KEYBIND_SECTIONS`).
    pub sections: Vec<DefaultsSection>,
}

impl DefaultsModel {
    /// The rows `query` finds, by label or by one key cap; of a pair, only the chords with
    /// the cap (the original filters before it pairs them). A section left empty goes.
    #[must_use]
    pub fn matching(&self, query: &Query) -> Self {
        let query = query.normalized();
        let found = |text: &str| text.to_lowercase().contains(&query);
        let sections = self
            .sections
            .iter()
            .map(|section| DefaultsSection {
                title: section.title,
                rows: section
                    .rows
                    .iter()
                    .map(|row| DefaultRow {
                        label: row.label,
                        chords: row
                            .chords
                            .iter()
                            .filter(|caps| found(row.label) || caps.iter().any(|cap| found(cap)))
                            .cloned()
                            .collect(),
                    })
                    .filter(|row| !row.chords.is_empty())
                    .collect(),
            })
            .filter(|section| !section.rows.is_empty())
            .collect();
        Self { sections }
    }
}

/// A section of the defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultsSection {
    /// `sectionLabels`.
    pub title: &'static str,
    pub rows: Vec<DefaultRow>,
}

/// A row of the defaults: a label and its chords (two for a prev/next pair).
#[derive(Clone, PartialEq, Eq)]
pub struct DefaultRow {
    pub label: &'static str,
    /// The key caps of each chord.
    pub chords: Vec<Vec<String>>,
}

impl fmt::Debug for DefaultRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DefaultRow")
            .field("label", &self.label)
            .field("chords", &self.chords)
            .finish()
    }
}

/// `DEFAULT_KEYBIND_SECTIONS` that the fixed table has rows in, with their labels and the
/// order of their rows (`SECTION_DISPLAY_ORDER`, by label; a label not listed comes after,
/// in the table's order).
const SECTIONS: [(&str, &[&str]); 4] = [
    ("Default shortcuts", &["Show keyboard shortcuts list"]),
    (
        "Navigation",
        &[
            "Toggle quick switcher",
            "Switch between communities",
            "Switch between channels",
            "Toggle between last community and DMs",
            "Move back through viewed channel history",
            "Move forward through viewed channel history",
            "Jump between unread channels",
            "Jump between unread channels with mentions",
            "Jump to the current call",
            "Create or join a community",
        ],
    ),
    (
        "Chat",
        &[
            "Focus the text area",
            "Upload a file",
            "Toggle saved media",
            "Toggle pinned messages",
            "Toggle the inbox",
            "Toggle the member list or voice chat",
            "Scroll chat up",
            "Scroll chat down",
            "Jump to the oldest unread message",
            "Mark channel as read",
            "Mark community as read",
            "Mark top inbox channel as read",
            "Start a group DM",
            "Copy channel link",
        ],
    ),
    ("Miscellaneous", &["Search messages", "Open help"]),
];

/// The section of a keybind of the fixed table (`section` of `InputKeybind.ts`); `None` for
/// `hideFromDefaults` ("Open your settings").
fn section_of(command: &Command, label: &str) -> Option<usize> {
    use flaxative_core::NavAction;
    Some(match command {
        Command::OpenKeybinds if label == "Show keyboard shortcuts list" => 0,
        Command::Switcher(_)
        | Command::NewDesktopTab
        | Command::CloseDesktopTab
        | Command::DesktopTabSlot(_)
        | Command::ToggleDesktopSplit
        | Command::Navigate(
            NavAction::Guild(_)
            | NavAction::Channel(_)
            | NavAction::History(_)
            | NavAction::Unread(_)
            | NavAction::Mention(_)
            | NavAction::CurrentCall
            | NavAction::ToggleGuildDms
            | NavAction::GuildSlot(_)
            | NavAction::AddGuild,
        ) => 1,
        Command::Navigate(_)
        | Command::TogglePins
        | Command::ToggleInbox
        | Command::ToggleMembers
        | Command::ScrollPage(_)
        | Command::FocusComposer
        | Command::Upload
        | Command::SendVoiceMessage
        | Command::SavedMedia => 2,
        Command::FocusSearch | Command::OpenKeybinds => 3,
        // `hideFromDefaults` (`InputKeybind.ts:845-859`).
        Command::ToggleSettings | Command::Zoom(_) => return None,
        // Not a keybind of the table: the search field's own keys.
        Command::SettingsSearch(_) => return None,
    })
}

/// "Default shortcuts" from the fixed table.
#[must_use]
pub fn defaults_model() -> DefaultsModel {
    let mut grouped: Vec<Vec<(&'static str, Chord)>> = vec![Vec::new(); SECTIONS.len()];
    for keybind in table() {
        if let Some(section) = section_of(&keybind.command, keybind.label) {
            grouped[section].push((keybind.label, keybind.chord));
        }
    }
    let sections = SECTIONS
        .iter()
        .zip(grouped)
        .filter(|(_, entries)| !entries.is_empty())
        .map(|((title, order), mut entries)| {
            // A stable sort: the listed labels first in their order, the rest as the table.
            entries.sort_by_key(|(label, _)| {
                order
                    .iter()
                    .position(|listed| listed == label)
                    .unwrap_or(usize::MAX)
            });
            let mut rows: Vec<DefaultRow> = Vec::new();
            for (label, chord) in entries {
                match rows.last_mut() {
                    // A prev/next pair shares its label: one row (`SHORTCUT_MERGE_PAIRS`).
                    Some(last) if last.label == label => last.chords.push(chord_caps(chord)),
                    _ => rows.push(DefaultRow {
                        label,
                        chords: vec![chord_caps(chord)],
                    }),
                }
            }
            DefaultsSection { title, rows }
        })
        .collect();
    DefaultsModel { sections }
}

// ---------------------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------------------

/// `.customTitle { font-size: 0.9375rem; line-height: 1.25rem }`.
const TITLE_SIZE: f32 = 15.0;
const TITLE_LINE_HEIGHT: f32 = 20.0;
/// `.customSubtitle { font-size: 0.75rem; line-height: 1rem }`, the hints' and the
/// conflict's size.
const SMALL_SIZE: f32 = 12.0;
const SMALL_LINE_HEIGHT: f32 = 16.0;
/// `.defaultLabel { font-size: 0.875rem }`.
const LABEL_SIZE: f32 = 14.0;
/// `.defaultChip { height: 1.375rem; padding: 0 0.375rem }`.
const CHIP_HEIGHT: f32 = 22.0;
const CHIP_PADDING: f32 = 6.0;
/// `.defaultRow { min-height: 2.75rem }`.
const DEFAULT_ROW_MIN_HEIGHT: f32 = 44.0;
/// The small buttons (`Button small`): 32 px high.
const SMALL_BUTTON_HEIGHT: f32 = 32.0;
/// `.dotsButton { width: 1.75rem }`: the delete button.
const ICON_BUTTON: f32 = 28.0;
const ICON_SIZE: f32 = 16.0;
/// `.recorderBox { min-height: 3.5rem }`.
const RECORDER_MIN_HEIGHT: f32 = 56.0;

fn muted(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_primary_muted),
    }
}

/// A key cap (`.defaultChip`).
fn chip<'a, M: 'a>(cap: &str) -> Element<'a, M> {
    container(
        text(cap.to_owned())
            .size(SMALL_SIZE)
            .font(FONT_SANS_MEDIUM)
            .wrapping(text::Wrapping::None),
    )
    .center_y(CHIP_HEIGHT)
    .align_x(Center)
    .padding(Padding {
        left: CHIP_PADDING,
        right: CHIP_PADDING,
        ..Padding::ZERO
    })
    .width(Length::Shrink)
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_primary.into()),
            border: Border {
                color: colors.background_modifier_accent,
                width: 1.0,
                radius: 4.0.into(),
            },
            text_color: Some(colors.text_primary),
            shadow: Shadow::default(),
            ..container::Style::default()
        }
    })
    .into()
}

/// The caps of one combo or chord, 4 px apart (`.defaultChips`).
fn chips<'a, M: 'a>(caps: &[String]) -> Element<'a, M> {
    let mut chips = Row::new().spacing(4).align_y(Center);
    for cap in caps {
        chips = chips.push(chip(cap));
    }
    container(chips).width(Length::Shrink).into()
}

/// A bordered card (`.customRow`, `.defaultsSectionRows`).
fn card_style(
    background: fn(&Theme) -> iced::Color,
    radius: f32,
) -> impl Fn(&Theme) -> container::Style {
    move |theme: &Theme| container::Style {
        background: Some(background(theme).into()),
        border: Border {
            color: theme.colors().background_modifier_accent,
            width: 1.0,
            radius: radius.into(),
        },
        ..container::Style::default()
    }
}

/// A small button with a label (`Button small`).
fn small_button<'a>(label: &str, primary: bool, on_press: Message) -> Element<'a, Message> {
    let button = if primary {
        form_button::primary(label)
    } else {
        form_button::secondary(label)
    };
    button
        .width(Length::Shrink)
        .height(SMALL_BUTTON_HEIGHT)
        .padding([0, 12])
        .on_press(on_press)
        .into()
}

/// The page's search field, holding `query`.
pub fn search_field<'a, M: Clone + 'a>(
    query: &Query,
    on_search: impl Fn(Query) -> M + 'a,
) -> Element<'a, M> {
    super::search::page_field(SEARCH_PLACEHOLDER, &query.0, move |text| {
        on_search(Query::new(text))
    })
}

/// A list's line when the search finds nothing in it.
fn no_match<'a, M: 'a>(line: &'static str) -> Element<'a, M> {
    text(line).size(LABEL_SIZE).style(muted).into()
}

/// "Custom shortcuts": the header, "Disable built-ins", then a card per action.
pub fn view<'a>(model: &KeybindsModel) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    // `.customHeaderText { gap: 0.125rem }`
    let header = column![
        text(CUSTOM_TITLE)
            .size(TITLE_SIZE)
            .line_height(Pixels(TITLE_LINE_HEIGHT))
            .font(FONT_SANS_SEMIBOLD),
        text(CUSTOM_SUBTITLE)
            .size(SMALL_SIZE)
            .line_height(Pixels(SMALL_LINE_HEIGHT))
            .style(muted),
    ]
    .spacing(2);
    let builtins = super::switch(
        DISABLE_BUILTINS,
        model.builtins_disabled,
        Message::DisableBuiltins,
    );
    let mut rows = Column::new().spacing(spacing.s2).width(Fill);
    if model.rows.is_empty() {
        rows = rows.push(no_match(NO_CUSTOM_MATCH));
    }
    for keybind_row in &model.rows {
        rows = rows.push(action_row(keybind_row));
    }
    // `.customSection { gap: var(--spacing-3) }`
    column![header, builtins, rows]
        .spacing(spacing.s3)
        .width(Fill)
        .into()
}

/// An action's card: its label and buttons, its combos, the recorder while it is open for
/// it, the conflict.
fn action_row<'a>(keybind_row: &KeybindRow) -> Element<'a, Message> {
    let action = keybind_row.action;
    let mut head = row![
        text(keybind_row.label)
            .size(LABEL_SIZE)
            .font(FONT_SANS_MEDIUM)
            .width(Fill)
    ]
    .spacing(DARK.spacing.s2)
    .align_y(Center);
    if keybind_row.custom {
        head = head.push(small_button(RESET, false, Message::ResetDefaults(action)));
    }
    head = head.push(small_button(ADD, true, Message::Record(action)));

    let mut body = Column::new().spacing(8).width(Fill).push(head);
    if keybind_row.combos.is_empty() && !keybind_row.recording {
        body = body.push(
            text(NO_SHORTCUT)
                .size(SMALL_SIZE)
                .line_height(Pixels(SMALL_LINE_HEIGHT))
                .style(muted),
        );
    }
    for (index, combo) in keybind_row.combos.iter().enumerate() {
        body = body.push(combo_line(action, index, combo));
    }
    if keybind_row.recording {
        body = body.push(recording_box());
    }
    if let Some(hint) = &keybind_row.hint {
        body = body.push(super::system_shortcuts::hint_view(hint));
    }
    if let Some(note) = keybind_row.note {
        body = body.push(
            text(note)
                .size(SMALL_SIZE)
                .line_height(Pixels(SMALL_LINE_HEIGHT))
                .style(muted),
        );
    }
    if let Some(conflict) = &keybind_row.conflict {
        body = body.push(conflict_line(conflict));
    }
    // `.customRow { gap: 0.5rem; padding: 0.625rem 0.75rem }`
    container(body)
        .padding([10, 12])
        .width(Fill)
        .style(card_style(
            |theme| theme.colors().background_secondary,
            DARK.radii.md,
        ))
        .into()
}

/// A combo: its caps, its "Global shortcut" switch where shown, its delete button.
fn combo_line<'a>(action: ShortcutAction, index: usize, combo: &ComboView) -> Element<'a, Message> {
    let mut line = row![chips(&combo.caps), space().width(Fill)]
        .spacing(DARK.spacing.s3)
        .align_y(Center);
    if let Some(global) = combo.global {
        line = line.push(
            row![
                text(GLOBAL)
                    .size(SMALL_SIZE)
                    .line_height(Pixels(SMALL_LINE_HEIGHT))
                    .style(muted),
                toggler(global)
                    .size(16)
                    .on_toggle(move |on| Message::SetGlobal(action, index, on))
                    .style(palette::toggler::form),
            ]
            .spacing(8)
            .align_y(Center),
        );
    }
    let delete = button(
        container(
            svg(icons::svg(IconName::Trash))
                .width(ICON_SIZE)
                .height(ICON_SIZE)
                .style(palette::svg::icon_muted),
        )
        .center(Fill),
    )
    .width(ICON_BUTTON)
    .height(ICON_BUTTON)
    .padding(0)
    .on_press(Message::Clear(action, index))
    .style(palette::button::ghost);
    line.push(delete).into()
}

/// The recorder while it waits (`.popout` with `.recorderBoxRecording`): the title and hint,
/// the box in `--status-danger`, "Done".
fn recording_box<'a>() -> Element<'a, Message> {
    let header = column![
        text(RECORDER_TITLE).size(15).font(FONT_SANS_SEMIBOLD),
        text(RECORDER_HINT)
            .size(13)
            .line_height(Pixels(18.0))
            .style(muted),
    ]
    .spacing(4);
    let recorder_box = container(text(RECORDING).size(15).font(FONT_SANS_SEMIBOLD).style(
        |theme: &Theme| text::Style {
            color: Some(theme.colors().status_danger),
        },
    ))
    .center_x(Fill)
    .center_y(RECORDER_MIN_HEIGHT)
    .padding([12, 16])
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.control_button_danger_hover_bg.into()),
            border: Border {
                color: colors.status_danger,
                width: 2.0,
                radius: DARK.radii.lg.into(),
            },
            ..container::Style::default()
        }
    });
    let done = row![
        space().width(Fill),
        small_button(DONE, false, Message::CancelRecord)
    ];
    let content = container(column![header, recorder_box, done].spacing(12).width(Fill))
        .padding(14)
        .width(Fill)
        .style(card_style(|theme| theme.colors().background_textarea, 8.0));
    keybind_recorder::recorder(content, Message::Captured, Message::CancelRecord)
}

/// "Conflicts with {label}" (`.conflictWarning`): the warning icon and the text in
/// `--accent-warning`.
fn conflict_line<'a>(conflict: &str) -> Element<'a, Message> {
    row![
        svg(icons::svg(IconName::Warning))
            .width(14)
            .height(14)
            .style(|theme: &Theme, _status| svg::Style {
                color: Some(theme.colors().accent_warning),
            }),
        text(conflict.to_owned())
            .size(SMALL_SIZE)
            .line_height(Pixels(SMALL_LINE_HEIGHT))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().accent_warning),
            }),
    ]
    .spacing(4)
    .align_y(Center)
    .into()
}

/// "Default shortcuts": each section's title over its rows on one bordered card.
pub fn defaults_view<'a, M: 'a>(model: &DefaultsModel) -> Element<'a, M> {
    let spacing = DARK.spacing;
    let mut sections = Column::new().spacing(spacing.s4).width(Fill);
    if model.sections.is_empty() {
        sections = sections.push(no_match(NO_DEFAULT_MATCH));
    }
    for section in &model.sections {
        let mut rows = Column::new().width(Fill);
        for (index, default_row) in section.rows.iter().enumerate() {
            if index > 0 {
                rows = rows.push(super::border());
            }
            let mut chords = Row::new().spacing(spacing.s3).align_y(Center);
            for chord in &default_row.chords {
                chords = chords.push(chips(chord));
            }
            rows = rows.push(
                container(
                    row![
                        text(default_row.label)
                            .size(LABEL_SIZE)
                            .width(Fill),
                        chords
                    ]
                    .spacing(spacing.s3)
                    .align_y(Center),
                )
                // `.defaultRow { padding: var(--spacing-3); min-height: 2.75rem }`
                .padding([0.0, spacing.s3])
                .center_y(DEFAULT_ROW_MIN_HEIGHT)
                .width(Fill),
            );
        }
        let card = container(rows).width(Fill).style(card_style(
            |theme| theme.colors().background_textarea,
            DARK.radii.lg,
        ));
        sections = sections.push(
            column![
                text(section.title)
                    .size(LABEL_SIZE)
                    .font(FONT_SANS_SEMIBOLD),
                card
            ]
            .spacing(spacing.s2),
        );
    }
    sections.into()
}

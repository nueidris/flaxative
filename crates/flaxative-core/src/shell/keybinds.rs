//! Keybinds (Desktop shell spec §8.1, §8.2; plan Task 11): the actions a shortcut can
//! trigger, their bindings, the matcher that turns a back end's raw inputs into presses and
//! releases, and which holds are armed for the transmit mode.
//!
//! - [`ShortcutAction`] carries the original's ids, labels and defaults
//!   (`feat/input/state/InputKeybind.ts:679-728, 851-922`, the labels of
//!   `feat/input/state/input_keybind/shared.ts`).
//! - [`Keybinds`] holds what the user changed: per action, its combos; an action without an
//!   entry has its defaults, an empty list is unbound.
//! - [`Matcher`] is `D/GlobalShortcutMatcher.ts`: a combo without modifiers matches whatever
//!   modifiers are held, with modifiers all four must match; a printable key matches by the
//!   layout's key; release is keyed on the key that pressed; modifier-only combos (optionally
//!   both sides) are pressed when their modifiers are, released when one goes.
//! - [`armed`] is `HOLD_ACTIONS_FOR_PTT_MODE` / `HOLD_ACTIONS_FOR_VOICE_ACTIVITY_MODE` of
//!   `feat/app/keybindings/utils/RuntimeKeybinds.ts:29-36`.
//! - [`conflicts`] is `combosLooseEqual` (`feat/input/utils/KeybindComboUtils.ts`).
//!
//! The holds themselves are kept by `voice::transmit` ([`HoldSource`](crate::voice::HoldSource)).
//! [`VoiceSettings::ptt_key`](crate::voice::VoiceSettings::ptt_key) is the first push-to-talk
//! combo by name, kept in sync both ways ([`Keybinds::ptt_key`]).
//!
//! Keys are never logged (spec §12): the `Debug` of [`Keybinds`] and [`Matcher`] prints no
//! combo, and nothing here traces.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use super::ShellState;
use super::ports::{
    BackendStatus, KeyCombo, KeybindAction, Modifiers, SessionEvent, ShellAction, ShellEvent,
    ShortcutAction, ShortcutEvent, ShortcutInput,
};
use super::settings::{ShellSettingChange, StoredKeybinds};
use crate::App;
use crate::event::{CoreEvent, UserAction};
use crate::machine::MachineVoice;
use crate::overlay::OverlayAction;
use crate::persist::PersistResult;
use crate::voice::camera::CameraAction;
use crate::voice::settings::MAX_PTT_KEY_BYTES;
use crate::voice::{TransmitMode, VoiceSettingChange};

// ---------------------------------------------------------------------------------------
// Actions
// ---------------------------------------------------------------------------------------

/// Whether an action fires once per press or lasts while held (spec §8.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShortcutKind {
    Press,
    Hold,
}

impl ShortcutAction {
    /// The original's id: the settings key and the portal's shortcut id.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::ToggleMute => "voice_toggle_mute",
            Self::ToggleDeafen => "voice_toggle_deafen",
            Self::PushToTalk => "voice_push_to_talk",
            Self::PushToMute => "voice_push_to_mute",
            Self::ToggleVoiceActivity => "voice_toggle_vad",
            Self::Disconnect => "voice_disconnect",
            Self::AnswerCall => "voice_answer_call",
            Self::DeclineCall => "voice_decline_call",
            Self::ToggleSoundboard => "voice_toggle_soundboard",
            Self::ToggleCompactCallView => "voice_toggle_compact_call_view",
            Self::VoiceToggleCamera => "voice_toggle_camera",
            // New: the original has no overlay (Overlay spec §5.1).
            Self::ToggleOverlay => "overlay_toggle",
            // New: the original has no game activity (Game activity spec §10).
            Self::QuickShareGame => "stream_game",
        }
    }

    /// The action with this id; `None` for any other (a newer version's, or one this client
    /// does not offer).
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|action| action.id() == id)
    }

    /// The original's label (`feat/input/state/input_keybind/shared.ts`,
    /// `feat/voice/utils/VoiceMessageDescriptors.ts`).
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::ToggleMute => "Toggle mute",
            Self::ToggleDeafen => "Toggle deafen",
            Self::PushToTalk => "Push to talk",
            Self::PushToMute => "Push to mute",
            Self::ToggleVoiceActivity => "Toggle voice activity",
            Self::Disconnect => "Disconnect from voice",
            Self::AnswerCall => "Answer the incoming call",
            Self::DeclineCall => "Decline the incoming call",
            Self::ToggleSoundboard => "Toggle the soundboard",
            Self::ToggleCompactCallView => "Expand or collapse compact call view",
            Self::VoiceToggleCamera => "Toggle camera",
            Self::ToggleOverlay => "Toggle voice overlay",
            Self::QuickShareGame => "Stream the game I'm playing",
        }
    }

    /// Press or hold (`HOLD_ACTIONS` of `RuntimeKeybinds.ts`).
    #[must_use]
    pub const fn kind(self) -> ShortcutKind {
        match self {
            Self::PushToTalk | Self::PushToMute => ShortcutKind::Hold,
            _ => ShortcutKind::Press,
        }
    }

    /// Whether a combo of the action may work while the window is not focused
    /// (`allowGlobal`).
    #[must_use]
    pub const fn global_capable(self) -> bool {
        matches!(
            self,
            Self::ToggleMute
                | Self::ToggleDeafen
                | Self::PushToTalk
                | Self::PushToMute
                | Self::ToggleVoiceActivity
                | Self::Disconnect
                | Self::VoiceToggleCamera
                | Self::ToggleOverlay
                | Self::QuickShareGame
        )
    }

    /// The original's default combos, `ctrlOrMeta` being Ctrl (`InputKeybind.ts:679-728`);
    /// the actions whose default is `{key: ''}` have none.
    #[must_use]
    pub fn default_combos(self) -> Vec<KeyCombo> {
        let combo =
            |key: &str, code: Option<&str>, ctrl: bool, shift: bool, global: bool| KeyCombo {
                code: code.map(str::to_owned),
                key: key.to_owned(),
                ctrl,
                shift,
                global,
                ..KeyCombo::default()
            };
        match self {
            Self::ToggleMute => vec![combo("m", None, true, true, true)],
            Self::ToggleDeafen => vec![combo("d", None, true, true, true)],
            Self::PushToTalk
            | Self::PushToMute
            | Self::ToggleVoiceActivity
            | Self::Disconnect
            | Self::VoiceToggleCamera
            // No default key: on Wayland it opens the system dialog over the game (spec §19
            // Q11).
            | Self::QuickShareGame => Vec::new(),
            Self::AnswerCall => vec![combo("Enter", None, true, false, false)],
            Self::DeclineCall => vec![combo("Escape", None, false, false, false)],
            Self::ToggleSoundboard => vec![combo("b", None, true, true, false)],
            Self::ToggleCompactCallView => vec![combo("v", Some("KeyV"), true, true, false)],
            // Next to Ctrl+Shift+M and D, global (Overlay spec §18 Q9).
            Self::ToggleOverlay => vec![combo("o", None, true, true, true)],
        }
    }
}

// ---------------------------------------------------------------------------------------
// Bindings
// ---------------------------------------------------------------------------------------

/// What the user bound (spec §5.4 `[keybinds]`): per action, its combos in order. An action
/// without an entry has its [defaults](ShortcutAction::default_combos); an empty list is an
/// action the user unbound. Its `Debug` prints no combo.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Keybinds {
    pub custom: BTreeMap<ShortcutAction, Vec<KeyCombo>>,
    /// "Disable built-ins": an action without an entry has no combo. Follows
    /// [`ShellSettings::disable_builtin_keybinds`](super::ShellSettings::disable_builtin_keybinds).
    pub builtins_disabled: bool,
}

impl fmt::Debug for Keybinds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Keybinds(…)")
    }
}

impl Keybinds {
    /// The action's combos: the user's, else the defaults unless those are disabled.
    #[must_use]
    pub fn effective(&self, action: ShortcutAction) -> Vec<KeyCombo> {
        match self.custom.get(&action) {
            Some(combos) => combos.clone(),
            None if self.builtins_disabled => Vec::new(),
            None => action.default_combos(),
        }
    }

    /// The user's entries by the original's ids, for the `[keybinds]` table, in the order
    /// of [`ShortcutAction::ALL`].
    #[must_use]
    pub fn stored(&self) -> Vec<(&'static str, &[KeyCombo])> {
        ShortcutAction::ALL
            .into_iter()
            .filter_map(|action| {
                self.custom
                    .get(&action)
                    .map(|combos| (action.id(), combos.as_slice()))
            })
            .collect()
    }

    /// Takes in what the file holds, entry by entry: an id this version does not know is
    /// skipped, and so is a combo without a key, a code or a button; a later entry for an
    /// action replaces an earlier one.
    pub fn apply_stored<'a>(
        &mut self,
        entries: impl IntoIterator<Item = (&'a str, Vec<KeyCombo>)>,
    ) {
        for (id, combos) in entries {
            let Some(action) = ShortcutAction::from_id(id) else {
                continue;
            };
            let combos = combos
                .into_iter()
                .filter(has_trigger)
                .map(|combo| for_action(action, combo))
                .collect();
            self.custom.insert(action, combos);
        }
    }

    /// The push-to-talk key as [`VoiceSettings::ptt_key`](crate::voice::VoiceSettings::ptt_key)
    /// names it: the first push-to-talk combo's DOM code, `Mouse{n}` for a mouse button;
    /// `None` without a combo, or for one without a usable name.
    #[must_use]
    pub fn ptt_key(&self) -> Option<String> {
        self.effective(ShortcutAction::PushToTalk)
            .first()
            .and_then(ptt_name)
    }

    /// Makes `key` (a [`ptt_key`](Self::ptt_key) name) the first push-to-talk combo, global
    /// as the original's `setPrimaryCustomKeybindCombo`; `None` removes the first combo. The
    /// others stay.
    pub fn set_ptt_key(&mut self, key: Option<&str>) {
        let mut combos = self.effective(ShortcutAction::PushToTalk);
        match key.filter(|key| !key.is_empty()) {
            Some(key) => {
                let combo = combo_from_ptt_name(key);
                match combos.first_mut() {
                    Some(first) => *first = combo,
                    None => combos.push(combo),
                }
            }
            None if !combos.is_empty() => {
                combos.remove(0);
            }
            None => {}
        }
        self.custom.insert(ShortcutAction::PushToTalk, combos);
    }

    /// Adds a recorded combo to the action's list, unless the list has it already
    /// (`combosLooseEqual`) or it has nothing to trigger on. A combo of an action that cannot
    /// be global is not global.
    fn add(&mut self, action: ShortcutAction, combo: KeyCombo) {
        if !has_trigger(&combo) {
            return;
        }
        let combo = for_action(action, combo);
        let mut combos = self.effective(action);
        if combos
            .iter()
            .any(|existing| loosely_equal(existing, &combo))
        {
            return;
        }
        combos.push(combo);
        self.custom.insert(action, combos);
    }

    /// Removes the action's combo at `index`; nothing for an index past the end.
    fn clear(&mut self, action: ShortcutAction, index: usize) {
        let mut combos = self.effective(action);
        if index < combos.len() {
            combos.remove(index);
            self.custom.insert(action, combos);
        }
    }

    /// The "Global shortcut" switch of the action's combo at `index`; nothing for an action
    /// that cannot be global or an index past the end.
    fn set_global(&mut self, action: ShortcutAction, index: usize, global: bool) {
        if !action.global_capable() {
            return;
        }
        let mut combos = self.effective(action);
        if let Some(combo) = combos.get_mut(index)
            && combo.global != global
        {
            combo.global = global;
            self.custom.insert(action, combos);
        }
    }
}

/// A combo as the action may have it: not global unless the action can be.
fn for_action(action: ShortcutAction, mut combo: KeyCombo) -> KeyCombo {
    combo.global &= action.global_capable();
    combo
}

/// Whether the combo has something to trigger on (`keyComboHasTriggerInput`).
fn has_trigger(combo: &KeyCombo) -> bool {
    !combo.key.is_empty()
        || combo.code.as_deref().is_some_and(|code| !code.is_empty())
        || combo.mouse_button.is_some()
}

/// `combosLooseEqual` (`feat/input/utils/KeybindComboUtils.ts`): everything but the global
/// switch.
fn loosely_equal(a: &KeyCombo, b: &KeyCombo) -> bool {
    a.key == b.key
        && a.code.as_deref().unwrap_or("") == b.code.as_deref().unwrap_or("")
        && a.ctrl == b.ctrl
        && a.alt == b.alt
        && a.shift == b.shift
        && a.meta == b.meta
        && a.modifier_only == b.modifier_only
        && a.both_sides == b.both_sides
        && a.mouse_button == b.mouse_button
}

/// The name [`Keybinds::ptt_key`] gives a combo.
fn ptt_name(combo: &KeyCombo) -> Option<String> {
    let name = match combo.mouse_button {
        Some(button) => format!("Mouse{button}"),
        None => combo
            .code
            .clone()
            .filter(|code| !code.is_empty())
            .or_else(|| us_layout_key_to_dom_code(&combo.key))?,
    };
    (!name.is_empty() && name.len() <= MAX_PTT_KEY_BYTES).then_some(name)
}

/// The combo a [`Keybinds::ptt_key`] name stands for.
fn combo_from_ptt_name(name: &str) -> KeyCombo {
    if let Some(button) = name
        .strip_prefix("Mouse")
        .and_then(|button| button.parse::<u8>().ok())
    {
        return KeyCombo {
            mouse_button: Some(button),
            global: true,
            ..KeyCombo::default()
        };
    }
    KeyCombo {
        code: Some(name.to_owned()),
        key: name.to_owned(),
        global: true,
        ..KeyCombo::default()
    }
}

/// Pairs of actions with a combo in common (`combosLooseEqual`), each pair once, in the
/// order of [`ShortcutAction::ALL`].
#[must_use]
pub fn conflicts(keybinds: &Keybinds) -> Vec<(ShortcutAction, ShortcutAction)> {
    let combos: Vec<(ShortcutAction, Vec<KeyCombo>)> = ShortcutAction::ALL
        .into_iter()
        .map(|action| (action, keybinds.effective(action)))
        .collect();
    let mut found = Vec::new();
    for (index, (first, first_combos)) in combos.iter().enumerate() {
        for (second, second_combos) in &combos[index + 1..] {
            let clash = first_combos
                .iter()
                .filter(|combo| has_trigger(combo))
                .any(|a| second_combos.iter().any(|b| loosely_equal(a, b)));
            if clash {
                found.push((*first, *second));
            }
        }
    }
    found
}

/// The actions whose shortcuts are live: every press action, and the holds of the transmit
/// mode (push-to-talk in push-to-talk mode, push-to-mute in voice activity;
/// `RuntimeKeybinds.ts:29-36`).
#[must_use]
pub fn armed(app: &App) -> BTreeSet<ShortcutAction> {
    armed_for(&app.machine.voice)
}

fn armed_for(voice: &MachineVoice) -> BTreeSet<ShortcutAction> {
    let hold = match voice.settings.transmit_mode {
        TransmitMode::PushToTalk => ShortcutAction::PushToTalk,
        TransmitMode::VoiceActivity => ShortcutAction::PushToMute,
    };
    ShortcutAction::ALL
        .into_iter()
        .filter(|action| action.kind() == ShortcutKind::Press || *action == hold)
        .collect()
}

/// The global combos of the armed, global-capable actions: what the matcher matches.
fn global_bindings(
    keybinds: &Keybinds,
    armed: &BTreeSet<ShortcutAction>,
) -> Vec<(ShortcutAction, KeyCombo)> {
    armed
        .iter()
        .filter(|action| action.global_capable())
        .flat_map(|action| {
            keybinds
                .effective(*action)
                .into_iter()
                .filter(|combo| combo.global)
                .map(|combo| (*action, combo))
        })
        .collect()
}

// ---------------------------------------------------------------------------------------
// Key names (`D/GlobalShortcutKeys.ts`, `IPC/GlobalShortcutKeyNames.ts`)
// ---------------------------------------------------------------------------------------

/// A modifier, in the original's `MODIFIER_ORDER`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum ModifierKind {
    Ctrl,
    Alt,
    Shift,
    Meta,
}

const MODIFIER_ORDER: [ModifierKind; 4] = [
    ModifierKind::Ctrl,
    ModifierKind::Alt,
    ModifierKind::Shift,
    ModifierKind::Meta,
];

impl ModifierKind {
    /// `MODIFIER_KEY_CODES`: the left and right keys.
    const fn codes(self) -> [&'static str; 2] {
        match self {
            Self::Ctrl => ["ControlLeft", "ControlRight"],
            Self::Alt => ["AltLeft", "AltRight"],
            Self::Shift => ["ShiftLeft", "ShiftRight"],
            Self::Meta => ["MetaLeft", "MetaRight"],
        }
    }

    const fn flag(self, modifiers: Modifiers) -> bool {
        match self {
            Self::Ctrl => modifiers.ctrl,
            Self::Alt => modifiers.alt,
            Self::Shift => modifiers.shift,
            Self::Meta => modifiers.meta,
        }
    }
}

/// The modifier key with this code, as the table's own string (`modifierKindForCode`).
fn modifier_code(code: &str) -> Option<(ModifierKind, &'static str)> {
    MODIFIER_ORDER.into_iter().find_map(|kind| {
        kind.codes()
            .into_iter()
            .find(|known| *known == code)
            .map(|known| (kind, known))
    })
}

/// `PUNCTUATION_KEY_CODES`.
fn punctuation_code(key: char) -> Option<&'static str> {
    Some(match key {
        ' ' => "Space",
        '-' | '_' => "Minus",
        '=' | '+' => "Equal",
        ',' | '<' => "Comma",
        '.' | '>' => "Period",
        ';' | ':' => "Semicolon",
        '\'' | '"' => "Quote",
        '/' | '?' => "Slash",
        '\\' | '|' => "Backslash",
        '[' | '{' => "BracketLeft",
        ']' | '}' => "BracketRight",
        '`' | '~' => "Backquote",
        _ => return None,
    })
}

/// `NAMED_KEY_CODES`.
fn named_key_code(name: &str) -> Option<&'static str> {
    Some(match name {
        "Spacebar" => "Space",
        "Esc" => "Escape",
        "Return" => "Enter",
        "Break" => "Pause",
        "Clear" => "NumLock",
        "Apps" => "ContextMenu",
        "Up" => "ArrowUp",
        "Down" => "ArrowDown",
        "Left" => "ArrowLeft",
        "Right" => "ArrowRight",
        "Del" => "Delete",
        "LaunchMediaPlayer" => "MediaSelect",
        _ => return None,
    })
}

/// The single character of `text`, if it is one.
fn single_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let first = chars.next()?;
    chars.next().is_none().then_some(first)
}

/// `SINGLE_CHARACTER_KEY`: one of `A`–`Z`, `0`–`9`.
fn is_single_character_key(text: &str) -> bool {
    single_char(text).is_some_and(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// `hookKeyNameToDomCode`. The original also accepts any DOM code of its key tables; core
/// has no tables (they are `flaxative-platform`'s), so a name shaped like a DOM code (a capital
/// letter, then letters and digits) stands for one.
fn hook_key_name_to_dom_code(name: &str) -> Option<String> {
    if let Some(c) = single_char(name) {
        if c.is_ascii_uppercase() {
            return Some(format!("Key{c}"));
        }
        if c.is_ascii_digit() {
            return Some(format!("Digit{c}"));
        }
        return None;
    }
    if let Some(code) = named_key_code(name) {
        return Some(code.to_owned());
    }
    let shaped = name.starts_with(|c: char| c.is_ascii_uppercase())
        && name.chars().all(|c| c.is_ascii_alphanumeric())
        && !matches!(name, "Unidentified" | "Dead" | "Process");
    shaped.then(|| name.to_owned())
}

/// `usLayoutKeyToDomCode`.
fn us_layout_key_to_dom_code(key: &str) -> Option<String> {
    if let Some(c) = single_char(key) {
        if let Some(code) = punctuation_code(c) {
            return Some(code.to_owned());
        }
        let upper = c.to_ascii_uppercase();
        if upper.is_ascii_uppercase() {
            return Some(format!("Key{upper}"));
        }
        if upper.is_ascii_digit() {
            return Some(format!("Digit{upper}"));
        }
        return None;
    }
    hook_key_name_to_dom_code(key)
}

/// `isPrintableShortcutKey` and `shouldPreferLayoutKey`: a printable key, not on the numpad.
fn prefers_layout_key(combo: &KeyCombo) -> bool {
    let printable = single_char(&combo.key).is_some()
        && !matches!(combo.key.as_str(), "Dead" | "Unidentified" | "Process");
    printable
        && !combo
            .code
            .as_deref()
            .is_some_and(|code| code.starts_with("Numpad"))
}

/// `hookKeyNameForLayoutKey`.
fn hook_key_name_for_layout_key(key: &str) -> Option<String> {
    let c = single_char(key)?;
    if let Some(code) = punctuation_code(c) {
        return Some(code.to_owned());
    }
    let upper = c.to_uppercase().collect::<String>();
    is_single_character_key(&upper).then_some(upper)
}

/// The layout's key of an input, as the hook names it: a single letter upper-cased.
fn input_layout_key(input: &ShortcutInput) -> Option<String> {
    let key = input.layout_key.as_deref()?;
    Some(match single_char(key) {
        Some(c) => c.to_uppercase().collect(),
        None => key.to_owned(),
    })
}

// ---------------------------------------------------------------------------------------
// Matcher
// ---------------------------------------------------------------------------------------

/// What a combo fires on (`ShortcutTrigger`).
#[derive(Clone, PartialEq, Eq)]
enum Trigger {
    Key {
        layout_key: Option<String>,
        code: Option<String>,
    },
    Mouse(u8),
    ModifierOnly {
        kinds: Vec<ModifierKind>,
        both_sides: bool,
    },
}

/// One bound combo (`ShortcutBinding`).
#[derive(Clone, PartialEq, Eq)]
struct Binding {
    action: ShortcutAction,
    trigger: Trigger,
    modifiers: Modifiers,
}

impl Binding {
    /// `bindingFromCombo`; `None` for a combo nothing can trigger.
    fn from_combo(action: ShortcutAction, combo: &KeyCombo) -> Option<Self> {
        let modifiers = Modifiers {
            ctrl: combo.ctrl,
            alt: combo.alt,
            shift: combo.shift,
            meta: combo.meta,
        };
        if let Some(button) = combo.mouse_button {
            return Some(Self {
                action,
                trigger: Trigger::Mouse(button),
                modifiers,
            });
        }
        let code = combo
            .code
            .clone()
            .filter(|code| !code.is_empty())
            .or_else(|| us_layout_key_to_dom_code(&combo.key));
        if combo.modifier_only {
            let code_kind = code
                .as_deref()
                .and_then(modifier_code)
                .map(|(kind, _)| kind);
            let kinds: Vec<ModifierKind> = MODIFIER_ORDER
                .into_iter()
                .filter(|kind| kind.flag(modifiers) || Some(*kind) == code_kind)
                .collect();
            if kinds.is_empty() {
                return None;
            }
            let both_sides = combo.both_sides && kinds.len() == 1;
            return Some(Self {
                action,
                trigger: Trigger::ModifierOnly { kinds, both_sides },
                modifiers,
            });
        }
        let layout_key = prefers_layout_key(combo)
            .then(|| hook_key_name_for_layout_key(&combo.key))
            .flatten()
            .filter(|name| is_single_character_key(name));
        if layout_key.is_none() && code.is_none() {
            return None;
        }
        Some(Self {
            action,
            trigger: Trigger::Key { layout_key, code },
            modifiers,
        })
    }
}

/// How a binding was pressed, which says what releases it (`PressRecord`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PressRecord {
    /// The back end's own code of the key that pressed it.
    Key(u32),
    Mouse(u8),
    ModifierOnly,
}

/// `modifiersMatch`: no modifiers match any; otherwise all four must be as held.
fn modifiers_match(expected: Modifiers, held: Modifiers) -> bool {
    expected == Modifiers::default() || expected == held
}

/// `keyTriggerMatches`.
fn key_trigger_matches(
    layout_key: Option<&str>,
    code: Option<&str>,
    input: &ShortcutInput,
) -> bool {
    if let (Some(trigger_key), Some(input_key)) = (layout_key, input_layout_key(input)) {
        if is_single_character_key(&input_key) {
            return input_key == trigger_key;
        }
        if is_single_character_key(trigger_key) && hook_key_name_to_dom_code(&input_key).is_some() {
            return false;
        }
    }
    code.is_some() && input.code.as_deref() == code
}

/// The global shortcut matcher (`D/GlobalShortcutMatcher.ts`): raw inputs in, presses and
/// releases of actions out. Two combos of one action press it once and release it when the
/// last lets go. Its `Debug` prints no key.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Matcher {
    /// The bindings as given, to tell a new set from the same.
    given: Vec<(ShortcutAction, KeyCombo)>,
    /// The bindings; a binding's index is its source.
    bindings: Vec<Binding>,
    pressed: BTreeMap<usize, PressRecord>,
    /// The modifier keys held, as the table's own strings.
    held_modifiers: BTreeSet<&'static str>,
    /// Releases only (`ShortcutPressPolicy.RELEASE_ONLY`): the recorder is open.
    paused: bool,
}

impl fmt::Debug for Matcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Matcher")
            .field("bindings", &self.bindings.len())
            .field("held", &self.held_actions())
            .field("paused", &self.paused)
            .finish_non_exhaustive()
    }
}

impl Matcher {
    /// Whether the action is held by any of its combos.
    #[must_use]
    pub fn is_held(&self, action: ShortcutAction) -> bool {
        self.held_actions().contains(&action)
    }

    /// Releases only while paused (the recorder is open).
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    /// Takes a new set of bindings (`setBindings`): a binding held whose combo changed or went
    /// away is released.
    pub fn set_bindings(&mut self, bindings: &[(ShortcutAction, KeyCombo)]) -> Vec<ShortcutEvent> {
        if self.given == bindings {
            return Vec::new();
        }
        let before = self.held_actions();
        let next: Vec<Binding> = bindings
            .iter()
            .filter_map(|(action, combo)| Binding::from_combo(*action, combo))
            .collect();
        let mut released = Vec::new();
        let pressed: Vec<usize> = self.pressed.keys().copied().collect();
        for source in pressed {
            if next.get(source) != self.bindings.get(source) {
                self.pressed.remove(&source);
                released.push(source);
            }
        }
        let releases: Vec<ShortcutAction> = released
            .into_iter()
            .filter_map(|source| self.bindings.get(source).map(|binding| binding.action))
            .collect();
        self.bindings = next;
        self.given = bindings.to_vec();
        self.changes(&before, &releases, &[])
    }

    /// One raw input (`handleKey` / `handleMouse`).
    pub fn feed(&mut self, input: &ShortcutInput) -> Vec<ShortcutEvent> {
        let before = self.held_actions();
        let (releases, presses) = match input.mouse_button {
            Some(button) => self.handle_mouse(button, input),
            None => self.handle_key(input),
        };
        self.changes(&before, &releases, &presses)
    }

    /// Releases everything held and forgets the modifiers (`releaseAll`).
    pub fn reset(&mut self) -> Vec<ShortcutEvent> {
        let held = self.held_actions();
        self.pressed.clear();
        self.held_modifiers.clear();
        held.into_iter()
            .map(|action| ShortcutEvent {
                action,
                pressed: false,
            })
            .collect()
    }

    fn held_actions(&self) -> BTreeSet<ShortcutAction> {
        self.pressed
            .keys()
            .filter_map(|source| self.bindings.get(*source).map(|binding| binding.action))
            .collect()
    }

    /// The actions' transitions, from the bindings' own: an action is pressed when its first
    /// combo is, released when its last one is.
    fn changes(
        &self,
        before: &BTreeSet<ShortcutAction>,
        releases: &[ShortcutAction],
        presses: &[ShortcutAction],
    ) -> Vec<ShortcutEvent> {
        let after = self.held_actions();
        let mut events: Vec<ShortcutEvent> = Vec::new();
        let mut push = |action: ShortcutAction, pressed: bool| {
            let event = ShortcutEvent { action, pressed };
            if !events.contains(&event) {
                events.push(event);
            }
        };
        for action in releases {
            if before.contains(action) && !after.contains(action) {
                push(*action, false);
            }
        }
        for action in presses {
            if !before.contains(action) && after.contains(action) {
                push(*action, true);
            }
        }
        events
    }

    /// `handleKey`: the released and the pressed bindings' actions.
    fn handle_key(&mut self, input: &ShortcutInput) -> (Vec<ShortcutAction>, Vec<ShortcutAction>) {
        let identity = input.layout_key.as_deref().or(input.code.as_deref());
        let held_code = identity.and_then(modifier_code).map(|(_, code)| code);
        self.reconcile_modifiers(input, if input.pressed { held_code } else { None });
        if !input.pressed {
            if let Some(code) = held_code {
                self.held_modifiers.remove(code);
            }
            let mut releases =
                self.release_where(|record| record == PressRecord::Key(input.raw_code));
            releases.extend(self.release_unsatisfied_modifier_only());
            return (releases, Vec::new());
        }
        let releases = self.release_unsatisfied_modifier_only();
        let satisfied_before = self.satisfied_modifier_only();
        if let Some(code) = held_code {
            self.held_modifiers.insert(code);
        }
        if self.paused {
            return (releases, Vec::new());
        }
        let mut presses = Vec::new();
        for (source, binding) in self.bindings.iter().enumerate() {
            if self.pressed.contains_key(&source) {
                continue;
            }
            let record = match &binding.trigger {
                Trigger::ModifierOnly { kinds, both_sides } => {
                    if satisfied_before.contains(&source)
                        || !self.modifier_only_satisfied(kinds, *both_sides)
                    {
                        continue;
                    }
                    PressRecord::ModifierOnly
                }
                Trigger::Key { layout_key, code } => {
                    if !key_trigger_matches(layout_key.as_deref(), code.as_deref(), input)
                        || !modifiers_match(binding.modifiers, input.modifiers)
                    {
                        continue;
                    }
                    PressRecord::Key(input.raw_code)
                }
                Trigger::Mouse(_) => continue,
            };
            presses.push((source, record, binding.action));
        }
        let actions = presses
            .into_iter()
            .map(|(source, record, action)| {
                self.pressed.insert(source, record);
                action
            })
            .collect();
        (releases, actions)
    }

    /// `handleMouse`.
    fn handle_mouse(
        &mut self,
        button: u8,
        input: &ShortcutInput,
    ) -> (Vec<ShortcutAction>, Vec<ShortcutAction>) {
        self.reconcile_modifiers(input, None);
        let mut releases = self.release_unsatisfied_modifier_only();
        if !input.pressed {
            releases.extend(self.release_where(|record| record == PressRecord::Mouse(button)));
            return (releases, Vec::new());
        }
        if self.paused {
            return (releases, Vec::new());
        }
        let matching: Vec<(usize, ShortcutAction)> = self
            .bindings
            .iter()
            .enumerate()
            .filter(|(source, binding)| {
                binding.trigger == Trigger::Mouse(button)
                    && !self.pressed.contains_key(source)
                    && modifiers_match(binding.modifiers, input.modifiers)
            })
            .map(|(source, binding)| (source, binding.action))
            .collect();
        let presses = matching
            .into_iter()
            .map(|(source, action)| {
                self.pressed.insert(source, PressRecord::Mouse(button));
                action
            })
            .collect();
        (releases, presses)
    }

    /// Releases the bindings pressed in a way `released` says; their actions.
    fn release_where(&mut self, released: impl Fn(PressRecord) -> bool) -> Vec<ShortcutAction> {
        let sources: Vec<usize> = self
            .pressed
            .iter()
            .filter(|(_, record)| released(**record))
            .map(|(source, _)| *source)
            .collect();
        sources
            .into_iter()
            .filter_map(|source| {
                self.pressed.remove(&source);
                self.bindings.get(source).map(|binding| binding.action)
            })
            .collect()
    }

    /// `reconcileModifierFlags`: a modifier the input's flags say is up is not held, unless
    /// it is the key being pressed or one the flags do not show.
    fn reconcile_modifiers(&mut self, input: &ShortcutInput, pressing: Option<&'static str>) {
        for kind in MODIFIER_ORDER {
            if kind.flag(input.modifiers) {
                continue;
            }
            for code in kind.codes() {
                if Some(code) != pressing
                    && !input.unflagged_modifiers.iter().any(|held| held == code)
                {
                    self.held_modifiers.remove(code);
                }
            }
        }
    }

    /// `releaseUnsatisfiedModifierOnly`.
    fn release_unsatisfied_modifier_only(&mut self) -> Vec<ShortcutAction> {
        let unsatisfied: Vec<usize> = self
            .pressed
            .iter()
            .filter(|(_, record)| **record == PressRecord::ModifierOnly)
            .map(|(source, _)| *source)
            .filter(
                |source| match self.bindings.get(*source).map(|binding| &binding.trigger) {
                    Some(Trigger::ModifierOnly { kinds, both_sides }) => {
                        !self.modifier_only_satisfied(kinds, *both_sides)
                    }
                    _ => true,
                },
            )
            .collect();
        unsatisfied
            .into_iter()
            .filter_map(|source| {
                self.pressed.remove(&source);
                self.bindings.get(source).map(|binding| binding.action)
            })
            .collect()
    }

    /// `satisfiedModifierOnlyBindings`: the sources.
    fn satisfied_modifier_only(&self) -> BTreeSet<usize> {
        self.bindings
            .iter()
            .enumerate()
            .filter(|(_, binding)| match &binding.trigger {
                Trigger::ModifierOnly { kinds, both_sides } => {
                    self.modifier_only_satisfied(kinds, *both_sides)
                }
                _ => false,
            })
            .map(|(source, _)| source)
            .collect()
    }

    /// `isModifierOnlySatisfied`.
    fn modifier_only_satisfied(&self, kinds: &[ModifierKind], both_sides: bool) -> bool {
        kinds.iter().all(|kind| {
            let [left, right] = kind.codes();
            let left = self.held_modifiers.contains(left);
            let right = self.held_modifiers.contains(right);
            if both_sides {
                left && right
            } else {
                left || right
            }
        })
    }
}

// ---------------------------------------------------------------------------------------
// Reducer
// ---------------------------------------------------------------------------------------

/// Follows the keybind events: the recorder and the edits of Settings → Keybinds, the push-to-
/// talk key both ways, the back ends' raw inputs through the matcher, the press actions, and
/// the releases on lock, suspend and a back end stopping. Runs after the voice reducers (so
/// it reads the transmit mode and the key this event left); returns the events it leads to:
/// the matched [`ShortcutEvent`]s (which `voice::transmit` takes for the holds) and the
/// actions the presses stand for.
pub(crate) fn reduce(
    shell: &mut ShellState,
    voice: &MachineVoice,
    event: &CoreEvent,
) -> Vec<CoreEvent> {
    let mut follow_ups = Vec::new();
    let shortcut = |event: ShortcutEvent| CoreEvent::Shell(ShellEvent::Shortcut(event));
    match event {
        // The `[keybinds]` table becomes the bindings (#925), before anything registers
        // them: the matcher below and the system-wide back end (`system_shortcuts`, after
        // this reducer) take them on this same event. Then the key setting is reconciled.
        CoreEvent::Persisted(PersistResult::Loaded { settings, .. }) => {
            shell.keybinds = Keybinds {
                builtins_disabled: settings.shell.disable_builtin_keybinds,
                ..Keybinds::default()
            };
            shell.keybinds.apply_stored(
                settings
                    .keybinds
                    .stored()
                    .into_iter()
                    .map(|(id, combos)| (id, combos.to_vec())),
            );
            follow_ptt_key(shell, voice);
        }
        CoreEvent::User(UserAction::SetVoiceSetting(VoiceSettingChange::PttKey(_))) => {
            follow_ptt_key(shell, voice);
        }
        CoreEvent::User(UserAction::Shell(ShellAction::SetSetting(
            ShellSettingChange::DisableBuiltinKeybinds(on),
        ))) => shell.keybinds.builtins_disabled = *on,
        CoreEvent::User(UserAction::Shell(ShellAction::Keybind(action))) => {
            edit(shell, action);
            let key = shell.keybinds.ptt_key();
            if key != voice.settings.ptt_key {
                follow_ups.push(CoreEvent::User(UserAction::SetVoiceSetting(
                    VoiceSettingChange::PttKey(key),
                )));
            }
        }
        CoreEvent::Shell(ShellEvent::ShortcutInput(input)) => {
            follow_ups.extend(shell.matcher.feed(input).into_iter().map(shortcut));
        }
        CoreEvent::Shell(ShellEvent::Shortcut(ShortcutEvent {
            action,
            pressed: true,
        })) => follow_ups.extend(press_action(*action, voice)),
        CoreEvent::Shell(
            ShellEvent::Session(SessionEvent::Locked | SessionEvent::Suspending)
            | ShellEvent::Backend(BackendStatus::Stopped | BackendStatus::Failed { .. }),
        ) => {
            follow_ups.extend(shell.matcher.reset().into_iter().map(shortcut));
        }
        _ => {}
    }
    // The matcher matches the global combos of what is armed now.
    let bindings = global_bindings(&shell.keybinds, &armed_for(voice));
    follow_ups.extend(
        shell
            .matcher
            .set_bindings(&bindings)
            .into_iter()
            .map(shortcut),
    );
    shell.matcher.set_paused(shell.recording.is_some());
    follow_ups
}

/// The key setting is the first push-to-talk combo: an older file's key, or one set on the
/// Voice & video page, becomes it.
fn follow_ptt_key(shell: &mut ShellState, voice: &MachineVoice) {
    if shell.keybinds.ptt_key() != voice.settings.ptt_key {
        shell
            .keybinds
            .set_ptt_key(voice.settings.ptt_key.as_deref());
    }
}

/// Writes the bindings into the `[keybinds]` table (#925): an action the user changed gets
/// its entry, one at its defaults loses it, and ids this version does not know stay as they
/// are, so that a newer version's bindings survive this one's save.
pub(crate) fn store(keybinds: &Keybinds, stored: &mut StoredKeybinds) {
    for action in ShortcutAction::ALL {
        match keybinds.custom.get(&action) {
            Some(combos) if stored.get(action.id()) == Some(combos.as_slice()) => {}
            Some(combos) => stored.set(action.id(), combos.clone()),
            None => stored.remove(action.id()),
        }
    }
}

/// Settings → Keybinds.
fn edit(shell: &mut ShellState, action: &KeybindAction) {
    match action {
        KeybindAction::Record(action) => shell.recording = Some(*action),
        KeybindAction::CancelRecord => shell.recording = None,
        KeybindAction::Captured(combo) => {
            if let Some(action) = shell.recording.take() {
                shell.keybinds.add(action, combo.clone());
            }
        }
        KeybindAction::Clear(action, index) => shell.keybinds.clear(*action, *index),
        KeybindAction::SetGlobal(action, index, global) => {
            shell.keybinds.set_global(*action, *index, *global);
        }
        KeybindAction::ResetDefaults(action) => {
            shell.keybinds.custom.remove(action);
        }
    }
}

/// What a press of an action does: the existing action it stands for. The holds are
/// `voice::transmit`'s; the in-window actions are the window's.
fn press_action(action: ShortcutAction, voice: &MachineVoice) -> Option<CoreEvent> {
    let user = match action {
        ShortcutAction::ToggleMute => UserAction::ToggleSelfMute,
        ShortcutAction::ToggleDeafen => UserAction::ToggleSelfDeaf,
        ShortcutAction::Disconnect => UserAction::LeaveVoice,
        ShortcutAction::ToggleVoiceActivity => {
            let mode = match voice.settings.transmit_mode {
                TransmitMode::PushToTalk => TransmitMode::VoiceActivity,
                TransmitMode::VoiceActivity => TransmitMode::PushToTalk,
            };
            UserAction::SetVoiceSetting(VoiceSettingChange::TransmitMode(mode))
        }
        // On → off; off → on without the preview, as the original's keybind
        // (`MediaEngineFacade.ts` `toggleCameraFromKeybind`); the camera's reducer ignores it
        // while not connected or when the camera cannot be turned on (Camera spec §12).
        ShortcutAction::VoiceToggleCamera => UserAction::Camera(CameraAction::Toggle),
        // Does nothing while the overlay is disabled (`overlay::reduce`).
        ShortcutAction::ToggleOverlay => UserAction::Overlay(OverlayAction::ToggleHidden),
        // The stream button's action (Game activity spec §10).
        ShortcutAction::QuickShareGame => UserAction::QuickShareGame,
        ShortcutAction::PushToTalk
        | ShortcutAction::PushToMute
        | ShortcutAction::AnswerCall
        | ShortcutAction::DeclineCall
        | ShortcutAction::ToggleSoundboard
        | ShortcutAction::ToggleCompactCallView => return None,
    };
    Some(CoreEvent::User(user))
}

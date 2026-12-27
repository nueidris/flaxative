//! The desktop shell's machine-local settings (Desktop shell spec §5.1, §5.4): the `[shell]`
//! table of `settings.toml`.
//!
//! The defaults are the original's (`DC/DesktopConfig.ts:110-128`,
//! `getDefaultDesktopWindowBehaviorSettings`), except "Launch at login", which is off until
//! the user turns it on (spec §18 Q5). The original's rule that without the tray icon the
//! three tray behaviours are off (`DC/DesktopConfig.ts:424-428`) is [`ShellSettings::normalize`],
//! applied on load and after every change.

use std::collections::BTreeMap;
use std::fmt;

use super::ports::KeyCombo;
use crate::voice::StoredValue;

/// How global shortcuts are read (`--input-hook` and its stored default, spec §5.3, §8.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum InputHookMode {
    /// The back end chosen for the session (spec §8.3).
    #[default]
    Auto,
    /// No back end: shortcuts work while the window is focused.
    Off,
    /// Direct input device access (Linux).
    Evdev,
    /// The platform's own hook (Windows hook, XRecord) even where the portal would be used.
    Native,
}

impl InputHookMode {
    /// Every value, in the order of the command-line option's help.
    pub const ALL: [Self; 4] = [Self::Auto, Self::Off, Self::Evdev, Self::Native];

    /// The name of the value, in the settings file and on the command line.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Off => "off",
            Self::Evdev => "evdev",
            Self::Native => "native",
        }
    }

    /// The value with this name; `None` for anything else.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|value| value.as_str() == text)
    }
}

/// Whether the user agreed to bind shortcuts through the Wayland portal (spec §8.3,
/// `D/LinuxGlobalShortcutsPortal.ts`: `unset | granted | declined`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PortalConsent {
    /// Never asked: nothing is bound until the user presses "Set up".
    #[default]
    Unset,
    Granted,
    Declined,
}

impl PortalConsent {
    /// Every value, in the original's order.
    pub const ALL: [Self; 3] = [Self::Unset, Self::Granted, Self::Declined];

    /// The original's name of the value, which is also how it is stored.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unset => "unset",
            Self::Granted => "granted",
            Self::Declined => "declined",
        }
    }

    /// The value with this name; `None` for anything else.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|value| value.as_str() == text)
    }
}

/// The desktop shell's settings (spec §5.1). [`Default`] is the original's defaults but
/// autostart and the coloured tray icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "the original's switches, one field each, as the settings file stores them"
)]
pub struct ShellSettings {
    /// "Show tray icon".
    pub show_tray_icon: bool,
    /// "Use colored tray icon". On by default, unlike the original (#1538). Stored as
    /// `tray_icon_colored`; the old `colored_tray_icon` is not read.
    pub colored_tray_icon: bool,
    /// "Use dark taskbar badge" (Windows).
    pub dark_taskbar_badge: bool,
    /// "Minimize to tray".
    pub minimize_to_tray: bool,
    /// "Close to tray".
    pub close_to_tray: bool,
    /// "Start minimized" (with autostart only).
    pub start_minimized: bool,
    /// "Remember size & position".
    pub remember_window_state: bool,
    /// "Launch Flaxative at login". Off by default, unlike the original (spec §18 Q5).
    pub autostart: bool,
    /// "Enable unread message badge".
    pub unread_badge: bool,
    /// How global shortcuts are read.
    pub input_hook: InputHookMode,
    /// "Use direct input device access" (Linux).
    pub direct_input: bool,
    /// The user's answer to the portal's "Set up".
    pub portal_consent: PortalConsent,
    /// "Let companion apps control your voice" (new, spec §11). Off by default.
    pub status_api_control: bool,
    /// "Disable built-ins" of Settings → Keybinds: only the user's own shortcuts work.
    pub disable_builtin_keybinds: bool,
}

impl Default for ShellSettings {
    fn default() -> Self {
        Self {
            show_tray_icon: true,
            colored_tray_icon: true,
            dark_taskbar_badge: false,
            minimize_to_tray: false,
            close_to_tray: true,
            start_minimized: false,
            remember_window_state: true,
            autostart: false,
            unread_badge: true,
            input_hook: InputHookMode::Auto,
            direct_input: false,
            portal_consent: PortalConsent::Unset,
            status_api_control: false,
            disable_builtin_keybinds: false,
        }
    }
}

/// One setting of [`ShellSettings`], by its name in the settings file. The registry is
/// append-only: a new setting goes at the end of [`ShellSettingKey::ALL`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShellSettingKey {
    ShowTrayIcon,
    ColoredTrayIcon,
    DarkTaskbarBadge,
    MinimizeToTray,
    CloseToTray,
    StartMinimized,
    RememberWindowState,
    Autostart,
    UnreadBadge,
    InputHook,
    DirectInput,
    PortalConsent,
    StatusApiControl,
    DisableBuiltinKeybinds,
}

impl ShellSettingKey {
    /// Every setting, in the order of the settings file.
    pub const ALL: [Self; 14] = [
        Self::ShowTrayIcon,
        Self::ColoredTrayIcon,
        Self::DarkTaskbarBadge,
        Self::MinimizeToTray,
        Self::CloseToTray,
        Self::StartMinimized,
        Self::RememberWindowState,
        Self::Autostart,
        Self::UnreadBadge,
        Self::InputHook,
        Self::DirectInput,
        Self::PortalConsent,
        Self::StatusApiControl,
        Self::DisableBuiltinKeybinds,
    ];

    /// The setting's name in the `[shell]` table.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ShowTrayIcon => "show_tray_icon",
            // #1538: a new name for the switch that became on by default.
            Self::ColoredTrayIcon => "tray_icon_colored",
            Self::DarkTaskbarBadge => "dark_taskbar_badge",
            Self::MinimizeToTray => "minimize_to_tray",
            Self::CloseToTray => "close_to_tray",
            Self::StartMinimized => "start_minimized",
            Self::RememberWindowState => "remember_window_state",
            Self::Autostart => "autostart",
            Self::UnreadBadge => "unread_badge",
            Self::InputHook => "input_hook",
            Self::DirectInput => "direct_input",
            Self::PortalConsent => "portal_consent",
            Self::StatusApiControl => "status_api_control",
            Self::DisableBuiltinKeybinds => "disable_builtin_keybinds",
        }
    }

    /// The setting with this name; `None` for anything else.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|key| key.as_str() == name)
    }
}

/// A change of one shell setting, carried by
/// [`ShellAction::SetSetting`](super::ShellAction::SetSetting).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellSettingChange {
    ShowTrayIcon(bool),
    ColoredTrayIcon(bool),
    DarkTaskbarBadge(bool),
    MinimizeToTray(bool),
    CloseToTray(bool),
    StartMinimized(bool),
    RememberWindowState(bool),
    Autostart(bool),
    UnreadBadge(bool),
    InputHook(InputHookMode),
    DirectInput(bool),
    PortalConsent(PortalConsent),
    StatusApiControl(bool),
    DisableBuiltinKeybinds(bool),
}

impl ShellSettingChange {
    /// The setting it changes.
    #[must_use]
    pub const fn key(self) -> ShellSettingKey {
        match self {
            Self::ShowTrayIcon(_) => ShellSettingKey::ShowTrayIcon,
            Self::ColoredTrayIcon(_) => ShellSettingKey::ColoredTrayIcon,
            Self::DarkTaskbarBadge(_) => ShellSettingKey::DarkTaskbarBadge,
            Self::MinimizeToTray(_) => ShellSettingKey::MinimizeToTray,
            Self::CloseToTray(_) => ShellSettingKey::CloseToTray,
            Self::StartMinimized(_) => ShellSettingKey::StartMinimized,
            Self::RememberWindowState(_) => ShellSettingKey::RememberWindowState,
            Self::Autostart(_) => ShellSettingKey::Autostart,
            Self::UnreadBadge(_) => ShellSettingKey::UnreadBadge,
            Self::InputHook(_) => ShellSettingKey::InputHook,
            Self::DirectInput(_) => ShellSettingKey::DirectInput,
            Self::PortalConsent(_) => ShellSettingKey::PortalConsent,
            Self::StatusApiControl(_) => ShellSettingKey::StatusApiControl,
            Self::DisableBuiltinKeybinds(_) => ShellSettingKey::DisableBuiltinKeybinds,
        }
    }

    /// The change that sets the boolean setting `key` to `on`; `None` for a setting that is
    /// not a switch (`InputHook`, `PortalConsent`).
    #[must_use]
    pub const fn switch(key: ShellSettingKey, on: bool) -> Option<Self> {
        Some(match key {
            ShellSettingKey::ShowTrayIcon => Self::ShowTrayIcon(on),
            ShellSettingKey::ColoredTrayIcon => Self::ColoredTrayIcon(on),
            ShellSettingKey::DarkTaskbarBadge => Self::DarkTaskbarBadge(on),
            ShellSettingKey::MinimizeToTray => Self::MinimizeToTray(on),
            ShellSettingKey::CloseToTray => Self::CloseToTray(on),
            ShellSettingKey::StartMinimized => Self::StartMinimized(on),
            ShellSettingKey::RememberWindowState => Self::RememberWindowState(on),
            ShellSettingKey::Autostart => Self::Autostart(on),
            ShellSettingKey::UnreadBadge => Self::UnreadBadge(on),
            ShellSettingKey::DirectInput => Self::DirectInput(on),
            ShellSettingKey::StatusApiControl => Self::StatusApiControl(on),
            ShellSettingKey::DisableBuiltinKeybinds => Self::DisableBuiltinKeybinds(on),
            ShellSettingKey::InputHook | ShellSettingKey::PortalConsent => return None,
        })
    }
}

impl ShellSettings {
    /// Takes one change in, then [`normalizes`](Self::normalize): with the tray icon off,
    /// turning a tray behaviour on leaves it off.
    pub fn apply(&mut self, change: ShellSettingChange) {
        self.assign(change);
        self.normalize();
    }

    /// One change without normalising (the loader normalises once, at the end, so the order
    /// of the file's entries does not matter).
    fn assign(&mut self, change: ShellSettingChange) {
        match change {
            ShellSettingChange::ShowTrayIcon(on) => self.show_tray_icon = on,
            ShellSettingChange::ColoredTrayIcon(on) => self.colored_tray_icon = on,
            ShellSettingChange::DarkTaskbarBadge(on) => self.dark_taskbar_badge = on,
            ShellSettingChange::MinimizeToTray(on) => self.minimize_to_tray = on,
            ShellSettingChange::CloseToTray(on) => self.close_to_tray = on,
            ShellSettingChange::StartMinimized(on) => self.start_minimized = on,
            ShellSettingChange::RememberWindowState(on) => self.remember_window_state = on,
            ShellSettingChange::Autostart(on) => self.autostart = on,
            ShellSettingChange::UnreadBadge(on) => self.unread_badge = on,
            ShellSettingChange::InputHook(mode) => self.input_hook = mode,
            ShellSettingChange::DirectInput(on) => self.direct_input = on,
            ShellSettingChange::PortalConsent(consent) => self.portal_consent = consent,
            ShellSettingChange::StatusApiControl(on) => self.status_api_control = on,
            ShellSettingChange::DisableBuiltinKeybinds(on) => self.disable_builtin_keybinds = on,
        }
    }

    /// The original's rule (`DC/DesktopConfig.ts:424-428`): without the tray icon, "Minimize
    /// to tray", "Close to tray" and "Start minimized" are off.
    pub fn normalize(&mut self) {
        if !self.show_tray_icon {
            self.minimize_to_tray = false;
            self.close_to_tray = false;
            self.start_minimized = false;
        }
    }

    /// The settings with [`normalize`](Self::normalize) applied.
    #[must_use]
    pub fn normalized(mut self) -> Self {
        self.normalize();
        self
    }

    /// One setting's value, as the settings file stores it.
    #[must_use]
    pub fn get(&self, key: ShellSettingKey) -> StoredValue {
        let text = |text: &str| StoredValue::Text(text.to_owned());
        match key {
            ShellSettingKey::ShowTrayIcon => StoredValue::Bool(self.show_tray_icon),
            ShellSettingKey::ColoredTrayIcon => StoredValue::Bool(self.colored_tray_icon),
            ShellSettingKey::DarkTaskbarBadge => StoredValue::Bool(self.dark_taskbar_badge),
            ShellSettingKey::MinimizeToTray => StoredValue::Bool(self.minimize_to_tray),
            ShellSettingKey::CloseToTray => StoredValue::Bool(self.close_to_tray),
            ShellSettingKey::StartMinimized => StoredValue::Bool(self.start_minimized),
            ShellSettingKey::RememberWindowState => StoredValue::Bool(self.remember_window_state),
            ShellSettingKey::Autostart => StoredValue::Bool(self.autostart),
            ShellSettingKey::UnreadBadge => StoredValue::Bool(self.unread_badge),
            ShellSettingKey::InputHook => text(self.input_hook.as_str()),
            ShellSettingKey::DirectInput => StoredValue::Bool(self.direct_input),
            ShellSettingKey::PortalConsent => text(self.portal_consent.as_str()),
            ShellSettingKey::StatusApiControl => StoredValue::Bool(self.status_api_control),
            ShellSettingKey::DisableBuiltinKeybinds => {
                StoredValue::Bool(self.disable_builtin_keybinds)
            }
        }
    }

    /// The settings as names and values, for the `[shell]` table (like
    /// [`VoiceSettings::stored`](crate::voice::VoiceSettings::stored)): one entry per
    /// [`ShellSettingKey`], in the order of [`ShellSettingKey::ALL`].
    #[must_use]
    pub fn stored(&self) -> Vec<(&'static str, StoredValue)> {
        ShellSettingKey::ALL
            .into_iter()
            .map(|key| (key.as_str(), self.get(key)))
            .collect()
    }

    /// Takes in what the file holds, value by value: a name that is not known (a newer
    /// version's) or a value of the wrong type leaves that setting as it was, never the
    /// others. Normalised afterwards, so a file cannot keep a tray behaviour on without the
    /// tray icon.
    pub fn apply_stored<'a>(&mut self, entries: impl IntoIterator<Item = (&'a str, StoredValue)>) {
        for (name, value) in entries {
            // #1538: the coloured tray icon's switch had this name until it was turned on by
            // default. Every profile has it `false` only because that was its default, so it
            // is not read: the icon is coloured for them too. It stays in old files until they
            // are next written.
            if name == "colored_tray_icon" {
                continue;
            }
            let Some(key) = ShellSettingKey::parse(name) else {
                continue;
            };
            match change_from(key, &value) {
                Some(change) => self.assign(change),
                None => tracing::warn!(
                    setting = key.as_str(),
                    "shell setting with an unusable value; keeping the current one"
                ),
            }
        }
        self.normalize();
    }
}

/// The change a stored value makes to `key`; `None` when the value has the wrong type or an
/// unknown name.
fn change_from(key: ShellSettingKey, value: &StoredValue) -> Option<ShellSettingChange> {
    let text = || match value {
        StoredValue::Text(text) => Some(text.as_str()),
        _ => None,
    };
    if let ShellSettingKey::InputHook = key {
        return text()
            .and_then(InputHookMode::parse)
            .map(ShellSettingChange::InputHook);
    }
    if let ShellSettingKey::PortalConsent = key {
        return text()
            .and_then(PortalConsent::parse)
            .map(ShellSettingChange::PortalConsent);
    }
    let StoredValue::Bool(on) = *value else {
        return None;
    };
    ShellSettingChange::switch(key, on)
}

/// The `[keybinds]` table of `settings.toml` as stored (spec §5.4, plan Task 7): per action id
/// (the original's, such as `voice_toggle_mute`), the combos bound to it, in order. An empty
/// list is an action the user unbound; an action without an entry has its defaults.
///
/// `shell::keybinds` (plan Task 11) reads it into its model at the startup load and writes
/// each edit back by id (#925): ids this version does not know are kept, so that a newer
/// version's bindings survive this one's save.
/// Bindings are never logged (spec §12): the `Debug` prints `StoredKeybinds(…)`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct StoredKeybinds {
    entries: BTreeMap<String, Vec<KeyCombo>>,
}

impl fmt::Debug for StoredKeybinds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StoredKeybinds(…)")
    }
}

impl StoredKeybinds {
    /// The combos bound to the action with this id; `None` when it has no entry.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&[KeyCombo]> {
        self.entries.get(id).map(Vec::as_slice)
    }

    /// Binds `combos` to the action with this id (an empty list unbinds it).
    pub fn set(&mut self, id: impl Into<String>, combos: Vec<KeyCombo>) {
        self.entries.insert(id.into(), combos);
    }

    /// Removes the action's entry: it has its defaults again.
    pub fn remove(&mut self, id: &str) {
        self.entries.remove(id);
    }

    /// Every entry, by id, for the `[keybinds]` table.
    #[must_use]
    pub fn stored(&self) -> Vec<(&str, &[KeyCombo])> {
        self.entries
            .iter()
            .map(|(id, combos)| (id.as_str(), combos.as_slice()))
            .collect()
    }

    /// Takes in what the file holds, entry by entry; a later entry for the same id replaces
    /// an earlier one.
    pub fn apply_stored<'a>(
        &mut self,
        entries: impl IntoIterator<Item = (&'a str, Vec<KeyCombo>)>,
    ) {
        for (id, combos) in entries {
            self.set(id, combos);
        }
    }
}

/// The `[notifications.sounds]` table of `settings.toml` as stored (spec §5.4, plan Task 7):
/// `master_volume`, `disabled` and one switch per sound, by name. The only stored form:
/// `shell::notif_prefs` (plan Task 14) reads it as `NotificationPrefs::from_stored` and writes
/// a change back name by name; names this version does not know are kept.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoredNotificationSounds {
    entries: BTreeMap<String, StoredValue>,
}

impl StoredNotificationSounds {
    /// The value stored under this name.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&StoredValue> {
        self.entries.get(name)
    }

    /// Stores `value` under this name.
    pub fn set(&mut self, name: impl Into<String>, value: StoredValue) {
        self.entries.insert(name.into(), value);
    }

    /// Removes the value stored under this name.
    pub fn remove(&mut self, name: &str) {
        self.entries.remove(name);
    }

    /// Every entry, by name, for the `[notifications.sounds]` table.
    #[must_use]
    pub fn stored(&self) -> Vec<(&str, StoredValue)> {
        self.entries
            .iter()
            .map(|(name, value)| (name.as_str(), value.clone()))
            .collect()
    }

    /// Takes in what the file holds, value by value.
    pub fn apply_stored<'a>(&mut self, entries: impl IntoIterator<Item = (&'a str, StoredValue)>) {
        for (name, value) in entries {
            self.set(name, value);
        }
    }
}

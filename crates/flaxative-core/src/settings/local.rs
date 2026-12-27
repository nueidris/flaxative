//! The machine-local tables of the user settings (Settings spec §5.4): `[appearance]`,
//! `[accessibility]`, the keys `[chat]` gains, and `[streamer]`, each in
//! [`LocalSettings`](crate::LocalSettings) and each with a `stored()` key list as the
//! overlay's and game activity's tables have.
//!
//! The file is read value by value (`apply_stored`): a key this version does not know, or a
//! value of the wrong type, leaves that setting as it was; a value out of range is clamped;
//! a file from before this sub-project has none of the tables and reads as the defaults.
//! `flaxative-platform` reads and writes the tables; this module only holds the data.
//!
//! The key lists are append-only (plan Global Constraints): a new key goes at the end of its
//! table's `ALL`.

use fluxer_proto::Theme;

use crate::read_aloud::voices::NarratorVoice;
use crate::voice::StoredValue;

/// The lowest zoom, in percent (`Accessibility.ts:124-132`).
pub const ZOOM_MIN: u16 = 50;
/// The highest zoom, in percent.
pub const ZOOM_MAX: u16 = 200;
/// The zoom of a fresh profile, in percent.
pub const ZOOM_DEFAULT: u16 = 100;

/// Generates `ALL`, `as_str` and `parse` for a table's key enum.
macro_rules! stored_keys {
    ($name:ident, $count:literal, [$($variant:ident => $text:literal),+ $(,)?]) => {
        impl $name {
            /// Every key, in the order the table is written (append-only).
            pub const ALL: [Self; $count] = [$(Self::$variant),+];

            /// The key's name in its table.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $text),+
                }
            }

            /// The key with this name; `None` for anything else.
            #[must_use]
            pub fn parse(text: &str) -> Option<Self> {
                Self::ALL.into_iter().find(|key| key.as_str() == text)
            }
        }
    };
}

/// A stored switch; `None` for a value of another type.
fn switch(value: &StoredValue) -> Option<bool> {
    match value {
        StoredValue::Bool(on) => Some(*on),
        _ => None,
    }
}

// --- [appearance] -------------------------------------------------------------------------

/// Device-local application typeface. Existing profiles keep their bundled/CSS default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AppFontKind {
    #[default]
    FluxerSans,
    System,
}

impl AppFontKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FluxerSans => "fluxer_sans",
            Self::System => "system",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "fluxer_sans" => Some(Self::FluxerSans),
            "system" => Some(Self::System),
            _ => None,
        }
    }
}

/// The `[appearance]` table: this machine's zoom and how the theme is chosen (spec §6.3,
/// §7.3; the original's `AccountTheme.ts` keeps the same two theme values locally).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppearanceLocal {
    /// The zoom, in percent, [`ZOOM_MIN`]`..=`[`ZOOM_MAX`].
    pub zoom: u16,
    /// "Sync theme across devices": on, the theme is the account's `theme`; off, it is
    /// [`local_theme`](Self::local_theme) and the account's is neither written nor followed.
    pub theme_sync: bool,
    /// The theme used while [`theme_sync`](Self::theme_sync) is off.
    pub local_theme: Theme,
    /// "Use the system title bar" (#1500, Appearance → Window): `Some` once the user chose,
    /// `None` while the desktop decides ([`crate::shell::title_bar::uses_system_title_bar`]:
    /// on under a tiling window manager, else off). A Flaxative-only key, written only once
    /// chosen, so a file with the default stays byte for byte what it was before the key
    /// existed.
    pub system_title_bar: Option<bool>,
    /// The default app face; an explicitly selected CSS face still takes precedence.
    pub app_font: AppFontKind,
}

impl Default for AppearanceLocal {
    /// The original's defaults (`AccountTheme.ts:21-24`): sync on, the local theme dark.
    fn default() -> Self {
        Self {
            zoom: ZOOM_DEFAULT,
            theme_sync: true,
            local_theme: Theme::Dark,
            system_title_bar: None,
            app_font: AppFontKind::default(),
        }
    }
}

/// A key of the `[appearance]` table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AppearanceKey {
    Zoom,
    ThemeSync,
    LocalTheme,
    /// `system_title_bar` (#1500), written only once chosen.
    SystemTitleBar,
    AppFont,
}

stored_keys!(AppearanceKey, 5, [
    Zoom => "zoom",
    ThemeSync => "theme_sync",
    LocalTheme => "local_theme",
    SystemTitleBar => "system_title_bar",
    AppFont => "app_font",
]);

impl AppearanceLocal {
    /// The table's name in `settings.toml`.
    pub const TABLE: &'static str = "appearance";

    /// The zoom brought into [`ZOOM_MIN`]`..=`[`ZOOM_MAX`].
    pub fn normalize(&mut self) {
        self.zoom = self.zoom.clamp(ZOOM_MIN, ZOOM_MAX);
    }

    /// One key's value, as the file stores it; `system_title_bar` while not chosen is
    /// stored as off, and [`stored`](Self::stored) leaves it out.
    #[must_use]
    pub fn get(&self, key: AppearanceKey) -> StoredValue {
        match key {
            AppearanceKey::Zoom => StoredValue::Int(i64::from(self.zoom)),
            AppearanceKey::ThemeSync => StoredValue::Bool(self.theme_sync),
            AppearanceKey::LocalTheme => StoredValue::Text(self.local_theme.as_str().to_owned()),
            AppearanceKey::SystemTitleBar => {
                StoredValue::Bool(self.system_title_bar.unwrap_or(false))
            }
            AppearanceKey::AppFont => StoredValue::Text(self.app_font.as_str().to_owned()),
        }
    }

    /// The table as names and values, in the order of [`AppearanceKey::ALL`];
    /// `system_title_bar` only once chosen (while the desktop decides, a file without the key
    /// reads as that), and the default app font is omitted, so an unchanged table remains unchanged.
    #[must_use]
    pub fn stored(&self) -> Vec<(&'static str, StoredValue)> {
        AppearanceKey::ALL
            .into_iter()
            .filter(|key| match key {
                AppearanceKey::SystemTitleBar => self.system_title_bar.is_some(),
                AppearanceKey::AppFont => self.app_font != AppFontKind::default(),
                _ => true,
            })
            .map(|key| (key.as_str(), self.get(key)))
            .collect()
    }

    /// Takes in what the file holds, value by value (see the module docs). A theme name
    /// this version does not know leaves the local theme as it was.
    pub fn apply_stored<'a>(&mut self, entries: impl IntoIterator<Item = (&'a str, StoredValue)>) {
        for (name, value) in entries {
            match (AppearanceKey::parse(name), &value) {
                (Some(AppearanceKey::Zoom), StoredValue::Int(zoom)) => {
                    let zoom = (*zoom).clamp(i64::from(ZOOM_MIN), i64::from(ZOOM_MAX));
                    self.zoom = u16::try_from(zoom).unwrap_or(ZOOM_DEFAULT);
                }
                (Some(AppearanceKey::ThemeSync), _) => {
                    self.theme_sync = switch(&value).unwrap_or(self.theme_sync);
                }
                (Some(AppearanceKey::LocalTheme), StoredValue::Text(text)) => {
                    if let Some(theme) = Theme::ALL.into_iter().find(|t| t.as_str() == text) {
                        self.local_theme = theme;
                    }
                }
                (Some(AppearanceKey::AppFont), StoredValue::Text(text)) => {
                    if let Some(font) = AppFontKind::parse(text) {
                        self.app_font = font;
                    }
                }
                (Some(AppearanceKey::SystemTitleBar), _) => {
                    if let Some(on) = switch(&value) {
                        self.system_title_bar = Some(on);
                    }
                }
                _ => {}
            }
        }
        self.normalize();
    }
}

// --- [accessibility] ----------------------------------------------------------------------

/// The `[accessibility]` table: the reduced-motion switches and the three "keep … under
/// reduced motion" switches, which the original keeps on the machine (spec §10.2,
/// `Accessibility.ts:75-91`, `LocalMotionSettings`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the original's local motion settings, one switch per field"
)]
pub struct AccessibilityLocal {
    /// "Sync reduced motion setting with system".
    pub sync_reduced_motion: bool,
    /// "Reduce motion", the manual control.
    pub reduced_motion: bool,
    /// `keepAnimatedEmojiUnderReducedMotion`: "Play animated emojis" turned on while motion
    /// is reduced keeps them playing.
    pub keep_animated_emoji: bool,
    /// `keepGifAutoPlayUnderReducedMotion`: the same for "Automatically play GIFs".
    pub keep_gif_auto_play: bool,
    /// `keepStickerAnimationUnderReducedMotion`: "Always animate" chosen while motion is
    /// reduced keeps stickers animating.
    pub keep_sticker_animation: bool,
    /// "Show member name styles" (member cosmetics plan Task 23, Decision 9): the banners
    /// behind member-list rows and the members' name fonts. On by default; a Flaxative-only
    /// switch, written only while it is off, so a file with the default stays byte for byte
    /// what it was before the key existed.
    pub show_member_name_styles: bool,
    /// "Show community tags" (#1530): the chips after members' names. On by default; written
    /// only while it is off, as [`show_member_name_styles`](Self::show_member_name_styles).
    pub show_community_tags: bool,
    /// Desktop Smooth scrolling preference, independent from reduced motion. On by default.
    pub smooth_scrolling: bool,
}

impl Default for AccessibilityLocal {
    /// `DEFAULT_LOCAL_MOTION_SETTINGS` (`Accessibility.ts:85-92`): sync on, the three keeps
    /// off.
    fn default() -> Self {
        Self {
            sync_reduced_motion: true,
            reduced_motion: false,
            keep_animated_emoji: false,
            keep_gif_auto_play: false,
            keep_sticker_animation: false,
            show_member_name_styles: true,
            show_community_tags: true,
            smooth_scrolling: true,
        }
    }
}

/// A key of the `[accessibility]` table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AccessibilityKey {
    SyncReducedMotion,
    ReducedMotion,
    KeepAnimatedEmoji,
    KeepGifAutoPlay,
    KeepStickerAnimation,
    ShowMemberNameStyles,
    ShowCommunityTags,
    SmoothScrolling,
}

stored_keys!(AccessibilityKey, 8, [
    SyncReducedMotion => "sync_reduced_motion",
    ReducedMotion => "reduced_motion",
    KeepAnimatedEmoji => "keep_animated_emoji_under_reduced_motion",
    KeepGifAutoPlay => "keep_gif_auto_play_under_reduced_motion",
    KeepStickerAnimation => "keep_sticker_animation_under_reduced_motion",
    ShowMemberNameStyles => "show_member_name_styles",
    ShowCommunityTags => "show_community_tags",
    SmoothScrolling => "smooth_scrolling",
]);

impl AccessibilityLocal {
    /// The table's name in `settings.toml`.
    pub const TABLE: &'static str = "accessibility";

    /// One key's value, as the file stores it.
    #[must_use]
    pub fn get(&self, key: AccessibilityKey) -> StoredValue {
        StoredValue::Bool(match key {
            AccessibilityKey::SyncReducedMotion => self.sync_reduced_motion,
            AccessibilityKey::ReducedMotion => self.reduced_motion,
            AccessibilityKey::KeepAnimatedEmoji => self.keep_animated_emoji,
            AccessibilityKey::KeepGifAutoPlay => self.keep_gif_auto_play,
            AccessibilityKey::KeepStickerAnimation => self.keep_sticker_animation,
            AccessibilityKey::ShowMemberNameStyles => self.show_member_name_styles,
            AccessibilityKey::ShowCommunityTags => self.show_community_tags,
            AccessibilityKey::SmoothScrolling => self.smooth_scrolling,
        })
    }

    /// The table as names and values, in the order of [`AccessibilityKey::ALL`];
    /// `show_member_name_styles` only while it is off (its default, on, is what a file
    /// without the key reads as), so a default table is written as before the key existed.
    #[must_use]
    pub fn stored(&self) -> Vec<(&'static str, StoredValue)> {
        AccessibilityKey::ALL
            .into_iter()
            .filter(|key| match key {
                AccessibilityKey::ShowMemberNameStyles => !self.show_member_name_styles,
                AccessibilityKey::ShowCommunityTags => !self.show_community_tags,
                AccessibilityKey::SmoothScrolling => !self.smooth_scrolling,
                _ => true,
            })
            .map(|key| (key.as_str(), self.get(key)))
            .collect()
    }

    /// Takes in what the file holds, value by value (see the module docs).
    pub fn apply_stored<'a>(&mut self, entries: impl IntoIterator<Item = (&'a str, StoredValue)>) {
        for (name, value) in entries {
            let (Some(key), Some(on)) = (AccessibilityKey::parse(name), switch(&value)) else {
                continue;
            };
            match key {
                AccessibilityKey::SyncReducedMotion => self.sync_reduced_motion = on,
                AccessibilityKey::ReducedMotion => self.reduced_motion = on,
                AccessibilityKey::KeepAnimatedEmoji => self.keep_animated_emoji = on,
                AccessibilityKey::KeepGifAutoPlay => self.keep_gif_auto_play = on,
                AccessibilityKey::KeepStickerAnimation => self.keep_sticker_animation = on,
                AccessibilityKey::ShowMemberNameStyles => self.show_member_name_styles = on,
                AccessibilityKey::ShowCommunityTags => self.show_community_tags = on,
                AccessibilityKey::SmoothScrolling => self.smooth_scrolling = on,
            }
        }
    }
}

// --- [read_aloud] -------------------------------------------------------------------------

/// Automatic message narration (Notifications → Text-to-speech, read aloud spec §3.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Narration {
    /// "Every channel": what anyone but the user sends, anywhere not muted.
    EveryChannel,
    /// "Current channel": only in the channel being viewed.
    CurrentChannel,
    /// "Never automatically", the default.
    #[default]
    Never,
}

impl Narration {
    /// The stored value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::EveryChannel => "every_channel",
            Self::CurrentChannel => "current_channel",
            Self::Never => "never",
        }
    }

    /// The narration of a stored value; anything else is `None`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        [Self::EveryChannel, Self::CurrentChannel, Self::Never]
            .into_iter()
            .find(|mode| mode.as_str() == text)
    }
}

/// The `[read_aloud]` table (read aloud spec §5.3): what the original keeps on the device.
/// Each key is written only while it differs from its default, so a file with the defaults
/// stays as it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadAloudLocal {
    /// "Natural voice". On by default.
    pub natural_voice: bool,
    /// "Narrator voice": `Some(AfHeart)` by default; an id this client does not know reads as
    /// `None`, which the locale's first voice stands in for (read aloud Decision 4).
    pub narrator_voice: Option<NarratorVoice>,
    /// "Automatic message narration". Never by default.
    pub narration: Narration,
}

impl Default for ReadAloudLocal {
    fn default() -> Self {
        Self {
            natural_voice: true,
            narrator_voice: Some(NarratorVoice::AfHeart),
            narration: Narration::Never,
        }
    }
}

/// A key of the `[read_aloud]` table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReadAloudKey {
    NaturalVoice,
    NarratorVoice,
    Narration,
}

stored_keys!(ReadAloudKey, 3, [
    NaturalVoice => "natural_voice",
    NarratorVoice => "narrator_voice",
    Narration => "narration",
]);

impl ReadAloudLocal {
    /// The table's name in `settings.toml`.
    pub const TABLE: &'static str = "read_aloud";

    /// The keys that differ from their defaults, as names and values, in the order of
    /// [`ReadAloudKey::ALL`]. An unknown voice is stored as the empty id.
    #[must_use]
    pub fn stored(&self) -> Vec<(&'static str, StoredValue)> {
        let defaults = Self::default();
        let mut out = Vec::new();
        if self.natural_voice != defaults.natural_voice {
            out.push((
                ReadAloudKey::NaturalVoice.as_str(),
                StoredValue::Bool(self.natural_voice),
            ));
        }
        if self.narrator_voice != defaults.narrator_voice {
            let id = self.narrator_voice.map_or("", NarratorVoice::id);
            out.push((
                ReadAloudKey::NarratorVoice.as_str(),
                StoredValue::Text(id.to_owned()),
            ));
        }
        if self.narration != defaults.narration {
            out.push((
                ReadAloudKey::Narration.as_str(),
                StoredValue::Text(self.narration.as_str().to_owned()),
            ));
        }
        out
    }

    /// Takes in what the file holds, value by value; a value of the wrong type or an unknown
    /// narration is ignored, an unknown voice id reads as `None`.
    pub fn apply_stored<'a>(&mut self, entries: impl IntoIterator<Item = (&'a str, StoredValue)>) {
        for (name, value) in entries {
            match (ReadAloudKey::parse(name), value) {
                (Some(ReadAloudKey::NaturalVoice), StoredValue::Bool(on)) => {
                    self.natural_voice = on;
                }
                (Some(ReadAloudKey::NarratorVoice), StoredValue::Text(id)) => {
                    self.narrator_voice = NarratorVoice::parse(&id);
                }
                (Some(ReadAloudKey::Narration), StoredValue::Text(mode)) => {
                    if let Some(mode) = Narration::parse(&mode) {
                        self.narration = mode;
                    }
                }
                _ => {}
            }
        }
    }
}

// --- [chat] -------------------------------------------------------------------------------

/// The keys this sub-project adds to the existing `[chat]` table (written next to the keys
/// of [`LocalChatSettings`](crate::chat::LocalChatSettings), which it leaves alone).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChatLocal {
    /// "Hide messages from blocked users" (Settings spec row 77): off, as the original.
    pub hide_blocked_messages: bool,
    /// The sizes the resizable popouts were last given, kept across restarts as the
    /// original's `AppStorageKey.UI_*_SIZE` (#414, #395); `None` until one is resized.
    pub popout_sizes: PopoutSizes,
}

/// A popout whose size the user drags and the machine remembers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Popout {
    /// The expression picker (`UI_EXPRESSION_PICKER_SIZE`, #414).
    ExpressionPicker,
    /// The pinned messages (`UI_PINS_POPOUT_SIZE`, #395).
    Pins,
    /// The inbox (`UI_INBOX_POPOUT_SIZE`, #395).
    Inbox,
}

/// The largest popout side stored, in logical pixels; a value above it is clamped.
pub const POPOUT_SIDE_MAX: u16 = 8192;

/// The remembered size (width, height in logical pixels) of each resizable popout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PopoutSizes {
    pub expression_picker: Option<(u16, u16)>,
    pub pins: Option<(u16, u16)>,
    pub inbox: Option<(u16, u16)>,
}

impl PopoutSizes {
    /// The size `popout` was last given.
    #[must_use]
    pub const fn get(&self, popout: Popout) -> Option<(u16, u16)> {
        match popout {
            Popout::ExpressionPicker => self.expression_picker,
            Popout::Pins => self.pins,
            Popout::Inbox => self.inbox,
        }
    }

    const fn slot(&mut self, popout: Popout) -> &mut Option<(u16, u16)> {
        match popout {
            Popout::ExpressionPicker => &mut self.expression_picker,
            Popout::Pins => &mut self.pins,
            Popout::Inbox => &mut self.inbox,
        }
    }

    /// Remembers `size` for `popout`, each side within 1..=[`POPOUT_SIDE_MAX`].
    pub fn set(&mut self, popout: Popout, (width, height): (u16, u16)) {
        let side = |value: u16| value.clamp(1, POPOUT_SIDE_MAX);
        *self.slot(popout) = Some((side(width), side(height)));
    }
}

/// A key this sub-project adds to the `[chat]` table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChatLocalKey {
    HideBlockedMessages,
    ExpressionPickerWidth,
    ExpressionPickerHeight,
    PinsPopoutWidth,
    PinsPopoutHeight,
    InboxPopoutWidth,
    InboxPopoutHeight,
}

stored_keys!(ChatLocalKey, 7, [
    HideBlockedMessages => "hide_blocked_messages",
    ExpressionPickerWidth => "expression_picker_width",
    ExpressionPickerHeight => "expression_picker_height",
    PinsPopoutWidth => "pins_popout_width",
    PinsPopoutHeight => "pins_popout_height",
    InboxPopoutWidth => "inbox_popout_width",
    InboxPopoutHeight => "inbox_popout_height",
]);

impl ChatLocalKey {
    /// The popout a size key belongs to, and whether it is the height.
    const fn popout_side(self) -> Option<(Popout, bool)> {
        match self {
            Self::HideBlockedMessages => None,
            Self::ExpressionPickerWidth => Some((Popout::ExpressionPicker, false)),
            Self::ExpressionPickerHeight => Some((Popout::ExpressionPicker, true)),
            Self::PinsPopoutWidth => Some((Popout::Pins, false)),
            Self::PinsPopoutHeight => Some((Popout::Pins, true)),
            Self::InboxPopoutWidth => Some((Popout::Inbox, false)),
            Self::InboxPopoutHeight => Some((Popout::Inbox, true)),
        }
    }
}

impl ChatLocal {
    /// The table the keys are written into.
    pub const TABLE: &'static str = "chat";

    /// One key's value, as the file stores it; a popout never resized is stored as 0, and
    /// [`stored`](Self::stored) leaves it out.
    #[must_use]
    pub fn get(&self, key: ChatLocalKey) -> StoredValue {
        match key.popout_side() {
            None => StoredValue::Bool(self.hide_blocked_messages),
            Some((popout, height)) => {
                let size = self.popout_sizes.get(popout).unwrap_or_default();
                StoredValue::Int(i64::from(if height { size.1 } else { size.0 }))
            }
        }
    }

    /// The keys as names and values, in the order of [`ChatLocalKey::ALL`]; a popout's size
    /// only once it was resized, so a file with the defaults is written as before.
    #[must_use]
    pub fn stored(&self) -> Vec<(&'static str, StoredValue)> {
        ChatLocalKey::ALL
            .into_iter()
            .filter(|key| {
                key.popout_side()
                    .is_none_or(|(popout, _)| self.popout_sizes.get(popout).is_some())
            })
            .map(|key| (key.as_str(), self.get(key)))
            .collect()
    }

    /// Takes in what the `[chat]` table holds, value by value; the table's other keys
    /// (those of `LocalChatSettings`) are not this type's and are skipped. A popout's size
    /// is taken only with both sides above 0.
    pub fn apply_stored<'a>(&mut self, entries: impl IntoIterator<Item = (&'a str, StoredValue)>) {
        let mut sides: [(Option<u16>, Option<u16>); 3] = [(None, None); 3];
        let index = |popout: Popout| match popout {
            Popout::ExpressionPicker => 0,
            Popout::Pins => 1,
            Popout::Inbox => 2,
        };
        for (name, value) in entries {
            let Some(key) = ChatLocalKey::parse(name) else {
                continue;
            };
            match (key.popout_side(), &value) {
                (None, _) => {
                    if let Some(on) = switch(&value) {
                        self.hide_blocked_messages = on;
                    }
                }
                (Some((popout, height)), StoredValue::Int(side)) if *side > 0 => {
                    let side = u16::try_from((*side).min(i64::from(POPOUT_SIDE_MAX)))
                        .unwrap_or(POPOUT_SIDE_MAX);
                    let entry = &mut sides[index(popout)];
                    if height {
                        entry.1 = Some(side);
                    } else {
                        entry.0 = Some(side);
                    }
                }
                _ => {}
            }
        }
        for popout in [Popout::ExpressionPicker, Popout::Pins, Popout::Inbox] {
            if let (Some(width), Some(height)) = sides[index(popout)] {
                self.popout_sizes.set(popout, (width, height));
            }
        }
    }
}

// --- [streamer] ---------------------------------------------------------------------------

/// The `[streamer]` table: streaming privacy's six switches (spec §11). The defaults are the
/// original's (`StreamerMode.ts`) except `auto_enable`, off here because it reads the
/// process list (spec §15 D6, §18 Q4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "the page's switches, one field each, as the settings file stores them"
)]
pub struct StreamerLocal {
    /// "Enable streaming privacy".
    pub enabled: bool,
    /// "Automatically enable when a capture program is running".
    pub auto_enable: bool,
    /// "Hide personal information".
    pub hide_personal_information: bool,
    /// "Hide invite links".
    pub hide_invite_links: bool,
    /// "Disable sounds".
    pub disable_sounds: bool,
    /// "Disable notifications".
    pub disable_notifications: bool,
}

impl Default for StreamerLocal {
    fn default() -> Self {
        Self {
            enabled: false,
            auto_enable: false,
            hide_personal_information: true,
            hide_invite_links: true,
            disable_sounds: true,
            disable_notifications: true,
        }
    }
}

/// A key of the `[streamer]` table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StreamerKey {
    Enabled,
    AutoEnable,
    HidePersonalInformation,
    HideInviteLinks,
    DisableSounds,
    DisableNotifications,
}

stored_keys!(StreamerKey, 6, [
    Enabled => "enabled",
    AutoEnable => "auto_enable",
    HidePersonalInformation => "hide_personal_information",
    HideInviteLinks => "hide_invite_links",
    DisableSounds => "disable_sounds",
    DisableNotifications => "disable_notifications",
]);

impl StreamerLocal {
    /// The table's name in `settings.toml`.
    pub const TABLE: &'static str = "streamer";

    fn slot(&mut self, key: StreamerKey) -> &mut bool {
        match key {
            StreamerKey::Enabled => &mut self.enabled,
            StreamerKey::AutoEnable => &mut self.auto_enable,
            StreamerKey::HidePersonalInformation => &mut self.hide_personal_information,
            StreamerKey::HideInviteLinks => &mut self.hide_invite_links,
            StreamerKey::DisableSounds => &mut self.disable_sounds,
            StreamerKey::DisableNotifications => &mut self.disable_notifications,
        }
    }

    /// One key's value, as the file stores it.
    #[must_use]
    pub fn get(&self, key: StreamerKey) -> StoredValue {
        let mut copy = *self;
        StoredValue::Bool(*copy.slot(key))
    }

    /// The table as names and values, in the order of [`StreamerKey::ALL`].
    #[must_use]
    pub fn stored(&self) -> Vec<(&'static str, StoredValue)> {
        StreamerKey::ALL
            .into_iter()
            .map(|key| (key.as_str(), self.get(key)))
            .collect()
    }

    /// Takes in what the file holds, value by value (see the module docs).
    pub fn apply_stored<'a>(&mut self, entries: impl IntoIterator<Item = (&'a str, StoredValue)>) {
        for (name, value) in entries {
            if let (Some(key), Some(on)) = (StreamerKey::parse(name), switch(&value)) {
                *self.slot(key) = on;
            }
        }
    }
}

// --- Changes ------------------------------------------------------------------------------

/// A change of one local setting, carried by
/// [`SettingsAction::Local`](super::SettingsAction::Local) and written at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalChange {
    /// In percent; clamped to [`ZOOM_MIN`]`..=`[`ZOOM_MAX`].
    Zoom(u16),
    ThemeSync(bool),
    LocalTheme(Theme),
    SyncReducedMotion(bool),
    ReducedMotion(bool),
    HideBlockedMessages(bool),
    /// One of the `[streamer]` switches.
    Streamer(StreamerKey, bool),
    /// `[accessibility] keep_animated_emoji_under_reduced_motion` (Settings plan Task 19).
    KeepAnimatedEmoji(bool),
    /// `[accessibility] keep_gif_auto_play_under_reduced_motion`.
    KeepGifAutoPlay(bool),
    /// `[accessibility] keep_sticker_animation_under_reduced_motion`.
    KeepStickerAnimation(bool),
    /// `[accessibility] show_member_name_styles` (member cosmetics plan Task 23), what
    /// [`UserAction::SetShowMemberNameStyles`](crate::UserAction::SetShowMemberNameStyles)
    /// writes.
    ShowMemberNameStyles(bool),
    /// `[accessibility] show_community_tags` (#1530), what
    /// [`UserAction::SetShowCommunityTags`](crate::UserAction::SetShowCommunityTags) writes.
    ShowCommunityTags(bool),
    /// `[appearance] system_title_bar` (#1500): "Use the system title bar", chosen.
    SystemTitleBar(bool),
    /// `[chat] <popout>_width` and `_height`: the size a resizable popout was dragged to
    /// (#414, #395).
    PopoutSize(Popout, u16, u16),
    /// `[read_aloud] natural_voice` (read aloud).
    NaturalVoice(bool),
    /// `[read_aloud] narrator_voice` (read aloud); `None` stores an unknown voice.
    NarratorVoice(Option<NarratorVoice>),
    /// `[read_aloud] narration` (read aloud).
    Narration(Narration),
    /// Device-local application typeface.
    AppFont(AppFontKind),
    /// Device-local preference, independent from reduced motion.
    SmoothScrolling(bool),
}

/// The local tables, borrowed from [`LocalSettings`](crate::LocalSettings).
pub(crate) struct Tables<'a> {
    pub appearance: &'a mut AppearanceLocal,
    pub accessibility: &'a mut AccessibilityLocal,
    pub chat: &'a mut ChatLocal,
    pub streamer: &'a mut StreamerLocal,
    pub read_aloud: &'a mut ReadAloudLocal,
}

impl LocalChange {
    /// Writes the change into its table.
    pub(crate) fn apply_to(self, tables: Tables<'_>) {
        match self {
            Self::Zoom(zoom) => {
                tables.appearance.zoom = zoom;
                tables.appearance.normalize();
            }
            Self::ThemeSync(on) => tables.appearance.theme_sync = on,
            Self::LocalTheme(theme) => tables.appearance.local_theme = theme,
            Self::SyncReducedMotion(on) => tables.accessibility.sync_reduced_motion = on,
            Self::ReducedMotion(on) => tables.accessibility.reduced_motion = on,
            Self::HideBlockedMessages(on) => tables.chat.hide_blocked_messages = on,
            Self::Streamer(key, on) => *tables.streamer.slot(key) = on,
            Self::KeepAnimatedEmoji(on) => tables.accessibility.keep_animated_emoji = on,
            Self::KeepGifAutoPlay(on) => tables.accessibility.keep_gif_auto_play = on,
            Self::KeepStickerAnimation(on) => tables.accessibility.keep_sticker_animation = on,
            Self::ShowMemberNameStyles(on) => tables.accessibility.show_member_name_styles = on,
            Self::ShowCommunityTags(on) => tables.accessibility.show_community_tags = on,
            Self::SystemTitleBar(on) => tables.appearance.system_title_bar = Some(on),
            Self::PopoutSize(popout, width, height) => {
                tables.chat.popout_sizes.set(popout, (width, height));
            }
            Self::NaturalVoice(on) => tables.read_aloud.natural_voice = on,
            Self::NarratorVoice(voice) => tables.read_aloud.narrator_voice = voice,
            Self::Narration(mode) => tables.read_aloud.narration = mode,
            Self::AppFont(font) => tables.appearance.app_font = font,
            Self::SmoothScrolling(on) => tables.accessibility.smooth_scrolling = on,
        }
    }
}

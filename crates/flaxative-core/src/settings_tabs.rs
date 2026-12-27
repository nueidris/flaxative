//! The skeleton of the settings screen: its tabs in the web app's display order, the groups
//! of the navigation, the sections of each tab, and which sub-project builds what.
//!
//! Tabs, groups and their order are those of
//! `fork:fluxer_app/src/features/user/components/settings_utils/SettingsConstants.tsx`
//! (`ALL_TABS_DESCRIPTORS`); labels are the web app's English messages. Sections are those
//! of the fork's section registry (`settings_utils/section_registry/*Sections.ts`) plus the
//! section ids the settings search index uses. Owners are sub-project numbers of the program
//! overview and must agree with `docs/parity/settings.toml`: the `settings_nav` test of
//! `flaxative-ui` compares the two, so a change of plan is made in both places. User settings
//! (7) built what Settings spec §4.1 ranks in; a tab or section it left for later names the
//! follow-up of Settings spec §4.2 (13 to 20) that builds it.
//!
//! [`SettingsTab::Accounts`] (multi-instance spec §6.5) is a fork addition: the original has
//! one account. It is listed after "Account" ([`ACCOUNTS_AFTER`]), with one account too
//! (multi-instance plan, Task 22).
//!
//! Not every tab is listed ([`SettingsTab::listed`]): the Billing group only where the
//! instance offers premium features, and the Developer group's "Embed debugger" and "Design
//! system" only in developer mode (Settings spec §4.3, §12).

use crate::App;
use crate::event::SettingsTab;

/// Every tab of the settings screen, in the web app's display order.
pub const TABS: [SettingsTab; 23] = [
    SettingsTab::MyProfile,
    SettingsTab::AccountSecurity,
    // A fork addition (multi-instance spec §6.5), after "Account" ([`ACCOUNTS_AFTER`]).
    SettingsTab::Accounts,
    SettingsTab::PrivacySafety,
    SettingsTab::LinkedAccounts,
    SettingsTab::AuthorizedApps,
    SettingsTab::BlockedUsers,
    SettingsTab::Devices,
    SettingsTab::Plutonium,
    SettingsTab::GiftInventory,
    SettingsTab::Appearance,
    SettingsTab::Themes,
    SettingsTab::Notifications,
    SettingsTab::ChatSettings,
    SettingsTab::VoiceVideo,
    SettingsTab::Accessibility,
    SettingsTab::Language,
    SettingsTab::Keybinds,
    SettingsTab::DesktopSettings,
    SettingsTab::AdvancedSettings,
    SettingsTab::Applications,
    SettingsTab::EmbedDebugger,
    SettingsTab::ComponentGallery,
];

/// The tab [`SettingsTab::Accounts`] follows in the navigation: "Account", the original's
/// "My Account" (multi-instance spec §6.5, "after My Account").
pub const ACCOUNTS_AFTER: SettingsTab = SettingsTab::AccountSecurity;

/// The groups of the settings navigation, in display order (the web app's tab categories).
pub const GROUPS: [SettingsGroup; 4] = [
    SettingsGroup::YourAccount,
    SettingsGroup::Billing,
    SettingsGroup::AppSettings,
    SettingsGroup::Developer,
];

/// A group of tabs in the settings navigation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingsGroup {
    YourAccount,
    Billing,
    AppSettings,
    Developer,
}

impl SettingsGroup {
    /// The group's heading (`getCategoryLabel`).
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::YourAccount => "Your account",
            Self::Billing => "Billing",
            Self::AppSettings => "App settings",
            Self::Developer => "Developer",
        }
    }
}

/// A section of a settings tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsSection {
    /// The web app's section id (`sectionId` in the parity list).
    pub id: &'static str,
    /// The section's heading.
    pub label: &'static str,
    /// The sub-project that builds the section. "overlay" (11) and "game-activity" (12) have
    /// no original: the web app has neither. A section User settings (7) built in part keeps
    /// 7; the parity list names the follow-up of each setting it left.
    pub owner: u8,
}

/// A [`SettingsSection`] literal: `section!(id, label, owner)`.
macro_rules! section {
    ($id:literal, $label:literal, $owner:literal) => {
        SettingsSection {
            id: $id,
            label: $label,
            owner: $owner,
        }
    };
}

impl SettingsTab {
    /// The web app's `tabType` (`tab` in the parity list).
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::MyProfile => "my_profile",
            Self::AccountSecurity => "account_security",
            Self::PrivacySafety => "privacy_safety",
            Self::LinkedAccounts => "linked_accounts",
            Self::AuthorizedApps => "authorized_apps",
            Self::BlockedUsers => "blocked_users",
            Self::Devices => "devices",
            Self::Plutonium => "plutonium",
            Self::GiftInventory => "gift_inventory",
            Self::Appearance => "appearance",
            Self::Themes => "themes",
            Self::Notifications => "notifications",
            Self::ChatSettings => "chat_settings",
            Self::VoiceVideo => "voice_video",
            Self::Accessibility => "accessibility",
            Self::Language => "language",
            Self::Keybinds => "keybinds",
            Self::DesktopSettings => "desktop_settings",
            Self::AdvancedSettings => "advanced_settings",
            Self::Applications => "applications",
            Self::EmbedDebugger => "embed_debugger",
            Self::ComponentGallery => "component_gallery",
            Self::Accounts => "accounts",
        }
    }

    /// The tab with this `tabType`.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        TABS.into_iter().find(|tab| tab.id() == id)
    }

    /// The tab's name in the navigation and as the title of its page.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::MyProfile => "Profile",
            Self::AccountSecurity => "Account",
            Self::PrivacySafety => "Privacy",
            Self::LinkedAccounts => "Connections",
            Self::AuthorizedApps => "Authorized apps",
            Self::BlockedUsers => "Blocked users",
            Self::Devices => "Devices",
            // `{product name} {premium product name}`, both from the instance's branding;
            // these are the defaults.
            Self::Plutonium => "Fluxer Plutonium",
            Self::GiftInventory => "Gifts",
            Self::Appearance => "Appearance",
            Self::Themes => "Themes",
            Self::Notifications => "Notifications",
            Self::ChatSettings => "Chat",
            Self::VoiceVideo => "Voice & video",
            Self::Accessibility => "Accessibility",
            Self::Language => "Language",
            Self::Keybinds => "Shortcuts",
            // Deliberately not `getDesktopSettingsTabLabel` ("Windows app", "Linux app", ...,
            // named after the platform to tell the desktop app from the web one): this client
            // has no web version, so it is the original's fallback on every platform
            // (Charles, 2026-11-19; `docs/parity/shell.md`, Divergences).
            Self::DesktopSettings => "Desktop app",
            Self::AdvancedSettings => "Advanced",
            Self::Applications => "Applications",
            Self::EmbedDebugger => "Embed debugger",
            Self::ComponentGallery => "Design system",
            Self::Accounts => "Accounts",
        }
    }

    /// The navigation group the tab is listed under.
    #[must_use]
    pub const fn group(self) -> SettingsGroup {
        match self {
            Self::MyProfile
            | Self::AccountSecurity
            | Self::PrivacySafety
            | Self::LinkedAccounts
            | Self::AuthorizedApps
            | Self::BlockedUsers
            | Self::Devices
            | Self::Accounts => SettingsGroup::YourAccount,
            Self::Plutonium | Self::GiftInventory => SettingsGroup::Billing,
            Self::Appearance
            | Self::Themes
            | Self::Notifications
            | Self::ChatSettings
            | Self::VoiceVideo
            | Self::Accessibility
            | Self::Language
            | Self::Keybinds
            | Self::DesktopSettings
            | Self::AdvancedSettings => SettingsGroup::AppSettings,
            Self::Applications | Self::EmbedDebugger | Self::ComponentGallery => {
                SettingsGroup::Developer
            }
        }
    }

    /// The sub-project that builds the tab, where a section does not say otherwise: voice is
    /// 2, text chat 4, the desktop shell (notification settings, shortcuts, the desktop tab) 6,
    /// the parity remainder (20) the connections, billing and developer tabs (Settings spec
    /// §3.2 rows 87–90, §4.2), and User settings (7) the rest.
    #[must_use]
    pub const fn owner(self) -> u8 {
        match self {
            Self::VoiceVideo => 2,
            Self::ChatSettings => 4,
            Self::Notifications | Self::Keybinds | Self::DesktopSettings => 6,
            // A fork addition: the original has one account (multi-instance spec §6.5).
            Self::Accounts => 14,
            Self::LinkedAccounts
            | Self::Plutonium
            | Self::GiftInventory
            | Self::Applications
            | Self::EmbedDebugger
            | Self::ComponentGallery => 20,
            _ => 7,
        }
    }

    /// A tab listed only where the instance offers premium features: the Billing group
    /// (`shouldShowPremiumFeatures`, `PremiumUtils.ts:21-26`; Settings spec §4.3). Its
    /// heading goes with its last tab.
    #[must_use]
    pub const fn premium_only(self) -> bool {
        matches!(self.group(), SettingsGroup::Billing)
    }

    /// A tab listed only in developer mode: "Embed debugger" and "Design system"
    /// (`UserSettingsModal.tsx:48-56`, `SettingsContextMenu.tsx:93-100`; Settings spec §12).
    /// "Applications" stays.
    #[must_use]
    pub const fn developer_only(self) -> bool {
        matches!(self, Self::EmbedDebugger | Self::ComponentGallery)
    }

    /// Whether the navigation lists the tab, with the instance's premium features
    /// ([`Session::premium_features`](crate::session::Session)) and the account's developer
    /// mode as given.
    #[must_use]
    pub const fn listed_with(self, premium_features: bool, developer_mode: bool) -> bool {
        (premium_features || !self.premium_only()) && (developer_mode || !self.developer_only())
    }

    /// Whether the navigation lists the tab for `app`: [`Self::listed_with`] with what the
    /// discovery document and the account say.
    #[must_use]
    pub fn listed(self, app: &App) -> bool {
        self.listed_with(
            app.session.premium_features,
            app.user_settings.developer_mode(),
        )
    }

    /// The sections of the tab, in display order. Empty for a tab that is one page.
    #[must_use]
    pub const fn sections(self) -> &'static [SettingsSection] {
        match self {
            Self::MyProfile => &[
                section!("profile-customization", "Profile customization", 7),
                // Badge visibility (#1095, `profile_edit::badges`).
                section!("profile-badges", "Badges", 20),
            ],
            Self::AccountSecurity => &[
                section!("account", "Sign-in details", 7),
                section!("security", "Security", 7),
                section!("blocked_users", "Blocked users", 8),
                section!("danger_zone", "Danger zone", 7),
            ],
            Self::PrivacySafety => &[
                section!("profile-privacy", "Profile privacy", 7),
                // `getFriendsAndDirectMessagesSectionLabel` (`PrivacySafetySections.ts:334`),
                // between the two as the original draws it (#1233).
                section!("connections", "Friends & direct messages", 7),
                section!("communication", "Communication", 7),
                section!("active-now", "Activity sharing", 7),
                // New: the original has no game activity (Game activity spec §9.2).
                section!("game-activity", "Game activity", 12),
                // With the mature-content gate (Settings spec row 49).
                section!("sensitive-content", "Sensitive content", 20),
                section!("data-export", "Data export", 7),
                section!("data-deletion", "Data deletion", 7),
            ],
            Self::LinkedAccounts => &[section!("connections", "Connections", 20)],
            Self::BlockedUsers => &[section!("blocked-users", "Blocked users", 8)],
            Self::Devices => &[section!("signed-in-devices", "Signed-in devices", 7)],
            Self::GiftInventory => &[section!("redeem-gift", "Redeem a gift", 20)],
            Self::Appearance => &[
                section!("theme", "Theme", 7),
                section!("hdr", "High dynamic range", 7),
                section!("app-zoom-level", "App zoom level", 7),
                section!("app-font", "App font", 7),
                section!("messages", "Messages", 7),
                section!("chat-font-scaling", "Chat font scaling", 7),
                // Partly built (Advanced's rows); its typing indicators are 20's (row 15).
                section!("interface", "Interface", 7),
                section!("channel-list", "Channel list", 7),
                // With the Active now panel (row 17).
                section!("active-now", "Active now", 20),
                section!("streamer-mode", "Streaming privacy", 7),
                // New (#1500): "Use the system title bar", Flaxative's own window chrome.
                section!("window", "Window", 7),
            ],
            // "This account" means something with two accounts (14); the theme files are 18's
            // (Settings spec §4.2, rows 3–6).
            Self::Themes => &[
                section!("this-account", "This account", 14),
                section!("base-theme", "Base theme", 7),
                section!("your-themes", "Your themes", 18),
                section!("colors-and-fonts", "Colors and fonts", 18),
                section!("assets", "Assets", 18),
                section!("transparent-window", "Desktop window", 18),
                section!("share-and-back-up", "Share and back up", 18),
                section!("quick-css", "Quick CSS", 18),
            ],
            Self::Notifications => &[
                section!("notifications", "General", 6),
                section!("mention-preference", "Mention preference", 6),
                section!("sounds", "Sounds", 6),
                // Read aloud (16; #928).
                section!("text-to-speech", "Text-to-speech notifications", 16),
            ],
            Self::ChatSettings => &[
                section!("display", "Display", 4),
                section!("input", "Input", 4),
            ],
            // Audio devices and processing come with voice, the stream settings with
            // screen share, the overlay's with the overlay (Overlay spec §9).
            Self::VoiceVideo => &[
                section!("audio", "Audio", 2),
                section!("video", "Video", 3),
                section!("overlay", "Overlay", 11),
            ],
            Self::Accessibility => &[
                section!("visual", "Visual", 7),
                // Keyboard (19) and Read aloud (16), Settings spec rows 56, 57.
                section!("screen-reader", "Screen reader", 19),
                section!("tts", "Text-to-speech", 16),
                section!("keyboard", "Keyboard", 7),
                section!("animation", "Animation", 7),
                section!("motion", "Motion", 7),
            ],
            Self::Language => &[
                // Interface language and spellcheck (17), Settings spec rows 19, 20, 23.
                section!("language-settings", "Interface language", 17),
                section!("time-format", "Time format", 7),
                section!("spellcheck", "Spellcheck", 17),
            ],
            // `KeybindsTab.tsx`: the custom list and the defaults (Desktop shell 36).
            Self::Keybinds => &[
                section!("custom-shortcuts", "Custom shortcuts", 6),
                section!("default-shortcuts", "Default shortcuts", 6),
            ],
            // The fork's local status API; Foundation builds it.
            Self::DesktopSettings => &[section!("companion-apps", "Companion apps", 1)],
            Self::Applications => &[section!("applications-list", "Applications", 20)],
            Self::EmbedDebugger => &[section!("unfurl-debugger", "Unfurl debugger", 20)],
            Self::AuthorizedApps
            | Self::Plutonium
            | Self::AdvancedSettings
            | Self::ComponentGallery
            | Self::Accounts => &[],
        }
    }

    /// The sub-project that builds a setting of this tab: its section's owner, or the tab's
    /// for a setting outside any (known) section.
    #[must_use]
    pub fn owner_of(self, section_id: Option<&str>) -> u8 {
        section_id
            .and_then(|id| self.sections().iter().find(|section| section.id == id))
            .map_or(self.owner(), |section| section.owner)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn tabs_are_listed_group_by_group_with_unique_ids() {
        let mut ids = HashSet::new();
        let mut groups = Vec::new();
        for tab in TABS {
            assert!(ids.insert(tab.id()), "{tab:?}");
            assert!(!tab.label().is_empty());
            if groups.last() != Some(&tab.group()) {
                groups.push(tab.group());
            }
        }
        assert_eq!(groups, GROUPS, "each group is one run of tabs");
    }

    #[test]
    fn owners_are_sub_projects_and_section_ids_are_unique_per_tab() {
        for tab in TABS {
            assert!((1..=20).contains(&tab.owner()));
            let mut ids = HashSet::new();
            for section in tab.sections() {
                assert!(ids.insert(section.id), "{tab:?}/{}", section.id);
                assert!((1..=20).contains(&section.owner));
            }
        }
    }

    #[test]
    fn accounts_tab_is_listed_after_account() {
        let tab = SettingsTab::Accounts;
        assert_eq!(tab.id(), "accounts");
        assert_eq!(tab.label(), "Accounts");
        assert_eq!(tab.group(), SettingsGroup::YourAccount);
        assert_eq!(ACCOUNTS_AFTER.group(), SettingsGroup::YourAccount);
        assert_eq!(tab.owner(), 14);
        assert!(tab.sections().is_empty());
        // Listed whatever the instance and the account say (multi-instance plan Task 22).
        assert!(tab.listed_with(false, false));
        let at = TABS.iter().position(|listed| *listed == tab);
        let after = TABS.iter().position(|listed| *listed == ACCOUNTS_AFTER);
        assert_eq!(at, after.map(|after| after + 1));
        assert_eq!(SettingsTab::from_id("accounts"), Some(tab));
    }

    #[test]
    fn owner_of_falls_back_to_the_tab() {
        assert_eq!(SettingsTab::VoiceVideo.owner_of(Some("video")), 3);
        assert_eq!(SettingsTab::VoiceVideo.owner_of(Some("audio")), 2);
        assert_eq!(SettingsTab::VoiceVideo.owner_of(Some("overlay")), 11);
        assert_eq!(SettingsTab::VoiceVideo.owner_of(Some("unknown")), 2);
        assert_eq!(SettingsTab::DesktopSettings.owner_of(None), 6);
        assert_eq!(
            SettingsTab::DesktopSettings.owner_of(Some("companion-apps")),
            1
        );
    }
}

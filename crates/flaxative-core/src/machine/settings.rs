//! The two halves of the local settings (spec §10.1), as data: [`MachineSettings`], what
//! stays in `settings.toml` for the whole machine, and [`AccountLocal`], what one account
//! keeps in its `accounts/<key>/account.toml`. Also the stored account list
//! ([`AccountsStored`], [`AccountRecord`]).
//!
//! [`LocalSettings::split`] and [`LocalSettings::join`] go between today's one
//! [`LocalSettings`] and the two halves; `join` of `split` is the value it started from.
//! The rule: everything keyed by a server id or a stream key belongs to the account
//! (drafts, recent searches, navigation, per-user volumes and mutes, soundboard favourites
//! and listener mutes, entrance-sound volumes and mutes, stream audio choices, forum
//! filters), plus the instance URL and `chat.trusted_domains`, because trust given on one
//! instance does not carry to another. Everything else is the machine's.

use std::collections::BTreeMap;

use fluxer_proto::Snowflake;
use url::Url;
use uuid::Uuid;

use crate::chat::search::RecentSearches;
use crate::chat::{ChatSettings, ForumFilters, LocalChatSettings, MediaVolume, PlaybackRates};
use crate::client::AccountKey;
use crate::desktop_tabs::DesktopTabs;
use crate::games::GamesSettings;
use crate::overlay::OverlaySettings;
use crate::persist::{
    LocalSettings, NavigationStored, PersistOp, StatusApiSettings, VoiceRejoin, WindowSettings,
};
use crate::settings::local::{
    AccessibilityLocal, AppearanceLocal, ChatLocal, ReadAloudLocal, StreamerLocal,
};
use crate::shell::ShellSettings;
use crate::shell::settings::{StoredKeybinds, StoredNotificationSounds};
use crate::update::UpdateSettings;
use crate::voice::stream::StreamAudioPrefs;
use crate::voice::{
    EntranceListenerPrefs, LocalVoiceState, ParticipantVolumes, SoundboardPrefs, VoiceSettings,
};

/// The machine's half of the local settings: every field of [`LocalSettings`] but the
/// account's (spec §10.1). Each field is documented on [`LocalSettings`]; only `chat`
/// differs, holding the `[chat]` keys that are not the account's ([`ChatMachineLocal`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineSettings {
    pub installation_id: Uuid,
    pub sidebar_width: u16,
    pub window: WindowSettings,
    pub desktop_tabs: Box<DesktopTabs>,
    pub notifications_enabled: bool,
    pub status_api: StatusApiSettings,
    pub voice: LocalVoiceState,
    pub voice_settings: Box<VoiceSettings>,
    pub chat: ChatMachineLocal,
    pub media: MediaVolume,
    pub media_rates: PlaybackRates,
    pub update: UpdateSettings,
    pub rejoin_voice: Option<Box<VoiceRejoin>>,
    pub utc_offset_minutes: i16,
    pub shell: Box<ShellSettings>,
    pub keybinds: Box<StoredKeybinds>,
    pub notification_sounds: Box<StoredNotificationSounds>,
    pub overlay: Box<OverlaySettings>,
    pub games: Box<GamesSettings>,
    pub appearance: Box<AppearanceLocal>,
    pub accessibility: Box<AccessibilityLocal>,
    pub chat_local: Box<ChatLocal>,
    pub streamer: Box<StreamerLocal>,
    pub read_aloud: ReadAloudLocal,
    pub age_block_until: Option<fluxer_proto::Timestamp>,
}

/// The machine's part of the `[chat]` table: the local chat settings and "Don't show again"
/// on the announcement publish nudge ([`LocalChatSettings`] without the account's keys).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChatMachineLocal {
    pub settings: ChatSettings,
    pub hide_crosspost_nudge: bool,
}

/// One account's half of the local settings: what is keyed by a server id or a stream key,
/// plus the instance and the locally trusted domains (spec §10.1). Each field is documented
/// on [`LocalSettings`] or [`LocalChatSettings`], where it comes from.
///
/// Its `Debug` prints the drafts and the recent searches, which are user text, as
/// [`LocalSettings`]'s does: whoever logs it decides what to print (plan Task 5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountLocal {
    pub instance_url: Url,
    pub participant_volumes: Box<ParticipantVolumes>,
    pub soundboard: Box<SoundboardPrefs>,
    pub stream_audio: Box<StreamAudioPrefs>,
    pub entrance: Box<EntranceListenerPrefs>,
    pub drafts: BTreeMap<Snowflake, String>,
    pub recent_searches: RecentSearches,
    pub trusted_domains: Vec<String>,
    pub forum_filters: ForumFilters,
    pub navigation: Box<NavigationStored>,
}

impl AccountLocal {
    /// A new account's half: nothing stored yet but the instance it signs in to.
    #[must_use]
    pub fn new(instance_url: Url) -> Self {
        Self {
            instance_url,
            participant_volumes: Box::default(),
            soundboard: Box::default(),
            stream_audio: Box::default(),
            entrance: Box::default(),
            drafts: BTreeMap::new(),
            recent_searches: RecentSearches::new(),
            trusted_domains: Vec::new(),
            forum_filters: ForumFilters::default(),
            navigation: Box::default(),
        }
    }

    /// Takes `navigation` as the stored navigation: the operation that writes it, `None`
    /// when it is what is stored already. The caller emits it as an
    /// [`Effect::Persist`](crate::Effect::Persist).
    pub fn set_navigation(&mut self, navigation: NavigationStored) -> Option<PersistOp> {
        let navigation = navigation.normalized();
        if *self.navigation == navigation {
            return None;
        }
        *self.navigation = navigation.clone();
        Some(PersistOp::Navigation(navigation))
    }
}

impl LocalSettings {
    /// The machine's half and the account's half of these settings (spec §10.1).
    /// [`join`](Self::join) puts them back together unchanged.
    #[must_use]
    pub fn split(self) -> (MachineSettings, AccountLocal) {
        // No `..`: a field added to `LocalSettings` does not compile here until it has a
        // side.
        let LocalSettings {
            instance_url,
            installation_id,
            sidebar_width,
            window,
            desktop_tabs,
            notifications_enabled,
            status_api,
            voice,
            participant_volumes,
            voice_settings,
            soundboard,
            stream_audio,
            entrance,
            chat,
            media,
            media_rates,
            update,
            navigation,
            rejoin_voice,
            utc_offset_minutes,
            shell,
            keybinds,
            notification_sounds,
            overlay,
            games,
            appearance,
            accessibility,
            chat_local,
            streamer,
            read_aloud,
            age_block_until,
        } = self;
        let LocalChatSettings {
            settings: chat_settings,
            drafts,
            recent_searches,
            trusted_domains,
            hide_crosspost_nudge,
            forum_filters,
        } = *chat;
        let machine = MachineSettings {
            installation_id,
            sidebar_width,
            window,
            desktop_tabs,
            notifications_enabled,
            status_api,
            voice,
            voice_settings,
            chat: ChatMachineLocal {
                settings: chat_settings,
                hide_crosspost_nudge,
            },
            media,
            media_rates,
            update,
            rejoin_voice,
            utc_offset_minutes,
            shell,
            keybinds,
            notification_sounds,
            overlay,
            games,
            appearance,
            accessibility,
            chat_local,
            streamer,
            read_aloud,
            age_block_until,
        };
        let account = AccountLocal {
            instance_url,
            participant_volumes,
            soundboard,
            stream_audio,
            entrance,
            drafts,
            recent_searches,
            trusted_domains,
            forum_filters,
            navigation,
        };
        (machine, account)
    }

    /// The settings made of a machine's half and an account's half: the inverse of
    /// [`split`](Self::split).
    #[must_use]
    pub fn join(machine: MachineSettings, account: AccountLocal) -> LocalSettings {
        let MachineSettings {
            installation_id,
            sidebar_width,
            window,
            desktop_tabs,
            notifications_enabled,
            status_api,
            voice,
            voice_settings,
            chat:
                ChatMachineLocal {
                    settings: chat_settings,
                    hide_crosspost_nudge,
                },
            media,
            media_rates,
            update,
            rejoin_voice,
            utc_offset_minutes,
            shell,
            keybinds,
            notification_sounds,
            overlay,
            games,
            appearance,
            accessibility,
            chat_local,
            streamer,
            read_aloud,
            age_block_until,
        } = machine;
        let AccountLocal {
            instance_url,
            participant_volumes,
            soundboard,
            stream_audio,
            entrance,
            drafts,
            recent_searches,
            trusted_domains,
            forum_filters,
            navigation,
        } = account;
        LocalSettings {
            instance_url,
            installation_id,
            sidebar_width,
            window,
            desktop_tabs,
            notifications_enabled,
            status_api,
            voice,
            participant_volumes,
            voice_settings,
            soundboard,
            stream_audio,
            entrance,
            chat: Box::new(LocalChatSettings {
                settings: chat_settings,
                drafts,
                recent_searches,
                trusted_domains,
                hide_crosspost_nudge,
                forum_filters,
            }),
            media,
            media_rates,
            update,
            navigation,
            rejoin_voice,
            utc_offset_minutes,
            shell,
            keybinds,
            notification_sounds,
            overlay,
            games,
            appearance,
            accessibility,
            chat_local,
            streamer,
            read_aloud,
            age_block_until,
        }
    }
}

/// One account in the stored account list (`[[accounts]]` in `settings.toml`, spec §10.1):
/// enough to draw its rail group before its first `READY`. The list's order is the rail's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountRecord {
    pub key: AccountKey,
    /// The instance's base URL.
    pub instance: Url,
    /// `None` until the account's first sign-in or `READY` names the user.
    pub user_id: Option<Snowflake>,
    pub username: Option<String>,
    /// The user's avatar hash.
    pub avatar: Option<String>,
    /// The account's group of the rail is collapsed to its label and DM button (#1576): a
    /// choice of this machine, kept with the record (`collapsed = true`), never synced.
    pub collapsed: bool,
}

impl AccountRecord {
    /// Whether `other` names the same account as this record: every field but
    /// [`collapsed`](Self::collapsed), a choice of the rail kept only in the list, never in the
    /// account's own file (#1576).
    #[must_use]
    pub fn same_identity(&self, other: &AccountRecord) -> bool {
        let AccountRecord {
            key,
            instance,
            user_id,
            username,
            avatar,
            collapsed: _,
        } = self;
        *key == other.key
            && *instance == other.instance
            && *user_id == other.user_id
            && *username == other.username
            && *avatar == other.avatar
    }
}

/// The stored account list: the accounts in rail order, the one in front, and the next key
/// to hand out (keys are never reused; the first is [`AccountKey::FIRST`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccountsStored {
    pub accounts: Vec<AccountRecord>,
    pub front: Option<AccountKey>,
    pub next_key: u32,
    /// The instance of the last account signed out of, kept only while the list is empty:
    /// the login screen of the next start is on it (review of plan Task 15, S1), as the
    /// one-account layout's `instance_url` kept it. `None` once an account is listed.
    pub last_instance: Option<Url>,
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use fluxer_proto::stream::{StreamKey, StreamScope};

    use super::*;
    use crate::chat::ArchivedFilter;
    use crate::chat::search::{RecentSearch, RecentSearchScope};
    use crate::persist::LastLocation;
    use crate::settings::local::AccessibilityKey;
    use crate::shell::KeyCombo;
    use crate::voice::StoredValue;
    use crate::voice::stream::audio_prefs::StreamAudioPref;

    /// Which half a field of [`LocalSettings`] goes to.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Side {
        Machine,
        Account,
    }

    /// One field of [`LocalSettings`] (or of its `[chat]` table): its name, its side and a
    /// change to it.
    type Field = (&'static str, Side, fn(&mut LocalSettings));

    /// Builds the table of fields and, from the same list, a destructuring of
    /// [`LocalSettings`] and [`LocalChatSettings`] without `..`: a field added to either
    /// without an entry here does not compile.
    macro_rules! fields {
        (
            $( $field:ident : $side:ident => $change:expr, )*
            @chat { $( $chat_field:ident : $chat_side:ident => $chat_change:expr, )* }
        ) => {{
            #[allow(dead_code, reason = "only checks that every field is listed")]
            fn every_field_is_listed(settings: LocalSettings) {
                let LocalSettings { $( $field: _, )* chat } = settings;
                let LocalChatSettings { $( $chat_field: _, )* } = *chat;
            }
            vec![
                $( (stringify!($field), Side::$side, $change as fn(&mut LocalSettings)), )*
                $(
                    (
                        concat!("chat.", stringify!($chat_field)),
                        Side::$chat_side,
                        $chat_change as fn(&mut LocalSettings),
                    ),
                )*
            ]
        }};
    }

    /// Every field of [`LocalSettings`], its side (spec §10.1) and a change to it.
    #[allow(clippy::too_many_lines, reason = "one line per field of the settings")]
    fn table() -> Vec<Field> {
        fields! {
            instance_url: Account => |s: &mut LocalSettings| {
                s.instance_url = Url::parse("http://localhost:8001/").expect("a URL");
            },
            installation_id: Machine => |s: &mut LocalSettings| {
                s.installation_id = Uuid::from_u128(7);
            },
            sidebar_width: Machine => |s: &mut LocalSettings| s.sidebar_width += 1,
            window: Machine => |s: &mut LocalSettings| s.window.maximized = !s.window.maximized,
            desktop_tabs: Machine => |s: &mut LocalSettings| {
                let left = s.desktop_tabs.open(AccountKey::FIRST, Snowflake(10)).unwrap();
                let right = s.desktop_tabs.open(AccountKey::FIRST, Snowflake(11)).unwrap();
                s.desktop_tabs.open_split(left, right);
            },
            notifications_enabled: Machine => |s: &mut LocalSettings| {
                s.notifications_enabled = !s.notifications_enabled;
            },
            status_api: Machine => |s: &mut LocalSettings| {
                s.status_api.enabled = !s.status_api.enabled;
            },
            voice: Machine => |s: &mut LocalSettings| s.voice.self_mute = !s.voice.self_mute,
            participant_volumes: Account => |s: &mut LocalSettings| {
                s.participant_volumes.volumes.insert(Snowflake(11), 50);
                s.participant_volumes.local_mutes.insert(Snowflake(12));
            },
            voice_settings: Machine => |s: &mut LocalSettings| {
                s.voice_settings.echo_cancellation = !s.voice_settings.echo_cancellation;
            },
            soundboard: Account => |s: &mut LocalSettings| {
                s.soundboard.favourites.push("13".to_owned());
                s.soundboard.listener_mutes.insert(Snowflake(14));
            },
            stream_audio: Account => |s: &mut LocalSettings| {
                s.stream_audio.entries.insert(
                    StreamKey {
                        scope: StreamScope::Guild(Snowflake(15)),
                        channel_id: Some(Snowflake(16)),
                        connection_id: "conn".to_owned(),
                    },
                    StreamAudioPref {
                        volume: 40,
                        muted: true,
                        last_used: Duration::from_secs(3),
                    },
                );
            },
            entrance: Account => |s: &mut LocalSettings| {
                s.entrance.volumes.insert(Snowflake(17), 30);
                s.entrance.mutes.insert(Snowflake(18));
            },
            media: Machine => |s: &mut LocalSettings| s.media.muted = !s.media.muted,
            media_rates: Machine => |s: &mut LocalSettings| s.media_rates.audio = 1.5,
            update: Machine => |s: &mut LocalSettings| s.update.automatic = !s.update.automatic,
            navigation: Account => |s: &mut LocalSettings| {
                s.navigation.selected_channels.insert(Some(Snowflake(19)), Snowflake(20));
                s.navigation.last_location = Some(LastLocation {
                    guild_id: Some(Snowflake(19)),
                    channel_id: Some(Snowflake(20)),
                });
            },
            rejoin_voice: Machine => |s: &mut LocalSettings| {
                s.rejoin_voice = Some(Box::new(VoiceRejoin {
                    user_id: Snowflake(21),
                    guild_id: Some(Snowflake(22)),
                    channel_id: Snowflake(23),
                    self_mute: true,
                    self_deaf: false,
                    at_ms: 24,
                    account: None,
                }));
            },
            utc_offset_minutes: Machine => |s: &mut LocalSettings| s.utc_offset_minutes = 120,
            shell: Machine => |s: &mut LocalSettings| {
                s.shell.show_tray_icon = !s.shell.show_tray_icon;
            },
            keybinds: Machine => |s: &mut LocalSettings| {
                s.keybinds.set("toggle_mute", vec![KeyCombo::default()]);
            },
            notification_sounds: Machine => |s: &mut LocalSettings| {
                s.notification_sounds.set("master_volume", StoredValue::Int(25));
            },
            overlay: Machine => |s: &mut LocalSettings| s.overlay.enabled = !s.overlay.enabled,
            games: Machine => |s: &mut LocalSettings| s.games.detect = !s.games.detect,
            appearance: Machine => |s: &mut LocalSettings| s.appearance.zoom += 10,
            accessibility: Machine => |s: &mut LocalSettings| {
                s.accessibility.reduced_motion = !s.accessibility.reduced_motion;
            },
            chat_local: Machine => |s: &mut LocalSettings| {
                s.chat_local.hide_blocked_messages = !s.chat_local.hide_blocked_messages;
            },
            streamer: Machine => |s: &mut LocalSettings| {
                s.streamer.enabled = !s.streamer.enabled;
            },
            read_aloud: Machine => |s: &mut LocalSettings| {
                s.read_aloud.natural_voice = !s.read_aloud.natural_voice;
            },
            age_block_until: Machine => |s: &mut LocalSettings| {
                s.age_block_until = fluxer_proto::Timestamp::from_unix_millis(28);
            },
            @chat {
                settings: Machine => |s: &mut LocalSettings| {
                    s.chat.settings.convert_emoticons = !s.chat.settings.convert_emoticons;
                },
                drafts: Account => |s: &mut LocalSettings| {
                    s.chat.drafts.insert(Snowflake(25), "unsent".to_owned());
                },
                recent_searches: Account => |s: &mut LocalSettings| {
                    s.chat.recent_searches.insert(
                        RecentSearchScope::Guild(Snowflake(26)),
                        vec![RecentSearch { query: "from:me".to_owned(), ts: 27 }],
                    );
                },
                trusted_domains: Account => |s: &mut LocalSettings| {
                    s.chat.trusted_domains.push("example.com".to_owned());
                },
                hide_crosspost_nudge: Machine => |s: &mut LocalSettings| {
                    s.chat.hide_crosspost_nudge = !s.chat.hide_crosspost_nudge;
                },
                forum_filters: Account => |s: &mut LocalSettings| {
                    s.chat.forum_filters.set(Snowflake(28), ArchivedFilter::Archived);
                },
            }
        }
    }

    fn fresh() -> LocalSettings {
        LocalSettings::new(Uuid::from_u128(1), "status-token".to_owned())
    }

    /// Settings with every table filled: each field of [`table`] changed.
    fn filled() -> LocalSettings {
        let mut settings = fresh();
        for (_, _, change) in table() {
            change(&mut settings);
        }
        settings
    }

    #[test]
    fn join_of_split_is_identity() {
        for settings in [fresh(), filled()] {
            let (machine, account) = settings.clone().split();
            assert_eq!(LocalSettings::join(machine, account), settings);
        }
        // The filled value really is filled: every table holds something.
        let filled = filled();
        assert_ne!(filled, fresh());
        assert!(!filled.chat.drafts.is_empty());
        assert!(!filled.participant_volumes.volumes.is_empty());
        assert!(!filled.participant_volumes.local_mutes.is_empty());
        assert!(!filled.soundboard.favourites.is_empty());
        assert!(!filled.entrance.mutes.is_empty());
        assert!(!filled.stream_audio.entries.is_empty());
        assert!(!filled.chat.forum_filters.entries().is_empty());
        assert!(filled.navigation.last_location.is_some());
        assert!(filled.rejoin_voice.is_some());
        assert!(!filled.keybinds.stored().is_empty());
        assert_ne!(filled.overlay, fresh().overlay);
        assert_ne!(filled.games, fresh().games);
    }

    #[test]
    fn split_puts_each_field_on_its_side() {
        let table = table();
        let mut names: Vec<&str> = table.iter().map(|(name, _, _)| *name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), table.len(), "a field is listed twice");

        let base = fresh();
        let (base_machine, base_account) = base.clone().split();
        for (name, side, change) in table {
            let mut changed = base.clone();
            change(&mut changed);
            assert_ne!(changed, base, "the change to {name} changes nothing");
            let (machine, account) = changed.split();
            match side {
                Side::Machine => {
                    assert_ne!(machine, base_machine, "{name} is not in the machine half");
                    assert_eq!(account, base_account, "{name} leaks into the account half");
                }
                Side::Account => {
                    assert_ne!(account, base_account, "{name} is not in the account half");
                    assert_eq!(machine, base_machine, "{name} leaks into the machine half");
                }
            }
        }
    }

    // --- "Show member name styles" (member cosmetics plan Task 23, Decision 9) -----------

    /// The key in the `[accessibility]` table.
    const NAME_STYLES: &str = "show_member_name_styles";

    /// The table read from `entries` over the defaults, as `flaxative-platform` reads the file.
    fn read_accessibility(entries: Vec<(&'static str, StoredValue)>) -> AccessibilityLocal {
        let mut table = AccessibilityLocal::default();
        table.apply_stored(entries);
        table
    }

    #[test]
    fn smooth_scrolling_defaults_on_and_round_trips_independently_of_reduced_motion() {
        let mut settings = fresh();
        assert!(settings.accessibility.smooth_scrolling);
        let key = "smooth_scrolling";
        assert!(
            !settings
                .accessibility
                .stored()
                .iter()
                .any(|(name, _)| *name == key)
        );
        settings.accessibility.smooth_scrolling = false;
        let (machine, account) = settings.clone().split();
        assert_eq!(account, fresh().split().1);
        assert_eq!(LocalSettings::join(machine, account), settings);
        let mut restored = read_accessibility(settings.accessibility.stored());
        assert!(!restored.smooth_scrolling);
        assert!(restored.sync_reduced_motion);
        assert!(!restored.reduced_motion);
        restored.apply_stored([(key, StoredValue::Int(1))]);
        assert!(!restored.smooth_scrolling);
        restored.apply_stored([(key, StoredValue::Bool(true))]);
        assert_eq!(restored, AccessibilityLocal::default());
    }

    #[test]
    fn defaults_to_on() {
        assert!(AccessibilityLocal::default().show_member_name_styles);
        let (machine, _) = fresh().split();
        assert!(machine.accessibility.show_member_name_styles);
        // It is the machine's, not the account's.
        let mut off = fresh();
        off.accessibility.show_member_name_styles = false;
        let (machine_off, account_off) = off.split();
        assert!(!machine_off.accessibility.show_member_name_styles);
        assert_eq!(account_off, fresh().split().1);
    }

    #[test]
    fn round_trips_through_settings_toml() {
        // Off is written as `show_member_name_styles = false` and read back off.
        let off = AccessibilityLocal {
            show_member_name_styles: false,
            ..AccessibilityLocal::default()
        };
        let written = off.stored();
        assert_eq!(
            written.last(),
            Some(&(NAME_STYLES, StoredValue::Bool(false))),
            "appended at the end of the table's keys"
        );
        assert_eq!(read_accessibility(written), off);
        // On, the default, is not written, and a file without it reads on.
        let on = AccessibilityLocal::default();
        let written = on.stored();
        assert!(written.iter().all(|(name, _)| *name != NAME_STYLES));
        assert_eq!(read_accessibility(written), on);
        // Through the machine's half: off survives a split and a join, and reads back.
        let mut settings = fresh();
        settings.accessibility.show_member_name_styles = false;
        let (machine, account) = settings.clone().split();
        let read = read_accessibility(machine.accessibility.stored());
        assert!(!read.show_member_name_styles);
        assert_eq!(LocalSettings::join(machine, account), settings);
        // A value of another type keeps the setting, as every key of the table.
        let kept = read_accessibility(vec![(NAME_STYLES, StoredValue::Int(0))]);
        assert!(kept.show_member_name_styles);
        // Name styles is the table's sixth, community tags seventh and smooth scrolling eighth.
        assert_eq!(AccessibilityKey::ALL.len(), 8);
        assert_eq!(
            AccessibilityKey::parse(NAME_STYLES),
            Some(AccessibilityKey::ShowMemberNameStyles)
        );
        // "Show community tags" follows the same rule: written only while off.
        let tags = AccessibilityLocal {
            show_community_tags: false,
            ..AccessibilityLocal::default()
        };
        let written = tags.stored();
        assert_eq!(
            written.last(),
            Some(&("show_community_tags", StoredValue::Bool(false)))
        );
        assert_eq!(read_accessibility(written), tags);
        assert!(
            AccessibilityLocal::default()
                .stored()
                .iter()
                .all(|(name, _)| *name != "show_community_tags")
        );
    }

    #[test]
    fn old_settings_file_without_key_reads_on() {
        // The `[accessibility]` table of a file from before the key (`fixtures/io_baseline`),
        // with every other switch away from its default.
        let old = vec![
            (
                "keep_animated_emoji_under_reduced_motion",
                StoredValue::Bool(true),
            ),
            (
                "keep_gif_auto_play_under_reduced_motion",
                StoredValue::Bool(true),
            ),
            (
                "keep_sticker_animation_under_reduced_motion",
                StoredValue::Bool(true),
            ),
            ("reduced_motion", StoredValue::Bool(true)),
            ("sync_reduced_motion", StoredValue::Bool(false)),
        ];
        let read = read_accessibility(old.clone());
        assert!(read.show_member_name_styles);
        assert!(read.reduced_motion && read.keep_sticker_animation);
        // A default table is written with exactly the keys it had before (so
        // `io_baseline_is_unchanged` holds with its fixture unchanged).
        let mut names: Vec<&str> = AccessibilityLocal::default()
            .stored()
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        names.sort_unstable();
        let mut old_names: Vec<&str> = old.into_iter().map(|(name, _)| name).collect();
        old_names.sort_unstable();
        assert_eq!(names, old_names);
    }

    #[test]
    fn set_show_member_name_styles_writes_the_machine_settings() {
        use crate::persist::PersistResult;
        use crate::{App, CoreConfig, CoreEvent, Effect, UserAction};

        // A local instance: nothing here may name the live one.
        let mut app = App::new(CoreConfig::new(
            Url::parse("http://127.0.0.1:8001/").expect("a URL"),
        ));
        app.apply(CoreEvent::Persisted(PersistResult::Loaded {
            token: None,
            settings: fresh(),
            cached_ready: None,
        }));
        let saved = |effects: &[Effect]| {
            effects.iter().rev().find_map(|effect| match effect {
                Effect::Persist(PersistOp::SaveMachineSettings(settings)) => {
                    Some(settings.accessibility.show_member_name_styles)
                }
                _ => None,
            })
        };
        assert_eq!(
            crate::machine::scope::scope(&CoreEvent::User(UserAction::SetShowMemberNameStyles(
                false
            ))),
            crate::machine::scope::Scope::Machine
        );
        let effects = app.apply(CoreEvent::User(UserAction::SetShowMemberNameStyles(false)));
        assert_eq!(saved(&effects), Some(false));
        let held = |app: &App| {
            app.machine
                .settings
                .as_ref()
                .map(|settings| settings.accessibility.show_member_name_styles)
        };
        assert_eq!(held(&app), Some(false));
        // Again: nothing changed, nothing written.
        let effects = app.apply(CoreEvent::User(UserAction::SetShowMemberNameStyles(false)));
        assert_eq!(saved(&effects), None);
        let effects = app.apply(CoreEvent::User(UserAction::SetShowMemberNameStyles(true)));
        assert_eq!(saved(&effects), Some(true));
        assert_eq!(held(&app), Some(true));
    }

    // --- "Use the system title bar" (#1500) ------------------------------------------------

    /// The key in the `[appearance]` table.
    const SYSTEM_TITLE_BAR: &str = "system_title_bar";

    fn read_appearance(entries: Vec<(&'static str, StoredValue)>) -> AppearanceLocal {
        let mut table = AppearanceLocal::default();
        table.apply_stored(entries);
        table
    }

    #[test]
    fn app_font_round_trip_keeps_unknown_and_default_values_safe() {
        use crate::settings::local::AppFontKind;
        let mut chosen =
            read_appearance(vec![("app_font", StoredValue::Text("system".to_owned()))]);
        assert_eq!(chosen.app_font, AppFontKind::System);
        assert_eq!(read_appearance(chosen.stored()), chosen);
        chosen.apply_stored([
            ("app_font", StoredValue::Text("future".to_owned())),
            ("app_font", StoredValue::Bool(false)),
        ]);
        assert_eq!(chosen.app_font, AppFontKind::System);
        chosen.apply_stored([("app_font", StoredValue::Text("fluxer_sans".to_owned()))]);
        assert_eq!(chosen, AppearanceLocal::default());
        assert!(!chosen.stored().iter().any(|(key, _)| *key == "app_font"));

        let mut settings = fresh();
        settings.appearance.app_font = AppFontKind::System;
        let (machine, account) = settings.clone().split();
        assert_eq!(machine.appearance.app_font, AppFontKind::System);
        assert_eq!(account, fresh().split().1);
        assert_eq!(LocalSettings::join(machine, account), settings);
    }

    #[test]
    fn system_title_bar_is_the_desktops_until_chosen_and_round_trips() {
        use crate::settings::local::AppearanceKey;

        // Not chosen: not written, and a file without the key reads as not chosen.
        let fresh_table = AppearanceLocal::default();
        assert_eq!(fresh_table.system_title_bar, None);
        let written = fresh_table.stored();
        assert_eq!(
            written.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
            ["zoom", "theme_sync", "local_theme"],
            "a default table is written as before the key existed"
        );
        assert_eq!(read_appearance(written), fresh_table);
        // Chosen either way: written at the end of the table and read back.
        for on in [true, false] {
            let chosen = AppearanceLocal {
                system_title_bar: Some(on),
                ..AppearanceLocal::default()
            };
            let written = chosen.stored();
            assert_eq!(
                written.last(),
                Some(&(SYSTEM_TITLE_BAR, StoredValue::Bool(on)))
            );
            assert_eq!(read_appearance(written), chosen);
        }
        // A value of another type leaves it as it was.
        assert_eq!(
            read_appearance(vec![(SYSTEM_TITLE_BAR, StoredValue::Int(1))]).system_title_bar,
            None
        );
        // The machine's, not the account's.
        let mut settings = fresh();
        settings.appearance.system_title_bar = Some(true);
        let (machine, account) = settings.clone().split();
        assert_eq!(machine.appearance.system_title_bar, Some(true));
        assert_eq!(account, fresh().split().1);
        assert_eq!(LocalSettings::join(machine, account), settings);
        assert_eq!(AppearanceKey::ALL.len(), 5);
        assert_eq!(
            AppearanceKey::parse(SYSTEM_TITLE_BAR),
            Some(AppearanceKey::SystemTitleBar)
        );
    }

    #[test]
    fn choosing_the_system_title_bar_writes_the_machine_settings() {
        use crate::persist::PersistResult;
        use crate::settings::{LocalChange, SettingsAction};
        use crate::{App, CoreConfig, CoreEvent, Effect, UserAction};

        // A local instance: nothing here may name the live one.
        let mut app = App::new(CoreConfig::new(
            Url::parse("http://127.0.0.1:8001/").expect("a URL"),
        ));
        app.apply(CoreEvent::Persisted(PersistResult::Loaded {
            token: None,
            settings: fresh(),
            cached_ready: None,
        }));
        let choose = |on| {
            CoreEvent::User(UserAction::Settings(SettingsAction::Local(
                LocalChange::SystemTitleBar(on),
            )))
        };
        assert_eq!(
            crate::machine::scope::scope(&choose(true)),
            crate::machine::scope::Scope::Machine
        );
        let saved = |effects: &[Effect]| {
            effects.iter().rev().find_map(|effect| match effect {
                Effect::Persist(PersistOp::SaveMachineSettings(settings)) => {
                    Some(settings.appearance.system_title_bar)
                }
                _ => None,
            })
        };
        let held = |app: &App| {
            app.machine
                .settings
                .as_ref()
                .map(|settings| settings.appearance.system_title_bar)
        };
        assert_eq!(held(&app), Some(None));
        let effects = app.apply(choose(true));
        assert_eq!(saved(&effects), Some(Some(true)));
        assert_eq!(held(&app), Some(Some(true)));
        let effects = app.apply(choose(false));
        assert_eq!(saved(&effects), Some(Some(false)));
        assert_eq!(held(&app), Some(Some(false)));
    }

    #[test]
    fn account_local_new_is_empty_but_for_the_instance() {
        let instance = Url::parse("http://localhost:8001/").expect("a URL");
        let local = AccountLocal::new(instance.clone());
        assert_eq!(local.instance_url, instance);
        assert_eq!(*local.participant_volumes, ParticipantVolumes::default());
        assert_eq!(*local.soundboard, SoundboardPrefs::default());
        assert_eq!(*local.stream_audio, StreamAudioPrefs::default());
        assert_eq!(*local.entrance, EntranceListenerPrefs::default());
        assert!(local.drafts.is_empty());
        assert!(local.recent_searches.is_empty());
        assert!(local.trusted_domains.is_empty());
        assert_eq!(local.forum_filters, ForumFilters::default());
        assert_eq!(*local.navigation, NavigationStored::default());
        // It is the account half of fresh settings on that instance.
        let mut settings = fresh();
        settings.instance_url = instance.clone();
        assert_eq!(settings.split().1, AccountLocal::new(instance));
    }
}

//! Every local setting survives the disk, in both layouts, with nothing lost, put back to its
//! default or moved to the wrong half: the one-account `settings.toml` (written, then
//! upgraded to the per-account layout and read back), and the per-account layout itself
//! (split, both halves written, read back and joined).
//!
//! [`every_field_set`] (in `support/every_field_set.rs`, shared with
//! `apps/flaxative/tests/logout_keeps_local_data.rs`) builds settings in which every field
//! differs from its default: every
//! `Option` is `Some`, every list and map holds something. Each struct is written as a
//! literal without `..`, so a field added to any of them does not compile here until it is
//! given a value (and so a place in these tests). The opaque tables (`[keybinds]`,
//! `[notifications.sounds]`, the forum filters) are filled through their API.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;
use std::fs;
use std::time::Duration;

use flaxative_core::chat::LocalChatSettings;
use flaxative_core::client::AccountKey;
use flaxative_core::games::settings::GamesSettings;
use flaxative_core::machine::settings::{AccountLocal, AccountRecord, AccountsStored};
use flaxative_core::overlay::settings::OverlaySettings;
use flaxative_core::persist::LocalSettings;
use flaxative_core::settings::{AccessibilityLocal, AppearanceLocal, StreamerLocal};
use flaxative_core::shell::settings::ShellSettings;
use flaxative_core::voice::{StoredValue, VoiceSettings};
use flaxative_platform::accounts::{
    AccountIdentity, load_client, save_account_local, save_machine,
};
use flaxative_platform::upgrade::{UpgradeOutcome, upgrade_if_needed};
use flaxative_platform::{Paths, settings};
use uuid::Uuid;

#[path = "support/every_field_set.rs"]
mod every_field_set;

use every_field_set::*;

/// Names of the top-level fields of [`LocalSettings`] (and of its `[chat]` table) whose
/// values differ between `a` and `b`, each with both values. Written out without `..`, so
/// a new field must be compared too.
fn differences(a: &LocalSettings, b: &LocalSettings) -> Vec<String> {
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
    } = a;
    let LocalChatSettings {
        settings: chat_settings,
        drafts,
        recent_searches,
        trusted_domains,
        hide_crosspost_nudge,
        forum_filters,
    } = &**chat;
    let mut out = Vec::new();
    fn check(out: &mut Vec<String>, name: &str, left: &dyn Debug, right: &dyn Debug, same: bool) {
        if !same {
            out.push(format!(
                "{name}:\n  expected {left:?}\n       got {right:?}"
            ));
        }
    }
    macro_rules! field {
        ($name:literal, $left:expr, $right:expr) => {
            check(&mut out, $name, &$left, &$right, $left == $right)
        };
    }
    field!("instance_url", *instance_url, b.instance_url);
    field!("installation_id", *installation_id, b.installation_id);
    field!("sidebar_width", *sidebar_width, b.sidebar_width);
    field!("window", *window, b.window);
    field!("desktop_tabs", **desktop_tabs, *b.desktop_tabs);
    field!(
        "notifications_enabled",
        *notifications_enabled,
        b.notifications_enabled
    );
    // The token is a secret: compared, not printed.
    if status_api.enabled != b.status_api.enabled || status_api.token != b.status_api.token {
        out.push("status_api".to_owned());
    }
    field!("voice", *voice, b.voice);
    field!(
        "participant_volumes",
        **participant_volumes,
        *b.participant_volumes
    );
    // Entry by entry, so a lost voice setting is named.
    let stored = |settings: &VoiceSettings| -> BTreeMap<&'static str, StoredValue> {
        settings.stored().into_iter().collect()
    };
    let (left, right) = (stored(voice_settings), stored(&b.voice_settings));
    for name in left.keys().chain(right.keys()).collect::<BTreeSet<_>>() {
        if left.get(name) != right.get(name) {
            out.push(format!(
                "voice_settings.{name}: expected {:?}, got {:?}",
                left.get(name),
                right.get(name)
            ));
        }
    }
    field!("voice_settings", **voice_settings, *b.voice_settings);
    field!("soundboard", **soundboard, *b.soundboard);
    field!("stream_audio", **stream_audio, *b.stream_audio);
    field!("entrance", **entrance, *b.entrance);
    field!("chat.settings", *chat_settings, b.chat.settings);
    field!("chat.drafts", *drafts, b.chat.drafts);
    field!(
        "chat.recent_searches",
        *recent_searches,
        b.chat.recent_searches
    );
    field!(
        "chat.trusted_domains",
        *trusted_domains,
        b.chat.trusted_domains
    );
    field!(
        "chat.hide_crosspost_nudge",
        *hide_crosspost_nudge,
        b.chat.hide_crosspost_nudge
    );
    field!("chat.forum_filters", *forum_filters, b.chat.forum_filters);
    field!("media", *media, b.media);
    field!("media_rates", *media_rates, b.media_rates);
    field!("update", *update, b.update);
    field!("navigation", **navigation, *b.navigation);
    field!("rejoin_voice", *rejoin_voice, b.rejoin_voice);
    field!(
        "utc_offset_minutes",
        *utc_offset_minutes,
        b.utc_offset_minutes
    );
    field!("shell", **shell, *b.shell);
    // The bindings are never printed (spec §12).
    if **keybinds != *b.keybinds {
        out.push("keybinds".to_owned());
    }
    field!(
        "notification_sounds",
        **notification_sounds,
        *b.notification_sounds
    );
    field!("overlay", **overlay, *b.overlay);
    field!("games", **games, *b.games);
    field!("appearance", **appearance, *b.appearance);
    field!("accessibility", **accessibility, *b.accessibility);
    field!("chat_local", **chat_local, *b.chat_local);
    field!("streamer", **streamer, *b.streamer);
    field!("read_aloud", *read_aloud, b.read_aloud);
    field!("age_block_until", *age_block_until, b.age_block_until);
    out
}

/// `expected` as a load gives it back: current UTC offset and transient split focus/layout.
/// The tab relation is persisted; focus and narrow presentation are not.
fn as_loaded(mut expected: LocalSettings) -> LocalSettings {
    expected.utc_offset_minutes =
        i16::try_from(settings::local_utc_offset_minutes()).expect("an offset");
    expected.desktop_tabs.split_focus = flaxative_core::desktop_tabs::DesktopTabSide::Left;
    expected.desktop_tabs.split_is_narrow = expected.desktop_tabs.split.is_some()
        && expected.window.w.saturating_sub(u32::from(expected.sidebar_width)).saturating_sub(120) < 560;
    expected.desktop_tabs.split_narrow_right = false;
    expected.desktop_tabs.pending_new_tab = false;
    expected
}

fn assert_same(expected: &LocalSettings, got: &LocalSettings, context: &str) {
    let differences = differences(&as_loaded(expected.clone()), got);
    assert!(
        differences.is_empty(),
        "{context}: settings lost, defaulted or moved:\n{}",
        differences.join("\n")
    );
}

fn variants() -> [(&'static str, LocalSettings); 3] {
    [
        ("every field set", every_field_set()),
        ("with the tray icon off", every_field_set_tray_off()),
        ("with the options flipped", every_field_set_flipped()),
    ]
}

#[test]
fn every_field_set_differs_from_the_defaults_and_is_already_normal() {
    let defaults = LocalSettings::new(Uuid::from_u128(1), "x".repeat(32));
    for (name, settings) in variants() {
        // Normal: a load gives it back as it is, so what a round trip changes is a loss.
        assert_eq!(settings.clone().normalized(), settings, "{name} is normal");
    }
    let settings = every_field_set();
    // Every top-level field, and every `[chat]` key, differs from its default.
    let all = differences(&defaults, &settings);
    let mut expected: Vec<&str> = vec![
        "instance_url",
        "installation_id",
        "sidebar_width",
        "window",
        "desktop_tabs",
        "notifications_enabled",
        "status_api",
        "voice",
        "participant_volumes",
        "voice_settings",
        "soundboard",
        "stream_audio",
        "entrance",
        "chat.settings",
        "chat.drafts",
        "chat.recent_searches",
        "chat.trusted_domains",
        "chat.hide_crosspost_nudge",
        "chat.forum_filters",
        "media",
        "media_rates",
        "update",
        "navigation",
        "rejoin_voice",
        "utc_offset_minutes",
        "shell",
        "keybinds",
        "notification_sounds",
        "overlay",
        "games",
        "appearance",
        "accessibility",
        "chat_local",
        "streamer",
        "read_aloud",
        "age_block_until",
    ];
    let mut named: Vec<&str> = all
        .iter()
        .filter(|line| !line.starts_with("voice_settings."))
        .map(|line| line.split(':').next().unwrap_or(line))
        .collect();
    named.sort_unstable();
    expected.sort_unstable();
    assert_eq!(named, expected);
    // Every voice setting differs, the ones written only when set among them.
    let default_voice: BTreeMap<_, _> = VoiceSettings::default().stored().into_iter().collect();
    let voice: BTreeMap<_, _> = settings.voice_settings.stored().into_iter().collect();
    for (name, value) in &default_voice {
        assert_ne!(voice.get(name), Some(value), "voice_settings.{name}");
    }
    assert!(voice.len() > default_voice.len());
    for name in [
        "stream_output_device",
        "noise_suppression",
        "stereo_microphone",
        "ptt_key",
        "screen_share_bitrate",
        "screen_share_encoder_gpu",
        "screen_share_audio_include_sources",
        "screen_share_audio_exclude_sources",
        "window_share_audio_include_sources",
        "screen_share_audio_device_id",
        "device_share_audio_include_sources",
        "device_share_audio_exclude_sources",
    ] {
        assert!(voice.contains_key(name), "{name} is written");
    }
    // And every key of the stored tables.
    let tables: [(&str, Stored, Stored); 6] = [
        (
            "shell",
            ShellSettings::default().stored(),
            settings.shell.stored(),
        ),
        (
            "overlay",
            OverlaySettings::default().stored(),
            settings.overlay.stored(),
        ),
        (
            "games",
            GamesSettings::default().stored(),
            settings.games.stored(),
        ),
        (
            "appearance",
            AppearanceLocal::default().stored(),
            settings.appearance.stored(),
        ),
        (
            "accessibility",
            AccessibilityLocal::default().stored(),
            settings.accessibility.stored(),
        ),
        (
            "streamer",
            StreamerLocal::default().stored(),
            settings.streamer.stored(),
        ),
    ];
    for (table, defaults, set) in tables {
        let set: BTreeMap<_, _> = set.into_iter().collect();
        for (name, value) in defaults {
            if table == "shell" && name == "show_tray_icon" {
                continue;
            }
            assert_ne!(set.get(name), Some(&value), "{table}.{name}");
        }
    }
}

#[test]
fn the_one_account_file_keeps_every_setting() {
    for (name, settings) in variants() {
        let dir = tempfile::tempdir().expect("temp dir");
        let paths = Paths::under(dir.path());
        settings::save(&paths, &settings).expect("settings.toml");
        assert_same(&settings, &settings::load(&paths), name);
    }
}

#[test]
fn the_upgrade_keeps_every_setting_on_its_side() {
    for (name, settings) in variants() {
        let dir = tempfile::tempdir().expect("temp dir");
        let paths = Paths::under(dir.path());
        settings::save(&paths, &settings).expect("settings.toml");
        assert!(
            matches!(upgrade_if_needed(&paths), UpgradeOutcome::Upgraded { .. }),
            "{name}"
        );
        let client = load_client(&paths).expect("the per-account layout");
        let local = client
            .locals
            .get(&AccountKey::FIRST)
            .expect("account 1")
            .clone();
        let (machine, account) = as_loaded(settings.clone()).split();
        let mut machine = machine;
        machine.utc_offset_minutes = client.machine.utc_offset_minutes;
        assert_eq!(client.machine, machine, "{name}: the machine's half");
        assert_eq!(local, account, "{name}: the account's half");
        assert_same(
            &settings,
            &LocalSettings::join(client.machine.clone(), local),
            &format!("{name}, upgraded"),
        );
        // A second start reads the same (and writes back nothing that loses it).
        let again = load_client(&paths).expect("the per-account layout");
        assert_eq!(again.machine, client.machine, "{name}: a second start");
        assert_eq!(again.locals, client.locals, "{name}: a second start");
    }
}

#[test]
fn the_per_account_layout_keeps_every_setting_on_its_side() {
    for (name, settings) in variants() {
        let dir = tempfile::tempdir().expect("temp dir");
        let paths = Paths::under(dir.path());
        let (machine, local) = settings.clone().split();
        let record = AccountRecord {
            key: AccountKey::FIRST,
            instance: local.instance_url.clone(),
            user_id: Some(USER),
            username: Some("ada".to_owned()),
            avatar: Some("a_0123".to_owned()),
            collapsed: false,
        };
        save_account_local(
            &paths,
            &AccountIdentity {
                record: record.clone(),
                released_token: false,
            },
            &local,
        )
        .expect("account.toml");
        let accounts = AccountsStored {
            accounts: vec![record],
            front: Some(AccountKey::FIRST),
            next_key: 2,
            last_instance: None,
        };
        save_machine(&paths, &machine, &accounts).expect("settings.toml");
        for start in ["first start", "second start"] {
            let client = load_client(&paths).expect("the per-account layout");
            let read = client
                .locals
                .get(&AccountKey::FIRST)
                .expect("account 1")
                .clone();
            assert_eq!(read, local, "{name}, {start}: the account's half");
            assert_same(
                &settings,
                &LocalSettings::join(client.machine.clone(), read),
                &format!("{name}, {start}"),
            );
        }
        // Each half only in its own file.
        let machine_text = fs::read_to_string(settings::file(&paths)).expect("settings.toml");
        for account_only in ["half a thought", "from:ada", "example.org", "quiet-otter"] {
            assert!(
                !machine_text.contains(account_only),
                "{name}: {account_only} not in settings.toml"
            );
        }
    }
}

/// The account's half alone: every field set (written out without `..`, so a new field
/// does not compile until it is here), written and read back.
#[test]
fn the_account_half_keeps_every_field() {
    let settings = every_field_set();
    let (_, local) = settings.split();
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
    } = &local;
    let empty = AccountLocal::new(instance_url.clone());
    assert_ne!(**participant_volumes, *empty.participant_volumes);
    assert!(!participant_volumes.volumes.is_empty() && !participant_volumes.local_mutes.is_empty());
    assert_ne!(**soundboard, *empty.soundboard);
    assert!(!soundboard.favourites.is_empty() && !soundboard.listener_mutes.is_empty());
    assert!(soundboard.synced);
    assert!(!stream_audio.entries.is_empty() && stream_audio.clock > Duration::ZERO);
    assert!(!entrance.volumes.is_empty() && !entrance.mutes.is_empty());
    assert!(!drafts.is_empty());
    assert!(!recent_searches.is_empty());
    assert!(!trusted_domains.is_empty());
    assert_ne!(*forum_filters, empty.forum_filters);
    assert!(
        !navigation.selected_channels.is_empty()
            && !navigation.recent_visits.is_empty()
            && navigation.last_location.is_some()
    );

    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    let record = AccountRecord {
        key: AccountKey::FIRST,
        instance: instance_url.clone(),
        user_id: Some(USER),
        username: None,
        avatar: None,
        collapsed: false,
    };
    save_account_local(
        &paths,
        &AccountIdentity {
            record: record.clone(),
            released_token: false,
        },
        &local,
    )
    .expect("account.toml");
    save_machine(
        &paths,
        &LocalSettings::new(Uuid::from_u128(5), "y".repeat(32))
            .split()
            .0,
        &AccountsStored {
            accounts: vec![record],
            front: Some(AccountKey::FIRST),
            next_key: 2,
            last_instance: None,
        },
    )
    .expect("settings.toml");
    let client = load_client(&paths).expect("the per-account layout");
    assert_eq!(client.locals.get(&AccountKey::FIRST), Some(&local));
}

//! The per-account file layout (multi-instance plan, Task 7; spec §10.1), in a temporary
//! directory: `settings.toml` with the machine's half and `[[accounts]]`,
//! `accounts/<key>/account.toml` with each account's half, `accounts/<key>/cache.sqlite3` in
//! the cache dir, and the keyring user name of one account.

use std::collections::BTreeSet;
use std::fs;
use std::time::Duration;

use flaxative_core::chat::ArchivedFilter;
use flaxative_core::chat::search::{RecentSearch, RecentSearchScope};
use flaxative_core::client::AccountKey;
use flaxative_core::machine::settings::{AccountLocal, AccountRecord, AccountsStored};
use flaxative_core::persist::{ChannelVisit, LastLocation, LocalSettings};
use flaxative_core::voice::stream::StreamAudioPref;
use flaxative_platform::accounts::{
    AccountIdentity, account_cache_dir, account_config_dir, load_client, remove_account_files,
    save_account_local, save_machine,
};
use flaxative_platform::secrets::{account_entry_user, instance_entry_user};
use flaxative_platform::{Cache, Paths, settings};
use fluxer_proto::Snowflake;
use fluxer_proto::stream::{StreamKey, StreamScope};
use url::Url;
use uuid::Uuid;

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const USER: Snowflake = Snowflake(1_554_240_000_000_000_001);
const OTHER_USER: Snowflake = Snowflake(1_554_240_000_000_000_003);

fn paths(dir: &tempfile::TempDir) -> Paths {
    Paths::under(dir.path())
}

fn url(text: &str) -> Url {
    Url::parse(text).expect("a URL")
}

fn key(n: u32) -> AccountKey {
    AccountKey::from_stored(n).expect("a key")
}

fn account_toml(paths: &Paths, key: AccountKey) -> std::path::PathBuf {
    account_config_dir(paths, key).join("account.toml")
}

/// An account's half with every table filled, with values that survive the load's
/// normalisation.
fn filled_local(instance: &str) -> AccountLocal {
    let mut local = AccountLocal::new(url(instance));
    local.participant_volumes.volumes.insert(OTHER_USER, 150);
    local.participant_volumes.local_mutes.insert(Snowflake(12));
    local
        .soundboard
        .favourites
        .push(format!("{}:{}", GUILD.0, 13));
    local.soundboard.listener_mutes.insert(Snowflake(14));
    local.stream_audio.clock = Duration::from_secs(3600);
    local.stream_audio.entries.insert(
        StreamKey {
            scope: StreamScope::Guild(GUILD),
            channel_id: Some(GENERAL),
            connection_id: "quiet-otter".to_owned(),
        },
        StreamAudioPref {
            volume: 50,
            muted: true,
            last_used: Duration::from_secs(3000),
        },
    );
    local.entrance.volumes.insert(OTHER_USER, 30);
    local.entrance.mutes.insert(Snowflake(18));
    local
        .drafts
        .insert(GENERAL, "half a thought\nand a line".to_owned());
    local.recent_searches.insert(
        RecentSearchScope::Guild(GUILD),
        vec![RecentSearch {
            query: "from:ada".to_owned(),
            ts: 1_763_100_000_000,
        }],
    );
    local.trusted_domains.push("example.org".to_owned());
    local
        .forum_filters
        .set(Snowflake(28), ArchivedFilter::Archived);
    local
        .navigation
        .selected_channels
        .insert(Some(GUILD), GENERAL);
    local.navigation.recent_visits.push(ChannelVisit {
        channel_id: GENERAL,
        guild_id: Some(GUILD),
        ts: 1_763_100_000_000,
    });
    local.navigation.last_location = Some(LastLocation {
        guild_id: Some(GUILD),
        channel_id: Some(GENERAL),
    });
    local
}

fn record(n: u32, instance: &str, user_id: Option<Snowflake>) -> AccountRecord {
    AccountRecord {
        key: key(n),
        instance: url(instance),
        user_id,
        username: user_id.map(|_| format!("person{n}")),
        avatar: user_id.map(|_| format!("a_{n:032x}")),
        collapsed: false,
    }
}

/// The identity an account's file is written with: `record(n, instance, user_id)`.
fn ident(n: u32, instance: &str, user_id: Option<Snowflake>) -> AccountIdentity {
    AccountIdentity {
        record: record(n, instance, user_id),
        released_token: false,
    }
}

/// The machine's half of settings that are not the defaults in any field that matters here.
fn machine() -> flaxative_core::machine::settings::MachineSettings {
    let mut settings =
        LocalSettings::new(Uuid::from_u128(7), "a-status-token-long-enough".to_owned());
    settings.sidebar_width = 300;
    settings.notifications_enabled = false;
    settings.voice.self_mute = true;
    settings.split().0
}

/// The keys of a TOML table.
fn keys(table: &toml::Table) -> BTreeSet<String> {
    table.keys().cloned().collect()
}

fn names(list: &[&str]) -> BTreeSet<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

fn parse(path: &std::path::Path) -> toml::Table {
    let text = fs::read_to_string(path).expect("the file");
    toml::from_str(&text).expect("valid TOML")
}

#[test]
fn account_toml_holds_exactly_the_account_tables() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let local = filled_local("https://fluxer.forked.io/");
    save_account_local(
        &paths,
        &ident(1, "https://fluxer.forked.io/", Some(USER)),
        &local,
    )
    .expect("save");

    let file = parse(&account_toml(&paths, AccountKey::FIRST));
    // `[account]` names the account as the list does (review of #1278, F1).
    assert_eq!(
        keys(&file),
        names(&["account", "chat", "navigation", "voice"])
    );
    assert_eq!(
        keys(file["account"].as_table().expect("a table")),
        names(&["avatar", "instance_url", "key", "user_id", "username"])
    );
    let table = |name: &str| file[name].as_table().expect("a table");
    // Today's table names: `[voice.volumes]`, `voice.local_mutes`, `[voice.soundboard]`,
    // `[voice.entrance]`, `[voice.stream_audio]`; nothing of `[voice]`'s own switches or
    // `[voice.settings]`.
    assert_eq!(
        keys(table("voice")),
        names(&[
            "cubic_volume_curve",
            "entrance",
            "local_mutes",
            "soundboard",
            "stream_audio",
            "volumes"
        ])
    );
    // `[chat] trusted_domains, forum_filters`, `[chat.drafts]`, `recent_searches`; not
    // `hide_crosspost_nudge` or `[chat.settings]`.
    assert_eq!(
        keys(table("chat")),
        names(&[
            "drafts",
            "forum_filters",
            "recent_searches",
            "trusted_domains"
        ])
    );
    assert_eq!(
        keys(table("navigation")),
        names(&["last_location", "recent_visits", "selected_channels"])
    );
    assert_eq!(
        table("chat")["drafts"][GENERAL.0.to_string().as_str()].as_str(),
        Some("half a thought\nand a line")
    );

    // It reads back as it was written.
    let accounts = AccountsStored {
        accounts: vec![record(1, "https://fluxer.forked.io/", Some(USER))],
        front: Some(AccountKey::FIRST),
        next_key: 2,
        last_instance: None,
    };
    save_machine(&paths, &machine(), &accounts).expect("save machine");
    let stored = load_client(&paths).expect("the new layout");
    assert_eq!(stored.locals.get(&AccountKey::FIRST), Some(&local));
    assert_eq!(stored.locals.len(), 1);

    // An empty account's file has no table at all but `[voice]`'s always-written ones.
    save_account_local(
        &paths,
        &ident(2, "http://localhost:4567/", None),
        &AccountLocal::new(url("http://localhost:4567/")),
    )
    .expect("save");
    let empty = parse(&account_toml(&paths, key(2)));
    assert!(!empty.contains_key("chat"), "{empty:?}");
    for name in ["volumes", "local_mutes", "entrance"] {
        assert!(!empty["voice"].as_table().expect("voice").contains_key(name));
    }
}

#[test]
fn machine_settings_toml_has_no_account_table() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let accounts = AccountsStored {
        accounts: vec![record(1, "https://fluxer.forked.io/", Some(USER))],
        front: Some(AccountKey::FIRST),
        next_key: 2,
        last_instance: None,
    };
    // The machine half of settings that had every account table filled.
    let mut full = LocalSettings::join(machine(), filled_local("https://fluxer.forked.io/"));
    full.chat.hide_crosspost_nudge = true;
    let (machine, _) = full.split();
    save_machine(&paths, &machine, &accounts).expect("save");

    let file = parse(&settings::file(&paths));
    for gone in ["instance_url", "navigation"] {
        assert!(!file.contains_key(gone), "settings.toml has {gone}");
    }
    let voice = file["voice"].as_table().expect("[voice]");
    assert_eq!(
        keys(voice),
        names(&["cubic_volume_curve", "self_deaf", "self_mute", "settings"]),
        "only the machine's voice values"
    );
    let chat = file["chat"].as_table().expect("[chat]");
    for gone in [
        "drafts",
        "trusted_domains",
        "recent_searches",
        "forum_filters",
    ] {
        assert!(!chat.contains_key(gone), "[chat] has {gone}");
    }
    assert_eq!(chat["hide_crosspost_nudge"].as_bool(), Some(true));
    assert!(chat.contains_key("settings"));
    // The machine tables are all there.
    for kept in [
        "installation_id",
        "sidebar_width",
        "notifications_enabled",
        "window",
        "status_api",
        "media",
        "update",
        "shell",
        "keybinds",
        "notifications",
        "overlay",
        "games",
        "appearance",
        "accessibility",
        "streamer",
        "accounts",
        "front",
        "next_account_key",
    ] {
        assert!(file.contains_key(kept), "settings.toml lacks {kept}");
    }

    // And the machine's half reads back unchanged.
    let stored = load_client(&paths).expect("the new layout");
    let mut expected = machine.clone();
    expected.utc_offset_minutes = stored.machine.utc_offset_minutes;
    assert_eq!(stored.machine, expected);
}

#[test]
fn accounts_round_trip_in_order_with_front_and_next_key() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    // Not in key order: the list's order is the rail's.
    let accounts = AccountsStored {
        accounts: vec![
            record(3, "http://localhost:4567/", Some(OTHER_USER)),
            record(1, "https://fluxer.forked.io/", Some(USER)),
            record(4, "https://fluxer.forked.io/", None),
        ],
        front: Some(key(1)),
        next_key: 7,
        last_instance: None,
    };
    save_machine(&paths, &machine(), &accounts).expect("save");

    let stored = load_client(&paths).expect("the new layout");
    assert_eq!(stored.accounts, accounts);
    // No account file yet: each account's half is empty but for its instance.
    assert_eq!(
        stored.locals.keys().copied().collect::<Vec<_>>(),
        vec![key(1), key(3), key(4)]
    );
    assert_eq!(
        stored.locals[&key(3)],
        AccountLocal::new(url("http://localhost:4567/"))
    );

    let file = parse(&settings::file(&paths));
    assert_eq!(file["next_account_key"].as_integer(), Some(7));
    assert_eq!(file["front"].as_integer(), Some(1));
    let first = file["accounts"].as_array().expect("[[accounts]]")[0]
        .as_table()
        .expect("a table");
    assert_eq!(first["key"].as_integer(), Some(3));
    assert_eq!(
        first["instance_url"].as_str(),
        Some("http://localhost:4567/")
    );
    assert_eq!(
        first["user_id"].as_str(),
        Some(OTHER_USER.0.to_string().as_str())
    );

    // Every account removed: still the new layout, and keys are not handed out again.
    let none_left = AccountsStored {
        accounts: Vec::new(),
        front: None,
        next_key: 7,
        last_instance: None,
    };
    save_machine(&paths, &machine(), &none_left).expect("save");
    let stored = load_client(&paths).expect("still the new layout");
    assert_eq!(stored.accounts, none_left);
    assert!(stored.locals.is_empty());
}

/// #1576: a collapsed rail group is kept with its account's `[[accounts]]` entry in
/// `settings.toml` (the machine's, never synced) as `collapsed = true`; an open one writes
/// nothing, and a value that is not `true` reads as open.
#[test]
fn collapsed_rail_groups_round_trip_in_the_account_list() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let mut collapsed = record(2, "http://localhost:4567/", Some(OTHER_USER));
    collapsed.collapsed = true;
    let accounts = AccountsStored {
        accounts: vec![
            record(1, "https://fluxer.forked.io/", Some(USER)),
            collapsed,
        ],
        front: Some(key(1)),
        next_key: 3,
        last_instance: None,
    };
    save_machine(&paths, &machine(), &accounts).expect("save");

    let stored = load_client(&paths).expect("the new layout");
    assert_eq!(stored.accounts, accounts);
    let file = parse(&settings::file(&paths));
    let entries = file["accounts"].as_array().expect("[[accounts]]");
    assert!(
        !entries[0]
            .as_table()
            .expect("a table")
            .contains_key("collapsed")
    );
    assert_eq!(entries[1]["collapsed"].as_bool(), Some(true));
    // The account's own file names it without `collapsed`, and is not stale for it.
    let mut named = accounts.accounts[1].clone();
    save_account_local(
        &paths,
        &AccountIdentity {
            record: named.clone(),
            released_token: false,
        },
        &AccountLocal::new(url("http://localhost:4567/")),
    )
    .expect("account file");
    let text = fs::read_to_string(account_toml(&paths, key(2))).expect("account.toml");
    assert!(!text.contains("collapsed"), "{text}");
    let stored = load_client(&paths).expect("the new layout");
    assert!(
        !stored.identity_stale.contains(&key(2)),
        "{:?}",
        stored.identity_stale
    );
    named.collapsed = false;
    assert!(named.same_identity(&accounts.accounts[1]));
    assert_ne!(named, accounts.accounts[1]);

    // A hand-edited value that is not a boolean is an open group; the entry stays.
    let text = fs::read_to_string(settings::file(&paths)).expect("settings.toml");
    fs::write(
        settings::file(&paths),
        text.replace("collapsed = true", "collapsed = \"yes\""),
    )
    .expect("write");
    let stored = load_client(&paths).expect("the new layout");
    assert_eq!(stored.accounts.accounts.len(), 2);
    assert!(
        stored
            .accounts
            .accounts
            .iter()
            .all(|record| !record.collapsed)
    );
}

#[test]
fn last_instance_is_kept_only_while_no_account_is_listed() {
    // Multi-instance plan Task 16 (review of Task 15, S1): the instance signed out of last is
    // the next start's login screen.
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let none_left = AccountsStored {
        accounts: Vec::new(),
        front: None,
        next_key: 3,
        last_instance: Some(url("http://localhost:4568/")),
    };
    save_machine(&paths, &machine(), &none_left).expect("save");
    let file = parse(&settings::file(&paths));
    assert_eq!(
        file["instance_url"].as_str(),
        Some("http://localhost:4568/")
    );
    assert_eq!(
        load_client(&paths).expect("the new layout").accounts,
        none_left
    );

    // With an account listed it is neither written nor read.
    let listed = AccountsStored {
        accounts: vec![record(1, "http://127.0.0.1:4567/", Some(USER))],
        front: Some(key(1)),
        next_key: 3,
        last_instance: Some(url("http://localhost:4568/")),
    };
    save_machine(&paths, &machine(), &listed).expect("save");
    let file = parse(&settings::file(&paths));
    assert!(file.get("instance_url").is_none(), "{file:?}");
    let stored = load_client(&paths).expect("the new layout");
    assert_eq!(stored.accounts.last_instance, None);
    assert_eq!(stored.accounts.accounts, listed.accounts);
}

#[test]
fn old_layout_and_new_install_are_not_the_new_layout() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    // A new install: no file at all, and none is written.
    assert_eq!(load_client(&paths), None);
    assert!(!settings::file(&paths).exists());
    // Today's one-account file.
    let _ = settings::load(&paths);
    assert!(settings::file(&paths).is_file());
    assert_eq!(load_client(&paths), None);
}

#[test]
fn unreadable_account_list_entries_are_dropped_and_keys_stay_unused() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    fs::create_dir_all(&paths.config_dir).expect("config dir");
    fs::write(
        settings::file(&paths),
        format!(
            "front = 9\nnext_account_key = 1\n\n\
             [[accounts]]\nkey = 2\ninstance_url = \"https://fluxer.forked.io/\"\nuser_id = \"{}\"\n\n\
             [[accounts]]\nkey = 0\ninstance_url = \"https://fluxer.forked.io/\"\n\n\
             [[accounts]]\nkey = 5\ninstance_url = \"ftp://nope\"\n\n\
             [[accounts]]\nkey = 2\ninstance_url = \"http://localhost:4567/\"\n\n\
             [[accounts]]\nkey = 4294967295\ninstance_url = \"http://localhost:4567/\"\n\n\
             [[accounts]]\nkey = 3\ninstance_url = \"http://localhost:4567/\"\nuser_id = \"me\"\nusername = 7\n",
            USER.0
        ),
    )
    .expect("write");

    let stored = load_client(&paths).expect("the new layout");
    assert_eq!(
        stored.accounts,
        AccountsStored {
            accounts: vec![
                AccountRecord {
                    key: key(2),
                    instance: url("https://fluxer.forked.io/"),
                    user_id: Some(USER),
                    username: None,
                    avatar: None,
                    collapsed: false,
                },
                AccountRecord {
                    key: key(3),
                    instance: url("http://localhost:4567/"),
                    user_id: None,
                    username: None,
                    avatar: None,
                    collapsed: false,
                },
            ],
            // `9` names no account.
            front: None,
            // Past every key in the file, whatever its `next_account_key` says: also past the
            // dropped entry's `5`, whose folders may still hold that account's files. The
            // entry keyed `u32::MAX` is dropped too: no key could follow it.
            next_key: 6,
            last_instance: None,
        }
    );
    assert!(
        !settings::file(&paths).with_extension("toml.bad").exists(),
        "an unreadable entry costs only that entry"
    );
}

#[test]
fn next_key_is_past_every_account_folder_on_disk() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    fs::create_dir_all(&paths.config_dir).expect("config dir");
    // `next_account_key` cannot be read, and the list names only account 1.
    fs::write(
        settings::file(&paths),
        "next_account_key = \"two\"\nfront = 1\n\n\
         [[accounts]]\nkey = 1\ninstance_url = \"https://fluxer.forked.io/\"\n",
    )
    .expect("write");
    // Account 3's settings and account 7's cache are still on disk.
    save_account_local(
        &paths,
        &ident(3, "https://fluxer.forked.io/", None),
        &filled_local("https://fluxer.forked.io/"),
    )
    .expect("save");
    drop(Cache::open_account(&paths, key(7)));
    // Folders that name no key do not count.
    for name in ["notes", "0", "08", "4294967295"] {
        fs::create_dir_all(paths.config_dir.join("accounts").join(name)).expect("folder");
    }

    let stored = load_client(&paths).expect("the new layout");
    // Account 3's folder names it: it is listed again (review of #1278, F1); account 7 has
    // only a cache, which names no account.
    assert_eq!(
        stored
            .accounts
            .accounts
            .iter()
            .map(|record| record.key)
            .collect::<Vec<_>>(),
        [key(1), key(3)]
    );
    assert_eq!(stored.accounts.next_key, 8);
}

#[test]
fn lost_settings_toml_with_account_folders_keeps_their_keys() {
    // Review of #1278, F1: an invalid `settings.toml` is set aside, and the account list is
    // rebuilt from the folders that name their account.
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let kept = filled_local("https://fluxer.forked.io/");
    save_account_local(
        &paths,
        &ident(1, "https://fluxer.forked.io/", Some(USER)),
        &kept,
    )
    .expect("save");
    fs::write(settings::file(&paths), "not = [toml").expect("write");

    // Not a new install: account 1's folder is there, so it is listed again, in front.
    let stored = load_client(&paths).expect("the new layout, with its list lost");
    assert_eq!(
        stored.accounts,
        AccountsStored {
            accounts: vec![record(1, "https://fluxer.forked.io/", Some(USER))],
            front: Some(key(1)),
            next_key: 2,
            last_instance: None,
        }
    );
    assert_eq!(stored.locals[&key(1)], kept);
    assert!(settings::file(&paths).with_extension("toml.bad").is_file());
    // The new file says so, and the next start reads the same.
    assert!(settings::file(&paths).is_file());
    let again = load_client(&paths).expect("the new layout");
    assert_eq!(again.accounts, stored.accounts);
    assert_eq!(again.machine, stored.machine);
    assert!(
        account_toml(&paths, key(1)).is_file(),
        "nothing of account 1 is touched"
    );

    // A missing file is the same.
    fs::remove_file(settings::file(&paths)).expect("remove");
    assert_eq!(
        load_client(&paths)
            .expect("the new layout")
            .accounts
            .next_key,
        2
    );
}

#[cfg(unix)]
#[test]
fn account_files_are_user_only_on_unix() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let accounts = AccountsStored {
        accounts: vec![record(1, "https://fluxer.forked.io/", Some(USER))],
        front: Some(AccountKey::FIRST),
        next_key: 2,
        last_instance: None,
    };
    save_machine(&paths, &machine(), &accounts).expect("save machine");
    save_account_local(
        &paths,
        &ident(1, "https://fluxer.forked.io/", Some(USER)),
        &filled_local("https://fluxer.forked.io/"),
    )
    .expect("save account");
    let cache = Cache::open_account(&paths, AccountKey::FIRST);
    assert!(!cache.is_in_memory());
    drop(cache);

    let mode =
        |path: &std::path::Path| fs::metadata(path).expect("metadata").permissions().mode() & 0o777;
    assert_eq!(mode(&settings::file(&paths)), 0o600, "settings.toml");
    assert_eq!(
        mode(&account_toml(&paths, AccountKey::FIRST)),
        0o600,
        "account.toml holds drafts"
    );
    assert_eq!(
        mode(&Cache::account_file(&paths, AccountKey::FIRST)),
        0o600,
        "the cache holds messages"
    );
}

#[test]
fn layout_paths_are_per_key() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    assert_eq!(
        account_config_dir(&paths, key(3)),
        paths.config_dir.join("accounts").join("3")
    );
    assert_eq!(
        account_cache_dir(&paths, key(3)),
        paths.cache_dir.join("accounts").join("3")
    );
    assert_eq!(
        Cache::account_file(&paths, key(3)),
        paths
            .cache_dir
            .join("accounts")
            .join("3")
            .join("cache.sqlite3")
    );
    // Today's one-account cache is not an account's.
    assert_ne!(
        Cache::account_file(&paths, AccountKey::FIRST),
        Cache::file(&paths)
    );
}

#[test]
fn remove_deletes_only_that_account() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let ready = {
        let frame: serde_json::Value =
            serde_json::from_str(include_str!("../../../fixtures/gateway/ready.json"))
                .expect("ready fixture");
        serde_json::from_value(frame["d"].clone()).expect("READY payload")
    };
    for n in [1, 2] {
        save_account_local(
            &paths,
            &ident(n, "https://fluxer.forked.io/", None),
            &filled_local("https://fluxer.forked.io/"),
        )
        .expect("save");
        Cache::open_account(&paths, key(n))
            .put_ready(&ready)
            .expect("cache");
    }
    // Today's files are not an account's either.
    let _ = settings::load(&paths);
    Cache::open(&paths).put_ready(&ready).expect("cache");

    remove_account_files(&paths, key(1)).expect("remove");

    assert!(!account_config_dir(&paths, key(1)).exists());
    assert!(!account_cache_dir(&paths, key(1)).exists());
    assert!(account_toml(&paths, key(2)).is_file());
    assert!(
        Cache::open_account(&paths, key(2))
            .get_ready()
            .expect("read")
            .is_some(),
        "the other account's cache is kept"
    );
    assert!(settings::file(&paths).is_file());
    assert!(Cache::open(&paths).get_ready().expect("read").is_some());
    // Removing an account that has no files is not an error.
    remove_account_files(&paths, key(1)).expect("remove again");
    remove_account_files(&paths, key(9)).expect("never had files");
}

#[test]
fn entry_user_includes_a_non_default_port() {
    // A scheme other than https is part of the name (#1365).
    assert_eq!(
        account_entry_user(&url("http://localhost:4567/"), USER),
        format!("http://localhost:4567#{}", USER.0)
    );
    assert_eq!(
        account_entry_user(&url("https://fluxer.forked.io/"), USER),
        format!("fluxer.forked.io#{}", USER.0)
    );
    // The scheme's default port written out is still the default.
    assert_eq!(
        account_entry_user(&url("https://fluxer.forked.io:443/"), USER),
        format!("fluxer.forked.io#{}", USER.0)
    );
    assert_eq!(
        account_entry_user(&url("https://fluxer.forked.io:8443/"), USER),
        format!("fluxer.forked.io:8443#{}", USER.0)
    );
    assert_eq!(
        account_entry_user(&url("http://127.0.0.1:4567/"), OTHER_USER),
        format!("http://127.0.0.1:4567#{}", OTHER_USER.0)
    );
}

#[test]
fn http_and_https_on_one_host_are_two_entries() {
    // #1365: an https instance keeps the name every release used (existing installations
    // find their token with no migration); the same host over http never shares it.
    for (https, http) in [
        ("https://fluxer.forked.io/", "http://fluxer.forked.io/"),
        ("https://h.example:8443/", "http://h.example:8443/"),
        ("https://127.0.0.1:4567/", "http://127.0.0.1:4567/"),
    ] {
        assert_ne!(
            instance_entry_user(&url(https)),
            instance_entry_user(&url(http))
        );
        assert_ne!(
            account_entry_user(&url(https), USER),
            account_entry_user(&url(http), USER)
        );
    }
    assert_eq!(
        instance_entry_user(&url("https://fluxer.forked.io/")),
        "fluxer.forked.io"
    );
    assert_eq!(
        instance_entry_user(&url("https://fluxer.forked.io:8443/")),
        "fluxer.forked.io:8443"
    );
    assert_eq!(
        instance_entry_user(&url("http://fluxer.forked.io/")),
        "http://fluxer.forked.io"
    );
    assert_eq!(
        instance_entry_user(&url("http://h.example:80/")),
        "http://h.example"
    );
    assert_eq!(
        instance_entry_user(&url("http://127.0.0.1:4567/")),
        "http://127.0.0.1:4567"
    );
}

#[test]
fn unknown_keys_in_account_toml_are_kept_set_aside_as_settings_toml_does() {
    // As `settings.toml`: a key this build does not know costs nothing (the file is not set
    // aside, the rest loads), and it is not written back.
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let accounts = AccountsStored {
        accounts: vec![record(1, "https://fluxer.forked.io/", Some(USER))],
        front: Some(AccountKey::FIRST),
        next_key: 2,
        last_instance: None,
    };
    save_machine(&paths, &machine(), &accounts).expect("save machine");
    let path = account_toml(&paths, AccountKey::FIRST);
    fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
    fs::write(
        &path,
        format!(
            "from_a_newer_version = true\n\n\
             [voice]\nlocal_mutes = [\"{}\"]\nlater = 3\n\n\
             [chat]\ntrusted_domains = [\"example.org\"]\nsomething_new = \"x\"\n\n\
             [chat.drafts]\n{} = \"kept\"\n\n\
             [elsewhere]\nwhat = 1\n",
            OTHER_USER.0, GENERAL.0
        ),
    )
    .expect("write");

    let stored = load_client(&paths).expect("the new layout");
    let local = &stored.locals[&AccountKey::FIRST];
    assert!(local.participant_volumes.local_mutes.contains(&OTHER_USER));
    assert_eq!(local.trusted_domains, vec!["example.org".to_owned()]);
    assert_eq!(local.drafts.get(&GENERAL).map(String::as_str), Some("kept"));
    assert_eq!(local.instance_url, url("https://fluxer.forked.io/"));
    assert!(
        !path.with_extension("toml.bad").exists(),
        "an unknown key does not set the file aside"
    );

    // The next write keeps what was read, not the keys this build does not know.
    save_account_local(
        &paths,
        &ident(1, "https://fluxer.forked.io/", Some(USER)),
        local,
    )
    .expect("save");
    let text = fs::read_to_string(&path).expect("the file");
    assert!(!text.contains("from_a_newer_version"));
    assert!(!text.contains("elsewhere"));
    assert_eq!(
        &load_client(&paths).expect("loads").locals[&AccountKey::FIRST],
        local
    );
}

#[test]
fn corrupt_account_toml_is_set_aside_and_defaults_load() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let accounts = AccountsStored {
        accounts: vec![
            record(1, "https://fluxer.forked.io/", Some(USER)),
            record(2, "http://localhost:4567/", Some(OTHER_USER)),
        ],
        front: Some(AccountKey::FIRST),
        next_key: 3,
        last_instance: None,
    };
    save_machine(&paths, &machine(), &accounts).expect("save machine");
    let kept = filled_local("http://localhost:4567/");
    save_account_local(
        &paths,
        &ident(2, "http://localhost:4567/", Some(OTHER_USER)),
        &kept,
    )
    .expect("save");
    for (text, what) in [
        (&b"this is = not [valid toml"[..], "not TOML"),
        (
            &b"[voice]\nlocal_mutes = 5\n"[..],
            "a value of the wrong type",
        ),
        (&[0xff, 0xfe, 0x00][..], "not UTF-8"),
    ] {
        let path = account_toml(&paths, AccountKey::FIRST);
        fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
        fs::write(&path, text).expect("write");

        let stored = load_client(&paths).expect("the new layout");
        assert_eq!(
            stored.locals[&AccountKey::FIRST],
            AccountLocal::new(url("https://fluxer.forked.io/")),
            "{what}: the defaults"
        );
        assert_eq!(
            fs::read(path.with_extension("toml.bad")).expect("set aside"),
            text,
            "{what}: kept aside for the user"
        );
        assert!(!path.exists(), "{what}: moved, not copied");
        // The other account is untouched.
        assert_eq!(stored.locals[&key(2)], kept, "{what}");
        assert_eq!(stored.accounts, accounts, "{what}");
    }
}

/// Writes `settings.toml` listing `listed`, and each of `folders` with its identity and a
/// filled half.
fn layout(paths: &Paths, listed: &[AccountRecord], front: u32, folders: &[AccountIdentity]) {
    let accounts = AccountsStored {
        accounts: listed.to_vec(),
        front: Some(key(front)),
        next_key: 0,
        last_instance: None,
    };
    save_machine(paths, &machine(), &accounts).expect("save machine");
    for identity in folders {
        save_account_local(
            paths,
            identity,
            &filled_local(identity.record.instance.as_str()),
        )
        .expect("save");
    }
}

#[test]
fn volume_migration_rewrites_each_legacy_half_once() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let first = ident(1, "https://one.example/", Some(USER));
    let second = ident(2, "https://two.example/", Some(USER));
    layout(
        &paths,
        &[first.record.clone(), second.record.clone()],
        1,
        &[first.clone(), second],
    );
    let machine_path = settings::file(&paths);
    let account_path = account_toml(&paths, key(1));
    for file in [&machine_path, &account_path] {
        let mut data = parse(file);
        let voice = data.get_mut("voice").unwrap().as_table_mut().unwrap();
        assert!(voice.remove("cubic_volume_curve").is_some());
        if file == &machine_path {
            let settings = voice.get_mut("settings").unwrap().as_table_mut().unwrap();
            settings.insert("input_volume".into(), toml::Value::Integer(200));
            settings.insert("output_volume".into(), toml::Value::Integer(50));
        } else {
            voice
                .get_mut("volumes")
                .unwrap()
                .as_table_mut()
                .unwrap()
                .insert(OTHER_USER.0.to_string(), toml::Value::Integer(50));
        }
        fs::write(file, toml::to_string(&data).unwrap()).unwrap();
    }

    // Generic diagnostic reads must not save the one-account projection over the list.
    let old_machine = fs::read(&machine_path).unwrap();
    let old_account = fs::read(&account_path).unwrap();
    let generic = settings::load(&paths);
    assert_eq!(generic.voice_settings.input_volume, 150);
    assert_eq!(generic.voice_settings.output_volume, 63);
    assert_eq!(fs::read(&machine_path).unwrap(), old_machine);
    assert_eq!(fs::read(&account_path).unwrap(), old_account);

    // Even generated values cannot trigger a generic single-account rewrite.
    let mut missing_id = parse(&machine_path);
    missing_id.remove("installation_id");
    fs::write(&machine_path, toml::to_string(&missing_id).unwrap()).unwrap();
    let missing_id_bytes = fs::read(&machine_path).unwrap();
    let _ = settings::load(&paths);
    assert_eq!(fs::read(&machine_path).unwrap(), missing_id_bytes);
    fs::write(&machine_path, &old_machine).unwrap();

    // A process without the instance lock sees the migrated values but does not
    // initiate a migration-only rewrite of the machine or any account.
    let read_only = flaxative_platform::accounts::load_client_with(&paths, false).expect("layout");
    assert_eq!(read_only.machine.voice_settings.input_volume, 150);
    assert_eq!(read_only.locals[&key(1)].participant_volumes.volume(OTHER_USER), 63);
    assert!(read_only.identity_stale.is_empty());
    assert_eq!(fs::read(&machine_path).unwrap(), old_machine);
    assert_eq!(fs::read(&account_path).unwrap(), old_account);

    let loaded = load_client(&paths).expect("layout");
    assert_eq!(loaded.machine.voice_settings.input_volume, 150);
    assert_eq!(loaded.machine.voice_settings.output_volume, 63);
    assert_eq!(
        parse(&machine_path)["voice"]["cubic_volume_curve"].as_bool(),
        Some(true)
    );
    assert_eq!(loaded.identity_stale, BTreeSet::from([key(1)]));
    let migrated = &loaded.locals[&key(1)];
    assert_eq!(migrated.participant_volumes.volume(OTHER_USER), 63);
    assert_eq!(
        migrated
            .stream_audio
            .entries
            .values()
            .next()
            .unwrap()
            .volume,
        63
    );
    assert_eq!(migrated.entrance.volume(OTHER_USER), 30);
    assert_eq!(
        loaded.locals[&key(2)]
            .stream_audio
            .entries
            .values()
            .next()
            .unwrap()
            .volume,
        50
    );

    // The runtime rewrites stale accounts through its normal read-only and identity guards.
    save_account_local(&paths, &first, migrated).expect("save migrated account");
    let reloaded = load_client(&paths).expect("second start");
    assert!(reloaded.identity_stale.is_empty());
    assert_eq!(reloaded.locals, loaded.locals);
    assert_eq!(
        reloaded.machine.voice_settings,
        loaded.machine.voice_settings
    );
}

fn listed_keys(stored: &flaxative_platform::accounts::StoredClient) -> Vec<u32> {
    stored
        .accounts
        .accounts
        .iter()
        .map(|record| record.key.get())
        .collect()
}

#[test]
fn accounts_the_list_lost_are_listed_again_in_key_order() {
    // Review of #1278, F1 / #1342: the list names 2 and 5 (an older build rewrote it, then an
    // upgrade added 5); the folders of 1, 3 and 4 name their accounts.
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let forked = "https://fluxer.forked.io/";
    let local = "http://localhost:4567/";
    let folders = [
        ident(1, forked, Some(USER)),
        ident(2, local, Some(USER)),
        ident(3, forked, Some(OTHER_USER)),
        ident(4, local, None),
        ident(5, forked, Some(Snowflake(77))),
    ];
    layout(
        &paths,
        &[folders[4].record.clone(), folders[1].record.clone()],
        5,
        &folders,
    );
    // A folder whose file names no account (a file of an earlier build) is not listed.
    let old = account_config_dir(&paths, key(6)).join("account.toml");
    fs::create_dir_all(old.parent().expect("a folder")).expect("folder");
    fs::write(
        &old,
        "[chat.drafts]
1 = \"x\"
",
    )
    .expect("write");

    let stored = load_client(&paths).expect("the new layout");
    // 5 and 2 keep their order; 1 goes before 5, 3 and 4 before 5 too (5 is the first
    // listed key above theirs).
    assert_eq!(listed_keys(&stored), [1, 3, 4, 5, 2]);
    assert_eq!(stored.accounts.front, Some(key(5)));
    assert_eq!(stored.accounts.next_key, 7);
    assert_eq!(stored.relisted, [key(1), key(3), key(4)]);
    for n in [1, 3, 4] {
        assert_eq!(
            stored.accounts.accounts.iter().find(|r| r.key == key(n)),
            Some(&folders[n as usize - 1].record)
        );
        assert_eq!(
            stored.locals[&key(n)],
            filled_local(folders[n as usize - 1].record.instance.as_str()),
            "account {n}'s data is kept"
        );
    }
    // Written at once: the next load lists the same, with nothing to list again.
    let again = load_client(&paths).expect("the new layout");
    assert_eq!(again.accounts, stored.accounts);
    assert!(again.relisted.is_empty());
}

/// Two different halves of one user: the older one (account 1, before a downgrade) and the
/// newer one (the upgrade's account 3, what the released build changed since).
fn two_halves(forked: &str) -> (AccountLocal, AccountLocal) {
    let mut older = AccountLocal::new(url(forked));
    older.participant_volumes.volumes.insert(OTHER_USER, 150);
    older.participant_volumes.local_mutes.insert(Snowflake(12));
    older.drafts.insert(GENERAL, "older text".to_owned());
    older
        .drafts
        .insert(Snowflake(31), "only in the older".to_owned());
    older.trusted_domains.push("older.example".to_owned());
    older.soundboard.listener_mutes.insert(Snowflake(14));
    older.entrance.mutes.insert(Snowflake(18));
    older
        .navigation
        .selected_channels
        .insert(Some(GUILD), Snowflake(41));
    let mut newer = AccountLocal::new(url(forked));
    newer.participant_volumes.volumes.insert(OTHER_USER, 40);
    newer.participant_volumes.local_mutes.insert(Snowflake(13));
    newer.drafts.insert(GENERAL, "newer text".to_owned());
    newer.trusted_domains.push("newer.example".to_owned());
    newer.entrance.mutes.insert(Snowflake(19));
    newer
        .navigation
        .selected_channels
        .insert(Some(GUILD), GENERAL);
    (older, newer)
}

/// The two halves of `two_halves` on disk: account 1 written first (older), account 3 a
/// second later (newer, the upgrade's: `released_token`); `listed` are the accounts
/// `settings.toml` names.
fn duplicate_layout(paths: &Paths, listed: &[u32]) -> (AccountLocal, AccountLocal) {
    let forked = "https://fluxer.forked.io/";
    let (older, newer) = two_halves(forked);
    let first = ident(1, forked, Some(USER));
    let upgraded = AccountIdentity {
        record: record(3, forked, Some(USER)),
        released_token: true,
    };
    // Written in the opposite order of the users' changes, as after a session of both
    // accounts: account 1 last (a navigation or identity write); neither stamped, so the
    // released profile's half is the newer (round 2, S3).
    save_account_local(paths, &upgraded, &newer).expect("save");
    save_account_local(paths, &first, &older).expect("save");
    let records: Vec<AccountRecord> = [&first, &upgraded]
        .iter()
        .filter(|identity| listed.contains(&identity.record.key.get()))
        .map(|identity| identity.record.clone())
        .collect();
    let accounts = AccountsStored {
        accounts: records,
        front: Some(key(*listed.last().expect("one listed"))),
        next_key: 0,
        last_instance: None,
    };
    save_machine(paths, &machine(), &accounts).expect("save machine");
    drop(Cache::open_account(paths, key(3)));
    (older, newer)
}

/// What the merge of `two_halves` must give: the newer half's tables, the older's draft in a
/// channel the newer has none for, and the unions of domains and mutes.
fn assert_merged(local: &AccountLocal, older: &AccountLocal, newer: &AccountLocal) {
    assert_eq!(
        local.participant_volumes.volumes,
        newer.participant_volumes.volumes
    );
    assert_eq!(
        local.participant_volumes.local_mutes,
        [Snowflake(12), Snowflake(13)].into_iter().collect()
    );
    assert_eq!(
        local.drafts.get(&GENERAL).map(String::as_str),
        Some("newer text")
    );
    assert_eq!(
        local.drafts.get(&Snowflake(31)).map(String::as_str),
        Some("only in the older")
    );
    assert_eq!(local.trusted_domains, ["newer.example", "older.example"]);
    assert_eq!(
        local.soundboard.listener_mutes,
        older.soundboard.listener_mutes
    );
    assert_eq!(
        local.entrance.mutes,
        [Snowflake(18), Snowflake(19)].into_iter().collect()
    );
    assert_eq!(local.navigation, newer.navigation);
}

#[test]
fn the_same_user_on_one_instance_is_merged_into_the_lower_key_with_the_newer_half() {
    // #1342, review of PR #1412, S2: an upgrade after a downgrade made account 3 of the
    // released build's profile, the same user on the same instance as account 1.
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let original_1 = {
        let (older, newer) = duplicate_layout(&paths, &[3]);
        let original = fs::read(account_toml(&paths, key(1))).expect("account 1");
        let original_3 = fs::read(account_toml(&paths, key(3))).expect("account 3");
        let stored = load_client(&paths).expect("the new layout");
        assert_eq!(listed_keys(&stored), [1]);
        assert_eq!(
            stored.accounts.front,
            Some(key(1)),
            "the front follows the merge"
        );
        assert_eq!(stored.released_tokens, BTreeSet::from([key(1)]));
        assert_eq!(stored.merged, [key(3)]);
        assert_merged(&stored.locals[&key(1)], &older, &newer);
        // Both originals are kept beside account 1's file.
        let dir1 = account_config_dir(&paths, key(1));
        assert_eq!(
            fs::read(dir1.join("account.toml.merged-3")).expect("copy"),
            original_3
        );
        assert_eq!(
            fs::read(dir1.join("account.toml.before-merge-3")).expect("copy"),
            original
        );
        assert!(!account_config_dir(&paths, key(3)).exists());
        assert!(!account_cache_dir(&paths, key(3)).exists());
        // The next start reads the same, merged on disk.
        let again = load_client(&paths).expect("the new layout");
        assert_eq!(again.accounts.accounts, stored.accounts.accounts);
        assert_eq!(again.accounts.next_key, 4);
        assert_merged(&again.locals[&key(1)], &older, &newer);
        original
    };
    let _ = original_1;
}

#[test]
fn the_users_last_change_decides_the_newer_half_not_the_last_write() {
    // Round 2, S3: `changed_at` (the user's own last change) decides, whatever was written
    // last. Account 1's user changed a volume after the upgrade's half was made; account 3
    // is written last (a navigation write).
    use flaxative_platform::accounts::save_account_local_changed;
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let forked = "https://fluxer.forked.io/";
    let (older, newer) = two_halves(forked);
    let first = ident(1, forked, Some(USER));
    let upgraded = AccountIdentity {
        record: record(3, forked, Some(USER)),
        released_token: true,
    };
    // Account 1's half is the one the user changed last ("older" in `two_halves` terms).
    save_account_local_changed(&paths, &first, &older, Some(2_000)).expect("save");
    save_account_local_changed(&paths, &upgraded, &newer, Some(1_000)).expect("save");
    let accounts = AccountsStored {
        accounts: vec![first.record.clone(), upgraded.record.clone()],
        front: Some(key(1)),
        next_key: 4,
        last_instance: None,
    };
    save_machine(&paths, &machine(), &accounts).expect("save machine");
    let stored = load_client(&paths).expect("merged");
    assert_eq!(listed_keys(&stored), [1]);
    let merged = &stored.locals[&key(1)];
    assert_eq!(
        merged.participant_volumes.volumes, older.participant_volumes.volumes,
        "account 1's last change wins"
    );
    assert_eq!(
        merged.drafts.get(&GENERAL).map(String::as_str),
        Some("older text")
    );
    assert_eq!(stored.changed_at.get(&key(1)), Some(&2_000));
}

#[test]
fn without_the_lock_duplicates_are_only_hidden() {
    // Round 2, N1: a process that does not hold the instance lock never merges or deletes.
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    duplicate_layout(&paths, &[1, 3]);
    let stored = flaxative_platform::accounts::load_client_with(&paths, false).expect("listed");
    assert_eq!(listed_keys(&stored), [1]);
    assert!(
        account_config_dir(&paths, key(3)).exists(),
        "nothing deleted"
    );
    assert!(
        !account_config_dir(&paths, key(1))
            .join("account.toml.merged-3")
            .exists()
    );
}

#[test]
fn listed_duplicates_are_merged_too() {
    // S5: both listed (the upgrade's record learned its user after the relisting).
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let (older, newer) = duplicate_layout(&paths, &[1, 3]);
    let stored = load_client(&paths).expect("the new layout");
    assert_eq!(listed_keys(&stored), [1]);
    assert_merged(&stored.locals[&key(1)], &older, &newer);
}

#[test]
fn a_merge_stopped_at_any_step_ends_the_same() {
    // The merge's steps: the list (without 3), the copies, account 1's file, account 3's
    // folders. Each stop leaves a state the next start merges to the same end.
    let finished = {
        let dir = tempfile::tempdir().expect("temp dir");
        let paths = paths(&dir);
        duplicate_layout(&paths, &[3]);
        let stored = load_client(&paths).expect("merged");
        (
            stored.accounts.accounts.clone(),
            stored.locals[&key(1)].clone(),
        )
    };
    // Stopped after the list was written: settings.toml names 1 only, both folders as
    // they were.
    {
        let dir = tempfile::tempdir().expect("temp dir");
        let paths = paths(&dir);
        duplicate_layout(&paths, &[3]);
        let first = record(1, "https://fluxer.forked.io/", Some(USER));
        let accounts = AccountsStored {
            accounts: vec![first],
            front: Some(key(1)),
            next_key: 4,
            last_instance: None,
        };
        save_machine(&paths, &machine(), &accounts).expect("save machine");
        let stored = load_client(&paths).expect("merged");
        assert_eq!(stored.accounts.accounts, finished.0);
        assert_eq!(stored.locals[&key(1)], finished.1, "stopped after the list");
    }
    // Stopped after account 1's file: the merged folder is still there.
    {
        let dir = tempfile::tempdir().expect("temp dir");
        let paths = paths(&dir);
        duplicate_layout(&paths, &[3]);
        let kept3 = fs::read(account_toml(&paths, key(3))).expect("account 3");
        let stored = load_client(&paths).expect("merged");
        fs::create_dir_all(account_config_dir(&paths, key(3))).expect("folder");
        fs::write(account_toml(&paths, key(3)), &kept3).expect("account 3 back");
        let copy = fs::read(account_config_dir(&paths, key(1)).join("account.toml.before-merge-3"))
            .expect("copy");
        let again = load_client(&paths).expect("merged again");
        assert_eq!(again.accounts.accounts, stored.accounts.accounts);
        assert_eq!(
            again.locals[&key(1)],
            finished.1,
            "stopped before the deletion"
        );
        assert_eq!(
            fs::read(account_config_dir(&paths, key(1)).join("account.toml.before-merge-3"))
                .expect("copy"),
            copy,
            "the copy of the original is never written over"
        );
    }
}

#[test]
fn duplicates_are_only_hidden_when_a_file_cannot_be_merged() {
    // A merge needs both files read: with the settings file lost to an I/O error nothing
    // is merged or deleted, the higher key is only left out of this run's list.
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    duplicate_layout(&paths, &[1, 3]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if fs::metadata(dir.path()).expect("metadata").uid() == 0 {
            eprintln!(
                "SKIPPED duplicates_are_only_hidden_when_a_file_cannot_be_merged: running as root"
            );
            return;
        }
        let file = settings::file(&paths);
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).expect("chmod");
        assert!(
            fs::read(&file).is_err(),
            "the file could not be made unreadable"
        );
        let stored = load_client(&paths).expect("the folders' accounts");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("chmod");
        assert!(stored.settings_unreadable);
        assert_eq!(listed_keys(&stored), [1]);
        assert!(
            account_config_dir(&paths, key(3)).exists(),
            "nothing deleted"
        );
        assert!(
            !account_config_dir(&paths, key(1))
                .join("account.toml.merged-3")
                .exists()
        );
    }
}

#[test]
fn an_unfinished_upgrades_folder_is_not_listed() {
    // N6: a folder the upgrade left at step 2 (no user, the released token) was never an
    // account of its own.
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let forked = "https://fluxer.forked.io/";
    layout(
        &paths,
        &[record(1, forked, Some(USER))],
        1,
        &[ident(1, forked, Some(USER))],
    );
    let unfinished = AccountIdentity {
        record: record(2, forked, None),
        released_token: true,
    };
    save_account_local(&paths, &unfinished, &AccountLocal::new(url(forked))).expect("save");
    let stored = load_client(&paths).expect("the new layout");
    assert_eq!(listed_keys(&stored), [1]);
    assert_eq!(stored.accounts.next_key, 3);
}

#[test]
fn a_removed_account_is_not_listed_again() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let forked = "https://fluxer.forked.io/";
    let folders = [
        ident(1, forked, Some(USER)),
        ident(2, forked, Some(OTHER_USER)),
    ];
    layout(
        &paths,
        &[folders[0].record.clone(), folders[1].record.clone()],
        1,
        &folders,
    );
    // Account 2 is removed: the list without it, then its files; a file left in its folder
    // (one that could not be deleted) does not bring it back.
    layout(&paths, &[folders[0].record.clone()], 1, &[]);
    remove_account_files(&paths, key(2)).expect("remove");
    let held = account_config_dir(&paths, key(2)).join("held-open");
    fs::create_dir_all(held.parent().expect("a folder")).expect("folder");
    fs::write(&held, "x").expect("write");

    let stored = load_client(&paths).expect("the new layout");
    assert_eq!(listed_keys(&stored), [1]);
    assert_eq!(stored.accounts.next_key, 3);
    // With the settings file lost too.
    fs::remove_file(settings::file(&paths)).expect("remove");
    assert_eq!(
        listed_keys(&load_client(&paths).expect("the new layout")),
        [1]
    );
}

#[test]
fn an_older_account_file_without_its_identity_still_loads_and_is_marked() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let forked = "https://fluxer.forked.io/";
    layout(&paths, &[record(1, forked, Some(USER))], 1, &[]);
    let path = account_toml(&paths, key(1));
    fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
    fs::write(&path, format!("[chat.drafts]\n{} = \"kept\"\n", GENERAL.0)).expect("write");

    let stored = load_client(&paths).expect("the new layout");
    assert_eq!(
        stored.locals[&key(1)]
            .drafts
            .get(&GENERAL)
            .map(String::as_str),
        Some("kept")
    );
    assert_eq!(stored.identity_stale, BTreeSet::from([key(1)]));
}

#[test]
fn a_pending_entry_is_per_account_and_never_the_instances() {
    // Review of #1278, F2.
    use flaxative_platform::secrets::pending_entry_user;
    let https = url("https://fluxer.forked.io/");
    let http = url("http://127.0.0.1:4567/");
    assert_eq!(
        pending_entry_user(&https, key(2)),
        "fluxer.forked.io#pending-2"
    );
    assert_eq!(
        pending_entry_user(&http, key(2)),
        "http://127.0.0.1:4567#pending-2"
    );
    assert_ne!(
        pending_entry_user(&https, key(2)),
        pending_entry_user(&https, key(3))
    );
    assert_ne!(
        pending_entry_user(&https, key(2)),
        instance_entry_user(&https)
    );
}

#[test]
fn the_keyring_ledger_round_trips_and_an_empty_one_is_no_file() {
    use flaxative_platform::accounts::{
        KeyringEntry, KeyringLedger, load_keyring_ledger, save_keyring_ledger,
    };
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    assert!(load_keyring_ledger(&paths).expect("no file").is_empty());
    let entry = |name: &str, n: u32| {
        KeyringEntry::new(
            name.to_owned(),
            url("http://127.0.0.1:4567/"),
            key(n),
            Some("ab".repeat(32)),
        )
    };
    let ledger = KeyringLedger {
        pending: vec![entry("http://127.0.0.1:4567#pending-2", 2)],
        forget: vec![entry("http://127.0.0.1:4567#5", 1)],
    };
    save_keyring_ledger(&paths, &ledger).expect("save");
    assert_eq!(load_keyring_ledger(&paths).expect("read"), ledger);
    let text = fs::read_to_string(paths.config_dir.join("keyring-cleanup.toml")).expect("file");
    assert!(!text.contains("flx_"), "no token in it");
    save_keyring_ledger(&paths, &KeyringLedger::default()).expect("save");
    assert!(!paths.config_dir.join("keyring-cleanup.toml").exists());
}

#[cfg(unix)]
#[test]
fn an_accounts_folder_that_cannot_be_listed_rewrites_nothing() {
    // Round 2, N6: a listing error is not "no folders": `removed_accounts` is kept and
    // nothing is rewritten.
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let dir = tempfile::tempdir().expect("temp dir");
    if fs::metadata(dir.path()).expect("metadata").uid() == 0 {
        eprintln!(
            "SKIPPED an_accounts_folder_that_cannot_be_listed_rewrites_nothing: running as root"
        );
        return;
    }
    let paths = paths(&dir);
    let forked = "https://fluxer.forked.io/";
    let accounts = AccountsStored {
        accounts: vec![record(1, forked, Some(USER))],
        front: Some(key(1)),
        next_key: 3,
        last_instance: None,
    };
    save_account_local(&paths, &ident(1, forked, Some(USER)), &filled_local(forked)).expect("save");
    save_account_local(
        &paths,
        &ident(2, forked, Some(OTHER_USER)),
        &filled_local(forked),
    )
    .expect("save");
    flaxative_platform::accounts::save_machine_with_removed(
        &paths,
        &machine(),
        &accounts,
        &BTreeSet::from([key(2)]),
    )
    .expect("save machine");
    let before = fs::read(settings::file(&paths)).expect("settings");
    let folder = paths.config_dir.join("accounts");
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o000)).expect("chmod");
    assert!(
        fs::read_dir(&folder).is_err(),
        "the folder could not be made unlistable"
    );
    let stored = load_client(&paths).expect("the new layout");
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).expect("chmod");
    assert!(stored.settings_unreadable, "treated as an unreadable input");
    assert_eq!(fs::read(settings::file(&paths)).expect("settings"), before);
    let again = load_client(&paths).expect("the new layout");
    assert_eq!(listed_keys(&again), [1], "account 2 stays removed");
}

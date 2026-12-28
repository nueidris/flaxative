//! The per-account file layout (multi-instance spec §10.1), as functions. The runtime's
//! storage (`apps/flaxative`'s `storage_rt`, plan Task 15) loads and saves through them, after
//! the upgrade ([`upgrade`](crate::upgrade), plan Task 8) has moved a one-account install's
//! files here. [`settings`](crate::settings) and [`Cache::open`](crate::Cache::open) are
//! still used where only the machine's tables are read (`--debug-info`) and for the
//! one-account load of a `--devserver` run.
//!
//! ```text
//! <config_dir>/settings.toml                  the machine's half, next_account_key, front,
//!                                             [[accounts]] (key, instance_url, user_id,
//!                                             username, avatar), in rail order
//! <config_dir>/accounts/<key>/account.toml    one account's half: today's account tables
//! <cache_dir>/accounts/<key>/cache.sqlite3    one account's cache, today's schema
//! ```
//!
//! ```toml
//! # settings.toml (the machine's tables as today, without the account's)
//! next_account_key = 3
//! front = 1
//!
//! [[accounts]]
//! key = 1
//! instance_url = "https://fluxer.example/"
//! user_id = "1554240000000000001"
//! username = "…"
//! avatar = "…"
//!
//! [[accounts]]
//! key = 2
//! instance_url = "http://localhost:4567/"
//! ```
//!
//! The account's token is in the keyring under
//! [`account_entry_user`](crate::secrets::account_entry_user). `<key>` is the
//! [`AccountKey`]'s number, never reused.
//!
//! Reading never fails, as for `settings.toml`: a missing `account.toml` is the empty half, an
//! invalid one is renamed to `account.toml.bad` and is the empty half, one that cannot be read
//! at all (an I/O error) is kept as it is and not written this run, a value that
//! cannot be read costs that value, and unknown keys are ignored.
//!
//! ## Rebuilding the list (review of #1278, F1; #1342; review of PR #1412)
//!
//! `settings.toml` is the only list of the accounts, but each `account.toml` also names its
//! account (`[account]`: key, instance URL, user id, username, avatar, as the record has them,
//! and `changed_at`, the user's own last change; written with the rest of the file, atomically). So a list that lost
//! accounts is completed from the folders at the load ([`load_client`]):
//!
//! - A folder is listed again when its `account.toml` names it (its own key) and the list
//!   does not; not when `settings.toml`'s `removed_accounts` names its key (an account
//!   removed whose folder could not be deleted, N3), nor when it is an unfinished upgrade's
//!   (no user, `released_token`, N6). A folder whose file names no account is not listed.
//! - Order: the listed accounts keep theirs; an account listed again goes before the first
//!   listed account with a higher key (keys are handed out in order), else last.
//! - The front stays the listed front; with none (a lost file) it is the first account. The
//!   next key is past every key listed and every folder.
//! - No user twice on one origin, listed or listed again (S5): the account with the lower key
//!   is kept (its folder, its keyring name, its place); its half becomes the newer of the
//!   two halves (the later `changed_at`, the user's own last change, round 2 S3; the half
//!   that has one; else the one with `released_token`; else the higher key, made later), with the older half's drafts in channels the newer has none
//!   for and the union of trusted domains and of local, soundboard and entrance mutes (S2);
//!   the front and the right to the released entry follow it. On disk, once the list is
//!   written: both original files are copied beside the kept one
//!   (`account.toml.merged-<key>`, `account.toml.before-merge-<key>`; never written over,
//!   deleted only with the kept account's folder), the kept file is written, then the other
//!   account's folders are deleted. A stop between any two steps is merged again, to the same
//!   end, at the next start.
//! - When `settings.toml` or either file could not be read, nothing is merged or deleted: the
//!   duplicate with the higher key is only left out of that run's list.
//! - The rebuilt list is written to `settings.toml` at once, unless it could not be read.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::PathBuf;

use flaxative_core::client::AccountKey;
use flaxative_core::machine::settings::{
    AccountLocal, AccountRecord, AccountsStored, MachineSettings,
};

use crate::paths::Paths;
use crate::settings::{self, SettingsError};

/// The folder of every account's files, in the config dir and in the cache dir.
const ACCOUNTS_DIR: &str = "accounts";

/// The keyring entries to look after, in the config dir ([`KeyringLedger`]).
const LEDGER_FILE: &str = "keyring-cleanup.toml";

/// Who an account folder belongs to, as its `account.toml` names it: the account's record
/// as the list has it, and whether its token may still be under the instance's entry
/// (`<host>`) a released build used. Its `Debug` shows the key only (the record names a
/// user).
#[derive(Clone, PartialEq, Eq)]
pub struct AccountIdentity {
    pub record: AccountRecord,
    /// Set by the upgrade (spec §10.4) on the account it makes of a released build's profile,
    /// cleared once that token is moved or found gone: only this account may read the
    /// instance's entry, which another account of the same instance must never take
    /// (review of #1278, F2).
    pub released_token: bool,
}

impl std::fmt::Debug for AccountIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountIdentity")
            .field("key", &self.record.key.to_string())
            .field("released_token", &self.released_token)
            .finish_non_exhaustive()
    }
}

/// Everything stored for the client in the per-account layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredClient {
    /// The machine's half of the settings (`settings.toml`).
    pub machine: MachineSettings,
    /// The accounts in rail order, the one in front, the next key.
    pub accounts: AccountsStored,
    /// Each listed account's half (`accounts/<key>/account.toml`), on the account list's
    /// instance URL.
    pub locals: BTreeMap<AccountKey, AccountLocal>,
    /// The listed accounts that may read their instance's released token entry
    /// ([`AccountIdentity::released_token`]).
    pub released_tokens: BTreeSet<AccountKey>,
    /// The listed accounts whose `account.toml` does not name them as the list does (a file
    /// of an earlier build, or none yet), or whose migrated voice sliders need saving.
    pub identity_stale: BTreeSet<AccountKey>,
    /// The accounts listed again from their folders at this load (see the module
    /// documentation), for the log.
    pub relisted: Vec<AccountKey>,
    /// `settings.toml` is there but could not be read (an I/O error, not bad content): it
    /// was neither set aside nor written, the machine's half is the defaults and the list
    /// is the folders' accounts. It must not be written this run (review of #1278, F1).
    pub settings_unreadable: bool,
    /// The listed accounts whose `account.toml` is there but could not be read: their half
    /// is empty and the file must not be written this run.
    pub unreadable_locals: BTreeSet<AccountKey>,
    /// The removed accounts whose folders may still be on disk (`removed_accounts` of
    /// `settings.toml`): never listed again; storage writes them with the list.
    pub removed: BTreeSet<AccountKey>,
    /// The accounts left out because they are the same user on the same origin as an account
    /// with a lower key (merged into it, or hidden this run when a file could not be read).
    pub merged: Vec<AccountKey>,
    /// When the user last changed each listed account's own data (`[account] changed_at`);
    /// storage writes it back with every write of the half.
    pub changed_at: BTreeMap<AccountKey, u64>,
}

/// `<config_dir>/accounts/<n>`: the folder of one account's settings.
#[must_use]
pub fn account_config_dir(paths: &Paths, key: AccountKey) -> PathBuf {
    paths
        .config_dir
        .join(ACCOUNTS_DIR)
        .join(key.get().to_string())
}

/// `<cache_dir>/accounts/<n>`: the folder of one account's cache.
#[must_use]
pub fn account_cache_dir(paths: &Paths, key: AccountKey) -> PathBuf {
    paths
        .cache_dir
        .join(ACCOUNTS_DIR)
        .join(key.get().to_string())
}

/// `<config_dir>/accounts/<n>/account.toml`.
fn account_file(paths: &Paths, key: AccountKey) -> PathBuf {
    account_config_dir(paths, key).join(settings::ACCOUNT_FILE_NAME)
}

/// The stored client; `None` when `settings.toml` has no `[[accounts]]` and no
/// `next_account_key`: an install of the one-account layout (to upgrade) or a new one (no
/// file at all, or an invalid one, set aside as [`settings::load`] does, and no account
/// folder). A file that is there but cannot be read (an I/O error) with account folders is
/// left as it is: the result is the machine's defaults and the folders' accounts,
/// [`StoredClient::settings_unreadable`], which nothing writes over this run (without account
/// folders it is `None`: the upgrade failed, see [`crate::upgrade`]). Generated machine values
/// are written back at once, as [`settings::load`] does.
///
/// The next key is also past every `accounts/<n>/` folder in the config dir and in the cache
/// dir, so a key whose files are still on disk is never handed out again. The list is
/// completed from the folders and duplicates are merged as the module documentation says;
/// the result is written to `settings.toml` at once (not when it could not be read).
#[must_use]
pub fn load_client(paths: &Paths) -> Option<StoredClient> {
    load_client_with(paths, true)
}

/// [`load_client`], by a process that holds the instance lock (`exclusive`) or not: without
/// it no duplicate is merged and no folder deleted; the duplicate with the higher key is only
/// left out of that run's list (review of PR #1412, round 2, N1).
#[must_use]
pub fn load_client_with(paths: &Paths, exclusive: bool) -> Option<StoredClient> {
    let past_folders = past_account_folders(paths);
    let mut settings_unreadable = false;
    let (machine, mut accounts, mut removed, mut changed) = match settings::load_machine(paths, exclusive) {
        settings::MachineRead::Layout(loaded) => {
            let (machine, accounts, removed) = *loaded;
            (machine, accounts, removed, false)
        }
        settings::MachineRead::NotLayout => {
            let past = past_folders?;
            if settings::file(paths).exists() {
                // A one-account file, to upgrade (`crate::upgrade` writes `accounts/1/` first).
                return None;
            }
            tracing::warn!(
                "no readable settings file, but account folders remain; listing them again"
            );
            let accounts = AccountsStored {
                accounts: Vec::new(),
                front: None,
                next_key: past,
                last_instance: None,
            };
            (settings::default_machine(), accounts, BTreeSet::new(), true)
        }
        settings::MachineRead::Unreadable => {
            // Without account folders it may be a released profile: the upgrade failed and
            // the storage runs read-only on it (review of PR #1412, S1).
            let past = past_folders?;
            // Kept as it is: the machine's defaults and the folders' accounts for this run,
            // and the file is not written (review of #1278, F1).
            settings_unreadable = true;
            let accounts = AccountsStored {
                accounts: Vec::new(),
                front: None,
                next_key: past,
                last_instance: None,
            };
            (
                settings::default_machine(),
                accounts,
                BTreeSet::new(),
                false,
            )
        }
    };
    if let Some(past) = past_folders {
        accounts.next_key = accounts.next_key.max(past);
    }
    let folders = match config_account_folders(paths) {
        Ok(folders) => {
            // A removed key whose folder is gone needs no remembering any more.
            let before = removed.len();
            removed.retain(|key| folders.contains(key));
            changed |= removed.len() != before;
            folders
        }
        Err(error) => {
            // Not "no folders": nothing is rewritten, merged or deleted this run, as for a
            // settings file that cannot be read (round 2, N6).
            tracing::warn!(%error, "cannot list the account folders; nothing is written this run");
            settings_unreadable = true;
            Vec::new()
        }
    };
    let mut reads: BTreeMap<AccountKey, settings::AccountRead> = BTreeMap::new();
    for record in &accounts.accounts {
        let read =
            settings::read_account(&account_file(paths, record.key), record.instance.clone());
        reads.insert(record.key, read);
    }
    // The folders the list does not name, read for their identity.
    let mut found = Vec::new();
    for key in folders {
        if reads.contains_key(&key) || removed.contains(&key) {
            continue;
        }
        let path = account_file(paths, key);
        if !path.is_file() {
            continue;
        }
        // The instance is the identity's; a placeholder until it is read.
        let read = settings::read_account(&path, placeholder_instance());
        match &read.identity {
            // An interrupted upgrade's half (review of PR #1412, N6): no user, the
            // released build's token; it was never an account of its own.
            Some(identity) if identity.released_token && identity.record.user_id.is_none() => {
                tracing::info!(account = %key, "an unfinished upgrade's folder is not listed");
            }
            Some(identity) if identity.record.key == key => {
                let instance = identity.record.instance.clone();
                found.push(identity.clone());
                reads.insert(
                    key,
                    settings::AccountRead {
                        local: AccountLocal {
                            instance_url: instance,
                            ..read.local
                        },
                        ..read
                    },
                );
            }
            Some(_) => {
                tracing::warn!(account = %key, "an account folder names another key; not listed");
            }
            None => {
                tracing::debug!(account = %key, "an account folder names no account; not listed");
            }
        }
    }
    let mut released: BTreeSet<AccountKey> = reads
        .iter()
        .filter(|(_, read)| {
            read.identity
                .as_ref()
                .is_some_and(|identity| identity.released_token)
        })
        .map(|(key, _)| *key)
        .collect();
    let relisted: Vec<AccountKey> = found.iter().map(|identity| identity.record.key).collect();
    if !found.is_empty() {
        changed = true;
        relist(&mut accounts, found);
        accounts.last_instance = None;
        tracing::warn!(
            relisted = ?relisted.iter().map(ToString::to_string).collect::<Vec<_>>(),
            "accounts the settings file did not list are listed again from their folders"
        );
    }
    // No user twice on one origin, listed or relisted (review of PR #1412, S5).
    let duplicates = duplicates(&accounts);
    if !duplicates.is_empty() {
        changed = true;
    }
    for (kept, merged) in &duplicates {
        accounts.accounts.retain(|record| record.key != *merged);
        if released.remove(merged) {
            released.insert(*kept);
        }
        if accounts.front == Some(*merged) {
            accounts.front = Some(*kept);
        }
    }
    keep_one_released_per_origin(&accounts, &mut released);
    if changed && accounts.front.is_none() {
        accounts.front = accounts.accounts.first().map(|record| record.key);
    }
    // Merge only on full knowledge: the list is written, and both files were read.
    let mut merged_away = Vec::new();
    for (kept, merged) in &duplicates {
        let readable = [kept, merged]
            .iter()
            .all(|key| reads.get(key).is_some_and(|read| !read.unreadable));
        if exclusive && !settings_unreadable && readable {
            merged_away.push((*kept, *merged));
        } else {
            tracing::warn!(account = %merged, "the same user as another account; hidden this run, merged at a start that holds the lock and can read and write every file");
        }
    }
    let mut written = false;
    if changed && !settings_unreadable {
        match settings::save_machine(paths, &machine, &accounts, &removed) {
            Ok(()) => written = true,
            Err(error) => tracing::warn!(%error, "cannot write the settings file"),
        }
    }
    if written {
        for (kept, merged) in merged_away {
            let Some(record) = accounts.accounts.iter().find(|r| r.key == kept).cloned() else {
                continue;
            };
            let identity = AccountIdentity {
                record,
                released_token: released.contains(&kept),
            };
            match merge_folders(paths, &identity, merged, &mut reads) {
                Ok(()) => {
                    tracing::info!(account = %kept, from = %merged, "the same user's accounts are merged")
                }
                Err(error) => {
                    tracing::warn!(account = %kept, from = %merged, %error, "cannot merge the same user's accounts; trying again at the next start");
                }
            }
        }
    }
    let mut identity_stale = BTreeSet::new();
    let mut unreadable_locals = BTreeSet::new();
    let mut locals = BTreeMap::new();
    let mut changed_at = BTreeMap::new();
    for record in &accounts.accounts {
        let read = reads.remove(&record.key);
        if let Some(at) = read.as_ref().and_then(|read| read.changed_at) {
            changed_at.insert(record.key, at);
        }
        if read.as_ref().is_some_and(|read| read.unreadable) {
            unreadable_locals.insert(record.key);
        }
        // The file names the account as the list does; the rail's `collapsed` is the list's
        // alone (#1576).
        let names_it = read
            .as_ref()
            .and_then(|read| read.identity.as_ref())
            .is_some_and(|identity| {
                identity.record.same_identity(record)
                    && identity.released_token == released.contains(&record.key)
            });
        let migrated = exclusive && read.as_ref().is_some_and(|read| read.volume_curve_stale);
        if (!names_it || migrated) && !unreadable_locals.contains(&record.key) {
            identity_stale.insert(record.key);
        }
        let local = read.map_or_else(
            || AccountLocal::new(record.instance.clone()),
            |read| read.local,
        );
        locals.insert(record.key, local);
    }
    released.retain(|key| locals.contains_key(key));
    let merged_keys: Vec<AccountKey> = duplicates.iter().map(|(_, merged)| *merged).collect();
    Some(StoredClient {
        machine,
        accounts,
        locals,
        released_tokens: released,
        identity_stale,
        settings_unreadable,
        unreadable_locals,
        removed,
        changed_at,
        relisted: relisted
            .into_iter()
            .filter(|key| !merged_keys.contains(key))
            .collect(),
        merged: merged_keys,
    })
}

/// A URL for a half read before its identity is known; replaced by the identity's.
fn placeholder_instance() -> url::Url {
    url::Url::parse("http://127.0.0.1/").expect("a valid URL")
}

/// The half of the same user from two folders (review of PR #1412, S2): the newer half's
/// tables (the one saved last), with the older half's drafts in the channels the newer has
/// none for, and the union of the trusted domains and of the local, soundboard and entrance
/// mutes.
fn merge_halves(newer: AccountLocal, older: AccountLocal) -> AccountLocal {
    let mut merged = newer;
    for (channel, draft) in older.drafts {
        merged.drafts.entry(channel).or_insert(draft);
    }
    for domain in older.trusted_domains {
        if !merged.trusted_domains.contains(&domain) {
            merged.trusted_domains.push(domain);
        }
    }
    merged
        .participant_volumes
        .local_mutes
        .extend(older.participant_volumes.local_mutes);
    merged
        .soundboard
        .listener_mutes
        .extend(older.soundboard.listener_mutes);
    merged.entrance.mutes.extend(older.entrance.mutes);
    merged
}

/// Merges the folder of `merged` into the account `identity` names (the lower key), on disk:
/// copies of both `account.toml` files are kept in the kept folder first
/// (`account.toml.merged-<merged>`, and `account.toml.before-merge-<merged>` of the kept
/// one; neither is written over once there, so a merge done again after a stop keeps the
/// originals), then the kept file is written with the merged half, then the merged account's
/// folders are deleted. A stop between any two steps leaves both accounts' data on disk, and
/// the next start does the merge again.
fn merge_folders(
    paths: &Paths,
    identity: &AccountIdentity,
    merged: AccountKey,
    reads: &mut BTreeMap<AccountKey, settings::AccountRead>,
) -> io::Result<()> {
    let kept = identity.record.key;
    let (Some(kept_read), Some(merged_read)) = (reads.get(&kept), reads.get(&merged)) else {
        return Ok(());
    };
    let keep_copy = |from: &PathBuf, name: String| -> io::Result<()> {
        let to = account_config_dir(paths, kept).join(name);
        if from.is_file() && !to.exists() {
            fs::create_dir_all(account_config_dir(paths, kept))?;
            fs::copy(from, &to)?;
            // On the disk before anything is written over or deleted (round 2, N5).
            fs::File::options().write(true).open(&to)?.sync_all()?;
            settings::sync_folder(&to);
        }
        Ok(())
    };
    keep_copy(
        &account_file(paths, merged),
        format!("{}.merged-{}", settings::ACCOUNT_FILE_NAME, merged.get()),
    )?;
    keep_copy(
        &account_file(paths, kept),
        format!(
            "{}.before-merge-{}",
            settings::ACCOUNT_FILE_NAME,
            merged.get()
        ),
    )?;
    let released = |read: &settings::AccountRead| {
        read.identity
            .as_ref()
            .is_some_and(|identity| identity.released_token)
    };
    let kept_newer = kept_is_newer(
        (kept_read.changed_at, released(kept_read)),
        (merged_read.changed_at, released(merged_read)),
    );
    let (newer, older) = if kept_newer {
        (kept_read.local.clone(), merged_read.local.clone())
    } else {
        (merged_read.local.clone(), kept_read.local.clone())
    };
    let changed_at = kept_read.changed_at.max(merged_read.changed_at);
    let mut half = merge_halves(newer, older);
    half.instance_url = identity.record.instance.clone();
    save_account_local_changed(paths, identity, &half, changed_at)
        .map_err(|error| io::Error::other(error.to_string()))?;
    if let Some(read) = reads.get_mut(&kept) {
        read.local = half;
        read.identity = Some(identity.clone());
        read.changed_at = changed_at;
    }
    remove_account_files(paths, merged)
}

/// Whether the kept half is the newer of a merge, from each half's `changed_at` (the user's
/// own last change) and whether it carries `released_token` (round 2, S3): the later
/// `changed_at` when both have one; the one that has one; else the half with
/// `released_token` (the profile the user ran on the released build); else the merged one
/// (the higher key, made later).
fn kept_is_newer(kept: (Option<u64>, bool), merged: (Option<u64>, bool)) -> bool {
    match (kept.0, merged.0) {
        (Some(kept), Some(merged)) if kept != merged => kept > merged,
        (Some(_), None) => true,
        (None, Some(_)) => false,
        _ => kept.1 && !merged.1,
    }
}

/// Lists the `found` accounts again in `accounts` (see the module documentation): each goes
/// before the first listed account with a higher key, else last.
fn relist(accounts: &mut AccountsStored, found: Vec<AccountIdentity>) {
    let relisted: BTreeSet<AccountKey> = found.iter().map(|identity| identity.record.key).collect();
    for identity in found {
        let record = identity.record;
        let at = accounts
            .accounts
            .iter()
            .position(|listed| listed.key > record.key && !relisted.contains(&listed.key))
            .unwrap_or(accounts.accounts.len());
        accounts.accounts.insert(at, record);
    }
}

/// The accounts that name the same user on the same origin as an account with a lower key:
/// (kept, merged away) pairs, the kept one the lowest key of its user. An unknown user is
/// never a duplicate.
fn duplicates(accounts: &AccountsStored) -> Vec<(AccountKey, AccountKey)> {
    let mut first: BTreeMap<(String, u64), AccountKey> = BTreeMap::new();
    let mut by_key: Vec<&AccountRecord> = accounts.accounts.iter().collect();
    by_key.sort_by_key(|record| record.key);
    let mut pairs = Vec::new();
    for record in by_key {
        let Some(user) = record.user_id else {
            continue;
        };
        let origin = record.instance.origin();
        if !origin.is_tuple() {
            continue;
        }
        match first.entry((origin.ascii_serialization(), user.0)) {
            std::collections::btree_map::Entry::Occupied(kept) => {
                pairs.push((*kept.get(), record.key));
            }
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(record.key);
            }
        }
    }
    pairs
}

/// The released token entry of an origin is the latest upgrade's: of the accounts of one
/// origin allowed to read it, only the one with the highest key keeps that right (an earlier
/// upgrade's right is stale once a later upgrade, after a downgrade, made another account).
fn keep_one_released_per_origin(accounts: &AccountsStored, released: &mut BTreeSet<AccountKey>) {
    let mut latest: BTreeMap<String, AccountKey> = BTreeMap::new();
    for record in &accounts.accounts {
        if released.contains(&record.key) {
            let origin = record.instance.origin().ascii_serialization();
            let entry = latest.entry(origin).or_insert(record.key);
            *entry = (*entry).max(record.key);
        }
    }
    released.retain(|key| latest.values().any(|kept| kept == key));
}

/// Writes `settings.toml`: the machine's half and the account list, none of an account's
/// tables. Atomic; on Unix readable by the user only.
///
/// # Errors
///
/// The folder cannot be created or the file cannot be written.
pub fn save_machine(
    paths: &Paths,
    machine: &MachineSettings,
    accounts: &AccountsStored,
) -> Result<(), SettingsError> {
    settings::save_machine(paths, machine, accounts, &BTreeSet::new())
}

/// [`save_machine`], with the keys of the removed accounts whose folders may still be on disk
/// (`removed_accounts`): the list is never rebuilt with them (review of PR #1412, N3).
///
/// # Errors
///
/// As [`save_machine`].
pub fn save_machine_with_removed(
    paths: &Paths,
    machine: &MachineSettings,
    accounts: &AccountsStored,
    removed: &BTreeSet<AccountKey>,
) -> Result<(), SettingsError> {
    settings::save_machine(paths, machine, accounts, removed)
}

/// Writes `accounts/<key>/account.toml` of the account `identity` names: its identity (the
/// list can be rebuilt from it) and its half. Atomic; on Unix readable by the user only.
///
/// # Errors
///
/// The folder cannot be created or the file cannot be written.
pub fn save_account_local(
    paths: &Paths,
    identity: &AccountIdentity,
    local: &AccountLocal,
) -> Result<(), SettingsError> {
    save_account_local_changed(paths, identity, local, None)
}

/// [`save_account_local`], with `changed_at`: when the user last changed the account's own
/// data (settings the user set, drafts, trusted domains; not an identity, right or navigation
/// rewrite), Unix seconds, written as `[account] changed_at`; `None` writes none. It decides
/// which half is newer in a merge (review of PR #1412, round 2, S3).
///
/// # Errors
///
/// As [`save_account_local`].
pub fn save_account_local_changed(
    paths: &Paths,
    identity: &AccountIdentity,
    local: &AccountLocal,
    changed_at: Option<u64>,
) -> Result<(), SettingsError> {
    settings::save_account(
        &account_file(paths, identity.record.key),
        identity,
        local,
        changed_at,
    )
}

/// Deletes one account's folders, in the config dir and in the cache dir; a folder that is
/// not there is not an error. Nothing of another account, nor `settings.toml`, is touched.
/// Its `account.toml` goes first, alone: a folder whose deletion then fails (a file held
/// open) no longer names its account, so the list is never rebuilt with it.
///
/// # Errors
///
/// A folder could not be deleted. Both are tried either way; the first error is returned.
pub fn remove_account_files(paths: &Paths, key: AccountKey) -> io::Result<()> {
    let identity = match fs::remove_file(account_file(paths, key)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    };
    let config = identity.and(remove_dir(account_config_dir(paths, key)));
    let cache = remove_dir(account_cache_dir(paths, key));
    config.and(cache)
}

/// The key past every `accounts/<n>/` folder of the config dir and the cache dir; `None`
/// when there is none. Only a folder named by a usable key, written as [`AccountKey`] writes
/// it (`7`, not `07`), counts; a folder that cannot be listed counts as none.
pub(crate) fn past_account_folders(paths: &Paths) -> Option<u32> {
    account_folders([&paths.config_dir, &paths.cache_dir])
        .into_iter()
        .map(|key| key.get() + 1)
        .max()
}

/// The keys of the `accounts/<n>/` folders of the config dir, in order; none without an
/// `accounts/` folder.
///
/// # Errors
///
/// `accounts/` is there but cannot be listed.
fn config_account_folders(paths: &Paths) -> io::Result<Vec<AccountKey>> {
    match fs::read_dir(paths.config_dir.join(ACCOUNTS_DIR)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
        Ok(_) => {}
    }
    Ok(account_folders([&paths.config_dir]).into_iter().collect())
}

/// The keys named by the `accounts/<n>/` folders of `dirs` (only a usable key written as
/// [`AccountKey`] writes it counts; a folder that cannot be listed counts as none).
fn account_folders<'a>(dirs: impl IntoIterator<Item = &'a PathBuf>) -> BTreeSet<AccountKey> {
    dirs.into_iter()
        .filter_map(|dir| fs::read_dir(dir.join(ACCOUNTS_DIR)).ok())
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?;
            let key = settings::usable_stored_key(name.parse().ok()?)?;
            (key.get().to_string() == name).then_some(key)
        })
        .collect()
}

fn remove_dir(dir: PathBuf) -> io::Result<()> {
    match fs::remove_dir_all(&dir) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// A keyring entry this client wrote and must look after: its user name, the instance its
/// token is for, the account it was the token of, and for an entry to forget what is known
/// of the token it held then. Its `Debug` shows the key only (the name holds a user id).
#[derive(Clone, PartialEq, Eq)]
pub struct KeyringEntry {
    /// The keyring user name ([`crate::secrets`]).
    pub entry: String,
    pub instance: url::Url,
    pub key: AccountKey,
    /// [`token_fingerprint`](crate::secrets::token_fingerprint) of the token the entry held
    /// when it was recorded; `None` when the keyring could not be read then. Only that token
    /// is ever revoked or cleared (review of PR #1412, M1).
    pub fingerprint: Option<String>,
    /// The day (Unix days) the entry was first recorded, and how many starts have tried to
    /// end its session: past [`FORGET_ATTEMPTS`] or [`FORGET_DAYS`] it is cleared locally
    /// without a logout (review of PR #1412, S6).
    pub first_seen_day: u64,
    pub attempts: u32,
}

/// How many starts try to end a forgotten session before its entry is cleared locally.
pub const FORGET_ATTEMPTS: u32 = 10;

/// How many days a forgotten session is tried before its entry is cleared locally.
pub const FORGET_DAYS: u64 = 30;

impl KeyringEntry {
    /// A new entry, recorded today.
    #[must_use]
    pub fn new(
        entry: String,
        instance: url::Url,
        key: AccountKey,
        fingerprint: Option<String>,
    ) -> Self {
        Self {
            entry,
            instance,
            key,
            fingerprint,
            first_seen_day: settings::now_secs() / 86_400,
            attempts: 0,
        }
    }

    /// Whether the entry is past its tries ([`FORGET_ATTEMPTS`], [`FORGET_DAYS`]) on `today`.
    #[must_use]
    pub fn given_up(&self, today: u64) -> bool {
        self.attempts >= FORGET_ATTEMPTS || today.saturating_sub(self.first_seen_day) >= FORGET_DAYS
    }
}

impl std::fmt::Debug for KeyringEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyringEntry")
            .field("key", &self.key.to_string())
            .field("attempts", &self.attempts)
            .finish_non_exhaustive()
    }
}

/// The keyring entries that may hold a token nothing else points to (review of #1278, F2 and
/// F3; PR #1412, M1), in `<config_dir>/keyring-cleanup.toml` (entry names and fingerprints,
/// never tokens; the file is deleted when both lists are empty):
///
/// - `pending`: a token saved under its account's pending name
///   ([`pending_entry_user`](crate::secrets::pending_entry_user)) before its user was known;
///   dropped once it is moved or cleared.
/// - `forget`: an entry whose token is to be revoked and cleared (a clear that failed, an
///   account removed while its token could not be read, a stale pending entry). A token
///   written under such a name afterwards removes the name from this list: it is a new token,
///   never revoked for the old one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyringLedger {
    pub pending: Vec<KeyringEntry>,
    pub forget: Vec<KeyringEntry>,
}

impl KeyringLedger {
    /// Whether nothing is to be looked after.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty() && self.forget.is_empty()
    }
}

/// The ledger as stored: empty without a file, and with one whose content cannot be read
/// (logged; an entry that cannot be read is dropped).
///
/// # Errors
///
/// The file is there but cannot be read (an I/O error): it is not to be written over, and no
/// cleanup is done this run (review of PR #1412, N1).
pub fn load_keyring_ledger(paths: &Paths) -> io::Result<KeyringLedger> {
    let path = paths.config_dir.join(LEDGER_FILE);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(KeyringLedger::default());
        }
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
            tracing::warn!("invalid keyring cleanup list; ignored");
            return Ok(KeyringLedger::default());
        }
        Err(error) => return Err(error),
    };
    let table: toml::Table = match toml::from_str(&text) {
        Ok(table) => table,
        Err(error) => {
            tracing::warn!(
                reason = error.message(),
                "invalid keyring cleanup list; ignored"
            );
            return Ok(KeyringLedger::default());
        }
    };
    let list = |name: &str| -> Vec<KeyringEntry> {
        table
            .get(name)
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                let entry = entry.as_table()?;
                let number = |name: &str| {
                    entry
                        .get(name)
                        .and_then(toml::Value::as_integer)
                        .and_then(|n| u64::try_from(n).ok())
                };
                Some(KeyringEntry {
                    entry: entry.get("entry")?.as_str()?.to_owned(),
                    instance: url::Url::parse(entry.get("instance_url")?.as_str()?).ok()?,
                    key: entry
                        .get("key")?
                        .as_integer()
                        .and_then(|n| u32::try_from(n).ok())
                        .and_then(AccountKey::from_stored)?,
                    fingerprint: entry
                        .get("fingerprint")
                        .and_then(toml::Value::as_str)
                        .map(str::to_owned),
                    first_seen_day: number("first_seen_day")
                        .unwrap_or_else(|| settings::now_secs() / 86_400),
                    attempts: number("attempts")
                        .and_then(|n| u32::try_from(n).ok())
                        .unwrap_or(0),
                })
            })
            .collect()
    };
    Ok(KeyringLedger {
        pending: list("pending"),
        forget: list("forget"),
    })
}

/// Writes the ledger atomically (mode `0600` on Unix); an empty one deletes the file.
///
/// # Errors
///
/// The file cannot be written or deleted.
pub fn save_keyring_ledger(paths: &Paths, ledger: &KeyringLedger) -> Result<(), SettingsError> {
    let path = paths.config_dir.join(LEDGER_FILE);
    if ledger.is_empty() {
        return match fs::remove_file(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(SettingsError::Io {
                path,
                source: error,
            }),
            _ => Ok(()),
        };
    }
    let list = |entries: &[KeyringEntry]| {
        toml::Value::Array(
            entries
                .iter()
                .map(|entry| {
                    let mut table = toml::Table::new();
                    table.insert("entry".to_owned(), toml::Value::String(entry.entry.clone()));
                    table.insert(
                        "instance_url".to_owned(),
                        toml::Value::String(entry.instance.to_string()),
                    );
                    table.insert(
                        "key".to_owned(),
                        toml::Value::Integer(i64::from(entry.key.get())),
                    );
                    if let Some(fingerprint) = &entry.fingerprint {
                        table.insert(
                            "fingerprint".to_owned(),
                            toml::Value::String(fingerprint.clone()),
                        );
                    }
                    table.insert(
                        "first_seen_day".to_owned(),
                        toml::Value::Integer(i64::try_from(entry.first_seen_day).unwrap_or(0)),
                    );
                    table.insert(
                        "attempts".to_owned(),
                        toml::Value::Integer(i64::from(entry.attempts)),
                    );
                    toml::Value::Table(table)
                })
                .collect(),
        )
    };
    let mut table = toml::Table::new();
    table.insert("pending".to_owned(), list(&ledger.pending));
    table.insert("forget".to_owned(), list(&ledger.forget));
    let text = toml::to_string(&table)?;
    settings::write_atomically(&path, text.as_bytes())
        .map_err(|source| SettingsError::Io { path, source })
}

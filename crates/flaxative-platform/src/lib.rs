//! Fluxer OS adapters: persistence, keyring, notifications, paths
//!
//! See `README.md` in this crate for what it does, how to use it and what it depends on.
//!
//! [`Store`] is what the runtime needs for persistence: [`Store::load`] produces the
//! [`PersistResult::Loaded`] the store expects as its first event, and [`Store::execute`]
//! carries out a [`PersistOp`]. The parts are usable on their own: [`Paths`], [`settings`],
//! [`Secrets`], [`Cache`], [`ImageCache`], [`SoundFiles`], [`ThemeFiles`], [`ThemeDownloads`]; the
//! per-account layout ([`accounts`]) and the upgrade to it ([`upgrade`]). [`notify`] shows the desktop notifications the
//! store asks for. For text chat: [`RfdDialogs`] (open and save dialogs), [`ArboardClipboard`]
//! (clipboard images), [`upload_files::open`] (a file to upload as a stream of chunks) and
//! [`thumbhash::decode`] (media placeholders). For presence: [`idle::system_idle`] (how long the
//! session has been idle). For calls: [`keep_awake`] (keeping the display awake while video is
//! shared or shown). For updates: [`update`] (the feed client, the
//! verified download, the install targets and how an update is applied). For the desktop
//! shell: [`desktop_entry`] (the Linux desktop entry, the URL schemes, the registry), [`single_instance`] (one client per data
//! directory, the channel from later launches), [`tray`]
//! (the tray trait, its icons and fake, the Linux StatusNotifierItem), [`autostart`] (the login
//! entry), [`badge`] (the task bar badge), [`displays`] (the displays' work areas),
//! [`notify::sound_allowed`] (whether a notification sound may play), [`shortcuts`] (the global
//! shortcut back ends' trait, key tables, fake, the Windows hooks and the X11 back end) and
//! [`activation`] (raising the window on Wayland with an activation token). For the in-game
//! overlay: [`overlay`] (the surface trait, its geometry, pixels, back-end choice, fake and
//! forbid switch). For game activity: [`games`] (the detector trait, the pure readers of
//! `/proc` and Steam's files, the fake and the forbid switch). For streaming privacy:
//! [`streamer`] (the capture-program detector over the games process reader, its fake). For
//! the window: [`window_corners`] (whether its corners may be rounded, `FLUXER_SQUARE_WINDOW`)
//! and [`display_check`] (whether there is a display to open it on, #98).

pub mod accounts;
pub mod activation;
pub mod appearance;
pub mod autostart;
pub mod badge;
pub mod cache;
pub mod clipboard;
pub mod cosmetic_fonts;
pub mod custom_notification_sounds;
pub mod decode_pool;
pub mod desktop_entry;
pub mod dialogs;
pub mod disk;
pub mod display_check;
pub mod displays;
pub mod files;
#[cfg(windows)]
pub mod fullscreen;
pub mod games;
pub mod idle;
pub mod images;
pub mod keep_awake;
pub mod media_source;
pub mod notify;
pub mod overlay;
pub mod paths;
pub mod secrets;
pub mod session_end;
pub mod settings;
pub mod shortcuts;
pub mod single_instance;
pub mod svg_guard;
pub mod template;
pub mod theme_downloads;
pub mod themes;
pub mod thumbhash;
pub mod tray;
pub mod update;
pub mod upgrade;
pub mod upload_files;
mod webp_shape;
pub mod window_corners;
// Settings plan Task 21.
pub mod streamer;

use std::sync::Arc;

use flaxative_core::persist::{LocalSettings, PersistOp, PersistResult};
use secrecy::SecretString;

pub use cache::{Cache, CacheError};
pub use clipboard::ArboardClipboard;
pub use custom_notification_sounds::{
    CustomNotificationSound, CustomNotificationSounds, CustomSoundError,
};
pub use dialogs::RfdDialogs;
pub use files::SoundFiles;
pub use images::{DEFAULT_MAX_MEM_BYTES, ImageCache, ImageCacheError};
pub use notify::{
    Clicked, NO_DESKTOP_NOTIFICATIONS_ENV, NotificationIcon, Notifier, NotifyError, OnClick,
    SilentNotifier, desktop_notifications_disabled, system_notifier,
};
pub use paths::{Migration, Paths};
pub use secrets::{KeyringStore, MemoryTokenStore, Secrets, SecretsError, TokenCall, TokenStore};
pub use settings::SettingsError;
pub use theme_downloads::ThemeDownloads;
pub use themes::ThemeFiles;

/// The name the client's directories and keyring entries are filed under.
#[cfg(not(feature = "preview"))]
pub const APP_NAME: &str = "flaxative";
/// The name the Preview build's directories and keyring entries are filed under (feature
/// `preview`, multi-instance spec §13): never the daily build's.
#[cfg(feature = "preview")]
pub const APP_NAME: &str = "flaxative-preview";

/// The name the client's directories and keyring entries were filed under before it was
/// renamed to Flaxative; [`paths::migrate_legacy`] and [`Secrets::load_token`] move them.
pub const LEGACY_APP_NAME: &str = "fluxer-native";

/// The shared product display name for this build.
pub use flaxative_core::APP_DISPLAY_NAME;

/// The selected colour app logo. The packaged Linux icon carries the same image under
/// the legacy desktop ID; individual state markers and monochrome tray modes stay intact.
pub(crate) const APP_ICON_SVG: &[u8] = include_bytes!("../../../packaging/logo/flaxative.svg");

/// The application id the desktop knows the client by: the Wayland `app_id`, the X11
/// `WM_CLASS` (instance `flaxative`, class `Flaxative`), and the basename of the desktop file
/// and the icon.
#[cfg(not(feature = "preview"))]
pub const APP_ID: &str = "flaxative";
/// The Preview build's application id (`flaxative-preview.desktop`, its icon, its window).
#[cfg(feature = "preview")]
pub const APP_ID: &str = "flaxative-preview";

/// The Windows AppUserModelID the process announces (taskbar grouping, toasts).
#[cfg(not(feature = "preview"))]
pub const WINDOWS_APP_USER_MODEL_ID: &str = "AuroraContributors.AuroraFluxer";
/// The Preview build's AppUserModelID (its own taskbar group, toasts and autostart entry).
#[cfg(feature = "preview")]
pub const WINDOWS_APP_USER_MODEL_ID: &str = "AuroraContributors.AuroraFluxerPreview";

/// A [`PersistOp`] could not be carried out. None of these stops the client: the runtime
/// logs the error and goes on (a token that could not be saved means logging in again at
/// the next start; a cache write that failed means a slower one).
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(transparent)]
    Settings(#[from] SettingsError),
    #[error(transparent)]
    Secrets(#[from] SecretsError),
    #[error(transparent)]
    Cache(#[from] CacheError),
    /// A half of the settings came to [`Store::execute`]: the file is written whole, by
    /// [`Store::save_settings`], from the halves the caller keeps (multi-instance plan,
    /// Task 5).
    #[error("a half of the settings is written with `save_settings`, joined with the other")]
    SettingsHalf,
    /// An operation of the per-account layout (the account list, the token's per-account
    /// entry) came to [`Store::execute`], the one-account store: only a client built from
    /// the per-account layout emits them, and the runtime carries them out there
    /// (multi-instance plan, Tasks 14 and 15).
    #[error("an operation of the per-account layout came to the one-account store")]
    AccountLayout,
}

/// Local storage as one object: the settings file, the keyring entry of the current
/// instance and the cache.
///
/// Keyring and file calls block; use it from a blocking thread, not the UI thread.
pub struct Store {
    paths: Paths,
    cache: Cache,
    /// Host of the instance the token belongs to; follows [`Store::save_settings`].
    instance_host: String,
    /// Where the token is kept: the OS keyring ([`KeyringStore`]) unless
    /// [`Store::load_with`] was given another.
    tokens: Arc<dyn TokenStore>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store")
            .field("paths", &self.paths)
            .field("cache", &self.cache)
            .field("instance_host", &self.instance_host)
            .finish_non_exhaustive()
    }
}

impl Store {
    /// Reads everything the store wants at startup. Never fails: missing or broken pieces
    /// come back as defaults, no token, no cached `READY` (each with a log line).
    ///
    /// The cached `READY` is only handed out together with a token: without one it is the
    /// data of an account that is no longer logged in.
    #[must_use]
    pub fn load(paths: Paths) -> (Self, PersistResult) {
        #[cfg(test)]
        let tokens = KeyringStore::mock();
        #[cfg(not(test))]
        let tokens = KeyringStore::new();
        Self::load_with(paths, Arc::new(tokens))
    }

    /// [`Store::load`] with the token kept in `tokens` instead of the OS keyring (the tests
    /// that pin what the client asks the keyring give a [`MemoryTokenStore`]).
    #[must_use]
    pub fn load_with(paths: Paths, tokens: Arc<dyn TokenStore>) -> (Self, PersistResult) {
        let settings = settings::load(&paths);
        let cache = Cache::open(&paths);
        let store = Self {
            instance_host: host_of(&settings),
            paths,
            cache,
            tokens,
        };
        let token = store.load_token();
        let cached_ready = match (&token, store.cache.get_ready()) {
            (Some(_), Ok(ready)) => ready.map(Box::new),
            (None, _) => None,
            (Some(_), Err(error)) => {
                tracing::warn!(%error, "cannot read the cached READY");
                None
            }
        };
        let loaded = PersistResult::Loaded {
            token,
            settings,
            cached_ready,
        };
        (store, loaded)
    }

    fn load_token(&self) -> Option<SecretString> {
        match self.tokens.load(&self.instance_host) {
            Ok(token) => token,
            Err(error) => {
                tracing::warn!(%error, "cannot read the session token; starting logged out");
                None
            }
        }
    }

    /// Carries out one [`PersistOp`] from an `Effect::Persist`. On success the runtime
    /// sends the returned result ([`PersistResult::Ok`], or the new token for
    /// [`PersistOp::RegenerateStatusToken`]) back as `CoreEvent::Persisted`.
    ///
    /// # Errors
    ///
    /// The file, keyring or database refused; see [`StoreError`].
    pub fn execute(&mut self, op: &PersistOp) -> Result<PersistResult, StoreError> {
        match op {
            PersistOp::SaveToken(token) => self.tokens.save(&self.instance_host, token)?,
            PersistOp::ClearToken => {
                // Both, even if the first fails: the cache is this account's data.
                let cleared = self.cache.clear();
                self.tokens.clear(&self.instance_host)?;
                cleared?;
            }
            // The runtime keeps the last of each half and writes them joined.
            PersistOp::SaveMachineSettings(_) | PersistOp::SaveAccountLocal(_) => {
                return Err(StoreError::SettingsHalf);
            }
            PersistOp::SaveAccounts(_) | PersistOp::RekeyToken { .. } => {
                return Err(StoreError::AccountLayout);
            }
            PersistOp::CacheMessages {
                channel_id,
                messages,
            } => self.cache.put_messages(*channel_id, messages)?,
            PersistOp::CacheReady(ready) => self.cache.put_ready(ready)?,
            PersistOp::Navigation(navigation) => {
                settings::save_navigation(&self.paths, navigation)?
            }
            // Nothing is written here: the store saves the settings once it has the token.
            PersistOp::RegenerateStatusToken => {
                return Ok(PersistResult::StatusToken(SecretString::from(
                    settings::new_status_token(),
                )));
            }
        }
        Ok(PersistResult::Ok)
    }

    /// Writes the settings file: the machine's half and the account's joined
    /// ([`LocalSettings::join`]), as the runtime keeps them from the
    /// [`PersistOp::SaveMachineSettings`] and [`PersistOp::SaveAccountLocal`] it carries out.
    ///
    /// # Errors
    ///
    /// The file could not be written; see [`StoreError`].
    pub fn save_settings(&mut self, settings: &LocalSettings) -> Result<(), StoreError> {
        // The store saves the settings before the token when the instance changes, so the
        // token of the next login is filed under the new host.
        self.instance_host = host_of(settings);
        settings::save(&self.paths, settings)?;
        Ok(())
    }

    /// The cache, for reading cached messages (`Cache::get_messages`).
    #[must_use]
    pub fn cache(&self) -> &Cache {
        &self.cache
    }

    /// The directories this store was loaded from.
    #[must_use]
    pub fn paths(&self) -> &Paths {
        &self.paths
    }
}

/// The keyring user name for an instance: its host, with the port when it is not the
/// scheme's default (two instances on one host are two accounts).
fn host_of(settings: &LocalSettings) -> String {
    secrets::instance_entry_user(&settings.instance_url)
}

#[cfg(test)]
mod tests {
    use fluxer_proto::{Message, ReadyPayload};
    use secrecy::ExposeSecret;
    use url::Url;

    use super::*;

    const MESSAGES_PAGE: &str = include_str!("../../../fixtures/rest/messages_page.json");
    const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
    const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";

    fn ready() -> ReadyPayload {
        let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
        serde_json::from_value(frame["d"].clone()).expect("READY payload")
    }

    /// A store in a temporary directory whose instance (and so keyring entry) is `host`:
    /// the mock keyring is shared by the tests of this binary.
    fn store_for(dir: &tempfile::TempDir, host: &str) -> (Store, PersistResult) {
        let paths = Paths::under(dir.path());
        let mut local = settings::load(&paths);
        local.instance_url = Url::parse(&format!("https://{host}")).expect("url");
        settings::save(&paths, &local).expect("save");
        Store::load(paths)
    }

    fn parts(loaded: PersistResult) -> (Option<String>, LocalSettings, Option<ReadyPayload>) {
        match loaded {
            PersistResult::Loaded {
                token,
                settings,
                cached_ready,
            } => (
                token.map(|token| token.expose_secret().to_owned()),
                settings,
                cached_ready.map(|ready| *ready),
            ),
            PersistResult::Ok | PersistResult::StatusToken(_) => panic!("expected Loaded"),
        }
    }

    #[test]
    fn app_id_is_the_windows_app_id() {
        assert_eq!(APP_ID, flaxative_ui::app::APP_ID);
        assert_eq!(APP_DISPLAY_NAME, flaxative_ui::app::TITLE);
    }

    #[test]
    fn regenerating_the_status_token_answers_with_a_fresh_one() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut store, loaded) = store_for(&dir, "token.example.org");
        let (_, settings, _) = parts(loaded);
        let mut tokens = vec![settings.status_api.token];
        for _ in 0..2 {
            match store.execute(&PersistOp::RegenerateStatusToken) {
                Ok(PersistResult::StatusToken(token)) => {
                    tokens.push(token.expose_secret().to_owned());
                }
                other => panic!("expected a new token, got {:?}", other.map(|_| ())),
            }
        }
        // 24 random bytes as base64url, different every time.
        assert!(
            tokens.iter().all(|token| token.len() == 32),
            "{}",
            tokens.len()
        );
        assert_ne!(tokens[0], tokens[1]);
        assert_ne!(tokens[1], tokens[2]);
    }

    #[test]
    fn first_start_loads_defaults_and_nothing_else() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (_store, loaded) = store_for(&dir, "first.example.org");
        let (token, settings, cached_ready) = parts(loaded);
        assert!(token.is_none());
        assert!(cached_ready.is_none());
        assert_eq!(settings.sidebar_width, 320);
    }

    #[test]
    fn what_was_persisted_is_loaded_at_the_next_start() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut store, loaded) = store_for(&dir, "restart.example.org");
        let (_, mut settings, _) = parts(loaded);
        let page: Vec<Message> = serde_json::from_str(MESSAGES_PAGE).expect("messages fixture");
        let channel_id = page[0].channel_id;

        settings.sidebar_width = 240;

        store.save_settings(&settings).expect("save settings");
        for op in [
            PersistOp::SaveToken(SecretString::from(TOKEN)),
            PersistOp::CacheReady(Box::new(ready())),
            PersistOp::CacheMessages {
                channel_id,
                messages: page.clone(),
            },
        ] {
            assert!(
                matches!(store.execute(&op), Ok(PersistResult::Ok)),
                "{op:?}"
            );
        }
        drop(store);

        let (store, loaded) = Store::load(Paths::under(dir.path()));
        let (token, loaded_settings, cached_ready) = parts(loaded);
        assert_eq!(token.as_deref(), Some(TOKEN));
        assert_eq!(loaded_settings, settings);
        assert_eq!(cached_ready, Some(ready()));
        assert_eq!(
            store
                .cache()
                .get_messages(channel_id, 50)
                .expect("get")
                .len(),
            page.len()
        );
    }

    #[test]
    fn clear_token_also_empties_the_cache() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut store, _) = store_for(&dir, "logout.example.org");
        store
            .execute(&PersistOp::SaveToken(SecretString::from(TOKEN)))
            .expect("save token");
        store
            .execute(&PersistOp::CacheReady(Box::new(ready())))
            .expect("cache ready");

        store.execute(&PersistOp::ClearToken).expect("clear");
        assert!(store.cache().get_ready().expect("get").is_none());
        drop(store);
        let (_, loaded) = Store::load(Paths::under(dir.path()));
        let (token, _, cached_ready) = parts(loaded);
        assert!(token.is_none());
        assert!(cached_ready.is_none());
    }

    #[test]
    fn cached_ready_is_withheld_without_a_token() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut store, _) = store_for(&dir, "tokenless.example.org");
        store
            .execute(&PersistOp::CacheReady(Box::new(ready())))
            .expect("cache ready");
        drop(store);
        let (_, loaded) = Store::load(Paths::under(dir.path()));
        assert!(parts(loaded).2.is_none());
    }

    #[test]
    fn store_keeps_the_token_in_the_given_token_store() {
        let dir = tempfile::tempdir().expect("temp dir");
        let paths = Paths::under(dir.path());
        let mut local = settings::load(&paths);
        local.instance_url = Url::parse("http://127.0.0.1:4567").expect("url");
        settings::save(&paths, &local).expect("save");
        let tokens = Arc::new(MemoryTokenStore::new());
        let (mut store, loaded) = Store::load_with(paths, Arc::clone(&tokens) as _);
        assert!(parts(loaded).0.is_none());
        store
            .execute(&PersistOp::SaveToken(SecretString::from(TOKEN)))
            .expect("save token");
        store.execute(&PersistOp::ClearToken).expect("clear");
        let user = "http://127.0.0.1:4567".to_owned();
        assert_eq!(
            tokens.calls(),
            [
                TokenCall::Load(user.clone()),
                TokenCall::Save(user.clone()),
                TokenCall::Clear(user),
            ]
        );
    }

    #[test]
    fn token_follows_the_instance_in_the_settings() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut store, loaded) = store_for(&dir, "old.example.org");
        let (_, mut settings, _) = parts(loaded);
        settings.instance_url = Url::parse("https://new.example.org:8443").expect("url");
        store.save_settings(&settings).expect("save settings");
        store
            .execute(&PersistOp::SaveToken(SecretString::from(TOKEN)))
            .expect("save token");

        assert!(
            Secrets::mock("old.example.org")
                .load_token()
                .expect("load")
                .is_none()
        );
        assert!(
            Secrets::mock("new.example.org:8443")
                .load_token()
                .expect("load")
                .is_some()
        );
    }
}

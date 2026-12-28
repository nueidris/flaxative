//! Personal name banners acceptance (personal name banners client plan, Task 10; spec §5,
//! §8, §9): the whole client, in-process, against the devserver. Tokens live in a
//! `MemoryTokenStore`, files under `Paths::under(tempdir)`; the voice room and sound devices
//! are the fakes. No window, keyring or desktop; nothing here names the live instance.
//!
//! The worlds:
//! - `cosmetics_accounts`: the `cosmetics` world (member cosmetics, no personal banners: the
//!   fork before this release) and `cosmetics_unsupported` beside it (upstream).
//! - `cosmetics_personal_accounts`: `cosmetics_personal` (the feature, "Quiet Room" hiding
//!   members' own banners, ada wearing an animated one) with a second login ("dora"), and the
//!   same scenario again on `localhost` as a second server.
//!
//! The window is played by [`Window`], as `flaxative_ui::app` drives it after each snapshot:
//! `Images::sync_forgotten`, `media::banners_to_request` and the restricted loads of the
//! window's `ImageCache` (the runtime's too, so `Effect::ForgetMedia` reaches it), the "Edit
//! community profile" sheet (`community_profile::{sync, update}`, the "Your banner" card's
//! messages) and Settings → Profile (`profile::sync`, `personal_banner::update`). A picked
//! file is a PNG drawn by `fluxer_devserver::images` under the test's home.
//!
//! - `upstream_and_old_fork_get_zero_personal_requests` (Review Focus 1, Charles's rule).
//! - `upload_wear_and_see_it_from_a_second_account`.
//! - `hiding_community_shows_the_fallback_to_others_and_explains_it_to_the_wearer`, with the
//!   Moderation switch off and on again in "Forked".
//! - `replaced_banner_reloads_from_the_new_url` (Review Focus 3).
//! - `delete_takes_it_off_everywhere`, from "Use in all my communities" on the Profile card.
//! - `reconnect_holds_personal_writes_until_ready` (Review Focus 1, lesson c).
//! - `resume_keeps_the_card_and_the_flags` (lesson c).
//! - `two_accounts_on_two_servers_stay_apart`.
//!
//! Every test also reads the client's whole log (`trace` for its own crates) for the banner
//! ids and hashes it met (lesson b).

#![cfg(feature = "devserver")]

use std::collections::BTreeSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use flaxative::{ClientSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::admin::{AdminAction, FieldEdit, FormAction, GuildTab};
use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::cosmetics::CosmeticsError;
use flaxative_core::menus::{self, MenuItem, MenuModel, UserMenuContext};
use flaxative_core::notif_settings::Clock;
use flaxative_core::selectors::cosmetics::{HiddenHere, PersonalCard, personal_card};
use flaxative_core::{
    AccountKey, App, Auth, ClientAction, ClientEvent, CoreEvent, SettingsTab, UserAction,
};
use flaxative_platform::media_source::MediaHttp;
use flaxative_platform::{DEFAULT_MAX_MEM_BYTES, ImageCache, MemoryTokenStore, Paths, TokenStore};
use flaxative_ui::Local;
use flaxative_ui::images::{
    FontBytes, ImageError, ImageLoader, Images, LoadedImage, Message as ImageMessage, Picture,
    RestrictedBytes, RestrictedKind,
};
use flaxative_ui::screens::main::modals::community_profile::{self, Message as Sheet};
use flaxative_ui::screens::main::personal_banner::{self, Message as Card};
use flaxative_ui::screens::main::{self, cosmetics_picker, media};
use flaxative_ui::screens::settings::profile;
use flaxative_voice::FakeRoom;
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer, DevWorlds, RequestLog, SECOND_LOGIN};
use fluxer_proto::models::{NameplateRef, Patch, PersonalNameplate, SetCosmetics};
use fluxer_proto::{Snowflake, Timestamp};
use iced::futures::future::BoxFuture;
use secrecy::SecretString;
use serde_json::Value;
use tokio::sync::mpsc;
use url::Url;

const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const SECOND: Snowflake = Snowflake(1_554_245_914_976_059_393);
/// Hides members' own banners (`nameplate_flags` bit 0); ada's, the user is a member.
const QUIET: Snowflake = Snowflake(1_554_245_914_976_059_410);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const QUIET_CHANNEL: Snowflake = Snowflake(1_554_245_923_565_994_010);
/// `demo` ("charlie"), the owner of "Forked".
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// Wears her animated personal banner in "Forked" and "Quiet Room".
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// ada's fallback in "Forked" (the instance banner "Aurora") and in "Quiet Room" ("Dunes").
const AURORA: Snowflake = Snowflake(1_560_000_000_000_000_101);
const DUNES: Snowflake = Snowflake(1_560_000_000_000_000_102);
const TIDE: Snowflake = Snowflake(1_560_000_000_000_000_103);
const ADA_BANNER: Snowflake = Snowflake(1_446_000_000_000_000_011);
const ADA_HASH: &str = "ada0c0de";
const ADA_REPLACED_HASH: &str = "ada1c0de";
/// "Forked"'s flags in the scenario: an unknown bit only, kept through every write.
const FORKED_FLAGS: u32 = 0b100;
const STEP: Duration = Duration::from_secs(30);

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

// ---------------------------------------------------------------------------------------
// The log (lesson b)

/// Everything the client logs, from every test of this binary, at `trace` for its own crates
/// (the devserver's own log is left out: it is the server).
fn logs() -> &'static Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs: Arc<Mutex<Vec<u8>>> = Arc::default();
        let writer = {
            let logs = Arc::clone(&logs);
            move || LogCapture(Arc::clone(&logs))
        };
        let filter = [
            "info",
            "fluxer_devserver=off",
            "flaxative=trace",
            "flaxative_core=trace",
            "fluxer_api=trace",
            "fluxer_gateway=trace",
            "flaxative_platform=trace",
            "flaxative_ui=trace",
            "fluxer_proto=trace",
        ]
        .join(",");
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_writer(writer)
            .with_ansi(false)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("one subscriber");
        logs
    })
}

struct LogCapture(Arc<Mutex<Vec<u8>>>);

impl Write for LogCapture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The log names none of `secrets` (banner ids and hashes the test met); it did log the run.
fn assert_log_names_none_of(secrets: &[String]) {
    let text = String::from_utf8_lossy(&logs().lock().unwrap_or_else(PoisonError::into_inner))
        .into_owned();
    assert!(text.contains("flaxative"), "the run logged nothing");
    for secret in secrets {
        // The line is shown with the id or hash masked: the test's output names none either.
        let line = text.lines().find(|line| line.contains(secret.as_str()));
        assert!(
            line.is_none(),
            "a banner id or hash in the log: {:?}",
            line.map(|line| line.replace(secret.as_str(), "<banner>"))
        );
    }
}

/// What a personal banner may never put in the log: its id and its hash (`a_` dropped).
fn secrets_of(banner: &PersonalNameplate) -> [String; 2] {
    let hash = banner.asset.as_str();
    [
        banner.id.0.to_string(),
        hash.strip_prefix("a_").unwrap_or(hash).to_owned(),
    ]
}

fn ada_secrets() -> Vec<String> {
    vec![
        ADA_BANNER.0.to_string(),
        ADA_HASH.to_owned(),
        ADA_REPLACED_HASH.to_owned(),
    ]
}

// ---------------------------------------------------------------------------------------
// What reached a world

/// A request a server without the capability must never get (Charles's rule): the slot
/// routes and the sheet's `GET …/members/@me/cosmetics`.
fn is_personal_route(method: &str, path: &str) -> bool {
    path.starts_with("/api/v1/users/@me/nameplates")
        || (method == "GET" && path.ends_with("/members/@me/cosmetics"))
}

/// The personal fields a body may carry only under `personal_nameplates_live()`.
const PERSONAL_FIELDS: [&str; 3] = [
    "personal_nameplate_id",
    "personal_nameplate",
    "nameplate_flags",
];

fn personal_fields(body: Option<&Value>) -> Vec<&'static str> {
    PERSONAL_FIELDS
        .into_iter()
        .filter(|field| body.is_some_and(|body| body.get(*field).is_some()))
        .collect()
}

/// Every personal request and every body with a personal field the world received.
fn personal_traffic(log: &RequestLog) -> Vec<String> {
    log.entries()
        .into_iter()
        .filter_map(|seen| {
            let fields = personal_fields(seen.body.as_ref());
            (is_personal_route(&seen.method, &seen.path) || !fields.is_empty())
                .then(|| format!("{} {} {fields:?}", seen.method, seen.path))
        })
        .collect()
}

/// The bodies of the user's saves in `guild` (`PUT /guilds/{g}/members/@me/cosmetics`), in
/// order, from `from` on.
fn saves(log: &RequestLog, guild: Snowflake, from: usize) -> Vec<Value> {
    let path = format!("/api/v1/guilds/{}/members/@me/cosmetics", guild.0);
    log.entries()
        .into_iter()
        .skip(from)
        .filter(|seen| seen.method == "PUT" && seen.path == path)
        .map(|seen| seen.body.unwrap_or(Value::Null))
        .collect()
}

/// The bodies of the community's `PATCH`, in order.
fn guild_patches(log: &RequestLog, guild: Snowflake) -> Vec<Value> {
    let path = format!("/api/v1/guilds/{}", guild.0);
    log.entries()
        .into_iter()
        .filter(|seen| seen.method == "PATCH" && seen.path == path)
        .map(|seen| seen.body.unwrap_or(Value::Null))
        .collect()
}

/// How many media requests named `hash`.
fn media_hits(log: &RequestLog, hash: &str) -> usize {
    log.entries()
        .iter()
        .filter(|seen| seen.path.contains("/nameplates/") && seen.path.contains(hash))
        .count()
}

// ---------------------------------------------------------------------------------------
// The rig: one client, its accounts signed in as the window signs them in

fn app_of(client: &ClientSnapshot, key: AccountKey) -> Option<&App> {
    client
        .accounts
        .iter()
        .find(|(listed, _)| *listed == key)
        .map(|(_, app)| &**app)
}

/// The account's live `READY` is in.
fn live(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. })
        && !app.stale
        && app.guilds.by_id.contains_key(&FORKED)
}

struct Rig {
    /// The UI's queue: the runtime stops when nobody holds it.
    _events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    /// The window's image cache, on the runtime's `MediaHttp`, also the runtime's (as `main`
    /// wires them): `Effect::ForgetMedia` reaches it.
    cache: ImageCache,
    home: tempfile::TempDir,
}

impl Rig {
    /// A client whose first account signs in on `first` (its update feed too).
    fn start(first: &DevServer) -> Rig {
        logs();
        let home = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let (room, _room) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let config = Config {
            update_feed_base: Some(first.update_feed().feed_base()),
            audio_null: true,
            ..Config::default()
        };
        let http = MediaHttp::new();
        let cache = ImageCache::with_http(
            home.path().join("window-cache"),
            DEFAULT_MAX_MEM_BYTES,
            &http,
        );
        let (events, _applied, handle) = Runtime::new(config, Paths::under(home.path()))
            .with_default_instance(first.instance_url.clone())
            .with_token_store(Arc::clone(&tokens) as Arc<dyn TokenStore>)
            .with_clock(Clock::Fixed(
                Timestamp::from_unix_millis(1_763_100_000_000).expect("a timestamp"),
            ))
            .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
            .with_media_http(http)
            .with_images(Arc::new(cache.clone()))
            .start();
        Rig {
            _events: events,
            handle,
            cache,
            home,
        }
    }

    async fn send(&self, event: ClientEvent) {
        self.handle
            .client_events()
            .send(event)
            .await
            .expect("the runtime is running");
    }

    async fn act(&self, key: AccountKey, action: UserAction) {
        self.send(ClientEvent::Account(key, CoreEvent::User(action)))
            .await;
    }

    async fn acts(&self, key: AccountKey, actions: Vec<UserAction>) {
        for action in actions {
            self.act(key, action).await;
        }
    }

    async fn admin(&self, key: AccountKey, action: AdminAction) {
        self.act(key, UserAction::Admin(action)).await;
    }

    fn client(&self) -> Arc<ClientSnapshot> {
        Arc::clone(&self.handle.client_snapshots().borrow())
    }

    /// The account's store now. Boxed, as every store snapshot here: a test holds many,
    /// each about 28 KiB, which a debug build's stack does not take.
    fn app(&self, key: AccountKey) -> Box<App> {
        Box::new(app_of(&self.client(), key).expect("the account").clone())
    }

    async fn wait_for(
        &self,
        what: &str,
        condition: impl Fn(&ClientSnapshot) -> bool,
    ) -> Arc<ClientSnapshot> {
        let mut snapshots = self.handle.client_snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|client| condition(client)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        Arc::clone(&snapshot)
    }

    /// Waits until `key`'s store satisfies `condition`; returns it.
    async fn wait_app(
        &self,
        key: AccountKey,
        what: &str,
        condition: impl Fn(&App) -> bool,
    ) -> Box<App> {
        let client = self
            .wait_for(what, |client| app_of(client, key).is_some_and(&condition))
            .await;
        Box::new(app_of(&client, key).expect("the account").clone())
    }

    /// Signs in as `login` on `instance`: at the login screen for the `first` account,
    /// through "Add an account" for the others. Waits for its live `READY`; returns its key.
    async fn sign_in(&self, instance: &Url, login: &str, first: bool) -> AccountKey {
        let client = if first {
            self.wait_for("the login screen", |client| {
                client.accounts.is_empty() && client.adding.is_some()
            })
            .await
        } else {
            self.send(ClientEvent::Client(ClientAction::StartAdding {
                instance: Some(instance.clone()),
            }))
            .await;
            self.wait_for("an account being added", |client| client.adding.is_some())
                .await
        };
        let adding = client.adding.as_ref().map(|(key, _)| *key).expect("adding");
        for action in [
            UserAction::SetInstance(instance.clone()),
            UserAction::SubmitLogin {
                login: login.to_owned(),
                password: SecretString::from(DEMO_PASSWORD),
            },
        ] {
            self.send(ClientEvent::Account(adding, CoreEvent::User(action)))
                .await;
        }
        self.wait_for(&format!("{login} signed in"), |client| {
            client.adding.is_none() && app_of(client, adding).is_some_and(live)
        })
        .await;
        adding
    }

    async fn front(&self, key: AccountKey) {
        self.send(ClientEvent::Client(ClientAction::BringToFront(key)))
            .await;
        self.wait_for("the account in front", |client| client.front == Some(key))
            .await;
    }

    /// Brings `key` to the front and opens `channel` of `guild`, whose member list (with the
    /// members' cosmetics) then arrives; waits for `users`' rows.
    async fn open(
        &self,
        key: AccountKey,
        guild: Snowflake,
        channel: Snowflake,
        users: &[Snowflake],
    ) -> Box<App> {
        self.front(key).await;
        self.act(key, UserAction::SelectGuild(Some(guild))).await;
        self.act(key, UserAction::SelectChannel(channel)).await;
        self.wait_app(key, "the member list", |app| {
            app.ui.selected_guild == Some(guild)
                && users.iter().all(|user| row(app, *user).is_some())
        })
        .await
    }

    /// A PNG banner picture under the test's home, as the open dialog hands it over.
    fn picture(&self, id: u64, seed: &str) -> FileRef {
        let image = fluxer_devserver::images::picture(seed, 640, 128);
        let (content_type, bytes) = fluxer_devserver::images::encode(&image, "image/png");
        let path = self.home.path().join(format!("banner-{id}.png"));
        std::fs::write(&path, &bytes).expect("write the picture");
        FileRef {
            id,
            source: FileSource::Path(path),
            name: format!("banner-{id}.png"),
            size: u64::try_from(bytes.len()).expect("a size"),
            content_type: content_type.to_owned(),
        }
    }

    /// The disk tier's file names.
    fn disk_files(&self) -> BTreeSet<String> {
        std::fs::read_dir(self.home.path().join("window-cache/images")).map_or_else(
            |_| BTreeSet::new(),
            |entries| {
                entries
                    .filter_map(Result::ok)
                    .filter(|entry| entry.path().is_file())
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect()
            },
        )
    }
}

/// The member list's rows as the window draws them.
fn rows(app: &App) -> Vec<main::MemberModel> {
    flaxative_ui::testing::whole_member_list(app)
        .into_iter()
        .flat_map(|group| group.members)
        .collect()
}

fn row(app: &App, user: Snowflake) -> Option<main::MemberModel> {
    rows(app).into_iter().find(|row| row.user_id == user)
}

/// The still URL `user`'s row draws (at 1x), if any.
fn row_still(app: &App, user: Snowflake) -> Option<Url> {
    row(app, user)
        .and_then(|row| row.cosmetics)
        .and_then(|cosmetics| cosmetics.banner)
        .map(|banner| banner.still_1x)
}

/// The banner `user`'s member object in `guild` shows, as `app` holds it.
fn shown(app: &App, guild: Snowflake, user: Snowflake) -> Option<NameplateRef> {
    app.guilds
        .by_id
        .get(&guild)?
        .members
        .get(&user)?
        .cosmetics
        .as_ref()?
        .nameplate
        .clone()
}

/// `(id, personal)` of what `user` shows in `guild`.
fn shown_id(app: &App, guild: Snowflake, user: Snowflake) -> Option<(Snowflake, bool)> {
    shown(app, guild, user).map(|plate| (plate.id, plate.personal))
}

fn flags(app: &App, guild: Snowflake) -> Option<u32> {
    app.guilds
        .by_id
        .get(&guild)
        .map(|record| record.guild.nameplate_flags.bits())
}

fn card(app: &App, guild: Option<Snowflake>) -> PersonalCard {
    personal_card(app, guild).expect("the \"Your banner\" card")
}

fn loaded(app: &App) -> bool {
    app.cosmetics.personal.loaded().is_some()
}

fn own_banner(app: &App) -> Option<PersonalNameplate> {
    app.cosmetics
        .personal
        .loaded()
        .and_then(|(nameplates, _)| nameplates.first().cloned())
}

fn item<'a>(menu: &'a MenuModel, id: &str) -> Option<&'a MenuItem> {
    menu.groups.iter().flatten().find(|item| item.id.0 == id)
}

fn member_menu(app: &App, guild: Snowflake, user: Snowflake) -> MenuModel {
    menus::user(
        app,
        UserMenuContext {
            user_id: user,
            guild_id: Some(guild),
            channel_id: None,
            message: None,
        },
    )
}

fn choice(banner: Patch<Snowflake>, personal: Patch<Snowflake>) -> SetCosmetics {
    SetCosmetics {
        nameplate_id: banner,
        name_font_id: Patch::Keep,
        personal_nameplate_id: personal,
        flag: fluxer_proto::models::Patch::Keep,
    }
}

// ---------------------------------------------------------------------------------------
// The window: what `flaxative_ui::app` asks of the image cache, the sheet and the Profile tab

/// The window's image loader: the `ImageCache`, noting every URL it is handed.
struct Recording {
    cache: ImageCache,
    seen: Mutex<Vec<Url>>,
}

impl Recording {
    fn seen(&self) -> Vec<Url> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn note(&self, url: &Url) {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(url.clone());
    }
}

impl ImageLoader for Recording {
    fn load(&self, url: Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
        self.note(&url);
        self.cache.load(url)
    }

    fn load_restricted(
        &self,
        url: Url,
        kind: RestrictedKind,
    ) -> BoxFuture<'static, Result<RestrictedBytes, ImageError>> {
        self.note(&url);
        self.cache.load_restricted(url, kind)
    }

    fn check_font_text(
        &self,
        font: FontBytes,
        text: String,
        scale: f32,
    ) -> BoxFuture<'static, Result<(), ImageError>> {
        self.cache.check_font_text(font, text, scale)
    }

    fn forget(&self, url: &Url) {
        self.cache.forget(url);
    }

    fn forgotten_since(&self, seen: u64) -> flaxative_ui::images::ForgottenSince {
        self.cache.forgotten_since(seen)
    }
}

/// One account's window state, driven as the shell drives it.
struct Window {
    loader: Arc<Recording>,
    images: Images,
    local: Local,
    profile: profile::State,
}

impl Window {
    /// Boxed, as the store snapshots are: `Local` is large.
    fn new(cache: &ImageCache) -> Box<Self> {
        let loader = Arc::new(Recording {
            cache: cache.clone(),
            seen: Mutex::new(Vec::new()),
        });
        Box::new(Self {
            images: Images::new(Arc::clone(&loader) as Arc<dyn ImageLoader>),
            loader,
            local: Local::default(),
            profile: profile::State::default(),
        })
    }

    /// One frame for `app`: the forgotten pictures dropped, the banners the screen asks for
    /// loaded; and what the sheet and the Profile tab tell the store, sent.
    async fn frame(&mut self, rig: &Rig, key: AccountKey) -> Box<App> {
        let app = rig.app(key);
        self.images.sync_forgotten();
        let mut actions = community_profile::sync(&mut self.local.account.community_profile, &app);
        actions.extend(profile::sync(&mut self.profile, &app));
        rig.acts(key, actions).await;
        let model = main::model_with(&app, &self.local.member_list);
        let (still, animated) = media::banners_to_request(&model, &app, &self.local);
        let _ = media::request_banners(&mut self.images, &still);
        let _ = media::request_banner_animation(&mut self.images, animated.as_ref());
        for url in still {
            self.load(url, RestrictedKind::NameplateStill).await;
        }
        if let Some(url) = animated {
            self.load(url, RestrictedKind::NameplateAnimated).await;
        }
        app
    }

    async fn load(&mut self, url: Url, kind: RestrictedKind) {
        let Some(load_id) = self.images.loading_id(&url) else {
            return;
        };
        let result = match self.loader.load_restricted(url.clone(), kind).await {
            Ok(RestrictedBytes::Image(image)) => Ok(Picture::from_loaded(image)),
            Ok(RestrictedBytes::Font(_)) => Err(ImageError("a font for a banner".to_owned())),
            Err(error) => Err(error),
        };
        self.images.update(ImageMessage::Loaded { url, load_id, result });
    }

    /// Opens "Edit community profile" of `guild` as its menu row does, and sends what the
    /// store is told (`OpenCosmeticsPicker`, then the card's loads).
    async fn open_sheet(&mut self, rig: &Rig, key: AccountKey, guild: Snowflake) {
        let open = vec![UserAction::OpenCosmeticsPicker(guild)];
        community_profile::open_on(&mut self.local.account.community_profile, &open);
        rig.acts(key, open).await;
        self.frame(rig, key).await;
    }

    /// A click in the sheet; what it tells the store, sent.
    async fn sheet(&mut self, rig: &Rig, key: AccountKey, message: Sheet) -> Vec<UserAction> {
        let app = rig.app(key);
        let actions =
            community_profile::update(&mut self.local.account.community_profile, message, &app);
        rig.acts(key, actions.clone()).await;
        actions
    }

    async fn card(&mut self, rig: &Rig, key: AccountKey, message: Card) -> Vec<UserAction> {
        self.sheet(rig, key, Sheet::Card(message)).await
    }

    /// A click on the Profile tab's card; what it tells the store, sent.
    async fn profile_card(&mut self, rig: &Rig, key: AccountKey, message: Card) -> Vec<UserAction> {
        let app = rig.app(key);
        let actions = personal_banner::update(
            &mut self.profile.your_banner,
            &mut self.profile.name_style,
            message,
            &app,
            None,
        );
        rig.acts(key, actions.clone()).await;
        actions
    }

    fn sheet_open(&self) -> Option<Snowflake> {
        self.local.account.community_profile.guild
    }
}

/// Uploads `file` from the sheet's card ("Upload banner…", the dialog's answer, the read,
/// "Upload") and waits for the user's banner in the reloaded list.
async fn upload_from_sheet(
    rig: &Rig,
    window: &mut Window,
    key: AccountKey,
    file: FileRef,
) -> PersonalNameplate {
    let guild = window.sheet_open().expect("the sheet is open");
    let app = rig
        .wait_app(key, "the card's list", |app| {
            loaded(app) && personal_card(app, Some(guild)).is_some_and(|card| card.live)
        })
        .await;
    assert!(card(&app, Some(guild)).can_upload);
    assert!(window.card(rig, key, Card::Upload).await.is_empty());
    assert!(
        window
            .local
            .account
            .community_profile
            .card
            .take_pick_request()
    );
    assert!(
        window
            .card(rig, key, Card::Picked(Some(file.clone())))
            .await
            .is_empty()
    );
    assert!(
        window
            .local
            .account
            .community_profile
            .card
            .take_read_request()
            .is_some()
    );
    window
        .card(
            rig,
            key,
            Card::Read {
                file: Box::new(file.clone()),
                preview: None,
            },
        )
        .await;
    let sent = window.card(rig, key, Card::Submit).await;
    assert!(
        matches!(sent.as_slice(), [UserAction::UploadPersonalNameplate { file: sent }] if sent.id == file.id),
        "{sent:?}"
    );
    let app = rig
        .wait_app(key, "the uploaded banner", |app| {
            own_banner(app).is_some() && !app.cosmetics.personal_busy()
        })
        .await;
    window.frame(rig, key).await;
    own_banner(&app).expect("the banner")
}

/// "Wear it here" on, then "Save", in the sheet; returns what Save told the store.
async fn wear_here(rig: &Rig, window: &mut Window, key: AccountKey) -> Vec<UserAction> {
    assert!(window.card(rig, key, Card::Wear(true)).await.is_empty());
    window
        .sheet(rig, key, Sheet::Picker(cosmetics_picker::Message::Save))
        .await
}

// ---------------------------------------------------------------------------------------
// The tests

/// Charles's rule, end to end: an account on the fork before this release (`cosmetics`:
/// member cosmetics, no `personal_nameplates`) and one on upstream, in one client. Whatever
/// they do (both picker hosts, community settings' Moderation, the member menu, Save, "Use
/// in all communities", and every personal action sent as a stale view would), neither world
/// receives a personal request or a body with a personal field, no card shows, and the rows
/// and menus are today's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn upstream_and_old_fork_get_zero_personal_requests() {
    let worlds = DevWorlds::spawn(&fixtures(), "cosmetics_accounts");
    let rig = Rig::start(&worlds.first);
    let old_fork = rig
        .sign_in(&worlds.first.instance_url, DEMO_LOGIN, true)
        .await;
    let upstream = rig
        .sign_in(&worlds.second.instance_url, DEMO_LOGIN, false)
        .await;

    for key in [old_fork, upstream] {
        let app = rig.open(key, FORKED, GENERAL, &[ADA]).await;
        assert!(!app.session.personal_nameplates);
        assert!(!app.personal_nameplates_live());
        assert_eq!(flags(&app, FORKED), Some(0));
        let mut window = Window::new(&rig.cache);
        // The sheet, with a draft and Save, then "Use in all communities".
        window.open_sheet(&rig, key, FORKED).await;
        let app = rig.app(key);
        assert!(personal_card(&app, Some(FORKED)).is_none());
        assert!(personal_card(&app, None).is_none());
        assert!(window.card(&rig, key, Card::Upload).await.is_empty());
        assert!(window.card(&rig, key, Card::Wear(true)).await.is_empty());
        if key == old_fork {
            let app = rig
                .wait_app(key, "the catalogue", |app| {
                    app.cosmetics.catalogue.loaded().is_some()
                })
                .await;
            assert!(app.cosmetics_supported());
            window
                .sheet(
                    &rig,
                    key,
                    Sheet::Picker(cosmetics_picker::Message::Banner(Some(TIDE))),
                )
                .await;
            let save = window
                .sheet(&rig, key, Sheet::Picker(cosmetics_picker::Message::Save))
                .await;
            assert!(
                matches!(save.as_slice(), [UserAction::SaveCosmetics { choice, .. }]
                    if choice.personal_nameplate_id == Patch::Keep),
                "{save:?}"
            );
            rig.wait_app(key, "the save", |app| {
                shown_id(app, FORKED, ME) == Some((TIDE, false))
            })
            .await;
            window
                .sheet(
                    &rig,
                    key,
                    Sheet::Picker(cosmetics_picker::Message::Everywhere),
                )
                .await;
        }
        // Settings → Profile: its card is not there, nothing is loaded for it.
        rig.act(key, UserAction::OpenSettings(Some(SettingsTab::MyProfile)))
            .await;
        rig.wait_app(key, "Settings → Profile", |app| {
            app.ui.settings == Some(SettingsTab::MyProfile)
        })
        .await;
        let app = window.frame(&rig, key).await;
        assert!(personal_card(&app, None).is_none());
        assert!(
            window
                .profile_card(&rig, key, Card::Everywhere)
                .await
                .is_empty()
        );
        rig.act(key, UserAction::OpenSettings(None)).await;
        // Community settings → Moderation, and the switch's edit sent anyway.
        rig.admin(
            key,
            AdminAction::OpenGuildSettings {
                guild_id: FORKED,
                tab: Some(GuildTab::Moderation),
            },
        )
        .await;
        rig.wait_app(key, "community settings", |app| {
            app.admin.guild_settings.is_some()
        })
        .await;
        rig.admin(
            key,
            AdminAction::Form(FormAction::Edit(FieldEdit::ShowPersonalBanners(false))),
        )
        .await;
        rig.admin(key, AdminAction::Form(FormAction::Save)).await;
        rig.admin(key, AdminAction::CloseSettings).await;
        // The member menu on ada (her banner is a community one here): today's rows.
        let app = rig.app(key);
        let menu = member_menu(&app, FORKED, ADA);
        if key == old_fork {
            assert_eq!(
                item(&menu, "block-nameplate-here").map(|item| item.label.as_str()),
                Some("Block this banner here")
            );
            assert_eq!(
                shown_id(&app, FORKED, ADA).map(|(_, personal)| personal),
                Some(false)
            );
            assert!(row_still(&app, ADA).is_some(), "ada's row draws as today");
        } else {
            assert!(item(&menu, "block-nameplate-here").is_none());
            assert!(rows(&app).iter().all(|row| row.cosmetics.is_none()));
        }
        // Every personal action, sent as if a stale view had offered it.
        let file = rig.picture(7001, "zero");
        rig.acts(
            key,
            vec![
                UserAction::LoadPersonalNameplates,
                UserAction::LoadMyGuildCosmetics { guild: FORKED },
                UserAction::UploadPersonalNameplate { file: file.clone() },
                UserAction::ReplacePersonalNameplate { slot: 0, file },
                UserAction::DeletePersonalNameplate { slot: 0 },
                UserAction::SaveCosmetics {
                    guild: FORKED,
                    choice: choice(Patch::Set(TIDE), Patch::Set(ADA_BANNER)),
                },
                UserAction::CosmeticsEverywhere(choice(Patch::Keep, Patch::Set(ADA_BANNER))),
            ],
        )
        .await;
        // A request the account does send, after them: once it is in, theirs would be too.
        rig.act(key, UserAction::OpenSettings(Some(SettingsTab::MyProfile)))
            .await;
        rig.wait_app(key, "Settings → Profile again", |app| {
            app.ui.settings == Some(SettingsTab::MyProfile)
        })
        .await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        let app = window.frame(&rig, key).await;
        assert!(app.cosmetics.personal.loaded().is_none());
        assert!(app.cosmetics.my_guild.is_empty());
        rig.act(key, UserAction::OpenSettings(None)).await;
    }

    for (name, world) in [("old fork", &worlds.first), ("upstream", &worlds.second)] {
        let log = world.request_log();
        assert!(
            log.entries()
                .iter()
                .any(|seen| seen.path.starts_with("/api/v1/")),
            "the {name} world was used"
        );
        assert_eq!(
            personal_traffic(&log),
            Vec::<String>::new(),
            "personal traffic to the {name} world"
        );
    }
    // The old fork did get the account's saves, without a personal field (the stale
    // action's personal choice was dropped, its community choice sent).
    let saved = saves(&worlds.first.request_log(), FORKED, 0);
    assert!(saved.len() >= 2, "{saved:?}");
    assert!(
        saved
            .iter()
            .all(|body| personal_fields(Some(body)).is_empty())
    );
}

/// Account 1 uploads a banner from "Edit community profile", wears it in "Forked" and
/// saves; the save carries `personal_nameplate_id`; account 2 (the second login of the same
/// world) gets the member update and its member list row draws the picture, loaded from the
/// world's media host.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn upload_wear_and_see_it_from_a_second_account() {
    let worlds = DevWorlds::spawn(&fixtures(), "cosmetics_personal_accounts");
    let rig = Rig::start(&worlds.first);
    let one = rig
        .sign_in(&worlds.first.instance_url, DEMO_LOGIN, true)
        .await;
    let two = rig
        .sign_in(&worlds.first.instance_url, SECOND_LOGIN, false)
        .await;
    let app = rig.open(two, FORKED, GENERAL, &[ME]).await;
    assert!(row_still(&app, ME).is_none(), "account 1 wears nothing yet");

    rig.open(one, FORKED, GENERAL, &[ME]).await;
    let mut window = Window::new(&rig.cache);
    window.open_sheet(&rig, one, FORKED).await;
    let app = rig.wait_app(one, "the card's list", loaded).await;
    let empty = card(&app, Some(FORKED));
    assert_eq!(
        (empty.banner.is_none(), empty.count, empty.can_upload),
        (true, (0, 1), true)
    );
    assert_eq!(personal_banner::count_text(empty.count), "0 / 1");

    let banner = upload_from_sheet(&rig, &mut window, one, rig.picture(7101, "one")).await;
    let app = rig.app(one);
    let filled = card(&app, Some(FORKED));
    assert_eq!(
        (
            filled.count,
            filled.can_upload,
            filled.can_replace,
            filled.can_delete
        ),
        ((1, 1), false, true, true)
    );
    assert_eq!(personal_banner::count_text(filled.count), "1 / 1");
    assert!(filled.hidden_here.is_none(), "Forked shows them");

    let log = worlds.first.request_log();
    let before = log.entries().len();
    let save = wear_here(&rig, &mut window, one).await;
    assert!(
        matches!(save.as_slice(), [UserAction::SaveCosmetics { guild: FORKED, choice }]
            if choice.personal_nameplate_id == Patch::Set(banner.id)),
        "{save:?}"
    );
    rig.wait_app(one, "the save and its member update", |app| {
        shown_id(app, FORKED, ME) == Some((banner.id, true))
    })
    .await;
    let sent = saves(&log, FORKED, before);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(
        sent[0]["personal_nameplate_id"],
        Value::String(banner.id.0.to_string())
    );

    // Account 2 sees it, and its window draws it from the world's media host.
    let app = rig
        .wait_app(two, "account 1's banner on account 2", |app| {
            shown_id(app, FORKED, ME) == Some((banner.id, true)) && row_still(app, ME).is_some()
        })
        .await;
    let still = row_still(&app, ME).expect("the row's still");
    assert!(still.path().contains(&banner.id.0.to_string()));
    let Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        panic!("signed in");
    };
    assert_eq!(
        still.origin(),
        Url::parse(&endpoints.media).expect("media").origin()
    );
    let mut other = Window::new(&rig.cache);
    rig.front(two).await;
    other.frame(&rig, two).await;
    assert!(
        other.images.picture(&still).is_some(),
        "the picture is drawn"
    );
    // Its menu on account 1 says what it would block: their own banner.
    let menu = member_menu(&rig.app(two), FORKED, ME);
    assert!(
        menu.groups
            .iter()
            .flatten()
            .all(|item| item.label != "Block this banner here")
    );
    let mut secrets = ada_secrets();
    secrets.extend(secrets_of(&banner));
    assert_log_names_none_of(&secrets);
}

/// "Quiet Room" hides members' own banners: there ada (who wears hers) shows her fallback
/// "Dunes" to everyone; the user wearing theirs there is told so on the card, word for word,
/// and their own member object shows their community choice. Then the owner of "Forked"
/// turns "Show members' own banners" off: the PATCH carries bit 0 only, the community keeps
/// its unknown bit, and account 2 sees ada's fallback "Aurora"; on again, her banner comes
/// back with nothing chosen again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hiding_community_shows_the_fallback_to_others_and_explains_it_to_the_wearer() {
    let worlds = DevWorlds::spawn(&fixtures(), "cosmetics_personal_accounts");
    let rig = Rig::start(&worlds.first);
    let one = rig
        .sign_in(&worlds.first.instance_url, DEMO_LOGIN, true)
        .await;
    let two = rig
        .sign_in(&worlds.first.instance_url, SECOND_LOGIN, false)
        .await;
    rig.open(two, FORKED, GENERAL, &[ADA]).await;
    rig.wait_app(two, "ada's own banner in Forked", |app| {
        shown_id(app, FORKED, ADA) == Some((ADA_BANNER, true)) && row_still(app, ADA).is_some()
    })
    .await;

    // In "Quiet Room" ada shows "Dunes".
    let app = rig.open(one, QUIET, QUIET_CHANNEL, &[ADA]).await;
    assert_eq!(flags(&app, QUIET).map(|bits| bits & 1), Some(1));
    let app = if shown_id(&app, QUIET, ADA).is_some() {
        app
    } else {
        rig.wait_app(one, "ada's cosmetics in Quiet Room", |app| {
            shown_id(app, QUIET, ADA).is_some()
        })
        .await
    };
    assert_eq!(shown_id(&app, QUIET, ADA), Some((DUNES, false)));
    let still = row_still(&app, ADA).expect("ada's row draws her fallback");
    assert!(!still.path().contains(&ADA_BANNER.0.to_string()));
    assert_eq!(
        item(&member_menu(&app, QUIET, ADA), "block-nameplate-here").map(|item| item.label.clone()),
        None,
        "the user does not moderate Quiet Room"
    );

    // The user uploads and wears theirs there: the card says why it does not show.
    let mut window = Window::new(&rig.cache);
    window.open_sheet(&rig, one, QUIET).await;
    let banner = upload_from_sheet(&rig, &mut window, one, rig.picture(7201, "quiet")).await;
    let app = rig.app(one);
    let here = card(&app, Some(QUIET));
    assert_eq!(
        here.hidden_here,
        Some(HiddenHere::Hidden {
            community: "Quiet Room".to_owned()
        })
    );
    assert_eq!(
        personal_banner::hidden_here_text(here.hidden_here.as_ref().expect("hidden")),
        "Quiet Room doesn't show members' own banners. Members here see the banner below instead."
    );
    window
        .sheet(
            &rig,
            one,
            Sheet::Picker(cosmetics_picker::Message::Banner(Some(TIDE))),
        )
        .await;
    let save = wear_here(&rig, &mut window, one).await;
    assert!(
        matches!(save.as_slice(), [UserAction::SaveCosmetics { guild: QUIET, choice }]
            if choice.personal_nameplate_id == Patch::Set(banner.id)
                && choice.nameplate_id == Patch::Set(TIDE)),
        "{save:?}"
    );
    let app = rig
        .wait_app(one, "the save in Quiet Room", |app| {
            app.cosmetics.picker.saved && shown_id(app, QUIET, ME).is_some()
        })
        .await;
    assert_eq!(shown_id(&app, QUIET, ME), Some((TIDE, false)));
    window.frame(&rig, one).await;
    let app = rig
        .wait_app(one, "the user's choices in Quiet Room again", |app| {
            app.cosmetics.my_guild.contains_key(&QUIET)
        })
        .await;
    assert_eq!(
        app.cosmetics.my_guild[&QUIET].personal_nameplate_id,
        Some(banner.id),
        "the choice is kept, only not shown"
    );
    assert!(!app.cosmetics.my_guild[&QUIET].personal_displayed);
    assert!(card(&app, Some(QUIET)).hidden_here.is_some());

    // The owner of "Forked" turns the display off.
    rig.front(one).await;
    rig.admin(
        one,
        AdminAction::OpenGuildSettings {
            guild_id: FORKED,
            tab: Some(GuildTab::Moderation),
        },
    )
    .await;
    rig.wait_app(one, "community settings", |app| {
        app.admin.guild_settings.is_some()
    })
    .await;
    rig.admin(
        one,
        AdminAction::Form(FormAction::Edit(FieldEdit::ShowPersonalBanners(false))),
    )
    .await;
    rig.admin(one, AdminAction::Form(FormAction::Save)).await;
    rig.wait_app(one, "Forked's flags from the answer", |app| {
        flags(app, FORKED) == Some(FORKED_FLAGS | 1)
    })
    .await;
    let app = rig
        .wait_app(two, "ada's fallback on account 2", |app| {
            flags(app, FORKED) == Some(FORKED_FLAGS | 1)
                && shown_id(app, FORKED, ADA) == Some((AURORA, false))
        })
        .await;
    assert!(
        row_still(&app, ADA).is_some_and(|url| !url.path().contains(&ADA_BANNER.0.to_string()))
    );

    // On again: her banner comes back, nobody chose anything again.
    rig.admin(
        one,
        AdminAction::Form(FormAction::Edit(FieldEdit::ShowPersonalBanners(true))),
    )
    .await;
    rig.admin(one, AdminAction::Form(FormAction::Save)).await;
    rig.wait_app(two, "ada's own banner back on account 2", |app| {
        flags(app, FORKED) == Some(FORKED_FLAGS)
            && shown_id(app, FORKED, ADA) == Some((ADA_BANNER, true))
    })
    .await;
    rig.admin(one, AdminAction::CloseSettings).await;
    let patches = guild_patches(&worlds.first.request_log(), FORKED);
    assert_eq!(
        patches,
        [
            serde_json::json!({"nameplate_flags": 1}),
            serde_json::json!({"nameplate_flags": 0})
        ],
        "bit 0 only; the server keeps the others"
    );
    let mut secrets = ada_secrets();
    secrets.extend(secrets_of(&banner));
    assert_log_names_none_of(&secrets);
}

/// ada replaces her picture (the step `ada_replaces`): account 2's row follows within the
/// member update; the old picture leaves the window's cache, memory and disk (the runtime's
/// `ForgetMedia`), and the window loads the new one from the server.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replaced_banner_reloads_from_the_new_url() {
    let worlds = DevWorlds::spawn(&fixtures(), "cosmetics_personal_accounts");
    let rig = Rig::start(&worlds.first);
    let _one = rig
        .sign_in(&worlds.first.instance_url, DEMO_LOGIN, true)
        .await;
    let two = rig
        .sign_in(&worlds.first.instance_url, SECOND_LOGIN, false)
        .await;
    rig.open(two, FORKED, GENERAL, &[ADA]).await;
    let app = rig
        .wait_app(two, "ada's own banner", |app| {
            shown_id(app, FORKED, ADA) == Some((ADA_BANNER, true)) && row_still(app, ADA).is_some()
        })
        .await;
    let old = row_still(&app, ADA).expect("ada's still");
    assert!(old.path().contains(ADA_HASH));
    let mut window = Window::new(&rig.cache);
    window.frame(&rig, two).await;
    assert!(window.images.picture(&old).is_some());
    assert!(
        rig.cache
            .is_restricted_in_memory(&old, RestrictedKind::NameplateStill)
    );
    let on_disk = rig.disk_files();
    assert!(!on_disk.is_empty(), "the still is kept on disk");
    let log = worlds.first.request_log();
    assert_eq!(media_hits(&log, ADA_REPLACED_HASH), 0);

    worlds
        .first
        .cosmetics_script()
        .trigger("ada_replaces")
        .expect("the step");
    let app = rig
        .wait_app(two, "ada's new picture", |app| {
            row_still(app, ADA).is_some_and(|url| url.path().contains(ADA_REPLACED_HASH))
        })
        .await;
    let new = row_still(&app, ADA).expect("the new still");
    assert_eq!(
        shown_id(&app, FORKED, ADA),
        Some((ADA_BANNER, true)),
        "the same banner"
    );
    // The runtime forgets the old picture off the UI thread.
    tokio::time::timeout(STEP, async {
        while !rig.cache.forgotten_since(0).urls.contains(&old) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the old picture is forgotten");
    assert!(
        !rig.cache
            .is_restricted_in_memory(&old, RestrictedKind::NameplateStill)
    );
    assert!(!rig.cache.is_in_memory(&old));
    let after = rig.disk_files();
    assert!(
        after.is_subset(&on_disk) && after.len() < on_disk.len(),
        "the old file left the disk: {} → {}",
        on_disk.len(),
        after.len()
    );

    // The next frame drops it from the window and loads the new one from the server.
    window.frame(&rig, two).await;
    assert!(window.images.picture(&old).is_none());
    assert!(window.images.picture(&new).is_some());
    assert!(media_hits(&log, ADA_REPLACED_HASH) >= 1);
    assert!(window.loader.seen().contains(&new));
    assert_log_names_none_of(&ada_secrets());
}

/// From Settings → Profile: upload, "Use in all my communities" (the result line counts
/// "Quiet Room"), then "Delete" with its confirm: the banner comes off every community where
/// it was worn, for the user and for account 2; the card is empty again; the picture is
/// forgotten; an upload at once is told the old one is still being removed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn delete_takes_it_off_everywhere() {
    let worlds = DevWorlds::spawn(&fixtures(), "cosmetics_personal_accounts");
    let rig = Rig::start(&worlds.first);
    let one = rig
        .sign_in(&worlds.first.instance_url, DEMO_LOGIN, true)
        .await;
    let two = rig
        .sign_in(&worlds.first.instance_url, SECOND_LOGIN, false)
        .await;
    rig.open(two, FORKED, GENERAL, &[ME]).await;
    rig.open(one, FORKED, GENERAL, &[ME]).await;
    rig.wait_app(one, "Second Guild and Quiet Room", |app| {
        [SECOND, QUIET].iter().all(|guild| {
            app.guilds
                .by_id
                .get(guild)
                .is_some_and(|record| !record.unavailable)
        })
    })
    .await;

    // Upload from the sheet, then Settings → Profile's card.
    let mut window = Window::new(&rig.cache);
    window.open_sheet(&rig, one, FORKED).await;
    let banner = upload_from_sheet(&rig, &mut window, one, rig.picture(7301, "all")).await;
    window.sheet(&rig, one, Sheet::Close).await;
    rig.act(one, UserAction::OpenSettings(Some(SettingsTab::MyProfile)))
        .await;
    rig.wait_app(one, "Settings → Profile", |app| {
        app.ui.settings == Some(SettingsTab::MyProfile)
    })
    .await;
    window.frame(&rig, one).await;
    let app = rig.app(one);
    let profile_card = card(&app, None);
    assert!(profile_card.banner.is_some() && profile_card.hidden_here.is_none());
    let everywhere = window.profile_card(&rig, one, Card::Everywhere).await;
    assert!(
        matches!(everywhere.as_slice(), [UserAction::CosmeticsEverywhere(sent)]
            if *sent == choice(Patch::Keep, Patch::Set(banner.id))),
        "{everywhere:?}"
    );
    let app = rig
        .wait_app(one, "the everywhere answer and its updates", |app| {
            app.cosmetics.everywhere.is_some()
                && shown_id(app, FORKED, ME) == Some((banner.id, true))
                && shown_id(app, SECOND, ME) == Some((banner.id, true))
        })
        .await;
    let result = app.cosmetics.everywhere.expect("the result");
    assert!(result.applied >= 3 && result.hidden == 1, "{result:?}");
    assert_eq!(
        cosmetics_picker::status(&app, &window.profile.name_style).as_deref(),
        Some(
            cosmetics_picker::everywhere_text_with_hidden(result.applied, result.skipped, 1)
                .as_str()
        )
    );
    assert!(
        cosmetics_picker::everywhere_text_with_hidden(result.applied, result.skipped, 1)
            .ends_with("1 doesn't show members' own banners; your banner below shows there.")
    );
    let app = rig
        .wait_app(two, "the banner on account 2", |app| {
            shown_id(app, FORKED, ME) == Some((banner.id, true))
        })
        .await;
    let still = row_still(&app, ME).expect("account 1's row");
    let mut other = Window::new(&rig.cache);
    rig.front(two).await;
    other.frame(&rig, two).await;
    assert!(other.images.picture(&still).is_some());

    // Delete, confirmed.
    rig.front(one).await;
    assert!(
        window
            .profile_card(&rig, one, Card::Delete)
            .await
            .is_empty()
    );
    assert!(
        window.profile.your_banner.confirm().is_some(),
        "Delete asks first"
    );
    let delete = window.profile_card(&rig, one, Card::ConfirmDelete).await;
    assert!(
        matches!(delete.as_slice(), [UserAction::DeletePersonalNameplate { slot }] if *slot == banner.slot),
        "{delete:?}"
    );
    let app = rig
        .wait_app(one, "the banner off everywhere", |app| {
            loaded(app)
                && own_banner(app).is_none()
                && [FORKED, SECOND, QUIET]
                    .iter()
                    .all(|guild| shown(app, *guild, ME).is_none_or(|plate| !plate.personal))
        })
        .await;
    let empty = card(&app, None);
    assert_eq!((empty.count, empty.banner.is_none()), ((0, 1), true));
    rig.wait_app(two, "the banner off on account 2", |app| {
        shown(app, FORKED, ME).is_none_or(|plate| !plate.personal)
            && row_still(app, ME).is_none_or(|url| url != still)
    })
    .await;
    tokio::time::timeout(STEP, async {
        while !rig.cache.forgotten_since(0).urls.contains(&still) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the deleted picture is forgotten");
    assert!(
        !rig.cache
            .is_restricted_in_memory(&still, RestrictedKind::NameplateStill)
    );

    // An upload at once: the old one is still being removed (503 with Retry-After).
    rig.act(
        one,
        UserAction::UploadPersonalNameplate {
            file: rig.picture(7302, "again"),
        },
    )
    .await;
    let app = rig
        .wait_app(one, "the busy answer", |app| {
            matches!(
                app.cosmetics.personal_error(),
                Some(CosmeticsError::Busy { .. })
            )
        })
        .await;
    let error = card(&app, None).error.expect("the card's error");
    assert_eq!(
        personal_banner::error_text(&error, app.notif_settings.now()),
        "Your old banner is still being removed. Try again in a moment."
    );
    let mut secrets = ada_secrets();
    secrets.extend(secrets_of(&banner));
    assert_log_names_none_of(&secrets);
}

/// The gateway drops and its next `READY` is held: the card's buttons are off, and so are
/// "Save" and "Use in all communities" while a "Wear it here" draft is held (review finding:
/// a stripped save read "Saved"): nothing is sent and the draft is kept. Once the `READY`
/// (with the feature) is in, "Save" sends the kept draft, both parts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reconnect_holds_personal_writes_until_ready() {
    let worlds = DevWorlds::spawn(&fixtures(), "cosmetics_personal_accounts");
    let rig = Rig::start(&worlds.first);
    let one = rig
        .sign_in(&worlds.first.instance_url, DEMO_LOGIN, true)
        .await;
    rig.open(one, FORKED, GENERAL, &[ME]).await;
    let mut window = Window::new(&rig.cache);
    window.open_sheet(&rig, one, FORKED).await;
    let banner = upload_from_sheet(&rig, &mut window, one, rig.picture(7401, "drop")).await;
    assert!(window.card(&rig, one, Card::Wear(true)).await.is_empty());
    window
        .sheet(
            &rig,
            one,
            Sheet::Picker(cosmetics_picker::Message::Banner(Some(TIDE))),
        )
        .await;

    let gateway = worlds.first.gateway();
    gateway.hold_ready(true);
    gateway.drop_connections(false);
    let app = rig
        .wait_app(one, "the connection lost", |app| {
            app.session.personal_nameplates && !app.personal_nameplates_live()
        })
        .await;
    let offline = card(&app, Some(FORKED));
    assert!(!offline.live);
    assert!(!(offline.can_upload || offline.can_replace || offline.can_delete));
    assert!(offline.banner.is_some(), "the card stays, its buttons off");

    let log = worlds.first.request_log();
    let before = log.entries().len();
    // "Save" and "Use in all communities" are off while the draft holds a personal part: a
    // press sends nothing, the draft stays, and nothing reads "Saved".
    let picker = |window: &Window| window.local.account.community_profile.picker.clone();
    assert!(!cosmetics_picker::can_save(
        &picker(&window),
        &app,
        Some(FORKED)
    ));
    for message in [
        cosmetics_picker::Message::Save,
        cosmetics_picker::Message::Everywhere,
    ] {
        let sent = window
            .sheet(&rig, one, Sheet::Picker(message.clone()))
            .await;
        assert!(sent.is_empty(), "{message:?} sent {sent:?}");
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let app = rig.app(one);
    let held = picker(&window);
    assert_eq!(held.personal, Some(true), "the wear draft is kept");
    assert_eq!(held.banner, Some(Some(TIDE)), "the tile draft is kept");
    assert_eq!(cosmetics_picker::status(&app, &held), None, "not \"Saved\"");
    assert!(!app.cosmetics.picker.saved);
    assert_eq!(saves(&log, FORKED, before), Vec::<Value>::new());
    assert!(
        log.entries()
            .iter()
            .skip(before)
            .all(|seen| !is_personal_route(&seen.method, &seen.path)),
        "no personal request before this connection's READY"
    );

    // The READY comes: the feature is live again; "Save" sends the kept draft, both parts.
    gateway.hold_ready(false);
    rig.wait_app(one, "live again", |app| {
        app.personal_nameplates_live() && loaded(app)
    })
    .await;
    window.frame(&rig, one).await;
    let app = rig.app(one);
    assert!(card(&app, Some(FORKED)).live);
    assert!(cosmetics_picker::can_save(
        &picker(&window),
        &app,
        Some(FORKED)
    ));
    let before = log.entries().len();
    let save = window
        .sheet(&rig, one, Sheet::Picker(cosmetics_picker::Message::Save))
        .await;
    assert!(
        matches!(save.as_slice(), [UserAction::SaveCosmetics { choice, .. }]
            if choice.personal_nameplate_id == Patch::Set(banner.id)
                && choice.nameplate_id == Patch::Set(TIDE)),
        "{save:?}"
    );
    let app = rig
        .wait_app(one, "the personal choice saved", |app| {
            shown_id(app, FORKED, ME) == Some((banner.id, true)) && app.cosmetics.picker.saved
        })
        .await;
    assert_eq!(
        cosmetics_picker::status(&app, &picker(&window)).as_deref(),
        Some(cosmetics_picker::SAVED)
    );
    let live_saves = saves(&log, FORKED, before);
    assert_eq!(live_saves.len(), 1, "{live_saves:?}");
    assert_eq!(
        live_saves[0]["personal_nameplate_id"],
        Value::String(banner.id.0.to_string())
    );
    assert_eq!(live_saves[0]["nameplate_id"], TIDE.0.to_string());
    assert_log_names_none_of(&secrets_of(&banner));
}

/// A resumed connection keeps the card (no reload, no flicker) and every bit of the
/// community's flags; the Moderation switch then sends bit 0 only and the answer's bits are
/// kept; a full reconnect's `READY` brings the same flags and the same banner back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resume_keeps_the_card_and_the_flags() {
    let worlds = DevWorlds::spawn(&fixtures(), "cosmetics_personal_accounts");
    let rig = Rig::start(&worlds.first);
    let one = rig
        .sign_in(&worlds.first.instance_url, DEMO_LOGIN, true)
        .await;
    rig.open(one, FORKED, GENERAL, &[ME]).await;
    let mut window = Window::new(&rig.cache);
    window.open_sheet(&rig, one, FORKED).await;
    let banner = upload_from_sheet(&rig, &mut window, one, rig.picture(7501, "resume")).await;
    wear_here(&rig, &mut window, one).await;
    rig.wait_app(one, "worn", |app| {
        shown_id(app, FORKED, ME) == Some((banner.id, true))
    })
    .await;
    assert_eq!(flags(&rig.app(one), FORKED), Some(FORKED_FLAGS));

    let gateway = worlds.first.gateway();
    let resumes = gateway.resumes();
    let log = worlds.first.request_log();
    let lists = |log: &RequestLog| {
        log.entries()
            .iter()
            .filter(|seen| seen.method == "GET" && seen.path == "/api/v1/users/@me/nameplates")
            .count()
    };
    let lists_before = lists(&log);
    gateway.drop_connections(true);
    tokio::time::timeout(STEP, async {
        while gateway.resumes() == resumes {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the session resumes");
    let app = rig
        .wait_app(one, "live after the resume", App::personal_nameplates_live)
        .await;
    let resumed = card(&app, Some(FORKED));
    assert_eq!(
        (
            resumed.banner.map(|kept| kept.id),
            resumed.count,
            resumed.live
        ),
        (Some(banner.id), (1, 1), true)
    );
    assert_eq!(flags(&app, FORKED), Some(FORKED_FLAGS));
    assert_eq!(shown_id(&app, FORKED, ME), Some((banner.id, true)));
    assert_eq!(lists(&log), lists_before, "a resume reloads nothing");

    // The switch after the resume: bit 0 only; the answer's other bits kept.
    rig.admin(
        one,
        AdminAction::OpenGuildSettings {
            guild_id: FORKED,
            tab: Some(GuildTab::Moderation),
        },
    )
    .await;
    rig.wait_app(one, "community settings", |app| {
        app.admin.guild_settings.is_some()
    })
    .await;
    rig.admin(
        one,
        AdminAction::Form(FormAction::Edit(FieldEdit::ShowPersonalBanners(false))),
    )
    .await;
    rig.admin(one, AdminAction::Form(FormAction::Save)).await;
    rig.wait_app(one, "the answer's flags", |app| {
        flags(app, FORKED) == Some(FORKED_FLAGS | 1)
    })
    .await;
    rig.admin(one, AdminAction::CloseSettings).await;
    assert_eq!(
        guild_patches(&log, FORKED),
        [serde_json::json!({"nameplate_flags": 1})]
    );

    // A full reconnect: its READY has the same flags, and the card comes back with the
    // same banner.
    gateway.drop_connections(false);
    rig.wait_app(one, "a new READY", |app| {
        app.personal_nameplates_live() && loaded(app)
    })
    .await;
    let app = window.frame(&rig, one).await;
    assert_eq!(flags(&app, FORKED), Some(FORKED_FLAGS | 1));
    assert_eq!(own_banner(&app).map(|kept| kept.id), Some(banner.id));
    let card_here = card(&app, Some(FORKED));
    assert!(matches!(
        card_here.hidden_here,
        Some(HiddenHere::Hidden { .. })
    ));
    assert_log_names_none_of(&secrets_of(&banner));
}

/// Two accounts of the same user on two servers that both have personal banners (the same
/// ids on both): what one uploads and wears never reaches, shows on or is forgotten from the
/// other; each card counts its own server's banner.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_accounts_on_two_servers_stay_apart() {
    let worlds = DevWorlds::spawn(&fixtures(), "cosmetics_personal_accounts");
    let rig = Rig::start(&worlds.first);
    let first = rig
        .sign_in(&worlds.first.instance_url, DEMO_LOGIN, true)
        .await;
    let second = rig
        .sign_in(&worlds.second.instance_url, DEMO_LOGIN, false)
        .await;
    assert_ne!(first, second);

    // The second account: ada's banner, on its own server's media host, loaded.
    let app = rig.open(second, FORKED, GENERAL, &[ADA]).await;
    let theirs = rig
        .wait_app(second, "ada's banner on the second server", |app| {
            shown_id(app, FORKED, ADA) == Some((ADA_BANNER, true)) && row_still(app, ADA).is_some()
        })
        .await;
    let second_ada = row_still(&theirs, ADA).expect("ada's still");
    assert_eq!(second_ada.host_str(), Some("localhost"));
    let mut second_window = Window::new(&rig.cache);
    second_window.frame(&rig, second).await;
    assert!(second_window.images.picture(&second_ada).is_some());
    drop(app);

    // The first account uploads and wears its banner.
    let app = rig.open(first, FORKED, GENERAL, &[ADA, ME]).await;
    let first_ada = rig
        .wait_app(first, "ada's banner on the first server", |app| {
            row_still(app, ADA).is_some()
        })
        .await;
    let first_ada = row_still(&first_ada, ADA).expect("ada's still");
    assert_ne!(first_ada, second_ada);
    drop(app);
    let mut window = Window::new(&rig.cache);
    window.open_sheet(&rig, first, FORKED).await;
    let banner = upload_from_sheet(&rig, &mut window, first, rig.picture(7601, "first")).await;
    wear_here(&rig, &mut window, first).await;
    rig.wait_app(first, "worn on the first server", |app| {
        shown_id(app, FORKED, ME) == Some((banner.id, true))
    })
    .await;

    // The second account knows nothing of it.
    let mut second_sheet = Window::new(&rig.cache);
    rig.front(second).await;
    second_sheet.open_sheet(&rig, second, FORKED).await;
    let app = rig.wait_app(second, "its own card", loaded).await;
    let own = card(&app, Some(FORKED));
    assert_eq!((own.banner.is_none(), own.count), (true, (0, 1)));
    assert!(shown(&app, FORKED, ME).is_none_or(|plate| !plate.personal));
    let second_log = worlds.second.request_log();
    assert!(
        second_log
            .entries()
            .iter()
            .all(|seen| !(seen.method == "POST" && seen.path == "/api/v1/users/@me/nameplates")),
        "the first account's upload reached the second server"
    );
    assert!(
        saves(&second_log, FORKED, 0).is_empty(),
        "the first account's save reached the second server"
    );

    // ada replaces hers on the first server only: only its picture is forgotten.
    worlds
        .first
        .cosmetics_script()
        .trigger("ada_replaces")
        .expect("the step");
    tokio::time::timeout(STEP, async {
        while !rig.cache.forgotten_since(0).urls.contains(&first_ada) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the first server's old picture is forgotten");
    assert!(!rig.cache.forgotten_since(0).urls.contains(&second_ada));
    assert!(
        rig.cache
            .is_restricted_in_memory(&second_ada, RestrictedKind::NameplateStill),
        "the second server's picture stays"
    );
    assert_eq!(
        shown_id(&rig.app(second), FORKED, ADA),
        Some((ADA_BANNER, true))
    );
    assert!(
        row_still(&rig.app(second), ADA).is_some_and(|url| url.path().contains(ADA_HASH)),
        "the second server's ada did not change"
    );
    // And the first account's card still counts only its own.
    let app = rig.app(first);
    assert_eq!(own_banner(&app).map(|kept| kept.id), Some(banner.id));
    let mut secrets = ada_secrets();
    secrets.extend(secrets_of(&banner));
    assert_log_names_none_of(&secrets);
}

//! Member cosmetics acceptance (member cosmetics plan, Task 34; spec §5, §6.4, §7): the whole
//! client, in-process, against the devserver: `cosmetics_accounts` (the `cosmetics` world, a
//! second login on it, and `cosmetics_unsupported` beside it as a second world), and
//! `cosmetics_large` (1,000 members, 200 banners). Tokens live in a `MemoryTokenStore`, files
//! under `Paths::under(tempdir)`; the voice room and sound devices are the fakes. No window,
//! keyring or desktop; nothing here names the live instance.
//!
//! The window is played by [`Window`], as `flaxative_ui::app` drives it after each snapshot:
//! `media::banners_to_request` (the Banners tab's stills, then the picker's, then the member
//! list's; one animation), `Images::request_all` and `media::request_banners` /
//! `request_banner_animation`, then each load through the restricted loader (the window's
//! `ImageCache`, sharing the runtime's `MediaHttp` and so its media hosts) handed back to
//! `Images::update`; and the name fonts of `media::wanted_fonts` / `picker_wanted_fonts`,
//! registered as `flaxative_ui::testing::load_name_font` does. Clicks are the screens' own
//! `update`s (the guild and member menus' items, the "Edit community profile" sheet), their
//! `UserAction`s sent to the account.
//!
//! - `upstream_server_gets_zero_cosmetics_requests` (Charles's rule; the capability end to
//!   end): beside an account on a world with member cosmetics, an account on upstream sees no
//!   banner, font, picker entry, Banners tab or moderation row, and its world receives no
//!   cosmetics request, API or media, whatever the account does.
//! - `wear_a_banner_and_font_and_see_it_on_another_account`.
//! - `everywhere_skips_a_blocking_community`.
//! - `community_banner_cleared_when_wearer_leaves_source`.
//! - `moderator_reset_and_block_clear_the_row`.
//! - `nameplates_update_refreshes_the_banners_tab`, with the picker's sheet open under
//!   community settings (review notes of #1449: the tab's stills do not crowd the picker's
//!   tiles out).
//! - `scrolling_1000_members_keeps_banners_within_budget` (Review Focus 5).
//! - `cosmetics_urls_never_leave_the_media_host`.
//! - `use_in_all_communities_with_nothing_picked_clears_everywhere`: today's behaviour of the
//!   review nit on PR #1490, for Charles to decide.
//! - `a_name_font_draws_no_glyph_of_another_text` (#1484): a message is drawn as before when
//!   only a member's name font covers one of its characters.

#![cfg(feature = "devserver")]

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use flaxative::{ClientSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::admin::{AdminAction, GuildTab, SettingsTabRef, perms};
use flaxative_core::cosmetics::{EverywhereResult, GuildNameplates};
use flaxative_core::menus::{self, MenuItem, MenuItemKind, MenuModel, UserMenuContext};
use flaxative_core::notif_settings::Clock;
use flaxative_core::selectors::cosmetics::banners_tab;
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
use flaxative_ui::screens::main::{self, cosmetics_picker, media, member_list};
use flaxative_voice::FakeRoom;
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer, DevWorlds, RequestLog, SECOND_LOGIN};
use fluxer_proto::models::{Patch, SetCosmetics};
use fluxer_proto::{Snowflake, Timestamp};
use iced::futures::future::BoxFuture;
use secrecy::SecretString;
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;
use url::Url;

const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const SECOND: Snowflake = Snowflake(1_554_245_914_976_059_393);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// `demo` ("charlie"), the owner of "Forked".
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// Wears the animated instance banner "Aurora" and "Cosmetics Sans".
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// Wears "Harbour lights", a banner of "Second Guild".
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);
const TIDE: Snowflake = Snowflake(1_560_000_000_000_000_103);
const SANS: Snowflake = Snowflake(1_560_000_000_000_000_201);
const HARBOUR: Snowflake = Snowflake(1_560_000_000_000_000_301);
/// "Second Guild"'s animated banner, which "Forked" blocks.
const FIREFLIES: Snowflake = Snowflake(1_560_000_000_000_000_302);
/// Added to "Forked" by the step `paper_boats`.
const PAPER_BOATS: Snowflake = Snowflake(1_560_000_000_000_000_304);
const STEP: Duration = Duration::from_secs(30);

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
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

/// A request a server without member cosmetics must never get (Charles's rule): the API
/// routes of spec §5 and the media paths of banners and fonts.
fn is_cosmetics_path(path: &str) -> bool {
    [
        "/cosmetics",
        "/nameplates",
        "/nameplate-blocklist",
        "nameplates/",
        "cosmetic-fonts/",
    ]
    .iter()
    .any(|part| path.contains(part))
}

fn cosmetics_requests(log: &RequestLog) -> Vec<String> {
    log.entries()
        .into_iter()
        .filter(|seen| is_cosmetics_path(&seen.path))
        .map(|seen| format!("{} {}", seen.method, seen.path))
        .collect()
}

/// The account's media endpoint, as its discovery document said.
fn media_origin(app: &App) -> url::Origin {
    let Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        panic!("not signed in");
    };
    Url::parse(&endpoints.media).expect("a media URL").origin()
}

struct Rig {
    /// The UI's queue: the runtime stops when nobody holds it.
    _events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    /// The window's image cache, on the runtime's `MediaHttp` (as `main` wires them).
    cache: ImageCache,
    _home: tempfile::TempDir,
}

impl Rig {
    /// A client whose first account signs in on `first` (its update feed too).
    fn start(first: &DevServer) -> Rig {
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
            _home: home,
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

    async fn admin(&self, key: AccountKey, action: AdminAction) {
        self.act(key, UserAction::Admin(action)).await;
    }

    async fn acts(&self, key: AccountKey, actions: Vec<UserAction>) {
        for action in actions {
            self.act(key, action).await;
        }
    }

    fn client(&self) -> Arc<ClientSnapshot> {
        Arc::clone(&self.handle.client_snapshots().borrow())
    }

    fn app(&self, key: AccountKey) -> App {
        app_of(&self.client(), key).expect("the account").clone()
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
    async fn wait_app(&self, key: AccountKey, what: &str, condition: impl Fn(&App) -> bool) -> App {
        let client = self
            .wait_for(what, |client| app_of(client, key).is_some_and(&condition))
            .await;
        app_of(&client, key).expect("the account").clone()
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

    /// Brings `key` to the front and opens "Forked" `#general`, whose member list (with the
    /// members' cosmetics) then arrives; waits for `users`' rows.
    async fn open_forked(&self, key: AccountKey, users: &[Snowflake]) -> App {
        self.front(key).await;
        self.act(key, UserAction::SelectGuild(Some(FORKED))).await;
        self.act(key, UserAction::SelectChannel(GENERAL)).await;
        self.wait_app(key, "Forked's member list", |app| {
            let rows = rows(app);
            users
                .iter()
                .all(|user| rows.iter().any(|row| row.user_id == *user))
        })
        .await
    }

    /// Clicks `item` of a menu: its action goes to the account.
    async fn click(&self, key: AccountKey, item: &MenuItem) {
        let MenuItemKind::Action(action) = &item.kind else {
            panic!("{} is not a plain row", item.label);
        };
        self.act(key, action.clone()).await;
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

/// What `user` wears in `guild`, as `app` holds it: banner and font ids.
fn worn(app: &App, guild: Snowflake, user: Snowflake) -> (Option<Snowflake>, Option<Snowflake>) {
    app.guilds
        .by_id
        .get(&guild)
        .and_then(|record| record.members.get(&user))
        .and_then(|member| member.cosmetics.as_ref())
        .map_or((None, None), |cosmetics| {
            (
                cosmetics.nameplate.as_ref().map(|plate| plate.id),
                cosmetics.name_font.as_ref().map(|font| font.id),
            )
        })
}

/// What `user`'s member list row draws: whether it has a banner and a font. The row follows
/// the server's member list update, which comes after the `GUILD_MEMBER_UPDATE`.
fn drawn(app: &App, user: Snowflake) -> (bool, bool) {
    row(app, user)
        .and_then(|row| row.cosmetics)
        .map_or((false, false), |cosmetics| {
            (cosmetics.banner.is_some(), cosmetics.font.is_some())
        })
}

/// "Second Guild" has arrived (its `GUILD_CREATE` comes after `READY`): the picker lists only
/// available communities.
fn second_available(app: &App) -> bool {
    app.guilds
        .by_id
        .get(&SECOND)
        .is_some_and(|record| !record.unavailable)
}

fn item<'a>(menu: &'a MenuModel, id: &str) -> Option<&'a MenuItem> {
    menu.groups.iter().flatten().find(|item| item.id.0 == id)
}

fn member_menu(app: &App, user: Snowflake) -> MenuModel {
    menus::user(
        app,
        UserMenuContext {
            user_id: user,
            guild_id: Some(FORKED),
            channel_id: Some(GENERAL),
            message: None,
        },
    )
}

/// The account's member cosmetics rows of every menu: "Edit community profile",
/// "Block this banner here", "Reset banner and font".
fn cosmetics_rows(app: &App, users: &[Snowflake]) -> Vec<String> {
    let mut found = Vec::new();
    let guild = menus::guild(app, FORKED);
    // The row is on every server (Community profiles 7, #1092); it is a cosmetics row only
    // while it opens the sheet.
    found.extend(
        item(&guild, "edit-community-profile")
            .filter(|item| {
                matches!(
                    &item.kind,
                    MenuItemKind::Action(UserAction::OpenCosmeticsPicker(_))
                )
            })
            .map(|item| item.label.clone()),
    );
    for user in users {
        let menu = member_menu(app, *user);
        for id in ["block-nameplate-here", "reset-member-cosmetics"] {
            found.extend(item(&menu, id).map(|item| item.label.clone()));
        }
    }
    found
}

fn choice(banner: Patch<Snowflake>, font: Patch<Snowflake>) -> SetCosmetics {
    SetCosmetics {
        nameplate_id: banner,
        name_font_id: font,
        personal_nameplate_id: Patch::Keep,
        flag: fluxer_proto::models::Patch::Keep,
    }
}

// ---------------------------------------------------------------------------------------
// The window: what `flaxative_ui::app` asks of the image cache and the font registry

/// The window's image loader: the `ImageCache`, noting every URL it is handed.
struct Recording {
    cache: ImageCache,
    seen: Mutex<Vec<(Url, Option<RestrictedKind>)>>,
}

impl Recording {
    fn new(cache: ImageCache) -> Arc<Self> {
        Arc::new(Self {
            cache,
            seen: Mutex::new(Vec::new()),
        })
    }

    fn seen(&self) -> Vec<(Url, Option<RestrictedKind>)> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn note(&self, url: &Url, kind: Option<RestrictedKind>) {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((url.clone(), kind));
    }
}

impl ImageLoader for Recording {
    fn load(&self, url: Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
        self.note(&url, None);
        self.cache.load(url)
    }

    fn load_restricted(
        &self,
        url: Url,
        kind: RestrictedKind,
    ) -> BoxFuture<'static, Result<RestrictedBytes, ImageError>> {
        self.note(&url, Some(kind));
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
}

/// One account's window state, driven as the shell drives it.
struct Window {
    loader: Arc<Recording>,
    images: Images,
    local: Local,
}

impl Window {
    fn new(cache: &ImageCache) -> Self {
        let loader = Recording::new(cache.clone());
        Self {
            images: Images::new(Arc::clone(&loader) as Arc<dyn ImageLoader>),
            loader,
            local: Local::default(),
        }
    }

    /// One frame for `app`: the banners and name fonts the screen asks for, loaded.
    async fn frame(&mut self, app: &App) {
        let model = main::model_with(app, &self.local.member_list);
        let (still, animated) = media::banners_to_request(&model, app, &self.local);
        let _ = self.images.request_all([]);
        let _ = media::request_banners(&mut self.images, &still);
        let _ = media::request_banner_animation(&mut self.images, animated.as_ref());
        for url in still {
            self.load(url, RestrictedKind::NameplateStill).await;
        }
        if let Some(url) = animated {
            self.load(url, RestrictedKind::NameplateAnimated).await;
        }
        let mut fonts = media::wanted_fonts(&model, &self.local);
        fonts.extend(media::picker_wanted_fonts(app, &self.local));
        for font in fonts {
            if !self.local.fonts.want(&font) {
                continue;
            }
            self.local.fonts.asked(&font);
            // `request_restricted` marks it as asked; the load is the task it returns.
            let _ = self
                .images
                .request_restricted(&font.url, RestrictedKind::Font);
            if let Ok(RestrictedBytes::Font(bytes)) = self
                .loader
                .load_restricted(font.url.clone(), RestrictedKind::Font)
                .await
            {
                flaxative_ui::testing::load_name_font(&mut self.local.fonts, &font, bytes);
            }
        }
        // Each name drawn in a name font, checked in it by the real cache first
        // (hostile-server review, finding 2).
        // As the shell does before it asks (the window said its factor: 1 unless set).
        self.local.fonts.set_window_scale(
            flaxative_ui::app::scale_factor(app),
            Some(self.local.media.monitor_scale.unwrap_or(1.0)),
        );
        let mut names = media::wanted_names(&model, &self.local);
        names.extend(media::picker_wanted_names(app, &self.local));
        for (font, name) in names {
            while let Some((bytes, name, scale)) = self.local.fonts.name_to_check(&font, &name) {
                let hash = bytes.hash;
                let result = self
                    .loader
                    .check_font_text(bytes, name.clone(), scale)
                    .await;
                self.local
                    .fonts
                    .update(flaxative_ui::cosmetic_fonts::Message::NameChecked {
                        hash,
                        name,
                        scale_bits: scale.to_bits(),
                        ok: result.is_ok(),
                        retry: false,
                    });
            }
        }
    }

    /// The task `Images::request_restricted` returned, run here: its answer goes back to
    /// `Images::update`.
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

    /// Opens "Edit community profile" of `guild` as its menu row does.
    fn open_sheet(&mut self, guild: Snowflake) {
        community_profile::open_on(
            &mut self.local.account.community_profile,
            &[UserAction::OpenCosmeticsPicker(guild)],
        );
    }

    /// A click in the sheet's picker; what it tells the store.
    fn picker(&mut self, app: &App, message: cosmetics_picker::Message) -> Vec<UserAction> {
        community_profile::update(
            &mut self.local.account.community_profile,
            Sheet::Picker(message),
            app,
        )
    }

    fn picker_status(&self, app: &App) -> Option<String> {
        cosmetics_picker::status(app, &self.local.account.community_profile.picker)
    }
}

// ---------------------------------------------------------------------------------------
// The tests

/// Charles's rule, end to end: an account on upstream Fluxer (the second world) beside one on
/// a server with member cosmetics (the first), in one client. The upstream account shows no
/// banner, font, picker entry, Banners tab or moderation row, and its world receives no
/// cosmetics request (API or media), whatever it does: its member list, the guild menu, a
/// member menu, Settings → Profile, community settings, and even the cosmetics actions sent
/// to it directly. The first account, meanwhile, has them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn upstream_server_gets_zero_cosmetics_requests() {
    let worlds = DevWorlds::spawn(&fixtures(), "cosmetics_accounts");
    let rig = Rig::start(&worlds.first);
    let with = rig
        .sign_in(&worlds.first.instance_url, DEMO_LOGIN, true)
        .await;
    let upstream = rig
        .sign_in(&worlds.second.instance_url, DEMO_LOGIN, false)
        .await;
    assert_ne!(with, upstream);

    // The first account has member cosmetics: ada's row wears her banner and font.
    let app = rig.open_forked(with, &[ADA, RELAY]).await;
    let app = if row(&app, ADA).and_then(|row| row.cosmetics).is_some() {
        app
    } else {
        rig.wait_app(with, "ada's cosmetics on the first world", |app| {
            row(app, ADA).and_then(|row| row.cosmetics).is_some()
        })
        .await
    };
    assert!(app.cosmetics_supported());
    assert_eq!(
        cosmetics_rows(&app, &[ADA, RELAY]),
        [
            "Edit community profile",
            "Block this banner here",
            "Reset banner and font",
            "Block this banner here",
            "Reset banner and font"
        ],
        "ada {:?} relay {:?} relay row {:?}",
        worn(&app, FORKED, ADA),
        worn(&app, FORKED, RELAY),
        row(&app, RELAY).map(|row| row.cosmetics)
    );

    // The upstream account, in front: the same community, the same members (ada wears her
    // banner there too, in the fixture), and nothing of it.
    let app = rig.open_forked(upstream, &[ADA, RELAY]).await;
    assert!(!app.cosmetics_supported());
    assert!(
        rows(&app).iter().all(|row| row.cosmetics.is_none()),
        "a row with cosmetics on upstream"
    );
    assert!(cosmetics_rows(&app, &[ADA, RELAY]).is_empty());
    assert!(!perms::settings_tabs(&app, FORKED).contains(&GuildTab::Banners));
    let mut window = Window::new(&rig.cache);
    window.frame(&app).await;
    // The sheet does not open; Settings → Profile has no "Name style".
    window.open_sheet(FORKED);
    assert_eq!(
        community_profile::model(&app, &window.local.account.community_profile),
        None
    );
    rig.act(
        upstream,
        UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
    )
    .await;
    let app = rig
        .wait_app(upstream, "Settings → Profile", |app| {
            app.ui.settings == Some(SettingsTab::MyProfile)
        })
        .await;
    assert!(!cosmetics_picker::available(&app));
    assert_eq!(media::picker_open(&app, &window.local), None);
    window.frame(&app).await;
    rig.act(upstream, UserAction::OpenSettings(None)).await;
    // Community settings: no Banners tab; Moderation has no blocklist to fetch.
    rig.admin(
        upstream,
        AdminAction::OpenGuildSettings {
            guild_id: FORKED,
            tab: Some(GuildTab::Banners),
        },
    )
    .await;
    let app = rig
        .wait_app(upstream, "community settings open", |app| {
            app.admin.guild_settings.is_some()
        })
        .await;
    assert_ne!(
        app.admin.guild_settings.as_ref().map(|open| open.tab),
        Some(GuildTab::Banners)
    );
    rig.admin(
        upstream,
        AdminAction::SelectTab(SettingsTabRef::Guild(GuildTab::Moderation)),
    )
    .await;
    window.frame(&rig.app(upstream)).await;
    rig.admin(upstream, AdminAction::CloseSettings).await;
    // Every cosmetics action, sent as if a stale view had offered it: each does nothing.
    rig.acts(
        upstream,
        vec![
            UserAction::OpenCosmeticsPicker(FORKED),
            UserAction::SaveCosmetics {
                guild: FORKED,
                choice: choice(Patch::Set(TIDE), Patch::Set(SANS)),
            },
            UserAction::CosmeticsEverywhere(choice(Patch::Set(TIDE), Patch::Clear)),
            UserAction::ResetMemberCosmetics {
                guild: FORKED,
                user: ADA,
            },
            UserAction::BlockNameplateHere {
                guild: FORKED,
                nameplate: HARBOUR,
            },
            UserAction::SetNameplateBlocklist {
                guild: FORKED,
                ids: vec![HARBOUR],
            },
            UserAction::RenameNameplate {
                guild: FORKED,
                id: HARBOUR,
                name: "Renamed".to_owned(),
            },
            UserAction::DeleteNameplate {
                guild: FORKED,
                id: HARBOUR,
            },
        ],
    )
    .await;
    // A request the account does send, after them: once it is in, theirs would be too.
    rig.act(upstream, UserAction::SelectGuild(Some(FORKED)))
        .await;
    rig.act(
        upstream,
        UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
    )
    .await;
    rig.wait_app(upstream, "Settings → Profile again", |app| {
        app.ui.settings == Some(SettingsTab::MyProfile)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let app = rig.app(upstream);
    window.frame(&app).await;
    assert!(rows(&app).iter().all(|row| row.cosmetics.is_none()));
    assert!(app.cosmetics.catalogue.loaded().is_none());
    assert!(app.cosmetics.guild_lists.is_empty());

    let upstream_log = worlds.second.request_log();
    assert!(
        upstream_log
            .entries()
            .iter()
            .any(|seen| seen.path.starts_with("/api/v1/")),
        "the upstream world was used"
    );
    assert_eq!(
        cosmetics_requests(&upstream_log),
        Vec::<String>::new(),
        "cosmetics requests to the upstream world"
    );
    // Nothing the upstream window asked the image cache for is a cosmetics picture or font.
    assert!(
        window
            .loader
            .seen()
            .iter()
            .all(|(url, kind)| kind.is_none() && !is_cosmetics_path(url.path())),
        "{:?}",
        window.loader.seen()
    );
    // The first world was asked for its catalogue: the feature is on there.
    assert!(
        cosmetics_requests(&worlds.first.request_log())
            .iter()
            .any(|request| request == "GET /api/v1/cosmetics/catalogue")
    );
}

/// Account 1 saves a banner and a font in "Edit community profile"; account 2 (the second
/// login of the same world, in "Forked") receives the `GUILD_MEMBER_UPDATE`, and its member
/// list draws them: the banner's picture loads from the world's media host and the name is in
/// the font.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wear_a_banner_and_font_and_see_it_on_another_account() {
    let worlds = DevWorlds::spawn(&fixtures(), "cosmetics_accounts");
    let rig = Rig::start(&worlds.first);
    let one = rig
        .sign_in(&worlds.first.instance_url, DEMO_LOGIN, true)
        .await;
    let two = rig
        .sign_in(&worlds.first.instance_url, SECOND_LOGIN, false)
        .await;
    let app = rig.open_forked(two, &[ME, ADA]).await;
    assert_eq!(worn(&app, FORKED, ME), (None, None));
    assert!(row(&app, ME).and_then(|row| row.cosmetics).is_none());

    // Account 1: the guild menu's "Edit community profile", Tide and Cosmetics Sans, Save.
    let app = rig.open_forked(one, &[ME]).await;
    let mut window = Window::new(&rig.cache);
    let edit = menus::guild(&app, FORKED);
    let edit = item(&edit, "edit-community-profile").expect("Edit community profile");
    rig.click(one, edit).await;
    window.open_sheet(FORKED);
    let app = rig
        .wait_app(one, "the catalogue", |app| {
            app.cosmetics.catalogue.loaded().is_some()
        })
        .await;
    window.frame(&app).await;
    assert!(
        window
            .picker(&app, cosmetics_picker::Message::Banner(Some(TIDE)))
            .is_empty()
    );
    assert!(
        window
            .picker(&app, cosmetics_picker::Message::Font(Some(SANS)))
            .is_empty()
    );
    let save = window.picker(&app, cosmetics_picker::Message::Save);
    assert!(
        matches!(
            save.as_slice(),
            [UserAction::SaveCosmetics { guild: FORKED, choice }]
                if *choice == self::choice(Patch::Set(TIDE), Patch::Set(SANS))
        ),
        "{save:?}"
    );
    rig.acts(one, save).await;
    let app = rig
        .wait_app(one, "the save and its GUILD_MEMBER_UPDATE", |app| {
            app.cosmetics.picker.saved && worn(app, FORKED, ME) == (Some(TIDE), Some(SANS))
        })
        .await;
    assert_eq!(window.picker_status(&app).as_deref(), Some("Saved."));

    // Account 2 sees it.
    let app = rig
        .wait_app(two, "account 1's cosmetics on account 2", |app| {
            worn(app, FORKED, ME) == (Some(TIDE), Some(SANS)) && drawn(app, ME) == (true, true)
        })
        .await;
    let cosmetics = row(&app, ME)
        .and_then(|row| row.cosmetics)
        .expect("account 1's row has its cosmetics");
    let banner = cosmetics.banner.expect("a banner");
    let font = cosmetics.font.expect("a font");
    assert_eq!(font.family, "Cosmetics Sans");
    let media = media_origin(&app);
    assert_eq!(banner.still_1x.origin(), media);
    assert_eq!(font.url.origin(), media);
    assert!(banner.animated.is_none(), "Tide is a still banner");
    // Its window draws them: the picture decoded, the name in the font.
    let mut window = Window::new(&rig.cache);
    window.frame(&app).await;
    assert!(window.images.picture(banner.still_at(1.0)).is_some());
    assert!(window.local.fonts.font_for(&font).is_some());
    let me_row = row(&app, ME).expect("account 1's row");
    assert_ne!(
        member_list::name_font(&me_row, &window.local.fonts),
        flaxative_ui::theme::fonts::FONT_SANS_MEDIUM
    );
}

/// "Use in all communities" with a banner "Forked" blocks: "Second Guild" gets it, "Forked"
/// is skipped (`202 {guild_count, skipped_count}`, Decision 7), and the sheet says so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn everywhere_skips_a_blocking_community() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_accounts");
    let rig = Rig::start(&server);
    let one = rig.sign_in(&server.instance_url, DEMO_LOGIN, true).await;
    let app = rig
        .wait_app(one, "Second Guild", |app| {
            app.guilds
                .by_id
                .get(&SECOND)
                .is_some_and(|record| !record.unavailable)
        })
        .await;
    let mut window = Window::new(&rig.cache);
    window.open_sheet(SECOND);
    rig.act(one, UserAction::OpenCosmeticsPicker(SECOND)).await;
    assert!(
        window
            .picker(&app, cosmetics_picker::Message::Banner(Some(FIREFLIES)))
            .is_empty()
    );
    let everywhere = window.picker(&app, cosmetics_picker::Message::Everywhere);
    assert!(
        matches!(
            everywhere.as_slice(),
            [UserAction::CosmeticsEverywhere(sent)]
                if *sent == choice(Patch::Set(FIREFLIES), Patch::Clear)
        ),
        "{everywhere:?}"
    );
    rig.acts(one, everywhere).await;
    let app = rig
        .wait_app(one, "the everywhere answer and its update", |app| {
            app.cosmetics.everywhere.is_some() && worn(app, SECOND, ME).0 == Some(FIREFLIES)
        })
        .await;
    assert_eq!(
        app.cosmetics.everywhere,
        Some(EverywhereResult {
            applied: 1,
            skipped: 1,
            hidden: 0,
        })
    );
    assert_eq!(worn(&app, FORKED, ME), (None, None));
    let status = window.picker_status(&app).expect("a status line");
    assert!(status.starts_with("Applied in 1 community."), "{status}");
    assert!(status.contains('1'), "{status}");
    // Nothing reached "Forked" later either.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(worn(&rig.app(one), FORKED, ME), (None, None));
}

/// A banner of "Second Guild" worn in "Forked" comes off when its wearer leaves "Second
/// Guild" (spec §5.6, the server's clearing job), for the wearer and for the other account;
/// the font stays, and the picker no longer lists "Second Guild".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn community_banner_cleared_when_wearer_leaves_source() {
    let worlds = DevWorlds::spawn(&fixtures(), "cosmetics_accounts");
    let rig = Rig::start(&worlds.first);
    let one = rig
        .sign_in(&worlds.first.instance_url, DEMO_LOGIN, true)
        .await;
    let two = rig
        .sign_in(&worlds.first.instance_url, SECOND_LOGIN, false)
        .await;
    rig.open_forked(two, &[ME]).await;
    rig.open_forked(one, &[ME]).await;
    rig.wait_app(one, "Second Guild", |app| {
        app.guilds
            .by_id
            .get(&SECOND)
            .is_some_and(|record| !record.unavailable)
    })
    .await;
    rig.act(one, UserAction::OpenCosmeticsPicker(FORKED)).await;
    rig.act(
        one,
        UserAction::SaveCosmetics {
            guild: FORKED,
            choice: choice(Patch::Set(HARBOUR), Patch::Set(SANS)),
        },
    )
    .await;
    let app = rig
        .wait_app(
            one,
            "Harbour lights worn, Second Guild's list known",
            |app| {
                worn(app, FORKED, ME) == (Some(HARBOUR), Some(SANS))
                    && app
                        .cosmetics
                        .guild_lists
                        .get(&SECOND)
                        .and_then(GuildNameplates::nameplates)
                        .is_some()
            },
        )
        .await;
    assert!(
        flaxative_core::selectors::cosmetics::picker_banners(&app, FORKED)
            .iter()
            .any(|section| matches!(
                &section.title,
                flaxative_core::selectors::cosmetics::PickerTitle::Community { guild, .. }
                    if *guild == SECOND
            ))
    );
    rig.wait_app(two, "Harbour lights on account 2", |app| {
        worn(app, FORKED, ME).0 == Some(HARBOUR) && drawn(app, ME).0
    })
    .await;

    // Leave "Second Guild" from its menu, confirmed.
    let menu = menus::guild(&app, SECOND);
    assert!(item(&menu, "leave-community").is_some());
    rig.act(
        one,
        UserAction::LeaveGuild {
            guild_id: SECOND,
            confirmed: true,
        },
    )
    .await;
    let app = rig
        .wait_app(one, "the banner off", |app| {
            !app.guilds.by_id.contains_key(&SECOND)
                && worn(app, FORKED, ME).0.is_none()
                && drawn(app, ME) == (false, true)
        })
        .await;
    assert_eq!(worn(&app, FORKED, ME), (None, Some(SANS)));
    let cosmetics = row(&app, ME)
        .and_then(|row| row.cosmetics)
        .expect("the font");
    assert!(cosmetics.banner.is_none());
    assert!(
        flaxative_core::selectors::cosmetics::picker_banners(&app, FORKED)
            .iter()
            .all(|section| !matches!(
                section.title,
                flaxative_core::selectors::cosmetics::PickerTitle::Community { .. }
            ))
    );
    let app = rig
        .wait_app(two, "the banner off on account 2", |app| {
            worn(app, FORKED, ME) == (None, Some(SANS)) && drawn(app, ME) == (false, true)
        })
        .await;
    assert!(
        row(&app, ME)
            .and_then(|row| row.cosmetics)
            .is_some_and(|cosmetics| cosmetics.banner.is_none() && cosmetics.font.is_some())
    );
}

/// The owner of "Forked" blocks relay's banner from "Second Guild" there ("Block this banner
/// here") and resets ada's banner and font ("Reset banner and font"): both rows lose them,
/// on both accounts; a blocked banner offers no second block.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn moderator_reset_and_block_clear_the_row() {
    let worlds = DevWorlds::spawn(&fixtures(), "cosmetics_accounts");
    let rig = Rig::start(&worlds.first);
    let one = rig
        .sign_in(&worlds.first.instance_url, DEMO_LOGIN, true)
        .await;
    let two = rig
        .sign_in(&worlds.first.instance_url, SECOND_LOGIN, false)
        .await;
    rig.open_forked(two, &[ADA, RELAY]).await;
    rig.open_forked(one, &[ADA, RELAY]).await;
    rig.wait_app(one, "relay's and ada's cosmetics", |app| {
        worn(app, FORKED, RELAY).0 == Some(HARBOUR) && worn(app, FORKED, ADA).1 == Some(SANS)
    })
    .await;

    // Block relay's banner here.
    let menu = member_menu(&rig.app(one), RELAY);
    let block = item(&menu, "block-nameplate-here").expect("Block this banner here");
    assert_eq!(block.label, "Block this banner here");
    rig.click(one, block).await;
    let app = rig
        .wait_app(one, "relay's banner off", |app| {
            worn(app, FORKED, RELAY).0.is_none()
                && drawn(app, RELAY) == (false, false)
                && app
                    .cosmetics
                    .blocklists
                    .get(&FORKED)
                    .is_some_and(|ids| ids.contains(&HARBOUR))
        })
        .await;
    assert!(row(&app, RELAY).and_then(|row| row.cosmetics).is_none());
    // The list kept "Fireflies", blocked before.
    assert!(app.cosmetics.blocklists[&FORKED].contains(&FIREFLIES));
    assert!(app.cosmetics.moderation_error(FORKED).is_none());

    // Reset ada's banner and font.
    let menu = member_menu(&app, ADA);
    let reset = item(&menu, "reset-member-cosmetics").expect("Reset banner and font");
    rig.click(one, reset).await;
    let app = rig
        .wait_app(one, "ada's cosmetics off", |app| {
            worn(app, FORKED, ADA) == (None, None) && drawn(app, ADA) == (false, false)
        })
        .await;
    assert!(row(&app, ADA).and_then(|row| row.cosmetics).is_none());
    assert!(item(&member_menu(&app, ADA), "reset-member-cosmetics").is_none());
    assert!(item(&member_menu(&app, RELAY), "block-nameplate-here").is_none());

    // The other account's rows follow.
    let app = rig
        .wait_app(two, "both rows cleared on account 2", |app| {
            worn(app, FORKED, ADA) == (None, None)
                && worn(app, FORKED, RELAY).0.is_none()
                && drawn(app, ADA) == (false, false)
                && drawn(app, RELAY) == (false, false)
        })
        .await;
    assert!(row(&app, ADA).and_then(|row| row.cosmetics).is_none());
    assert!(row(&app, RELAY).and_then(|row| row.cosmetics).is_none());
}

/// Community settings → Banners of "Forked": its list loads (empty), and when another member
/// adds a banner (`GUILD_NAMEPLATES_UPDATE`) the tab lists it and its picture loads. With
/// "Edit community profile" left open under the settings (they take the whole window), the
/// tab's pictures come first and the picker's tiles still get theirs (review notes of
/// #1449); once the settings close, the picker's come first again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nameplates_update_refreshes_the_banners_tab() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_accounts");
    let rig = Rig::start(&server);
    let one = rig.sign_in(&server.instance_url, DEMO_LOGIN, true).await;
    let app = rig.open_forked(one, &[ADA]).await;
    let mut window = Window::new(&rig.cache);

    // The picker's sheet first (its lists load), then the settings over it.
    let edit = menus::guild(&app, FORKED);
    rig.click(
        one,
        item(&edit, "edit-community-profile").expect("Edit community profile"),
    )
    .await;
    window.open_sheet(FORKED);
    rig.wait_app(one, "the picker's lists", |app| {
        app.cosmetics.catalogue.loaded().is_some()
            && second_available(app)
            && app
                .cosmetics
                .guild_lists
                .get(&SECOND)
                .and_then(GuildNameplates::nameplates)
                .is_some()
    })
    .await;
    rig.admin(
        one,
        AdminAction::OpenGuildSettings {
            guild_id: FORKED,
            tab: Some(GuildTab::Banners),
        },
    )
    .await;
    let app = rig
        .wait_app(one, "the Banners tab with its list", |app| {
            app.admin
                .guild_settings
                .as_ref()
                .is_some_and(|open| open.tab == GuildTab::Banners)
                && app
                    .cosmetics
                    .guild_lists
                    .get(&FORKED)
                    .and_then(GuildNameplates::nameplates)
                    .is_some()
        })
        .await;
    assert!(banners_tab(&app, FORKED).rows.is_empty());
    let picker_tiles = |app: &App, window: &Window| {
        cosmetics_picker::wanted_banners(
            app,
            &window.local.account.community_profile.picker,
            Some(FORKED),
            media::banner_scale(app, &window.local.media),
            media::MAX_STILL_BANNERS,
        )
    };
    let tiles = picker_tiles(&app, &window);
    assert!(
        tiles.len() >= 5,
        "{tiles:?} {:?}",
        app.cosmetics.guild_lists
    );
    window.frame(&app).await;

    // Another member adds "Paper boats".
    server
        .cosmetics_script()
        .trigger("paper_boats")
        .expect("the step");
    let app = rig
        .wait_app(one, "Paper boats in the tab", |app| {
            banners_tab(app, FORKED)
                .rows
                .iter()
                .any(|row| row.id == PAPER_BOATS)
        })
        .await;
    let tab = banners_tab(&app, FORKED);
    assert_eq!(tab.rows.len(), 1);
    assert_eq!(tab.rows[0].name, "Paper boats");
    assert_eq!(tab.rows[0].creator, Some(ADA));
    assert_eq!(tab.count, 1);
    let still = tab.rows[0]
        .banner
        .as_ref()
        .expect("its pictures")
        .still_at(media::banner_scale(&app, &window.local.media))
        .clone();
    let (wanted, animated) = media::banners_to_request(
        &main::model_with(&app, &window.local.member_list),
        &app,
        &window.local,
    );
    assert_eq!(
        wanted.first(),
        Some(&still),
        "the tab's picture comes first"
    );
    assert!(animated.is_none());
    assert!(wanted.len() <= media::MAX_STILL_BANNERS);
    // The picker's tiles (now with "Paper boats" too) are all still asked for.
    for tile in picker_tiles(&app, &window) {
        assert!(wanted.contains(&tile), "{tile} crowded out: {wanted:?}");
    }
    window.frame(&app).await;
    assert!(
        window.images.picture(&still).is_some(),
        "the tab's picture loaded"
    );

    // The settings close: the sheet is there again, its tiles first.
    rig.admin(one, AdminAction::CloseSettings).await;
    let app = rig
        .wait_app(one, "the settings closed", |app| {
            app.admin.guild_settings.is_none()
        })
        .await;
    let (wanted, _) = media::banners_to_request(
        &main::model_with(&app, &window.local.member_list),
        &app,
        &window.local,
    );
    let tiles = picker_tiles(&app, &window);
    assert!(tiles.contains(&still));
    assert_eq!(&wanted[..tiles.len()], &tiles[..]);
}

/// Review Focus 5: "Forked" with 1,000 members, 200 of them wearing one of 200 banners,
/// scrolled from top to bottom in 20 steps at 2x: at every step at most 40 still banners are
/// decoded and the `Images` budget holds; nothing animates without a hovered row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scrolling_1000_members_keeps_banners_within_budget() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_large");
    let rig = Rig::start(&server);
    let one = rig.sign_in(&server.instance_url, DEMO_LOGIN, true).await;
    rig.act(one, UserAction::SelectGuild(Some(FORKED))).await;
    rig.act(one, UserAction::SelectChannel(GENERAL)).await;
    // The ranges follow the viewport (#195): a viewport of 700 rows with the largest buffer
    // asks for the ten pages the server allows, rows 0 to 999.
    rig.act(
        one,
        UserAction::MemberListViewport {
            guild_id: FORKED,
            channel_id: GENERAL,
            first: 0,
            last: 699,
            buffer: 256,
        },
    )
    .await;
    let counts = |app: &App| {
        let rows = rows(app);
        let banners = rows
            .iter()
            .filter(|row| row.cosmetics.as_ref().is_some_and(|c| c.banner.is_some()))
            .count();
        (rows.len(), banners)
    };
    let deadline = std::time::Instant::now() + STEP;
    let app = loop {
        let app = rig.app(one);
        // The ten ranges' 1,000 rows (`MEMBER_LIST_MAX_RANGES`) count the group headers too.
        let (members, banners) = counts(&app);
        let groups = flaxative_ui::testing::whole_member_list(&app).len();
        if members + groups == 1_000 && banners == 200 {
            break app;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "rows and banners: {:?}",
            counts(&app)
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let groups = &flaxative_ui::testing::whole_member_list(&app);
    let kind = member_list::ListKind::Community;
    let all = rows(&app);

    let mut window = Window::new(&rig.cache);
    window.local.media.monitor_scale = Some(2.0);
    // The list's height: its rows, their slots and the group headers, generously.
    let content: f32 = member_list::list_height(groups, kind, false)
        + all.len() as f32 * 8.0
        + groups.len() as f32 * 48.0;
    let height = 800.0;
    let steps = 20;
    let mut seen = HashSet::new();
    let mut last_end = 0;
    for step in 0..steps {
        let offset_y = (content - height).max(0.0) * step as f32 / (steps - 1) as f32;
        let viewport = member_list::MemberViewport { offset_y, height };
        window.local.member_list.scrolled(viewport);
        window.frame(&app).await;
        let model = main::model_with(&app, &window.local.member_list);
        let (wanted, animated) = media::banners_to_request(&model, &app, &window.local);
        assert!(
            animated.is_none(),
            "an animation without hover at {offset_y}"
        );
        assert!(wanted.len() <= media::MAX_STILL_BANNERS);
        seen.extend(wanted.iter().cloned());
        let decoded = window.images.still_banners_decoded();
        assert!(
            decoded <= media::MAX_STILL_BANNERS,
            "{decoded} decoded at {offset_y}"
        );
        // The pictures held: at most 40 banners at 640x128, inside the 96 MiB budget.
        assert!(
            window.images.bytes() <= media::MAX_STILL_BANNERS * 640 * 128 * 4,
            "{} bytes at {offset_y}",
            window.images.bytes()
        );
        assert!(window.images.bytes() <= flaxative_ui::images::DEFAULT_MAX_BYTES);
        last_end = member_list::visible_rows(groups, kind, viewport, false).end;
    }
    assert_eq!(
        last_end,
        all.len(),
        "the last step shows the end of the list"
    );
    assert!(
        seen.len() > 2 * media::MAX_STILL_BANNERS,
        "only {} banners scrolled past: the budget is not tested",
        seen.len()
    );
    // No animation was asked for, of the loader or of the server.
    assert!(
        window
            .loader
            .seen()
            .iter()
            .all(|(_, kind)| *kind != Some(RestrictedKind::NameplateAnimated))
    );
    let pictures: Vec<String> = server
        .request_log()
        .entries()
        .into_iter()
        .map(|seen| seen.path)
        .filter(|path| path.contains("nameplates/"))
        .collect();
    assert!(pictures.len() >= seen.len(), "{} fetched", pictures.len());
    assert!(
        pictures.iter().all(|path| !path.contains("/a_")),
        "an animation was fetched"
    );
}

/// Every URL the image cache is handed for cosmetics, by every account's window, is on that
/// account's own media host: banners of the member list, the picker and the Banners tab, the
/// fonts of the rows and the picker. The upstream account's window hands it none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cosmetics_urls_never_leave_the_media_host() {
    let worlds = DevWorlds::spawn(&fixtures(), "cosmetics_accounts");
    let rig = Rig::start(&worlds.first);
    let one = rig
        .sign_in(&worlds.first.instance_url, DEMO_LOGIN, true)
        .await;
    let two = rig
        .sign_in(&worlds.first.instance_url, SECOND_LOGIN, false)
        .await;
    let upstream = rig
        .sign_in(&worlds.second.instance_url, DEMO_LOGIN, false)
        .await;

    let mut windows = Vec::new();
    for key in [one, two, upstream] {
        let app = rig.open_forked(key, &[ADA]).await;
        let mut window = Window::new(&rig.cache);
        window.frame(&app).await;
        windows.push((key, window));
    }
    // Account 1 also opens the picker and the Banners tab, and hovers ada's row (her banner
    // is animated).
    rig.front(one).await;
    rig.act(one, UserAction::OpenCosmeticsPicker(FORKED)).await;
    let app = rig
        .wait_app(one, "the picker's lists", |app| {
            app.cosmetics.catalogue.loaded().is_some()
                && second_available(app)
                && app
                    .cosmetics
                    .guild_lists
                    .get(&SECOND)
                    .and_then(GuildNameplates::nameplates)
                    .is_some()
        })
        .await;
    {
        let window = &mut windows[0].1;
        window.open_sheet(FORKED);
        window.local.media.hover(media::Hovered::MemberRow(ADA));
        // The animation is asked for once the pointer has rested on the row.
        window.local.media.elapsed += media::BANNER_DWELL;
        window.frame(&app).await;
    }
    rig.admin(
        one,
        AdminAction::OpenGuildSettings {
            guild_id: SECOND,
            tab: Some(GuildTab::Banners),
        },
    )
    .await;
    rig.admin(
        one,
        AdminAction::OpenGuildSettings {
            guild_id: FORKED,
            tab: Some(GuildTab::Banners),
        },
    )
    .await;
    worlds
        .first
        .cosmetics_script()
        .trigger("paper_boats")
        .expect("the step");
    let app = rig
        .wait_app(one, "Paper boats", |app| {
            !banners_tab(app, FORKED).rows.is_empty()
        })
        .await;
    windows[0].1.frame(&app).await;

    let mut cosmetics_loads = 0;
    for (key, window) in &windows {
        let app = rig.app(*key);
        let origin = media_origin(&app);
        for (url, kind) in window.loader.seen() {
            if kind.is_some() || is_cosmetics_path(url.path()) {
                cosmetics_loads += 1;
                assert_eq!(url.origin(), origin, "{url} for {key:?}");
            }
        }
    }
    let first = &windows[0].1.loader.seen();
    for kind in [
        RestrictedKind::NameplateStill,
        RestrictedKind::NameplateAnimated,
        RestrictedKind::Font,
    ] {
        assert!(
            first.iter().any(|(_, seen)| *seen == Some(kind)),
            "no {kind:?} load: {first:?}"
        );
    }
    assert!(cosmetics_loads > 0);
    assert!(
        windows[2]
            .1
            .loader
            .seen()
            .iter()
            .all(|(url, kind)| kind.is_none() && !is_cosmetics_path(url.path()))
    );
    // The servers agree: the media paths reached the first world only.
    let media = |log: &RequestLog| {
        log.entries()
            .into_iter()
            .filter(|seen| {
                seen.path.contains("nameplates/") || seen.path.contains("cosmetic-fonts/")
            })
            .count()
    };
    assert!(media(&worlds.first.request_log()) > 0);
    assert_eq!(media(&worlds.second.request_log()), 0);
}

/// The review nit on PR #1490, as the client behaves today (for Charles to decide; not
/// changed here): "Use in all communities" in the sheet of a community where the user wears
/// nothing, with nothing picked, sends "no banner, no font" to every community, which takes
/// off what they wear elsewhere.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn use_in_all_communities_with_nothing_picked_clears_everywhere() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_accounts");
    let rig = Rig::start(&server);
    let one = rig.sign_in(&server.instance_url, DEMO_LOGIN, true).await;
    rig.wait_app(one, "Second Guild", |app| {
        app.guilds
            .by_id
            .get(&SECOND)
            .is_some_and(|record| !record.unavailable)
    })
    .await;
    rig.act(
        one,
        UserAction::SaveCosmetics {
            guild: SECOND,
            choice: choice(Patch::Set(TIDE), Patch::Set(SANS)),
        },
    )
    .await;
    let app = rig
        .wait_app(one, "Tide in Second Guild", |app| {
            worn(app, SECOND, ME) == (Some(TIDE), Some(SANS))
        })
        .await;
    assert_eq!(worn(&app, FORKED, ME), (None, None));

    // "Forked"'s sheet, nothing picked: "Use in all communities".
    let mut window = Window::new(&rig.cache);
    window.open_sheet(FORKED);
    rig.act(one, UserAction::OpenCosmeticsPicker(FORKED)).await;
    let everywhere = window.picker(&app, cosmetics_picker::Message::Everywhere);
    assert!(
        matches!(
            everywhere.as_slice(),
            [UserAction::CosmeticsEverywhere(sent)]
                if *sent == choice(Patch::Clear, Patch::Clear)
        ),
        "today: nothing worn and nothing picked is sent as a clear: {everywhere:?}"
    );
    rig.acts(one, everywhere).await;
    let app = rig
        .wait_app(one, "the clear everywhere", |app| {
            app.cosmetics.everywhere.is_some() && worn(app, SECOND, ME) == (None, None)
        })
        .await;
    assert_eq!(
        app.cosmetics.everywhere,
        Some(EverywhereResult {
            applied: 2,
            skipped: 0,
            hidden: 0,
        })
    );
    assert_eq!(
        window.picker_status(&app).as_deref(),
        Some("Applied in 2 communities.")
    );
}

// ---------------------------------------------------------------------------------------
// #1484: a name font as the last-resort glyph fallback

/// The code point only the test's name font covers: the last one of Supplementary Private
/// Use Area-B, which no bundled font and (as far as can be known) no installed one maps.
const PRIVATE: char = '\u{10FFFD}';

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// The glyph of each printable ASCII character in the font's format 4 `cmap` subtable.
fn ascii_glyphs(font: &[u8], cmap: usize) -> Vec<(u32, u16)> {
    let count = usize::from(u16_at(font, cmap + 2));
    let table = (0..count)
        .map(|index| cmap + 4 + index * 8)
        .map(|record| cmap + u32_at(font, record + 4) as usize)
        .find(|table| u16_at(font, *table) == 4)
        .expect("a format 4 subtable");
    let segments = usize::from(u16_at(font, table + 6) / 2);
    let ends = table + 14;
    let starts = ends + segments * 2 + 2;
    let deltas = starts + segments * 2;
    let ranges = deltas + segments * 2;
    let mut glyphs = Vec::new();
    for c in 0x20u16..0x7f {
        for segment in 0..segments {
            let (start, end) = (
                u16_at(font, starts + segment * 2),
                u16_at(font, ends + segment * 2),
            );
            if c < start || c > end {
                continue;
            }
            let delta = u16_at(font, deltas + segment * 2);
            let range = u16_at(font, ranges + segment * 2);
            let glyph = if range == 0 {
                c.wrapping_add(delta)
            } else {
                let at = ranges + segment * 2 + usize::from(range) + usize::from(c - start) * 2;
                match u16_at(font, at) {
                    0 => 0,
                    glyph => glyph.wrapping_add(delta),
                }
            };
            if glyph != 0 {
                glyphs.push((u32::from(c), glyph));
            }
            break;
        }
    }
    glyphs
}

/// `fixtures/fonts/cosmetics-sans.ttf` whose `cmap` also maps [`PRIVATE`] (to the glyph of
/// "W"): a format 12 subtable appended to the file, the directory pointed at it.
fn font_covering_private() -> Vec<u8> {
    let mut font = std::fs::read(fixtures().join("fonts/cosmetics-sans.ttf")).expect("the font");
    let tables = usize::from(u16_at(&font, 4));
    let record = (0..tables)
        .map(|index| 12 + index * 16)
        .find(|record| &font[*record..*record + 4] == b"cmap")
        .expect("a cmap");
    let cmap = u32_at(&font, record + 8) as usize;
    let mut groups = ascii_glyphs(&font, cmap);
    let w = groups
        .iter()
        .find(|(c, _)| *c == u32::from('W'))
        .map(|(_, glyph)| *glyph)
        .expect("W");
    groups.push((u32::from(PRIVATE), w));
    let mut subtable = Vec::new();
    subtable.extend(12u16.to_be_bytes());
    subtable.extend(0u16.to_be_bytes());
    subtable.extend(((16 + groups.len() * 12) as u32).to_be_bytes());
    subtable.extend(0u32.to_be_bytes());
    subtable.extend((groups.len() as u32).to_be_bytes());
    for (c, glyph) in &groups {
        subtable.extend(c.to_be_bytes());
        subtable.extend(c.to_be_bytes());
        subtable.extend(u32::from(*glyph).to_be_bytes());
    }
    let mut table = Vec::new();
    table.extend(0u16.to_be_bytes());
    table.extend(1u16.to_be_bytes());
    table.extend(3u16.to_be_bytes());
    table.extend(10u16.to_be_bytes());
    table.extend(12u32.to_be_bytes());
    table.extend(subtable);
    while !font.len().is_multiple_of(4) {
        font.push(0);
    }
    let offset = font.len() as u32;
    let length = table.len() as u32;
    let mut padded = table.clone();
    while !padded.len().is_multiple_of(4) {
        padded.push(0);
    }
    let checksum = padded
        .chunks(4)
        .map(|word| u32::from_be_bytes([word[0], word[1], word[2], word[3]]))
        .fold(0u32, u32::wrapping_add);
    font.extend(padded);
    font[record + 4..record + 8].copy_from_slice(&checksum.to_be_bytes());
    font[record + 8..record + 12].copy_from_slice(&offset.to_be_bytes());
    font[record + 12..record + 16].copy_from_slice(&length.to_be_bytes());
    font
}

/// #1484: a member's name font that covers a character no other font has is loaded the way
/// the window loads it (validated by `flaxative-platform`, registered with iced's font system),
/// and a message in `#general` holding that character is drawn exactly as before the font was
/// loaded: its family is left out of cosmic-text's last-resort fallback, so it draws no
/// glyph of another text (`server_font_never_reaches_messages_or_popouts` covers the fonts
/// the window hands the texts).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_name_font_draws_no_glyph_of_another_text() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_accounts");
    let rig = Rig::start(&server);
    let one = rig.sign_in(&server.instance_url, DEMO_LOGIN, true).await;
    rig.open_forked(one, &[ADA]).await;
    let text = format!("only the name font has {PRIVATE}{PRIVATE}{PRIVATE}");
    rig.act(
        one,
        UserAction::ComposerEdited {
            channel_id: GENERAL,
            text: text.clone(),
            cursor: text.len(),
        },
    )
    .await;
    rig.act(one, UserAction::SendDraft(GENERAL)).await;
    let app = rig
        .wait_app(one, "the message", |app| {
            app.messages
                .by_channel
                .get(&GENERAL)
                .is_some_and(|channel| {
                    channel.items.values().any(|record| {
                        record.message.content == text
                            && record.state == flaxative_core::messages::MessageState::Sent
                    })
                })
        })
        .await;

    let bytes = font_covering_private();
    let metrics = flaxative_platform::cosmetic_fonts::validate(&bytes, "Cosmetics Sans")
        .expect("the client takes the font");
    let ada = row(&app, ADA)
        .and_then(|row| row.cosmetics)
        .and_then(|cosmetics| cosmetics.font)
        .expect("ada's font");
    let local = Local::default();
    let mut offscreen = flaxative_ui::testing::Offscreen::tiny_skia();
    let before = offscreen.render(flaxative_ui::view(&app, &local), (1280, 720));

    let mut fonts = local.fonts.clone();
    let font = FontBytes {
        hash: Sha256::digest(&bytes).into(),
        bytes: Arc::from(bytes),
        metrics,
    };
    assert!(flaxative_ui::testing::load_name_font(
        &mut fonts, &ada, font
    ));
    // The same window state, without the registry: only the process's font system changed.
    let mut offscreen = flaxative_ui::testing::Offscreen::tiny_skia();
    let after = offscreen.render(flaxative_ui::view(&app, &local), (1280, 720));
    let list_left = 1280 - 264;
    let changed = before
        .enumerate_pixels()
        .filter(|(x, y, pixel)| *x < list_left && after.get_pixel(*x, *y) != *pixel)
        .count();
    // The name font is loaded and can be asked for by name.
    assert!(fonts.font_for(&ada).is_some());
    // The member list, whose fonts come from the window's registry (empty here), is as it was.
    assert!(
        before
            .enumerate_pixels()
            .all(|(x, y, pixel)| x < list_left || after.get_pixel(x, y) == pixel)
    );
    if let Some(dir) = std::env::var_os("FLUXER_UI_DUMP_DIR") {
        let dir = Path::new(&dir);
        before
            .save(dir.join("issue_1484_before.png"))
            .expect("dump");
        after.save(dir.join("issue_1484_after.png")).expect("dump");
    }
    assert_eq!(
        changed, 0,
        "the name font drew the message's private-use characters (#1484)"
    );
}

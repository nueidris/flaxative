//! Game icons acceptance (game icons client plan Task 9; spec §5, §6.7, §7, §9): the whole
//! client, in-process, against the devserver's `game_icons` worlds. Tokens live in a
//! `MemoryTokenStore`, files under `Paths::under(tempdir)`; the game detector is the fake
//! (`flaxative_platform::games::fake`) on a games clock that moves only when a test says, the
//! voice room and sound devices are the fakes. No window, keyring or desktop, and nothing here
//! contacts Steam or the live instance: the app ids and icons are the devserver's made-up
//! table (`crates/fluxer-devserver/src/game_icons.rs`).
//!
//! The window is played by [`Window`], as `flaxative_ui::app` drives it after each snapshot:
//! `media::game_icons_wanted` (the Activity cards near the viewport, game icons spec §7.8,
//! then the open profile's card), each URL through `Images::request_restricted(url, RestrictedKind::GameIcon)` and,
//! when that starts a load, the load through the window's `ImageCache` (on the runtime's
//! `MediaHttp`, so its media hosts) handed back to `Images::update`. A tile "draws the icon"
//! when its slot's chosen picture (`GameIconSlot::shown`: the cover, else the icon once the
//! cover failed, #1523) is held by `Images`, as `widgets::game_icon::tile` does; otherwise
//! it draws the glyph.
//!
//! - `upstream_server_gets_zero_game_icon_requests` (Charles's capability rule, Review
//!   Focus 5): two accounts in one client, one on a server with game icons and one on a
//!   server without them that serves the same presences, icons included. The second sends no
//!   `steam_app_id`, makes no lookup and no media load under `game-icons/`, and draws no
//!   slot; the first does all of it. Switching accounts and logging the first out keep them
//!   apart.
//! - `steam_game_sends_its_id_and_shows_the_looked_up_icon`: the id goes out, the own row and
//!   card show the icon after the lookup, other members' icons arrive through presence and
//!   are drawn, ada keeps hers through the scenario's scripted update, and a watcher (what
//!   another account's client receives) gets the icon. #1523: the own row and ada's draw the
//!   cover picture (at 128, as the card), grace's the icon (no cover), linus's the icon
//!   once his cover failed.
//! - `own_icon_appears_after_the_race` (Review Focus 4): the first play of a game the instance
//!   has not stored yet: `null`, then the one retry 10 s later answers the icon.
//! - `added_game_sends_no_id_and_shows_the_glyph`, then "Don't show": no activity, no lookup.
//! - `fault_icons_fall_back_to_the_glyph` (Review Focus 2): an oversized, a non-square, a
//!   non-WebP and an off-host picture are each fetched once, refused, never asked again, and
//!   drawn as the glyph; the off-host target is never requested.
//! - `hostile_icons_read_as_none` (Review Focus 2): a path for a hash, an unknown source and
//!   extra members around a hash without a file: the glyph, no request but the media host's
//!   own path, and no retry storm.
//!
//! The rig's machine has been left alone for `AWAY`: an unattended machine, as the CI's
//! Windows runner is (`GetLastInputInfo`), so every run's own presence goes `idle` and `afk`
//! at the first idle tick after `READY`: one op 3 more in the gateway's budget wherever the
//! run is (#1502).
//!
//! Across all: the client's log (at `trace` for its own crates) names no app id and no icon
//! hash (spec §5.4).

#![cfg(feature = "devserver")]

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flaxative::games_rt::{DetectorSource, GamesClock, GamesWaker, SCAN_PLAYING_MS};
use flaxative::{ClientSnapshot, Config, Handle, IdleProbe, InputClock, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::games::{GameKey, GamesAction, GamesAvailability, GamesSettingChange, Source};
use flaxative_core::profiles::ProfileAnchor;
use flaxative_core::{AccountKey, App, Auth, ClientAction, ClientEvent, CoreEvent, UserAction};
use flaxative_platform::games::fake::FakeGamesControl;
use flaxative_platform::games::{GameDetector, SeenGame};
use flaxative_platform::media_source::MediaHttp;
use flaxative_platform::{DEFAULT_MAX_MEM_BYTES, ImageCache, MemoryTokenStore, Paths, TokenStore};
use flaxative_ui::Local;
use flaxative_ui::images::{
    FontBytes, ImageError, ImageLoader, ImageState, Images, LoadedImage, Message as ImageMessage,
    Picture, RestrictedBytes, RestrictedKind,
};
use flaxative_ui::screens::main::{self, media, profile_popout};
use flaxative_ui::widgets::game_icon::GameIconSlot;
use flaxative_voice::FakeRoom;
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer, DevWorlds, RequestLog};
use fluxer_proto::Snowflake;
use iced::futures::future::BoxFuture;
use secrecy::SecretString;
use serde_json::Value;
use tokio::sync::mpsc;
use url::Url;

const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// `demo` ("charlie"), the signed-in user.
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);
const GRACE: Snowflake = Snowflake(1_554_240_000_000_000_004);
const LINUS: Snowflake = Snowflake(1_554_240_000_000_000_005);
const HEDY: Snowflake = Snowflake(1_554_240_000_000_000_006);

/// The devserver's made-up Steam apps (`game_icons.rs`'s table) and their icons' hashes.
const QUEST_APP: u32 = 1_000_001;
const RACER_APP: u32 = 1_000_002;
const RACE_APP: u32 = 1_000_003;
const QUEST_HASH: &str = "3f9c0a7d12e4b8a6";
const RACER_HASH: &str = "5b2e81c4d09f3a77";
const RACE_HASH: &str = "7d4a0c9e1b2f6385";
const BIG_HASH: &str = "9e13b7a5c2d40f68";
const WIDE_HASH: &str = "a0c6e2f4b1d39857";
const NOT_WEBP_HASH: &str = "c3f1a9d7e5b20486";
const OFF_HOST_HASH: &str = "e8d6b4a2c0f19735";
/// #1523: "Example Quest"'s cover picture; "Example Glider" (linus), its icon and its cover
/// whose file always fails.
const QUEST_COVER_HASH: &str = "6a1e5c3b9d07f24e";
const GLIDER_HASH: &str = "4c8e2a6f0b1d3957";
const GLIDER_COVER_HASH: &str = "d2b0f8e6a4c13579";
/// The sizes the tiles ask for (#1523): a cover at 128 (row and card alike), an icon at its
/// largest, 64.
const ROW_COVER: u32 = 128;
const CARD_COVER: u32 = 128;
const ICON: u32 = 64;
/// The hostile scenario's well-formed hash without a file.
const EXTRAS_HASH: &str = "0123456789abcdef";
/// A game added by hand, its executable and process.
const ADDED: &str = "Example Quest Deluxe";
const ADDED_EXE: &str = "examplequestdeluxe.exe";
/// Everything a log line must not name: the app ids and the icons' hashes.
const SECRETS: [&str; 15] = [
    "1000001",
    "1000002",
    "1000003",
    "1000008",
    "1000009",
    QUEST_COVER_HASH,
    GLIDER_HASH,
    GLIDER_COVER_HASH,
    QUEST_HASH,
    RACER_HASH,
    RACE_HASH,
    BIG_HASH,
    WIDE_HASH,
    NOT_WEBP_HASH,
    OFF_HOST_HASH,
];

const STEP: Duration = Duration::from_secs(30);
/// How long the rig's machine says nobody has touched it (see the module's documentation):
/// past `IDLE_AFTER` and the default `afk_timeout`.
const AWAY: Duration = Duration::from_secs(2 * 60 * 60);
/// The own lookup's retry after a `null` (`flaxative_core::games::icons::OWN_ICON_RETRY`), and
/// how much later than that the test still waits for it.
const RETRY: Duration = Duration::from_secs(10);
const RETRY_SLACK: Duration = Duration::from_secs(20);
/// How far behind the system's clock the games clock starts: the games it sees must have
/// started before the store's (system) clock.
const GAMES_CLOCK_BEHIND_MS: u64 = 2 * 60 * 60 * 1000;
/// How long the window keeps drawing to show that a refused or missing icon is not fetched
/// again (the retry rule's first delays are 1 s growing to 10 s).
const WATCH: Duration = Duration::from_secs(4);

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

// ---- the log ------------------------------------------------------------------------------

/// Everything the client logs, from every test of this binary, at `trace` for its own crates.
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

/// The log names no app id and no icon hash (it did log the run).
fn assert_log_names_nothing() {
    let text = String::from_utf8_lossy(&logs().lock().unwrap_or_else(PoisonError::into_inner))
        .into_owned();
    assert!(text.contains("flaxative"), "the run logged nothing");
    for secret in SECRETS {
        let line = text.lines().find(|line| line.contains(secret));
        assert!(line.is_none(), "{secret:?} in the log: {line:?}");
    }
}

// ---- the fakes ----------------------------------------------------------------------------

/// The games thread's clock: Unix milliseconds that move only when the test says.
struct FakeGamesClock(AtomicU64);

impl GamesClock for FakeGamesClock {
    fn now_ms(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }

    fn waits(&self) -> bool {
        false
    }
}

fn system_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(0))
}

fn steam(app_id: u32, name: &str) -> SeenGame {
    SeenGame {
        key: GameKey::Steam(app_id),
        name: name.to_owned(),
        source: Source::Steam,
        pids: vec![31_337],
        started: None,
    }
}

fn added_game() -> SeenGame {
    SeenGame {
        key: GameKey::Exe(ADDED_EXE.to_owned()),
        name: ADDED.to_owned(),
        source: Source::Added,
        pids: vec![31_338],
        started: None,
    }
}

// ---- the rig ------------------------------------------------------------------------------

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

/// The requests of a world a server without game icons must never get: the lookup and
/// anything under the media path `game-icons/`.
fn game_icon_requests(log: &RequestLog) -> Vec<String> {
    log.entries()
        .into_iter()
        .filter(|seen| seen.path.contains("game-icons"))
        .map(|seen| format!("{} {}", seen.method, seen.path))
        .collect()
}

/// How often a world was asked for the icon file of `hash`.
fn media_hits(log: &RequestLog, hash: &str) -> usize {
    log.entries()
        .iter()
        .filter(|seen| seen.path == format!("/media/game-icons/steam/{hash}.webp"))
        .count()
}

fn lookups(log: &RequestLog) -> usize {
    log.entries()
        .iter()
        .filter(|seen| seen.method == "POST" && seen.path == "/api/v1/game-icons/steam/lookup")
        .count()
}

/// The `steam_app_id`s of every op 3 a world received.
fn sent_app_ids(server: &DevServer) -> Vec<Value> {
    server
        .presence()
        .ops()
        .iter()
        .flat_map(|op| {
            op["activities"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|entry| entry.get("steam_app_id").cloned())
        })
        .collect()
}

/// The game names of every op 3 a world received.
fn sent_games(server: &DevServer) -> Vec<String> {
    server
        .presence()
        .ops()
        .iter()
        .flat_map(|op| {
            op["activities"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|entry| entry["name"].as_str().map(str::to_owned))
        })
        .collect()
}

struct Rig {
    /// The UI's queue: the runtime stops when nobody holds it.
    _events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    games: FakeGamesControl,
    clock: Arc<FakeGamesClock>,
    waker: GamesWaker,
    /// The window's image cache, on the runtime's `MediaHttp` (as `main` wires them).
    cache: ImageCache,
    _home: tempfile::TempDir,
}

impl Rig {
    /// A client whose first account signs in on `first`, with the fake game detector.
    fn start(first: &DevServer) -> Rig {
        logs();
        let home = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let (room, _room) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let games = FakeGamesControl::new();
        let factory = {
            let games = games.clone();
            move || Ok(Box::new(games.detector()) as Box<dyn GameDetector>)
        };
        let clock = Arc::new(FakeGamesClock(AtomicU64::new(
            system_ms().saturating_sub(GAMES_CLOCK_BEHIND_MS),
        )));
        let waker = GamesWaker::new();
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
            .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
            .with_games(Some(DetectorSource::Custom(Box::new(factory))))
            .with_games_clock(Arc::clone(&clock) as Arc<dyn GamesClock>, waker.clone())
            .with_media_http(http)
            .with_images(Arc::new(cache.clone()))
            // Not the machine's own idle time: the CI's Windows runner says hours, a Linux
            // one without a session's idle API says nothing (then the windows' input, never
            // older than the run); the store's op 3s differed by one (#1502).
            .with_idle(
                Some(Arc::new(|| Some(AWAY)) as IdleProbe),
                Arc::new(|| AWAY) as InputClock,
            )
            .start();
        Rig {
            _events: events,
            handle,
            games,
            clock,
            waker,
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

    fn client(&self) -> Arc<ClientSnapshot> {
        Arc::clone(&self.handle.client_snapshots().borrow())
    }

    fn app(&self, key: AccountKey) -> App {
        app_of(&self.client(), key).expect("the account").clone()
    }

    async fn wait_for(
        &self,
        what: &str,
        limit: Duration,
        condition: impl Fn(&ClientSnapshot) -> bool,
    ) -> Arc<ClientSnapshot> {
        let mut snapshots = self.handle.client_snapshots();
        let snapshot = tokio::time::timeout(limit, snapshots.wait_for(|client| condition(client)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        Arc::clone(&snapshot)
    }

    /// Waits until `key`'s store satisfies `condition`; returns it.
    async fn wait_app(&self, key: AccountKey, what: &str, condition: impl Fn(&App) -> bool) -> App {
        self.wait_app_long(key, what, STEP, condition).await
    }

    async fn wait_app_long(
        &self,
        key: AccountKey,
        what: &str,
        limit: Duration,
        condition: impl Fn(&App) -> bool,
    ) -> App {
        let client = self
            .wait_for(what, limit, |client| {
                app_of(client, key).is_some_and(&condition)
            })
            .await;
        app_of(&client, key).expect("the account").clone()
    }

    /// Signs in as `login` on `instance`: at the login screen for the `first` account,
    /// through "Add an account" for the others. Waits for its live `READY`; returns its key.
    async fn sign_in(&self, instance: &Url, login: &str, first: bool) -> AccountKey {
        let client = if first {
            self.wait_for("the login screen", STEP, |client| {
                client.accounts.is_empty() && client.adding.is_some()
            })
            .await
        } else {
            self.send(ClientEvent::Client(ClientAction::StartAdding {
                instance: Some(instance.clone()),
            }))
            .await;
            self.wait_for("an account being added", STEP, |client| {
                client.adding.is_some()
            })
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
        self.wait_for(&format!("{login} signed in"), STEP, |client| {
            client.adding.is_none() && app_of(client, adding).is_some_and(live)
        })
        .await;
        adding
    }

    async fn front(&self, key: AccountKey) {
        self.send(ClientEvent::Client(ClientAction::BringToFront(key)))
            .await;
        self.wait_for("the account in front", STEP, |client| {
            client.front == Some(key)
        })
        .await;
    }

    /// Brings `key` to the front and opens "Forked" `#general`, whose member list (with the
    /// members' presences) then arrives; waits until `users` show a game.
    async fn open_forked(&self, key: AccountKey, users: &[Snowflake]) -> App {
        self.front(key).await;
        self.act(key, UserAction::SelectGuild(Some(FORKED))).await;
        self.act(key, UserAction::SelectChannel(GENERAL)).await;
        self.wait_app(key, "Forked's member list with the games", |app| {
            users.iter().all(|user| block(app, *user).is_some())
        })
        .await
    }

    /// Opens `user`'s profile popout on `key`, as a click on their row does.
    async fn open_profile(&self, key: AccountKey, user: Snowflake) {
        self.act(
            key,
            UserAction::OpenProfile {
                user_id: user,
                guild_id: Some(FORKED),
                anchor: ProfileAnchor {
                    x: 1024.0,
                    y: 132.0,
                    width: 248.0,
                    height: 40.0,
                },
            },
        )
        .await;
        self.wait_app(key, "the profile popout", |app| {
            app.profiles
                .open
                .as_ref()
                .is_some_and(|open| open.key.user_id == user)
        })
        .await;
    }

    /// Turns detection on (on `key`; the setting is the machine's) and waits for the
    /// detector.
    async fn detect(&self, key: AccountKey) {
        self.act(
            key,
            UserAction::Games(GamesAction::Set(GamesSettingChange::Detect(true))),
        )
        .await;
        self.wait_app(key, "the detector is ready", |app| {
            app.machine.games.availability == GamesAvailability::Ready
        })
        .await;
    }

    /// Moves the games clock one scan period on and lets the thread scan.
    fn scan(&self) {
        self.clock.0.fetch_add(SCAN_PLAYING_MS, Ordering::SeqCst);
        self.waker.tick();
        self.waker.sync();
    }

    /// The detector sees `games` from now on; one scan, and `key`'s store runs them.
    async fn run_games(&self, key: AccountKey, games: Vec<SeenGame>) -> App {
        self.games.set_games(games.clone());
        self.scan();
        let keys: Vec<GameKey> = games.into_iter().map(|game| game.key).collect();
        self.wait_app(key, "the games are running", |app| {
            app.machine
                .games
                .running
                .iter()
                .map(|running| running.game.key.clone())
                .collect::<Vec<_>>()
                == keys
        })
        .await
    }

    async fn shutdown(self) {
        self.waker.sync();
        self.handle.shutdown().await;
    }
}

/// What the server and the store say of the own presence, for a step that timed out: the op
/// 3s the server took, the ones it dropped, its room; the store's last frame, what game
/// activity runs and hides, and what the rules would broadcast.
fn presence_report(server: &DevServer, app: &App) -> String {
    let presence = server.presence();
    let settings = app
        .machine
        .settings
        .as_ref()
        .map(|settings| &*settings.games);
    format!(
        "server: {} op 3s taken {:?}, {} dropped, room {}; store: last sent {:?}, \
         running {:?}, hidden {:?}, share {:?}, broadcast {:?}",
        presence.ops().len(),
        presence.ops(),
        presence.op3_dropped(),
        presence.op3_room(),
        app.presence.me.last_sent,
        app.machine
            .games
            .running
            .iter()
            .map(|running| &running.game.key)
            .collect::<Vec<_>>(),
        settings.map(|settings| &settings.hidden),
        settings.map(|settings| settings.share),
        flaxative_core::games::rules::broadcast(app, app.notif_settings.now()),
    )
}

/// What a member's game shows: the name and the Activity card picture's slot (`None`: the
/// server has no game icons, and the card draws the glyph tile).
#[derive(Debug)]
struct Block {
    name: String,
    slot: Option<GameIconSlot>,
}

/// The member list row's game block of `user`, as the window draws it.
fn block(app: &App, user: Snowflake) -> Option<Block> {
    flaxative_ui::testing::whole_member_list(app)
        .into_iter()
        .flat_map(|group| group.members)
        .find(|row| row.user_id == user)
        .and_then(|row| row.game)
        .map(|game| Block {
            name: game.name,
            slot: game.icon,
        })
}

/// The slot of `user`'s "Playing" card in the profile popout.
fn card_slot(app: &App, user: Snowflake) -> Option<GameIconSlot> {
    profile_popout::activity_card(app, user).and_then(|card| card.icon)
}

/// The icon URL of a slot, when it has one.
fn slot_url(slot: Option<&GameIconSlot>) -> Option<Url> {
    slot.and_then(GameIconSlot::icon).cloned()
}

/// Whether `url` is the icon of `hash` on `app`'s media host, at `size`.
fn is_icon(url: &Url, app: &App, hash: &str, size: u32) -> bool {
    let Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        return false;
    };
    let media = Url::parse(&endpoints.media).expect("a media URL");
    url.origin() == media.origin()
        && url
            .path()
            .ends_with(&format!("/game-icons/steam/{hash}.webp"))
        && url.query() == Some(&format!("size={size}"))
}

// ---- the window ---------------------------------------------------------------------------

/// The window's image loader: the `ImageCache`, noting every URL it is handed.
struct Recording {
    cache: ImageCache,
    seen: Mutex<Vec<(Url, Option<RestrictedKind>)>>,
}

impl Recording {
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

/// What a tile draws.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Drawn {
    /// No tile: the line or card as before game icons.
    Nothing,
    Glyph,
    /// A picture (the cover, or the icon), from this URL.
    Icon(Url),
}

/// One account's window state, driven as the shell drives it: its images are the ones the
/// screen reads (`local.media.images`), so a cover that failed makes the screen ask for the
/// icon (#1523).
struct Window {
    loader: Arc<Recording>,
    local: Local,
}

impl Window {
    fn new(cache: &ImageCache) -> Self {
        let loader = Arc::new(Recording {
            cache: cache.clone(),
            seen: Mutex::new(Vec::new()),
        });
        let mut local = Local::default();
        local.media.images = Images::new(Arc::clone(&loader) as Arc<dyn ImageLoader>);
        // "Show all (N)" pressed: the scenario has more players than the Activity section's
        // three cards (game icons spec §7.8), and every player's picture is checked.
        local.member_list.set_activity_expanded(true);
        Self { loader, local }
    }

    fn images(&mut self) -> &mut Images {
        &mut self.local.media.images
    }

    /// One frame for `app`: the game icons the screen asks for, loaded when `Images` starts
    /// a load (the task `request_restricted` returns, run here).
    async fn frame(&mut self, app: &App) {
        let model = main::model_with(app, &self.local.member_list);
        let wanted = media::game_icons_wanted(&model, app, &self.local);
        for url in wanted {
            let before = self.images().state(&url);
            let _ = media::request_game_icons(self.images(), std::slice::from_ref(&url));
            if before == ImageState::Loading || self.images().state(&url) != ImageState::Loading {
                continue;
            }
            let load_id = self.images().loading_id(&url).expect("load in flight");
            let result = match self
                .loader
                .cache
                .load_restricted(url.clone(), RestrictedKind::GameIcon)
                .await
            {
                Ok(RestrictedBytes::Image(image)) => Ok(Picture::from_loaded(image)),
                Ok(RestrictedBytes::Font(_)) => Err(ImageError("a font for an icon".to_owned())),
                Err(error) => Err(error),
            };
            self.images().update(ImageMessage::Loaded { url, load_id, result });
        }
    }

    /// Frames for `app` for `how_long`, a few a second, as a window redraws.
    async fn frames(&mut self, rig: &Rig, key: AccountKey, how_long: Duration) {
        let until = tokio::time::Instant::now() + how_long;
        while tokio::time::Instant::now() < until {
            self.frame(&rig.app(key)).await;
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// What a tile with `slot` draws now.
    fn drawn(&self, slot: Option<&GameIconSlot>) -> Drawn {
        match slot {
            None => Drawn::Nothing,
            Some(GameIconSlot::Glyph) => Drawn::Glyph,
            Some(slot @ GameIconSlot::Image { .. }) => {
                let images = &self.local.media.images;
                match slot.shown(|url| images.state(url)) {
                    Some(url) if images.picture(url).is_some() => Drawn::Icon(url.clone()),
                    _ => Drawn::Glyph,
                }
            }
        }
    }

    /// What `user`'s Activity card picture draws (the row has none since §7.8).
    fn row(&self, app: &App, user: Snowflake) -> Drawn {
        self.drawn(block(app, user).and_then(|block| block.slot).as_ref())
    }

    /// Frames until `user`'s card picture draws an icon; returns its URL.
    async fn until_row_icon(&mut self, rig: &Rig, key: AccountKey, user: Snowflake) -> Url {
        let until = tokio::time::Instant::now() + STEP;
        loop {
            let app = rig.app(key);
            self.frame(&app).await;
            if let Drawn::Icon(url) = self.row(&app, user) {
                return url;
            }
            assert!(
                tokio::time::Instant::now() < until,
                "{user:?}'s row never drew its icon: {:?}",
                block(&app, user)
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// The `GameIcon` loads the window asked its loader for.
    fn game_icon_loads(&self) -> Vec<Url> {
        self.loader
            .seen()
            .into_iter()
            .filter(|(_, kind)| *kind == Some(RestrictedKind::GameIcon))
            .map(|(url, _)| url)
            .collect()
    }
}

// ---- the tests ----------------------------------------------------------------------------

/// Charles's rule, end to end: beside an account on a server with game icons, an account on a
/// server without them (`game_icons_upstream`: the same members and presences, icons
/// included) sends no `steam_app_id`, makes no lookup and no media load under `game-icons/`,
/// and draws no tile anywhere, while the same Steam game runs for two minutes and its member
/// list and popouts are open. Switching between the accounts and logging the first out keep
/// them apart: the second world never sees a game icon request, and the first gets none
/// after its account has logged out.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[allow(clippy::too_many_lines, reason = "one client, step by step")]
async fn upstream_server_gets_zero_game_icon_requests() {
    let worlds = DevWorlds::spawn(&fixtures(), "game_icons_accounts");
    let rig = Rig::start(&worlds.first);
    let with = rig
        .sign_in(&worlds.first.instance_url, DEMO_LOGIN, true)
        .await;
    let upstream = rig
        .sign_in(&worlds.second.instance_url, DEMO_LOGIN, false)
        .await;
    assert_ne!(with, upstream);
    assert!(rig.app(with).session.game_icons);
    assert!(!rig.app(upstream).session.game_icons);
    assert!(rig.app(upstream).session.presence_activities);

    // A Steam game for two minutes (twelve scans), the machine's: both accounts show it.
    rig.detect(with).await;
    rig.run_games(with, vec![steam(QUEST_APP, "Example Quest")])
        .await;
    for _ in 0..12 {
        rig.scan();
    }
    let first = &worlds.first;
    let second = &worlds.second;
    tokio::time::timeout(STEP, async {
        while !(sent_app_ids(first).contains(&Value::from(QUEST_APP))
            && sent_games(second)
                .iter()
                .any(|name| name == "Example Quest"))
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("both accounts show the game");

    // The upstream account, in front: its member list, the own popout and ada's.
    let app = rig.open_forked(upstream, &[ME, ADA, GRACE, HEDY]).await;
    let mut window = Window::new(&rig.cache);
    for user in [ME, ADA, GRACE, HEDY] {
        let block = block(&app, user).expect("a game block");
        assert_eq!(block.slot, None, "a tile on upstream: {user:?}");
        assert_eq!(window.row(&app, user), Drawn::Nothing);
    }
    assert!(
        app.guilds.by_id.contains_key(&FORKED),
        "the upstream world's guild"
    );
    for user in [ME, ADA] {
        rig.open_profile(upstream, user).await;
        let app = rig.app(upstream);
        assert!(profile_popout::activity_card(&app, user).is_some());
        assert_eq!(card_slot(&app, user), None, "a card tile on upstream");
        window
            .frames(&rig, upstream, Duration::from_millis(600))
            .await;
    }
    assert_eq!(
        media::game_icons_wanted(
            &main::model_with(&app, &window.local.member_list),
            &app,
            &window.local,
        ),
        Vec::<Url>::new()
    );
    assert!(
        window.game_icon_loads().is_empty(),
        "{:?}",
        window.loader.seen()
    );

    // The first account, in front: the own icon after the lookup, ada's and grace's through
    // presence, hedy's glyph.
    let app = rig.open_forked(with, &[ME, ADA, GRACE, HEDY]).await;
    let mut first_window = Window::new(&rig.cache);
    let own = rig
        .wait_app(with, "the own icon looked up", |app| {
            slot_url(block(app, ME).and_then(|block| block.slot).as_ref()).is_some()
        })
        .await;
    assert!(is_icon(
        &slot_url(block(&own, ME).and_then(|block| block.slot).as_ref()).expect("own"),
        &own,
        QUEST_HASH,
        ICON
    ));
    for (user, hash, size) in [
        (ME, QUEST_COVER_HASH, ROW_COVER),
        (ADA, QUEST_COVER_HASH, ROW_COVER),
        (GRACE, RACER_HASH, ICON),
    ] {
        let url = first_window.until_row_icon(&rig, with, user).await;
        assert!(is_icon(&url, &app, hash, size), "{user:?}: {url}");
    }
    assert_eq!(first_window.row(&rig.app(with), HEDY), Drawn::Glyph);

    // Back to the upstream account, then a game change: still nothing of game icons there.
    rig.front(upstream).await;
    window
        .frames(&rig, upstream, Duration::from_millis(600))
        .await;
    rig.run_games(with, vec![steam(RACER_APP, "Example Racer")])
        .await;
    tokio::time::timeout(Duration::from_secs(40), async {
        while !(sent_app_ids(first).contains(&Value::from(RACER_APP))
            && sent_games(second)
                .iter()
                .any(|name| name == "Example Racer"))
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("both accounts show the new game (paced)");
    window
        .frames(&rig, upstream, Duration::from_millis(600))
        .await;
    assert!(
        block(&rig.app(upstream), ME).is_some_and(|block| block.slot.is_none()),
        "the own row on upstream"
    );

    // The first account logs out: its lookups stop, the upstream account goes on as before.
    let lookups_before = lookups(&first.request_log());
    rig.act(with, UserAction::Logout).await;
    let gone = rig
        .wait_app(with, "the first account logged out", |app| {
            matches!(app.session.auth, Auth::LoggedOut { .. })
        })
        .await;
    assert!(!gone.session.game_icons, "no capability after logout");
    for app_id in [QUEST_APP, RACER_APP] {
        let app_id = std::num::NonZeroU32::new(app_id).expect("not zero");
        assert_eq!(
            gone.own_game_icons.lookup(app_id),
            None,
            "the map is emptied"
        );
    }
    rig.run_games(upstream, vec![steam(RACE_APP, "Example Race")])
        .await;
    tokio::time::timeout(Duration::from_secs(40), async {
        while !sent_games(second).iter().any(|name| name == "Example Race") {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the upstream account shows the third game (paced)");
    window
        .frames(&rig, upstream, Duration::from_millis(600))
        .await;
    assert_eq!(
        lookups(&first.request_log()),
        lookups_before,
        "a lookup after the logout"
    );

    // The upstream world: used, and never asked anything of game icons; no op 3 carried an id.
    let upstream_log = second.request_log();
    assert!(
        upstream_log
            .entries()
            .iter()
            .any(|seen| seen.path.starts_with("/api/v1/")),
        "the upstream world was used"
    );
    assert_eq!(
        game_icon_requests(&upstream_log),
        Vec::<String>::new(),
        "game icon requests to the upstream world"
    );
    assert_eq!(sent_app_ids(second), Vec::<Value>::new());
    assert!(
        window.game_icon_loads().is_empty(),
        "{:?}",
        window.loader.seen()
    );
    // The first world had all of it.
    let first_log = first.request_log();
    assert!(
        lookups(&first_log) >= 2,
        "{:?}",
        game_icon_requests(&first_log)
    );
    assert!(media_hits(&first_log, QUEST_COVER_HASH) >= 1);
    assert_eq!(
        sent_app_ids(first)
            .into_iter()
            .filter(|id| id.as_u64() == Some(u64::from(RACE_APP)))
            .count(),
        0,
        "the logged-out account sent nothing"
    );
    rig.shutdown().await;
    assert_log_names_nothing();
}

/// A Steam game sends its id, the own row and card show the icon after the lookup (and the
/// own popout asks for it at the card's size), the other members' icons arrive through
/// presence and are drawn, ada keeps hers through the scripted update three seconds in, and
/// a watcher of the user (another account's client) receives the icon the server put on the
/// activity.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn steam_game_sends_its_id_and_shows_the_looked_up_icon() {
    let server = DevServer::spawn(&fixtures(), "game_icons");
    let rig = Rig::start(&server);
    let key = rig.sign_in(&server.instance_url, DEMO_LOGIN, true).await;
    rig.detect(key).await;
    rig.run_games(key, vec![steam(QUEST_APP, "Example Quest")])
        .await;
    let app = rig
        .wait_app(key, "the own icon", |app| {
            card_slot(app, ME)
                .and_then(|slot| slot.icon().cloned())
                .is_some()
        })
        .await;
    let ids = sent_app_ids(&server);
    assert!(
        !ids.is_empty()
            && ids
                .iter()
                .all(|id| id.as_u64() == Some(u64::from(QUEST_APP))),
        "{ids:?}"
    );
    assert_eq!(lookups(&server.request_log()), 1, "one lookup");
    assert!(is_icon(
        &slot_url(card_slot(&app, ME).as_ref()).expect("the card"),
        &app,
        QUEST_HASH,
        64
    ));
    // The watcher's presence carries the icon, never the id.
    let published = server.presence().published();
    let last = published.last().expect("published");
    assert_eq!(last["activities"][0]["icon"]["hash"], QUEST_HASH);
    assert!(!last.to_string().contains("steam_app_id"), "{last}");

    let app = rig.open_forked(key, &[ME, ADA, GRACE, HEDY, LINUS]).await;
    let mut window = Window::new(&rig.cache);
    // #1523: the own row and ada's draw the cover; grace's the icon (no cover); linus's the
    // icon once his cover failed (its file answers 500).
    for (user, hash, size) in [
        (ME, QUEST_COVER_HASH, ROW_COVER),
        (ADA, QUEST_COVER_HASH, ROW_COVER),
        (GRACE, RACER_HASH, ICON),
        (LINUS, GLIDER_HASH, ICON),
    ] {
        let url = window.until_row_icon(&rig, key, user).await;
        assert!(is_icon(&url, &app, hash, size), "{user:?}: {url}");
    }
    assert!(
        media_hits(&server.request_log(), GLIDER_COVER_HASH) >= 1,
        "linus's cover was tried first"
    );
    assert_eq!(window.row(&app, HEDY), Drawn::Glyph, "an added game");
    // The own popout: the card's cover at 128.
    rig.open_profile(key, ME).await;
    let app = rig.app(key);
    let wanted = media::game_icons_wanted(
        &main::model_with(&app, &window.local.member_list),
        &app,
        &window.local,
    );
    let card = card_slot(&app, ME)
        .and_then(|slot| slot.cover().cloned())
        .expect("the card's cover");
    assert!(is_icon(&card, &app, QUEST_COVER_HASH, CARD_COVER), "{card}");
    assert!(wanted.contains(&card), "{wanted:?}");
    window.frame(&app).await;
    assert_eq!(
        window.drawn(card_slot(&app, ME).as_ref()),
        Drawn::Icon(card)
    );

    // Three seconds in, ada turns dnd with "heads down": her row keeps the icon.
    let app = rig
        .wait_app(key, "ada's scripted update", |app| {
            app.presence.status(ADA) == fluxer_proto::UserStatus::Dnd
        })
        .await;
    window.frame(&app).await;
    let Drawn::Icon(url) = window.row(&app, ADA) else {
        panic!("ada's icon went: {:?}", block(&app, ADA));
    };
    assert!(is_icon(&url, &app, QUEST_COVER_HASH, ROW_COVER));
    // Each URL was fetched once.
    let log = server.request_log();
    assert_eq!(media_hits(&log, RACER_HASH), 1);
    rig.shutdown().await;
    assert_log_names_nothing();
}

/// Review Focus 4: the user's first play of a game the instance has not stored yet (the
/// race: its server fetches the icon a moment after it took the activity). The lookup
/// answers `null`, the one retry 10 s later answers the icon, and the own row and card show
/// it; no third lookup follows.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn own_icon_appears_after_the_race() {
    let server = DevServer::spawn(&fixtures(), "game_icons");
    let rig = Rig::start(&server);
    let key = rig.sign_in(&server.instance_url, DEMO_LOGIN, true).await;
    rig.detect(key).await;
    rig.run_games(key, vec![steam(RACE_APP, "Example Race")])
        .await;
    let asked = tokio::time::Instant::now();
    tokio::time::timeout(STEP, async {
        while lookups(&server.request_log()) == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the first lookup");
    // `null` first: the own card shows the glyph.
    let app = rig
        .wait_app(key, "the own card", |app| card_slot(app, ME).is_some())
        .await;
    assert_eq!(card_slot(&app, ME), Some(GameIconSlot::Glyph));
    let ids = sent_app_ids(&server);
    assert!(
        !ids.is_empty()
            && ids
                .iter()
                .all(|id| id.as_u64() == Some(u64::from(RACE_APP))),
        "{ids:?}"
    );
    // The retry, 10 s after the answer: the icon.
    let app = rig
        .wait_app_long(key, "the retry's icon", RETRY + RETRY_SLACK, |app| {
            matches!(card_slot(app, ME), Some(GameIconSlot::Image { .. }))
        })
        .await;
    assert!(
        asked.elapsed() >= RETRY - Duration::from_millis(500),
        "the retry came after {:?}",
        asked.elapsed()
    );
    assert_eq!(
        lookups(&server.request_log()),
        2,
        "one lookup and one retry"
    );
    assert!(is_icon(
        &slot_url(card_slot(&app, ME).as_ref()).expect("the card"),
        &app,
        RACE_HASH,
        64
    ));
    rig.open_forked(key, &[ME]).await;
    let mut window = Window::new(&rig.cache);
    let url = window.until_row_icon(&rig, key, ME).await;
    assert!(is_icon(&url, &rig.app(key), RACE_HASH, ICON));
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(lookups(&server.request_log()), 2, "no third lookup");
    rig.shutdown().await;
    assert_log_names_nothing();
}

/// A game added by hand never sends an id and never looks one up; its row and card draw the
/// glyph. Then a Steam game, and "Don't show" for it: the next op 3 has no activity, and no
/// further lookup follows.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn added_game_sends_no_id_and_shows_the_glyph() {
    let server = DevServer::spawn(&fixtures(), "game_icons");
    let rig = Rig::start(&server);
    let key = rig.sign_in(&server.instance_url, DEMO_LOGIN, true).await;
    rig.detect(key).await;
    rig.run_games(key, vec![added_game()]).await;
    tokio::time::timeout(STEP, async {
        while !sent_games(&server).iter().any(|name| name == ADDED) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the added game is shown");
    let app = rig.open_forked(key, &[ME]).await;
    let mut window = Window::new(&rig.cache);
    window.frames(&rig, key, Duration::from_millis(800)).await;
    assert_eq!(window.row(&app, ME), Drawn::Glyph);
    assert_eq!(card_slot(&app, ME), Some(GameIconSlot::Glyph));
    assert_eq!(sent_app_ids(&server), Vec::<Value>::new());
    assert_eq!(
        lookups(&server.request_log()),
        0,
        "a lookup for an added game"
    );
    // The window loaded the members' pictures (ada's cover, grace's R, linus's cover and,
    // once it failed, his icon) and nothing for the own row.
    for url in window.game_icon_loads() {
        assert!(
            is_icon(&url, &app, QUEST_COVER_HASH, ROW_COVER)
                || is_icon(&url, &app, RACER_HASH, ICON)
                || is_icon(&url, &app, GLIDER_COVER_HASH, ROW_COVER)
                || is_icon(&url, &app, GLIDER_HASH, ICON),
            "{url}"
        );
    }

    // A Steam game (paced after the added one), then "Don't show" for it.
    rig.run_games(key, vec![steam(QUEST_APP, "Example Quest")])
        .await;
    tokio::time::timeout(Duration::from_secs(40), async {
        while !sent_app_ids(&server).contains(&Value::from(QUEST_APP)) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the Steam game is shown with its id");
    rig.wait_app(key, "the own icon", |app| {
        matches!(card_slot(app, ME), Some(GameIconSlot::Image { .. }))
    })
    .await;
    let lookups_shown = lookups(&server.request_log());
    // CI run 541's order (#1154): the settings' frame, the unattended machine's idle frame
    // (#1502), the added game, the clear the pace sends when the Steam game replaces it, the
    // Steam game, and now "Don't show", at once, with no wait for the gateway's budget: the
    // store counts its own op 3s, so the clear is never the sixth in 20 s that the server
    // drops.
    let ops = server.presence().ops().len();
    rig.act(
        key,
        UserAction::Games(GamesAction::Hide(GameKey::Steam(QUEST_APP))),
    )
    .await;
    let cleared = tokio::time::timeout(STEP, async {
        while server.presence().ops().len() == ops {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        cleared.is_ok(),
        "no clear: {}",
        presence_report(&server, &rig.app(key))
    );
    let clear = server.presence().ops()[ops].clone();
    assert_eq!(clear["activities"], Value::Array(Vec::new()), "{clear}");
    assert_eq!(
        server.presence().op3_dropped(),
        0,
        "an op 3 past the budget: {}",
        presence_report(&server, &rig.app(key))
    );
    let app = rig
        .wait_app(key, "no own game", |app| block(app, ME).is_none())
        .await;
    assert_eq!(card_slot(&app, ME), None);
    for _ in 0..4 {
        rig.scan();
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(
        lookups(&server.request_log()),
        lookups_shown,
        "a lookup after hiding"
    );
    assert!(
        server.presence().ops()[ops..].iter().all(|op| op
            .get("activities")
            .is_none_or(|games| games == &Value::Array(Vec::new()))),
        "a hidden game was sent"
    );
    rig.shutdown().await;
    assert_log_names_nothing();
}

/// Review Focus 2, the pictures: `game_icons_faults`' members wear an icon over 128 KiB (ada),
/// a 48×32 one (grace), a PNG labelled WebP (hedy) and one whose file redirects off the media
/// host (relay); linus's is the race (404 for 2 s). Each refused picture is fetched once and
/// never again while the window keeps drawing, and its row draws the glyph; the off-host
/// redirect is not followed (its target is never asked for) and is refused for the run too
/// (#1510). The race's 404 is retried by the ordinary rule and then drawn.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fault_icons_fall_back_to_the_glyph() {
    let server = DevServer::spawn(&fixtures(), "game_icons_faults");
    let rig = Rig::start(&server);
    let key = rig.sign_in(&server.instance_url, DEMO_LOGIN, true).await;
    let app = rig
        .open_forked(key, &[ADA, GRACE, HEDY, LINUS, RELAY])
        .await;
    let mut window = Window::new(&rig.cache);
    let linus = window.until_row_icon(&rig, key, LINUS).await;
    assert!(
        is_icon(&linus, &app, RACE_HASH, ICON),
        "the race, once stored"
    );
    window.frames(&rig, key, WATCH).await;
    let app = rig.app(key);
    let log = server.request_log();
    for (user, hash) in [
        (ADA, BIG_HASH),
        (GRACE, WIDE_HASH),
        (HEDY, NOT_WEBP_HASH),
        (RELAY, OFF_HOST_HASH),
    ] {
        // Refused for the run, the off-host redirect included (#1510): once.
        let most = 1;
        assert!(
            matches!(
                block(&app, user).and_then(|block| block.slot),
                Some(GameIconSlot::Image { .. })
            ),
            "{user:?} has an icon to try"
        );
        assert_eq!(window.row(&app, user), Drawn::Glyph, "{user:?}");
        let hits = media_hits(&log, hash);
        assert!(
            (1..=most).contains(&hits),
            "{user:?}'s picture fetched {hits} times"
        );
    }
    assert!(
        !log.entries()
            .iter()
            .any(|seen| seen.path.ends_with("/off-host.webp")),
        "the redirect was followed off the media host"
    );
    // The race: 404 until 2 s after its first request, then loaded on a retry of the
    // ordinary rule (at most its two retries and a cycle in that time).
    let race = media_hits(&log, RACE_HASH);
    assert!((2..=4).contains(&race), "the race was asked {race} times");
    rig.shutdown().await;
    assert_log_names_nothing();
}

/// Review Focus 2, the `icon` values: half a second after READY, ada's presence carries a
/// path where the hash goes, grace's a source this client does not know and hedy's extra
/// members (an off-host `url`) around a well-formed hash the server has no file for. ada and
/// grace draw the glyph without any request; hedy's row asks the media host for that hash
/// only (404), retries by the ordinary rule without a storm, and draws the glyph.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hostile_icons_read_as_none() {
    let server = DevServer::spawn(&fixtures(), "game_icons_hostile");
    let rig = Rig::start(&server);
    let key = rig.sign_in(&server.instance_url, DEMO_LOGIN, true).await;
    rig.open_forked(key, &[ADA, GRACE, HEDY]).await;
    let app = rig
        .wait_app(key, "the three hostile presences", |app| {
            [
                (ADA, "Example Bad Hash"),
                (GRACE, "Example Other Store"),
                (HEDY, "Example Extras"),
            ]
            .iter()
            .all(|(user, name)| block(app, *user).is_some_and(|block| block.name == *name))
        })
        .await;
    assert_eq!(
        block(&app, ADA).and_then(|block| block.slot),
        Some(GameIconSlot::Glyph)
    );
    assert_eq!(
        block(&app, GRACE).and_then(|block| block.slot),
        Some(GameIconSlot::Glyph)
    );
    let extras = slot_url(block(&app, HEDY).and_then(|block| block.slot).as_ref())
        .expect("hedy's icon is read: extra members are ignored");
    assert!(is_icon(&extras, &app, EXTRAS_HASH, ICON), "{extras}");
    let mut window = Window::new(&rig.cache);
    window.frames(&rig, key, WATCH).await;
    let app = rig.app(key);
    for user in [ADA, GRACE, HEDY] {
        assert_eq!(window.row(&app, user), Drawn::Glyph, "{user:?}");
    }
    let log = server.request_log();
    // The ordinary rule: two retries 1 s and more apart, then a cooldown of 2 s and more; a
    // storm would be one request per frame (16 in the watch).
    let hits = media_hits(&log, EXTRAS_HASH);
    assert!(
        (1..=5).contains(&hits),
        "hedy's missing icon was asked {hits} times"
    );
    // linus keeps `game_icons`' Example Glider (#1523): its cover and icon are not hostile.
    let others: Vec<String> = game_icon_requests(&log)
        .into_iter()
        .filter(|request| {
            !request.contains(EXTRAS_HASH)
                && !request.contains(GLIDER_HASH)
                && !request.contains(GLIDER_COVER_HASH)
        })
        .collect();
    assert_eq!(
        others,
        Vec::<String>::new(),
        "requests for the hostile icons"
    );
    assert!(
        window
            .game_icon_loads()
            .iter()
            .all(|url| url.origin() == extras.origin()),
        "a load off the media host"
    );
    rig.shutdown().await;
    assert_log_names_nothing();
}

/// Polls `condition` until it holds, for at most [`STEP`].
async fn poll(what: &str, condition: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + STEP;
    while !condition() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for: {what}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Whether a presence (`d` of an op 3 or Identify's `presence`) names `name` with the app id
/// `app_id`, or without any id when `app_id` is `None`.
fn shows(presence: &Value, name: &str, app_id: Option<u32>) -> bool {
    let entry = &presence["activities"][0];
    entry["name"] == name
        && entry.get("steam_app_id").and_then(Value::as_u64) == app_id.map(u64::from)
}

/// #1154 review: "Don't show" between IDENTIFY and READY. The socket drops and the new
/// IDENTIFY, which carries the game, waits for its READY (as on a server slow to start the
/// session); the user hides the game meanwhile, and the gateway machine, not ready, drops the
/// clear. Once READY comes the store sends its frame once more: the server's presence ends
/// without the game, with exactly one op 3 after READY.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_clear_between_identify_and_ready_reaches_the_server() {
    let server = DevServer::spawn(&fixtures(), "game_icons");
    let gateway = server.gateway();
    let rig = Rig::start(&server);
    let key = rig.sign_in(&server.instance_url, DEMO_LOGIN, true).await;
    rig.detect(key).await;
    // A game added by hand: no app id, so nothing about the id makes the frame after READY
    // differ from the one last handed over.
    rig.run_games(key, vec![added_game()]).await;
    poll("the game is published", || {
        server
            .presence()
            .published()
            .last()
            .is_some_and(|last| last["activities"][0]["name"] == ADDED)
    })
    .await;

    let received = gateway.identifies_received();
    let identifies = gateway.identifies();
    gateway.hold_ready(true);
    gateway.drop_connections(false);
    poll("the new IDENTIFY waits for its READY", || {
        gateway.identifies_received() > received
    })
    .await;
    rig.act(
        key,
        UserAction::Games(GamesAction::Hide(GameKey::Exe(ADDED_EXE.to_owned()))),
    )
    .await;
    rig.wait_app(key, "the clear handed over", |app| {
        app.presence
            .me
            .last_sent
            .as_ref()
            .is_some_and(|frame| frame.activities == Some(Vec::new()))
    })
    .await;
    let ops = server.presence().ops().len();
    let published = server.presence().published().len();
    gateway.hold_ready(false);
    poll("READY", || gateway.identifies() > identifies).await;
    let identified = server.presence().identified();
    assert!(
        identified
            .last()
            .is_some_and(|presence| shows(presence, ADDED, None)),
        "IDENTIFY carried the game: {identified:?}"
    );
    // At once after READY: not on some later change that happens to send a frame (an idle
    // tick; without the fix the game stayed until one came).
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let cleared = server.presence().published()[published..]
            .last()
            .is_some_and(|last| last["activities"] == Value::Array(Vec::new()));
        if cleared {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the server still has the game after READY: {}",
            presence_report(&server, &rig.app(key))
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    let after = server.presence().ops()[ops..].to_vec();
    assert_eq!(after.len(), 1, "one op 3 after READY: {after:?}");
    assert_eq!(
        after[0]["activities"],
        Value::Array(Vec::new()),
        "{after:?}"
    );
    assert_eq!(server.presence().op3_dropped(), 0);
    rig.shutdown().await;
    assert_log_names_nothing();
}

/// Whole-branch review, item 1: the Steam app id survives reconnects. A first play while the
/// connection is down reaches the server with the id once it is back (IDENTIFY carries the
/// game without it, the READY that grants game icons is followed by an op 3 with it) and the
/// own lookup then answers; a resumed session gets the frame again with the id; a fresh
/// session after a drop gets IDENTIFY without it and then the op 3 with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reconnects_keep_the_app_id() {
    let server = DevServer::spawn(&fixtures(), "game_icons");
    let gateway = server.gateway();
    let rig = Rig::start(&server);
    let key = rig.sign_in(&server.instance_url, DEMO_LOGIN, true).await;
    rig.detect(key).await;

    // Disconnected (READY held back), the game starts.
    gateway.hold_ready(true);
    gateway.drop_connections(false);
    poll("the session is gone", || gateway.live_connections() == 0).await;
    let identifies = server.presence().identified().len();
    rig.run_games(key, vec![steam(QUEST_APP, "Example Quest")])
        .await;
    let ops = server.presence().ops().len();
    gateway.hold_ready(false);
    poll("the op 3 with the id after READY", || {
        server.presence().ops()[ops..]
            .iter()
            .any(|op| shows(op, "Example Quest", Some(QUEST_APP)))
    })
    .await;
    let identified = server.presence().identified();
    assert!(identified.len() > identifies, "IDENTIFY carried a presence");
    for presence in &identified[identifies..] {
        assert!(
            !presence.to_string().contains("steam_app_id"),
            "IDENTIFY with an id: {presence}"
        );
    }
    assert!(
        identified[identifies..]
            .iter()
            .any(|presence| shows(presence, "Example Quest", None)),
        "IDENTIFY carried the game: {identified:?}"
    );
    // The watcher's presence has the icon, and the own lookup found it.
    poll("the icon published", || {
        server
            .presence()
            .published()
            .last()
            .is_some_and(|last| last["activities"][0]["icon"]["hash"] == QUEST_HASH)
    })
    .await;
    rig.wait_app(key, "the own icon", |app| {
        matches!(card_slot(app, ME), Some(GameIconSlot::Image { .. }))
    })
    .await;

    // A resumed session: the frame again, id included.
    let ops = server.presence().ops().len();
    let identifies = server.presence().identified().len();
    gateway.drop_connections(true);
    poll("the resent op 3 after RESUMED", || {
        server.presence().ops()[ops..]
            .iter()
            .any(|op| shows(op, "Example Quest", Some(QUEST_APP)))
    })
    .await;
    assert_eq!(
        server.presence().identified().len(),
        identifies,
        "resumed, not identified"
    );

    // A fresh session: IDENTIFY without the id, then the op 3 with it.
    let ops = server.presence().ops().len();
    gateway.drop_connections(false);
    poll("the op 3 with the id after the new READY", || {
        server.presence().ops()[ops..]
            .iter()
            .any(|op| shows(op, "Example Quest", Some(QUEST_APP)))
    })
    .await;
    let identified = server.presence().identified();
    assert!(identified.len() > identifies);
    assert!(
        identified[identifies..]
            .iter()
            .all(|p| shows(p, "Example Quest", None))
    );
    assert_eq!(
        server.presence().published().last().expect("published")["activities"][0]["icon"]["hash"],
        QUEST_HASH,
        "viewers keep the icon"
    );
    rig.shutdown().await;
    assert_log_names_nothing();
}

/// Whole-branch review, item 1: against a server without game icons, nothing ever carries the
/// id, whatever the connection does (a resume, a fresh session).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reconnects_send_no_app_id_without_the_capability() {
    let server = DevServer::spawn(&fixtures(), "game_icons_upstream");
    let gateway = server.gateway();
    let rig = Rig::start(&server);
    let key = rig.sign_in(&server.instance_url, DEMO_LOGIN, true).await;
    assert!(!rig.app(key).session.game_icons);
    rig.detect(key).await;
    rig.run_games(key, vec![steam(QUEST_APP, "Example Quest")])
        .await;
    poll("the game is shown", || {
        sent_games(&server)
            .iter()
            .any(|name| name == "Example Quest")
    })
    .await;
    for resumable in [true, false, true] {
        let ops = server.presence().ops().len();
        gateway.drop_connections(resumable);
        poll("a frame after the reconnect", || {
            server.presence().ops().len() > ops
                || server
                    .presence()
                    .identified()
                    .last()
                    .is_some_and(|p| shows(p, "Example Quest", None))
        })
        .await;
        poll("the session is back", || gateway.live_connections() == 1).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(sent_app_ids(&server), Vec::<Value>::new());
    for presence in server.presence().identified() {
        assert!(!presence.to_string().contains("steam_app_id"), "{presence}");
    }
    assert_eq!(
        game_icon_requests(&server.request_log()),
        Vec::<String>::new()
    );
    rig.shutdown().await;
    assert_log_names_nothing();
}

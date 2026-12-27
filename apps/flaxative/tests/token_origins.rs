//! Tokens reach only their own instance (multi-instance plan, Task 31; spec §11, acceptance
//! A10): one test per client kind (API, gateway, uploads, media, image loader, URL refresher)
//! against the devserver's two worlds, which differ in host and in port (`127.0.0.1` and
//! `localhost`), and the ways a server could send a token elsewhere: a redirect to another
//! origin (refused: `ApiClient` follows a redirect only to the request's own origin, #1400),
//! an upload URL on another origin, the other world's port on this world's host.
//!
//! Each test reads the worlds' `RequestLog`s. After a full session of the client's accounts
//! (`demo` and `demo2` on the first world, `other` on the second; each signs in, gets its
//! `READY`, opens a channel, sends a message, uploads a file, has its pictures loaded, plays a
//! video whose URL has expired so that the URL refresher runs once), no request on either world
//! carried another world's token or one nobody handed out, and every token a world saw signs
//! in one of that world's own users.
//!
//! `AuthSeen` only reads the `Authorization` header (review F8 of #1403): a token in a query
//! string, a body or another header, or one sent to a third origin, would not be seen here.
//!
//! The players of a full session are opened one at a time across the whole binary and closed
//! before the next one opens ([`Rig::play`]): `flaxative-media-playback` admits at most
//! `MAX_PLAYERS` (10) players per process and refuses the next with `Unsupported("too many
//! players")`, and this binary runs seven full sessions of three players in parallel.
//!
//! The worlds are the devserver's `multi_presigned` (`multi` with presigned uploads on the
//! first world; the second world sends files in the message's multipart body): both upload
//! paths are covered. The client keeps its tokens in a `MemoryTokenStore`, starts on the first
//! world and has the fake voice room and sound devices: nothing here names the live instance
//! or touches the desktop.

#![cfg(feature = "devserver")]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use flaxative::{ClientSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::chat::{FileRef, FileSource, UploadState, VideoState, VideoTarget};
use flaxative_core::notif_settings::Clock;
use flaxative_core::selectors::video_player;
use flaxative_core::{
    AccountKey, App, Auth, ClientAction, ClientEvent, CoreEvent, MessageState, UserAction,
};
use flaxative_platform::{DEFAULT_MAX_MEM_BYTES, ImageCache, MemoryTokenStore, Paths, TokenStore};
use flaxative_ui::Local;
use flaxative_ui::images::ImageLoader;
use flaxative_ui::screens::main::{self, media};
use flaxative_video::VideoKey;
use flaxative_voice::FakeRoom;
use fluxer_devserver::{
    AuthSeen, DEMO_LOGIN, DEMO_PASSWORD, DevServer, DevWorlds, OTHER_LOGIN, SECOND_LOGIN,
    SeenRequest,
};
use fluxer_proto::{GatewayEvent, Message, Snowflake, Timestamp};
use secrecy::{ExposeSecret, SecretString};
use serde_json::json;
use tokio::sync::{Semaphore, mpsc, watch};
use url::Url;

/// "Forked" on the first world, "Elsewhere" on the second: one id, two guilds.
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// `#general` of "Forked", `#lobby` of "Elsewhere".
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The users `demo`, `demo2` and `other` sign in as.
const DEMO_ID: Snowflake = Snowflake(1_554_240_000_000_000_001);
const DEMO2_ID: Snowflake = Snowflake(1_554_240_000_000_000_004);
const OTHER_ID: Snowflake = Snowflake(1_554_290_000_000_000_001);
/// `#staff` of "Forked" on the first world, opened only by
/// `same_host_other_port_never_gets_the_token`.
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
/// "ada" of "Forked", the author of the video messages.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// The attachment id of every video message here.
const VIDEO_ATTACHMENT: Snowflake = Snowflake(1_554_262_000_000_000_900);
/// The picture every account uploads.
const PICTURE: &str = "media/transparent/palette.png";
const STEP: Duration = Duration::from_secs(30);

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn worlds() -> DevWorlds {
    DevWorlds::spawn(&fixtures(), "multi_presigned")
}

/// The users of `world`'s logins.
fn users_of(worlds: &DevWorlds, world: &DevServer) -> &'static [Snowflake] {
    if std::ptr::eq(world, &worlds.first) {
        &[DEMO_ID, DEMO2_ID]
    } else {
        &[OTHER_ID]
    }
}

// ---- the client's log ---------------------------------------------------------------------

/// A log writer into a buffer shared by every test of this binary.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap_or_else(PoisonError::into_inner)).into_owned()
    }
}

impl std::io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Captured {
    type Writer = Captured;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

/// The client's own log, from every thread and every test of this binary: every `tracing`
/// event at `trace` level, and the `log` crate's records (reqwest's, tungstenite's) through
/// the application's own bridge and its redaction (`flaxative::logging::bridge_sdk_logs`, which
/// passes them on up to `debug`). The devserver's own events are left out; the in-process
/// server's `hyper` and `axum` events cannot be told from the client's and are kept.
fn log() -> &'static Captured {
    static LOG: OnceLock<Captured> = OnceLock::new();
    LOG.get_or_init(|| {
        let log = Captured::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(log.clone())
            .with_ansi(false)
            .with_env_filter(tracing_subscriber::EnvFilter::new(
                "trace,fluxer_devserver=off,tower_http=off",
            ))
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("the only subscriber");
        flaxative::logging::bridge_sdk_logs();
        log
    })
}

// ---- the client -------------------------------------------------------------------------

/// The client, with its tokens in `tokens`, starting on `first`, recording its session in
/// `record`.
struct Rig {
    /// The UI's queue: the runtime stops when nobody holds it.
    _events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    tokens: Arc<MemoryTokenStore>,
    home: tempfile::TempDir,
    record: tempfile::TempDir,
}

impl Rig {
    fn start(first: &DevServer) -> Self {
        log();
        let home = tempfile::tempdir().expect("temp dir");
        let record = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let (room, _room) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let config = Config {
            update_feed_base: Some(first.update_feed().feed_base()),
            audio_null: true,
            record: Some(record.path().to_owned()),
            ..Config::default()
        };
        // As `main` wires them: the runtime sets the accounts' media hosts on the cache's
        // `MediaHttp` (#1497).
        let media_http = flaxative_platform::media_source::MediaHttp::new();
        let images = ImageCache::with_http(
            home.path().join("window-cache"),
            DEFAULT_MAX_MEM_BYTES,
            &media_http,
        );
        let (events, _applied, handle) = Runtime::new(config, Paths::under(home.path()))
            .with_default_instance(first.instance_url.clone())
            .with_token_store(Arc::clone(&tokens) as Arc<dyn TokenStore>)
            .with_clock(Clock::Fixed(
                Timestamp::from_unix_millis(1_763_100_000_000).expect("a timestamp"),
            ))
            .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
            .with_images(Arc::new(images))
            .with_media_http(media_http)
            .start();
        Self {
            _events: events,
            handle,
            tokens,
            home,
            record,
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

    async fn wait_for(
        &self,
        what: &str,
        condition: impl Fn(&ClientSnapshot) -> bool,
    ) -> Arc<ClientSnapshot> {
        let mut snapshots: watch::Receiver<Arc<ClientSnapshot>> = self.handle.client_snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|client| condition(client)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}; {}", describe(&self.now())))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        Arc::clone(&snapshot)
    }

    fn now(&self) -> Arc<ClientSnapshot> {
        self.handle.client_snapshots().borrow().clone()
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
        self.act(adding, UserAction::SetInstance(instance.clone()))
            .await;
        self.act(
            adding,
            UserAction::SubmitLogin {
                login: login.to_owned(),
                password: SecretString::from(DEMO_PASSWORD),
            },
        )
        .await;
        self.wait_for(&format!("{login} signed in as {adding}"), |client| {
            client.adding.is_none() && app_of(client, adding).is_some_and(live)
        })
        .await;
        adding
    }

    async fn bring_to_front(&self, key: AccountKey) {
        self.send(ClientEvent::Client(ClientAction::BringToFront(key)))
            .await;
        self.wait_for(&format!("{key} in front"), |client| {
            client.front == Some(key)
        })
        .await;
    }

    /// Opens `#general` (`#lobby` on the second world) of account `key` and waits for its
    /// history.
    async fn open_general(&self, key: AccountKey) {
        self.act(key, UserAction::OpenGuild(FORKED)).await;
        self.act(key, UserAction::SelectChannel(GENERAL)).await;
        self.wait_for(&format!("{key}'s #general"), |client| {
            app_of(client, key).is_some_and(|app| {
                app.ui.selected_channel == Some(GENERAL)
                    && app
                        .messages
                        .by_channel
                        .get(&GENERAL)
                        .is_some_and(|channel| !channel.items.is_empty())
            })
        })
        .await;
    }

    /// Sends `text` in `channel` of account `key`, signed in as `author`, with `files` in its
    /// tray; returns the message once the server has confirmed it, after checking that the
    /// server made `author` its author (the request carried that account's own token, not
    /// another account's of the same instance).
    async fn send_message(
        &self,
        key: AccountKey,
        author: Snowflake,
        channel: Snowflake,
        text: &str,
        files: Vec<FileRef>,
    ) -> Message {
        if !files.is_empty() {
            self.act(
                key,
                UserAction::AddFiles {
                    channel_id: channel,
                    files,
                },
            )
            .await;
        }
        self.act(
            key,
            UserAction::ComposerEdited {
                channel_id: channel,
                text: text.to_owned(),
                cursor: text.len(),
            },
        )
        .await;
        self.act(key, UserAction::SendDraft(channel)).await;
        let sent = |app: &App| {
            app.messages.by_channel.get(&channel).and_then(|channel| {
                channel
                    .items
                    .values()
                    .find(|record| {
                        record.message.content == text && record.state == MessageState::Sent
                    })
                    .map(|record| record.message.clone())
            })
        };
        let client = self
            .wait_for(&format!("{key} sent {text:?}"), |client| {
                app_of(client, key).and_then(sent).is_some()
            })
            .await;
        let message = app_of(&client, key).and_then(sent).expect("the message");
        assert_eq!(
            message.author.id, author,
            "{key}'s message {text:?} was sent as its own user"
        );
        message
    }

    /// A copy of the picture for account `key`, as a file dropped on its composer.
    fn picture(&self, key: AccountKey) -> FileRef {
        let bytes = std::fs::read(fixtures().join(PICTURE)).expect("the picture");
        let path = self.home.path().join(format!("picture-{key}.png"));
        std::fs::write(&path, &bytes).expect("write the picture");
        FileRef {
            id: u64::from(key.get()) * 100 + 1,
            source: FileSource::Path(path),
            name: format!("picture-{key}.png"),
            size: bytes.len() as u64,
            content_type: "image/png".to_owned(),
        }
    }

    /// Gives account `key` a new message in `#general`, as its gateway would.
    async fn message(&self, key: AccountKey, message: Message) {
        let id = message.id;
        self.send(ClientEvent::Account(
            key,
            CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(message))),
        ))
        .await;
        self.wait_for(&format!("{key} has message {}", id.0), |client| {
            app_of(client, key).is_some_and(|app| {
                app.messages
                    .by_channel
                    .get(&GENERAL)
                    .is_some_and(|messages| messages.items.contains_key(&id))
            })
        })
        .await;
    }

    /// Account `key` plays the video of `message`, waits until it plays (and shows a frame)
    /// or fails, then closes it and waits until the player is gone; returns the state it
    /// reached. Only one player of this binary is open at a time (see the module
    /// documentation): the player count is process-wide and capped.
    async fn play(&self, key: AccountKey, message: Snowflake) -> VideoState {
        static ONE_PLAYER: Semaphore = Semaphore::const_new(1);
        let _turn = ONE_PLAYER.acquire().await.expect("never closed");
        let target = video_target(message);
        self.act(key, UserAction::PlayVideo(target)).await;
        let client = self
            .wait_for(&format!("{key}'s video plays or fails"), |client| {
                app_of(client, key)
                    .and_then(|app| video_player(app, &target))
                    .is_some_and(|player| {
                        matches!(player.state, VideoState::Playing | VideoState::Failed(_))
                    })
            })
            .await;
        let player = app_of(&client, key)
            .and_then(|app| video_player(app, &target))
            .expect("a player");
        let bus = self.handle.frame_bus();
        let frame = VideoKey::Media { id: player.id.0 };
        if player.state == VideoState::Playing {
            self.until(&format!("a frame of {key}'s video"), || {
                bus.get(&frame).is_some()
            })
            .await;
        }
        self.act(key, UserAction::CloseVideo(player.id)).await;
        self.wait_for(&format!("{key}'s player closed"), |client| {
            app_of(client, key).is_some_and(|app| video_player(app, &target).is_none())
        })
        .await;
        // The frame's key goes once the player is dropped, and with it its place in the
        // process-wide count.
        self.until(&format!("{key}'s player dropped"), || {
            bus.get(&frame).is_none()
        })
        .await;
        player.state
    }

    /// Waits until `condition` holds, polling; panics after [`STEP`].
    async fn until(&self, what: &str, condition: impl Fn() -> bool) {
        let deadline = tokio::time::Instant::now() + STEP;
        while !condition() {
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for: {what}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// The token stored for `user` on `instance`, once it is filed there: a login is saved
    /// under the account's pending entry, and the persist worker moves it under the user
    /// (`RekeyToken`, queued after the `SaveAccounts` that names the user) some moments after
    /// the snapshot a sign-in waits for, so this waits for it; panics after [`STEP`].
    async fn token(&self, instance: &Url, user: Snowflake) -> String {
        let entry = format!(
            "http://{}:{}#{}",
            instance.host_str().expect("a host"),
            instance.port().expect("a port"),
            user.0
        );
        let deadline = tokio::time::Instant::now() + STEP;
        loop {
            if let Some(token) = self.tokens.load(&entry).expect("the memory store") {
                return token.expose_secret().to_owned();
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "no token was stored under the user's entry within {STEP:?}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

/// Keys, the front and each account's state, for a failure's message (no names, no tokens).
fn describe(client: &ClientSnapshot) -> String {
    let state = |app: &App| {
        format!(
            "{} on {} stale={} guilds={}",
            match &app.session.auth {
                Auth::LoggedIn { .. } => "logged in",
                Auth::LoggedOut { .. } => "logged out",
                _ => "signing in",
            },
            app.session.instance,
            app.stale,
            app.guilds.by_id.len(),
        )
    };
    let accounts: Vec<String> = client
        .accounts
        .iter()
        .map(|(key, app)| format!("{key}: {}", state(app)))
        .collect();
    format!(
        "accounts {accounts:?}, front {:?}, adding {:?}",
        client.front,
        client.adding.as_ref().map(|(key, _)| *key)
    )
}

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

fn video_target(message: Snowflake) -> VideoTarget {
    VideoTarget::Attachment {
        message_id: message,
        attachment_id: VIDEO_ATTACHMENT,
    }
}

/// A message in `#general` with a video attachment served at `origin`'s media route whose
/// signature has run out: the media route answers 404 until it is re-signed.
fn expired_video(id: Snowflake, origin: &Url) -> Message {
    let mut url = origin
        .join(&format!(
            "media/attachments/{}/{}/composer.mp4",
            GENERAL.0, VIDEO_ATTACHMENT.0
        ))
        .expect("a URL");
    url.set_query(Some("ex=00000001&is=00000000&hm=5ecre7"));
    serde_json::from_value(json!({
        "id": id.0.to_string(),
        "channel_id": GENERAL.0.to_string(),
        "author": {
            "id": ADA.0.to_string(),
            "username": "ada",
            "discriminator": "0000",
            "global_name": null,
            "avatar": null,
            "flags": 0,
        },
        "type": 0,
        "flags": 0,
        "content": "the clip",
        "timestamp": "2026-11-25T10:00:00.000Z",
        "mentions": [],
        "attachments": [{
            "id": VIDEO_ATTACHMENT.0.to_string(),
            "filename": "composer.mp4",
            "content_type": "video/mp4",
            "size": 3_481_220,
            "url": url.as_str(),
            "proxy_url": url.as_str(),
            "width": 1280,
            "height": 720,
            "duration": 12,
            "flags": 0,
        }],
        "embeds": [],
    }))
    .expect("a message")
}

// ---- the full session -------------------------------------------------------------------

/// One account of the session.
struct Signed {
    key: AccountKey,
    user: Snowflake,
    /// Its instance.
    instance: Url,
    /// Whether it uploads a picture: `demo2` may not attach files in `#general` (the
    /// fixture's permissions), so it does not.
    uploads: bool,
    /// The pictures it shows: its uploaded picture, its avatars and icons.
    images: Vec<Url>,
    /// Its media hosts (its instance's media and static endpoints), which the window's image
    /// cache loads from (#1497).
    media_hosts: Vec<Url>,
}

/// The worlds and the client after a full session of every account.
struct Session {
    worlds: DevWorlds,
    rig: Rig,
    accounts: Vec<Signed>,
}

/// The media hosts of `app`'s account: its media and static endpoints.
fn media_hosts(app: &App) -> Vec<Url> {
    app.session
        .endpoints
        .as_ref()
        .map(|endpoints| {
            [&endpoints.media, &endpoints.static_cdn]
                .into_iter()
                .filter_map(|endpoint| Url::parse(endpoint).ok())
                .collect()
        })
        .unwrap_or_default()
}

/// Loads `urls` through a platform `ImageCache` of its own under `dir` on the media hosts
/// `hosts`, as the window does.
async fn load_images(dir: &Path, hosts: &[Url], urls: &[Url]) {
    let http = flaxative_platform::media_source::MediaHttp::new();
    http.set_media_hosts(hosts);
    let cache = ImageCache::with_http(dir, DEFAULT_MAX_MEM_BYTES, &http);
    for url in urls {
        // A picture that does not decode is fine here: what matters is the request.
        let _ = cache.load(url.clone()).await;
    }
}

/// `demo` (account 1) and `demo2` (account 2) on the first world, `other` (account 3) on
/// the second. Each in turn comes to the front, opens `#general`, sends a message, uploads
/// a picture (but `demo2`, who may not), has its pictures loaded by the image cache, and plays a video whose URL has
/// expired, so that the URL refresher re-signs it once. The runtime is still running.
async fn full_session() -> Session {
    let worlds = worlds();
    let rig = Rig::start(&worlds.first);
    let mut accounts = Vec::new();
    for (world, login, user, uploads) in [
        (&worlds.first, DEMO_LOGIN, DEMO_ID, true),
        (&worlds.first, SECOND_LOGIN, DEMO2_ID, false),
        (&worlds.second, OTHER_LOGIN, OTHER_ID, true),
    ] {
        let key = rig
            .sign_in(&world.instance_url, login, accounts.is_empty())
            .await;
        accounts.push(Signed {
            key,
            user,
            instance: world.instance_url.clone(),
            uploads,
            images: Vec::new(),
            media_hosts: Vec::new(),
        });
    }
    for (index, account) in accounts.iter_mut().enumerate() {
        let key = account.key;
        rig.bring_to_front(key).await;
        rig.open_general(key).await;
        rig.send_message(
            key,
            account.user,
            GENERAL,
            &format!("hello from {key}"),
            Vec::new(),
        )
        .await;
        let mut images = Vec::new();
        if account.uploads {
            let sent = rig
                .send_message(
                    key,
                    account.user,
                    GENERAL,
                    &format!("a picture from {key}"),
                    vec![rig.picture(key)],
                )
                .await;
            let attachment = sent.attachments.first().unwrap_or_else(|| {
                let client = rig.now();
                let refusal = app_of(&client, key).map(|app| app.chat.uploads.refusal);
                panic!("{key}'s picture was not uploaded: {refusal:?}")
            });
            images.push(Url::parse(&attachment.url).expect("the picture's URL"));
        }
        let client = rig.now();
        let app = app_of(&client, key).expect("the account");
        let model = main::model(app);
        let (still, _) = media::wanted(&model, app, &Local::default());
        images.extend(still);
        account.media_hosts = media_hosts(app);
        load_images(
            &rig.home.path().join(format!("images-{key}")),
            &account.media_hosts,
            &images,
        )
        .await;
        account.images = images;

        let video = Snowflake(1_554_262_000_000_000_801 + index as u64);
        rig.message(key, expired_video(video, &account.instance))
            .await;
        let state = rig.play(key, video).await;
        assert_eq!(state, VideoState::Playing, "{key}'s re-signed video plays");
    }
    Session {
        worlds,
        rig,
        accounts,
    }
}

impl Session {
    async fn end(self) -> Ended {
        let Rig {
            _events,
            handle,
            home,
            record,
            ..
        } = self.rig;
        handle.shutdown().await;
        Ended {
            worlds: self.worlds,
            record,
            home,
            accounts: self.accounts,
        }
    }
}

/// A [`Session`] whose runtime has stopped: the logs are complete.
struct Ended {
    worlds: DevWorlds,
    /// The session's `--record` output.
    record: tempfile::TempDir,
    /// The client's home: its settings, account list, caches.
    home: tempfile::TempDir,
    accounts: Vec<Signed>,
}

impl Ended {
    fn both(&self) -> [&DevServer; 2] {
        [&self.worlds.first, &self.worlds.second]
    }

    /// The accounts of `world`.
    fn accounts_on(&self, world: &DevServer) -> Vec<&Signed> {
        self.accounts
            .iter()
            .filter(|account| account.instance.origin() == world.instance_url.origin())
            .collect()
    }
}

// ---- what the worlds saw ----------------------------------------------------------------

/// Every request of `world`: no other world's token, none nobody handed out, and every token
/// one of `users`'.
fn only_own_tokens(world: &DevServer, users: &[Snowflake]) {
    let entries = world.request_log().entries();
    let wrong: Vec<&SeenRequest> = entries
        .iter()
        .filter(|seen| match seen.auth {
            AuthSeen::None => false,
            AuthSeen::Own(user) => !users.contains(&user),
            AuthSeen::Foreign | AuthSeen::Unknown => true,
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "{} saw tokens that are not its own users': {wrong:?}",
        world.instance_url
    );
}

/// The tokens of `world`'s requests whose path contains `part`.
fn requests(world: &DevServer, part: &str) -> Vec<AuthSeen> {
    world
        .request_log()
        .entries()
        .into_iter()
        .filter(|seen| seen.path.contains(part))
        .map(|seen| seen.auth)
        .collect()
}

/// Waits until `world` saw a request whose path contains `part`; returns their tokens.
async fn requests_seen(world: &DevServer, part: &str) -> Vec<AuthSeen> {
    for _ in 0..600 {
        let seen = requests(world, part);
        if !seen.is_empty() {
            return seen;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{} never saw {part}", world.instance_url);
}

fn assert_only_own_everywhere(session: &Ended) {
    for world in session.both() {
        only_own_tokens(world, users_of(&session.worlds, world));
    }
}

// ---- one test per client kind -----------------------------------------------------------

/// The REST client: every account's API requests went to its own instance, signed in as
/// itself; the requests sent before signing in (discovery, login) carried no token: one
/// login per account (two on the first world, one on the second), and at least one
/// discovery on each.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn token_origin_api() {
    let session = full_session().await.end().await;
    assert_only_own_everywhere(&session);
    for world in session.both() {
        let api = requests(world, "/api/v1/");
        for account in session.accounts_on(world) {
            assert!(
                api.contains(&AuthSeen::Own(account.user)),
                "{}'s API requests reached its instance with its token",
                account.key
            );
        }
        let logins: Vec<AuthSeen> = world
            .request_log()
            .entries()
            .into_iter()
            .filter(|seen| seen.path == "/api/v1/auth/login")
            .map(|seen| seen.auth)
            .collect();
        assert_eq!(
            logins,
            vec![AuthSeen::None; session.accounts_on(world).len()],
            "{}: one tokenless login per account",
            world.instance_url
        );
        let discovery = requests(world, "/api/.well-known/");
        assert!(
            !discovery.is_empty() && discovery.iter().all(|auth| *auth == AuthSeen::None),
            "{}: {discovery:?}",
            world.instance_url
        );
    }
}

/// The gateway: each world's `IDENTIFY`s (and `RESUME`s) are those of its own accounts.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn token_origin_gateway() {
    let session = full_session().await.end().await;
    assert_only_own_everywhere(&session);
    for world in session.both() {
        let mut users: Vec<Snowflake> = requests(world, "/gateway")
            .into_iter()
            .map(|auth| match auth {
                AuthSeen::Own(user) => user,
                other => panic!("{} identified with {other:?}", world.instance_url),
            })
            .collect();
        users.sort_unstable();
        users.dedup();
        let mut own: Vec<Snowflake> = session
            .accounts_on(world)
            .iter()
            .map(|account| account.user)
            .collect();
        own.sort_unstable();
        assert_eq!(users, own, "{}", world.instance_url);
    }
}

/// Uploads: the first world's presigned flow (the plan with the account's token, the `PUT`
/// to the upload URL without one) and the second world's multipart message (the upload
/// itself, a `multipart/form-data` `POST` with `other`'s own token, on the second world
/// only), each on the account's own instance.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn token_origin_uploads() {
    let session = full_session().await.end().await;
    assert_only_own_everywhere(&session);
    let first = &session.worlds.first;
    let second = &session.worlds.second;
    // The upload plans (`POST /channels/{id}/attachments`).
    let plans = |world: &DevServer| -> Vec<AuthSeen> {
        world
            .request_log()
            .entries()
            .into_iter()
            .filter(|seen| seen.path.starts_with("/api/v1/channels/"))
            .filter(|seen| seen.path.ends_with("/attachments"))
            .map(|seen| seen.auth)
            .collect()
    };
    let first_plans = plans(first);
    assert_eq!(first_plans, [AuthSeen::Own(DEMO_ID)]);
    let puts = requests(first, "/uploads/");
    assert_eq!(puts.len(), 1, "one PUT: `demo`'s picture");
    assert!(puts.iter().all(|auth| *auth == AuthSeen::None), "{puts:?}");
    // The second world has no presigned flow: the picture went with the message.
    assert!(plans(second).is_empty());
    assert!(requests(second, "/uploads/").is_empty());
    let multipart = |world: &DevServer| -> Vec<(String, String, AuthSeen)> {
        world
            .request_log()
            .entries()
            .into_iter()
            .filter(|seen| seen.multipart)
            .map(|seen| (seen.method, seen.path, seen.auth))
            .collect()
    };
    assert_eq!(
        multipart(second),
        [(
            "POST".to_owned(),
            format!("/api/v1/channels/{}/messages", GENERAL.0),
            AuthSeen::Own(OTHER_ID)
        )],
        "`other`'s picture: one multipart message, with its own token, on its own instance"
    );
    // The first world's uploads are presigned: no multipart body reached it, `other`'s
    // least of all.
    assert_eq!(multipart(first), []);
    // The picture is served by the instance that received it.
    let other = session
        .accounts
        .iter()
        .find(|account| account.user == OTHER_ID)
        .expect("`other`");
    let picture = other.images.first().expect("`other`'s picture");
    assert!(picture.path().contains("/attachments/"), "{picture}");
    assert_eq!(picture.origin(), second.instance_url.origin());
}

/// An upload URL the server names on another origin (the other world's) gets the file
/// without a token: the other world sees the `PUT` with none, and no token of the first. The
/// other world does not know the URL and refuses it: the upload fails ("Try again"), the
/// message is not sent, and both accounts stay signed in with their tokens.
///
/// The `PUT` goes through `ApiClient::http()`, which never attaches a token: this guards
/// against that changing, not against a leak that exists today (review F6 of #1403).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn upload_url_on_another_origin_gets_no_token() {
    let worlds = worlds();
    let rig = Rig::start(&worlds.first);
    let first = rig
        .sign_in(&worlds.first.instance_url, DEMO_LOGIN, true)
        .await;
    let second = rig
        .sign_in(&worlds.second.instance_url, OTHER_LOGIN, false)
        .await;
    let token = rig.token(&worlds.first.instance_url, DEMO_ID).await;
    rig.bring_to_front(first).await;
    rig.open_general(first).await;
    worlds
        .first
        .upload_urls_on(Some(worlds.second.instance_url.clone()));
    worlds.second.request_log().clear();
    let text = "a picture elsewhere";
    rig.act(
        first,
        UserAction::AddFiles {
            channel_id: GENERAL,
            files: vec![rig.picture(first)],
        },
    )
    .await;
    rig.act(
        first,
        UserAction::ComposerEdited {
            channel_id: GENERAL,
            text: text.to_owned(),
            cursor: text.len(),
        },
    )
    .await;
    rig.act(first, UserAction::SendDraft(GENERAL)).await;
    let puts = requests_seen(&worlds.second, "/uploads/").await;
    assert!(puts.iter().all(|auth| *auth == AuthSeen::None), "{puts:?}");
    let client = rig
        .wait_for("the upload failed", |client| {
            app_of(client, first).is_some_and(|app| {
                app.chat
                    .uploads
                    .jobs
                    .values()
                    .any(|job| job.channel_id == GENERAL && job.state == UploadState::Failed)
            })
        })
        .await;
    let app = app_of(&client, first).expect("the account");
    assert!(
        app.messages
            .by_channel
            .get(&GENERAL)
            .is_some_and(|channel| {
                !channel.items.values().any(|record| {
                    record.message.content == text && record.state == MessageState::Sent
                })
            }),
        "the message was not sent"
    );
    assert!(live(app), "the account is still signed in");
    assert!(app_of(&client, second).is_some_and(live));
    assert_eq!(rig.token(&worlds.first.instance_url, DEMO_ID).await, token);
    rig.handle.shutdown().await;
    only_own_tokens(&worlds.first, &[DEMO_ID, DEMO2_ID]);
    only_own_tokens(&worlds.second, &[OTHER_ID]);
}

/// The video players: every media request went to the media origin of the account playing,
/// without a token.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn token_origin_media() {
    let session = full_session().await.end().await;
    assert_only_own_everywhere(&session);
    for world in session.both() {
        let videos = requests(world, "/composer.mp4");
        assert!(
            !videos.is_empty(),
            "{} served the video",
            world.instance_url
        );
        let media = requests(world, "/media/");
        assert!(
            media.iter().all(|auth| *auth == AuthSeen::None),
            "{}: {media:?}",
            world.instance_url
        );
    }
}

/// The platform `ImageCache` sends no `Authorization` at all: every picture of every account
/// is fetched without a token, from the instance that named it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn token_origin_image_loader() {
    let session = full_session().await.end().await;
    assert_only_own_everywhere(&session);
    for world in session.both() {
        world.request_log().clear();
    }
    let dir = tempfile::tempdir().expect("temp dir");
    for account in &session.accounts {
        assert!(
            account.images.len() > 1,
            "{}: {:?}",
            account.key,
            account.images
        );
        load_images(
            &dir.path().join(account.key.to_string()),
            &account.media_hosts,
            &account.images,
        )
        .await;
    }
    for world in session.both() {
        let entries = world.request_log().entries();
        assert!(
            !entries.is_empty(),
            "{} served pictures",
            world.instance_url
        );
        assert!(
            entries.iter().all(|seen| seen.auth == AuthSeen::None),
            "{}: {entries:?}",
            world.instance_url
        );
        for account in session.accounts_on(world) {
            assert!(
                account
                    .images
                    .iter()
                    .all(|url| url.origin() == world.instance_url.origin()),
                "{}'s pictures are on its own instance",
                account.key
            );
        }
    }

    // #1497: a cache that follows only one world's media hosts asks the other world for
    // nothing, whatever URL it is handed.
    let [first, second] = session.both();
    let on_first = session.accounts_on(first)[0];
    let on_second = session.accounts_on(second)[0];
    second.request_log().clear();
    load_images(
        &dir.path().join("crossed"),
        &on_first.media_hosts,
        &on_second.images,
    )
    .await;
    assert!(
        second.request_log().entries().is_empty(),
        "a picture off the media hosts was asked for"
    );
}

/// The URL refresher: each account's expired video URL was re-signed once, on its own
/// instance, with its own token.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn token_origin_url_refresher() {
    let session = full_session().await.end().await;
    assert_only_own_everywhere(&session);
    for world in session.both() {
        let mut refreshed = requests(world, "/attachments/refresh-urls");
        let mut own: Vec<AuthSeen> = session
            .accounts_on(world)
            .iter()
            .map(|account| AuthSeen::Own(account.user))
            .collect();
        let order = |auth: &AuthSeen| match auth {
            AuthSeen::Own(user) => user.0,
            _ => 0,
        };
        refreshed.sort_by_key(order);
        own.sort_by_key(order);
        assert_eq!(refreshed, own, "{}", world.instance_url);
    }
}

/// Account `key` (`DEMO_ID` on `first`) after an API request that `first` redirected to
/// `elsewhere`, which the client refuses (#1400): `first` logged the request, on a path
/// containing `part`, with the account's own token; `elsewhere` saw nothing from it (every
/// request it received since `elsewhere` was cleared is its own account's); the account is
/// still signed in and live; its stored token is `token`, as before.
async fn assert_redirect_refused(
    rig: &Rig,
    key: AccountKey,
    first: &DevServer,
    elsewhere: &DevServer,
    part: &str,
    token: &str,
) {
    let sent = requests_seen(first, part).await;
    assert!(sent.contains(&AuthSeen::Own(DEMO_ID)), "{sent:?}");
    // A followed redirect arrives right after the 307; give it time to show.
    tokio::time::sleep(Duration::from_millis(500)).await;
    first.redirect_api_to(None);
    let reached: Vec<SeenRequest> = elsewhere
        .request_log()
        .entries()
        .into_iter()
        .filter(|seen| seen.auth != AuthSeen::Own(OTHER_ID))
        .collect();
    assert!(
        reached.is_empty(),
        "the redirect was followed to {}: {reached:?}",
        elsewhere.instance_url
    );
    let client = rig.now();
    assert!(
        app_of(&client, key).is_some_and(live),
        "the account is still signed in: {}",
        describe(&client)
    );
    assert_eq!(
        rig.token(&first.instance_url, DEMO_ID).await,
        token,
        "the stored token is kept"
    );
}

/// An API answer redirecting to another instance (`307`) is not followed (#1400; the name is
/// the plan's): the first world logged the request with the account's own token, the other
/// world saw nothing from it, the account is still signed in and live and its stored token is
/// kept. Following it would have sent the body and the `X-Fluxer-*` headers there, and the
/// other world's 401 would have signed the account out.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn redirect_across_origins_drops_the_token() {
    let worlds = worlds();
    let rig = Rig::start(&worlds.first);
    let first = rig
        .sign_in(&worlds.first.instance_url, DEMO_LOGIN, true)
        .await;
    rig.sign_in(&worlds.second.instance_url, OTHER_LOGIN, false)
        .await;
    let token = rig.token(&worlds.first.instance_url, DEMO_ID).await;
    rig.bring_to_front(first).await;
    worlds
        .first
        .redirect_api_to(Some(worlds.second.instance_url.clone()));
    worlds.first.request_log().clear();
    worlds.second.request_log().clear();
    rig.act(first, UserAction::OpenGuild(FORKED)).await;
    rig.act(first, UserAction::SelectChannel(GENERAL)).await;
    assert_redirect_refused(
        &rig,
        first,
        &worlds.first,
        &worlds.second,
        &format!("/channels/{}/messages", GENERAL.0),
        &token,
    )
    .await;
    rig.handle.shutdown().await;
    only_own_tokens(&worlds.first, &[DEMO_ID, DEMO2_ID]);
    only_own_tokens(&worlds.second, &[OTHER_ID]);
}

/// The second world's port on the first world's host is another origin: an upload URL there
/// gets the file without the first world's token, and a redirect there is not followed (as
/// in `redirect_across_origins_drops_the_token`: the first world logged the request with the
/// account's token, the other port saw nothing from it, the account stays signed in with its
/// stored token).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn same_host_other_port_never_gets_the_token() {
    let worlds = worlds();
    let first_host = worlds.first.instance_url.host_str().expect("a host");
    let second_port = worlds.second.instance_url.port().expect("a port");
    let elsewhere: Url = format!("http://{first_host}:{second_port}/")
        .parse()
        .expect("a URL");
    assert_eq!(elsewhere.host(), worlds.first.instance_url.host());
    let rig = Rig::start(&worlds.first);
    let first = rig
        .sign_in(&worlds.first.instance_url, DEMO_LOGIN, true)
        .await;
    rig.sign_in(&worlds.second.instance_url, OTHER_LOGIN, false)
        .await;
    let token = rig.token(&worlds.first.instance_url, DEMO_ID).await;
    rig.bring_to_front(first).await;
    rig.open_general(first).await;
    worlds.second.request_log().clear();

    // An upload URL on the other port.
    worlds.first.upload_urls_on(Some(elsewhere.clone()));
    rig.act(
        first,
        UserAction::AddFiles {
            channel_id: GENERAL,
            files: vec![rig.picture(first)],
        },
    )
    .await;
    rig.act(
        first,
        UserAction::ComposerEdited {
            channel_id: GENERAL,
            text: "other port".to_owned(),
            cursor: 10,
        },
    )
    .await;
    rig.act(first, UserAction::SendDraft(GENERAL)).await;
    let puts = requests_seen(&worlds.second, "/uploads/").await;
    assert!(puts.iter().all(|auth| *auth == AuthSeen::None), "{puts:?}");

    // A redirect to the other port: the history of `#staff`, not opened yet.
    worlds.first.redirect_api_to(Some(elsewhere));
    worlds.first.request_log().clear();
    worlds.second.request_log().clear();
    rig.act(first, UserAction::SelectChannel(STAFF)).await;
    assert_redirect_refused(
        &rig,
        first,
        &worlds.first,
        &worlds.second,
        &format!("/channels/{}/", STAFF.0),
        &token,
    )
    .await;
    rig.handle.shutdown().await;
    only_own_tokens(&worlds.first, &[DEMO_ID, DEMO2_ID]);
    only_own_tokens(&worlds.second, &[OTHER_ID]);
}

/// Every file under `dir`, at any depth.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut dirs = vec![dir.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("a directory") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                dirs.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files
}

/// Spec §11, A10: after a full session, none of the three tokens is in
/// - the client's log: every `tracing` event at `trace` level, and the `log` crate's records
///   (reqwest's, tungstenite's) through the application's bridge (`flaxative::logging`), which
///   passes them on up to `debug` (its `trace` records are dropped, as in the application);
/// - every file the client wrote under its home (settings, the account list, the message and
///   `READY` caches, the image caches) and under its `--record` directory, at any depth;
/// - the `Debug` of the machine and of every account's state.
///
/// Not searched: stdout and stderr, panic files (no panic hook is installed here), and the
/// token store, which is a `MemoryTokenStore` standing in for the system keyring, the only
/// place a token is meant to be.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_token_in_log_or_record_output() {
    let session = full_session().await;
    let mut tokens = Vec::new();
    for account in &session.accounts {
        tokens.push(session.rig.token(&account.instance, account.user).await);
    }
    assert_eq!(tokens.len(), 3);
    let client = session.rig.now();
    let mut texts = vec![(
        "the machine's Debug".to_owned(),
        format!("{:?}", client.machine),
    )];
    for (key, app) in &client.accounts {
        texts.push(("an account's Debug".to_owned(), format!("{key}: {app:?}")));
    }
    let session = session.end().await;
    let records = files_under(session.record.path());
    assert!(!records.is_empty(), "the session was recorded");
    let written = files_under(session.home.path());
    for name in ["settings", "accounts", "cache"] {
        assert!(
            written
                .iter()
                .any(|path| path.to_string_lossy().contains(name)),
            "the client wrote its {name} under its home: {written:?}"
        );
    }
    for path in records.iter().chain(&written) {
        let bytes = std::fs::read(path).expect("a file");
        texts.push((
            path.display().to_string(),
            String::from_utf8_lossy(&bytes).into_owned(),
        ));
    }
    let log = log().text();
    assert!(log.contains("account=a3"), "the test saw the client's log");
    assert!(log.contains("TRACE"), "the log was captured at trace level");
    texts.push(("the log".to_owned(), log));
    for (what, text) in &texts {
        for (index, token) in tokens.iter().enumerate() {
            assert!(
                !text.contains(token.as_str()),
                "the token of account {} reached {what}",
                index + 1
            );
        }
    }
    assert_only_own_everywhere(&session);
}

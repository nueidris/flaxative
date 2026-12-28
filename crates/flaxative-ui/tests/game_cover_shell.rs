//! The shell asks for a game's icon as soon as its cover failed or was refused (#1523 review,
//! item 2): driven through the shell's own update path (`TestDaemon`), with a loader that
//! records what it is asked for. Before the fix, a refused cover scheduled nothing and the
//! tile stayed the glyph until an unrelated message.

use std::sync::{Arc, Mutex};

use flaxative_core::notif_settings::Clock;
use flaxative_core::{AccountKey, App, ClientSnapshot, CoreEvent};
use flaxative_ui::app::TestDaemon;
use flaxative_ui::files::{FileError, SoundFileReader};
use flaxative_ui::images::{
    ImageError, ImageLoader, LoadedImage, Message as ImageMessage, RestrictedBytes, RestrictedKind,
};
use flaxative_ui::shell::WindowSystem;
use flaxative_ui::{Services, UiMessage};
use flaxative_video::FrameBus;
use fluxer_proto::{GatewayEvent, Timestamp};
use iced::futures::future::BoxFuture;
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};
use url::Url;

mod common;

const PRESENCE_ICON: &str =
    include_str!("../../../fixtures/gateway/presence_update_activity_icon.json");
const COVER_HASH: &str = "6a1e5c3b9d07f24e";
const ICON_HASH: &str = "3f9c0a7d12e4b8a6";
/// 2026-11-21T19:00:00Z.
const T0: i64 = 1_795_287_600_000;

struct NoFiles;

impl SoundFileReader for NoFiles {
    fn read(
        &self,
        _path: std::path::PathBuf,
        _max_bytes: usize,
    ) -> BoxFuture<'static, Result<flaxative_core::voice::SoundBytes, FileError>> {
        Box::pin(async { Err(FileError::Unsupported) })
    }
}

/// Records every restricted load it is asked for; never answers (the daemon drops tasks).
#[derive(Default)]
struct Recording {
    asked: Mutex<Vec<(Url, RestrictedKind)>>,
}

impl Recording {
    fn asked(&self) -> Vec<(Url, RestrictedKind)> {
        self.asked.lock().expect("asked").clone()
    }
}

impl ImageLoader for Recording {
    fn load(&self, _url: Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
        Box::pin(async { Err(ImageError("not in this test".to_owned())) })
    }

    fn load_restricted(
        &self,
        url: Url,
        kind: RestrictedKind,
    ) -> BoxFuture<'static, Result<RestrictedBytes, ImageError>> {
        self.asked.lock().expect("asked").push((url, kind));
        Box::pin(async { Err(ImageError("never polled".to_owned())) })
    }
}

/// Logged in, #general open, ada playing "Example Quest" with its icon and cover, on a
/// server with game icons.
fn app() -> App {
    let mut app = common::app_with_history_in_zone(0, Vec::new());
    app.notif_settings.set_clock(Clock::Fixed(
        Timestamp::from_unix_millis(T0).expect("a time"),
    ));
    app.session.game_icons = true;
    let mut frame: Value = serde_json::from_str(PRESENCE_ICON).expect("fixture frame");
    frame["d"]["activities"][0]["icon"]["cover"] = json!(COVER_HASH);
    let event =
        GatewayEvent::from_dispatch("PRESENCE_UPDATE", frame["d"].clone()).expect("a presence");
    app.apply(CoreEvent::Gateway(event));
    app
}

/// The shell booted on `app` with `loader`, after its first snapshot.
fn booted(app: App, loader: &Arc<Recording>) -> (TestDaemon, watch::Sender<Arc<ClientSnapshot>>) {
    let key = AccountKey::from_stored(1).expect("a key");
    let client = ClientSnapshot::from_parts(
        Arc::clone(&app.machine),
        vec![(key, Arc::new(app))],
        Some(key),
        None,
    )
    .expect("a snapshot");
    let client = Arc::new(client);
    let (snapshots_tx, snapshots) = watch::channel(Arc::clone(&client));
    let (events, _sent) = mpsc::channel(256);
    let mut services = Services::new(Arc::new(NoFiles), FrameBus::new());
    services.images = Some(Arc::clone(loader) as Arc<dyn ImageLoader>);
    let mut daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::X11);
    daemon.update(UiMessage::Snapshot(client));
    (daemon, snapshots_tx)
}

fn is(url: &Url, hash: &str) -> bool {
    url.path()
        .ends_with(&format!("/game-icons/steam/{hash}.webp"))
}

/// The cover is asked for alone; once the loader refuses it (or it fails), the very next
/// thing the shell does is ask for the icon, with no other message in between.
#[test]
fn a_failed_or_refused_cover_makes_the_shell_ask_for_the_icon_at_once() {
    for error in [
        ImageError::refused("not square"),
        ImageError("HTTP 500".to_owned()),
    ] {
        let loader = Arc::new(Recording::default());
        let (mut daemon, _keep) = booted(app(), &loader);
        let asked = loader.asked();
        let covers: Vec<&(Url, RestrictedKind)> = asked
            .iter()
            .filter(|(url, _)| is(url, COVER_HASH))
            .collect();
        assert_eq!(covers.len(), 1, "the cover once: {asked:?}");
        assert_eq!(covers[0].1, RestrictedKind::GameCover);
        assert!(
            !asked.iter().any(|(url, _)| is(url, ICON_HASH)),
            "no icon while the cover may come: {asked:?}"
        );
        let cover = covers[0].0.clone();

        daemon.update(UiMessage::Images(ImageMessage::Loaded {
            load_id: daemon.local().media.images.loading_id(&cover).expect("load in flight"),
            url: cover,
            result: Err(error.clone()),
        }));
        let asked = loader.asked();
        let icons: Vec<&(Url, RestrictedKind)> =
            asked.iter().filter(|(url, _)| is(url, ICON_HASH)).collect();
        assert_eq!(icons.len(), 1, "{error:?}: the icon at once: {asked:?}");
        assert_eq!(icons[0].1, RestrictedKind::GameIcon);
        assert_eq!(icons[0].0.query(), Some("size=64"));
    }
}

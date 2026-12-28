//! No default instance (#1556): a fresh install, started without `--instance` or
//! `FLUXER_INSTANCE`, opens on a login screen that names no instance and asks nothing of any
//! instance, not even after the user presses "Log in" with the instance field still empty.
//! Once an instance is typed, the login goes there.
//!
//! The update feed is a local devserver's, so the start contacts nothing outside the test;
//! the instance typed at the end is a second local devserver.

#![cfg(feature = "devserver")]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use flaxative::{ClientSnapshot, Config, Runtime};
use flaxative_core::notif_settings::Clock;
use flaxative_core::{ApiResult, Auth, CoreEvent, UserAction};
use flaxative_platform::{MemoryTokenStore, Paths, TokenStore};
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer, WorldHost};
use fluxer_proto::Timestamp;
use secrecy::SecretString;
use tokio::sync::{mpsc, watch};

const STEP: Duration = Duration::from_secs(30);

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// The events applied so far, without waiting.
fn drain(applied: &mut mpsc::Receiver<CoreEvent>) -> Vec<CoreEvent> {
    let mut events = Vec::new();
    while let Ok(event) = applied.try_recv() {
        events.push(event);
    }
    events
}

/// An answer to a request, or a request that failed: something was sent (or tried).
fn is_request_answer(event: &CoreEvent) -> bool {
    matches!(event, CoreEvent::Api(_) | CoreEvent::EffectFailed { .. })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fresh_start_names_no_instance_and_sends_nothing() {
    let home = tempfile::tempdir().expect("temp dir");
    let feed = DevServer::spawn_on(&fixtures(), "basic", WorldHost::Localhost);
    let config = Config {
        update_feed_base: Some(feed.update_feed().feed_base()),
        audio_null: true,
        ..Config::default()
    };
    let tokens = Arc::new(MemoryTokenStore::new());
    let (events, mut applied, handle) = Runtime::new(config, Paths::under(home.path()))
        .with_token_store(Arc::clone(&tokens) as Arc<dyn TokenStore>)
        .with_clock(Clock::Fixed(
            Timestamp::from_unix_millis(1_763_100_000_000).expect("a timestamp"),
        ))
        .start();
    let mut snapshots: watch::Receiver<Arc<ClientSnapshot>> = handle.client_snapshots();
    tokio::time::timeout(
        STEP,
        snapshots.wait_for(|client| client.shown().1.local.is_some()),
    )
    .await
    .expect("timed out waiting for the startup load")
    .expect("the runtime stopped");
    // A moment for anything the start would do (a discovery, a token check).
    tokio::time::sleep(Duration::from_millis(500)).await;
    let client = Arc::clone(&snapshots.borrow());
    let (_, app) = client.shown();
    assert!(
        client.accounts.is_empty(),
        "a fresh install lists no account"
    );
    assert!(!app.session.has_instance(), "{}", app.session.instance);
    assert!(flaxative_core::is_no_instance(&app.session.instance));
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
    assert_eq!(flaxative_ui::screens::login::model(app).instance, "");

    // "Log in" with the instance field still empty sends nothing either.
    events
        .send(CoreEvent::User(UserAction::SubmitLogin {
            login: DEMO_LOGIN.to_owned(),
            password: SecretString::from(DEMO_PASSWORD),
        }))
        .await
        .expect("the runtime runs");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let seen = drain(&mut applied);
    assert!(
        !seen.iter().any(is_request_answer),
        "a request was made without an instance: {seen:?}"
    );
    let client = Arc::clone(&snapshots.borrow());
    assert!(matches!(
        client.shown().1.session.auth,
        Auth::LoggedOut { error: None }
    ));

    // Once an instance is typed, the login goes there: its discovery answers.
    let instance = DevServer::spawn_on(&fixtures(), "basic", WorldHost::Localhost);
    for action in [
        UserAction::SetInstance(instance.instance_url.clone()),
        UserAction::SubmitLogin {
            login: DEMO_LOGIN.to_owned(),
            password: SecretString::from(DEMO_PASSWORD),
        },
    ] {
        events
            .send(CoreEvent::User(action))
            .await
            .expect("the runtime runs");
    }
    let discovered = tokio::time::timeout(STEP, async {
        while let Some(event) = applied.recv().await {
            if matches!(event, CoreEvent::Api(ApiResult::Discovered { .. })) {
                return true;
            }
        }
        false
    })
    .await
    .expect("timed out waiting for the typed instance's discovery");
    assert!(discovered, "the runtime stopped");
    assert_eq!(
        snapshots.borrow().shown().1.session.instance,
        instance.instance_url
    );
    handle.shutdown().await;
}

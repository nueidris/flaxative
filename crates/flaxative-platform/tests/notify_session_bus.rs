//! A notification shown for real, over D-Bus, from where the runtime shows it (#752): a
//! blocking thread of a multi-thread tokio runtime (`apps/flaxative/src/runtime.rs`,
//! `notify_worker`), with the hints and the avatar icon a message notification carries.
//!
//! The notification service is a fake `org.freedesktop.Notifications` on a private bus
//! (`dbus-daemon` with a minimal configuration that activates no service, so nothing reaches
//! the desktop). It answers the calls `notify-rust` makes, records each `Notify`, and reports
//! a click on the notification with `ActionInvoked`, preceded, when asked, by the
//! `ActivationToken` signal Plasma sends (Notifications spec 1.2; Desktop shell Task 30).
//!
//! The notifier finds the session bus through `DBUS_SESSION_BUS_ADDRESS`, and `notify-rust`
//! asks the server's version once per process: so the client side runs in a child process
//! (this test binary again, running only [`client_side`]) with that variable set, fresh.
//!
//! Needs `dbus-daemon` (Debian/Ubuntu package `dbus`).
#![cfg(all(unix, not(target_os = "macos")))]

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Cursor};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use flaxative_platform::notify::{Clicked, Notification, NotificationIcon};
use flaxative_platform::{APP_DISPLAY_NAME, APP_ID, OnClick, system_notifier};
use fluxer_proto::Snowflake;
use futures_util::StreamExt;
use image::{ImageFormat, Rgba, RgbaImage};
use zbus::OwnedVariant;
use zbus::message::Type;

/// Set in the child process: run the client side.
const CHILD: &str = "FLUXER_NOTIFY_BUS_CHILD";
const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
/// The id the fake server gives every notification.
const ID: u32 = 7;
/// Set in the child process: the activation token every click must carry (none when unset).
const EXPECT_TOKEN: &str = "FLUXER_NOTIFY_BUS_EXPECT_TOKEN";
/// The token the fake server hands out with a click, as a compositor-issued one looks.
const TOKEN: &str = "kwin-4242-notification-click";

fn notification(message_id: u64) -> Notification {
    Notification {
        title: "ada in #general".to_owned(),
        body: "ping <@1>".to_owned(),
        channel_id: Snowflake(1_554_245_923_565_993_984),
        message_id: Snowflake(message_id),
        scope: None,
        icon: None,
    }
}

/// The avatar as the media proxy sends it (`?size=128&format=png`).
fn avatar() -> NotificationIcon {
    let image = RgbaImage::from_pixel(128, 128, Rgba([88, 101, 242, 255]));
    let mut png = Cursor::new(Vec::new());
    image
        .write_to(&mut png, ImageFormat::Png)
        .expect("encode png");
    NotificationIcon::from_png(png.into_inner())
}

/// A `Notify` call as the fake server received it.
#[derive(Debug)]
struct Shown {
    app_name: String,
    summary: String,
    actions: Vec<String>,
    hints: HashMap<String, OwnedVariant>,
}

/// A private bus: the daemon is killed when this is dropped.
struct Bus {
    daemon: Child,
    address: String,
    _dir: tempfile::TempDir,
}

impl Bus {
    fn start() -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        // No <servicedir>: nothing is activated, the desktop's notification daemon included.
        let config = format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir={}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#,
            dir.path().display()
        );
        let config_path = dir.path().join("bus.conf");
        std::fs::write(&config_path, config).expect("write bus config");
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config_path.display()))
            .args(["--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("dbus-daemon runs (Debian/Ubuntu package `dbus`)");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().expect("stdout"))
            .read_line(&mut address)
            .expect("the bus address");
        let address = address.trim().to_owned();
        assert!(!address.is_empty(), "dbus-daemon printed no address");
        Self {
            daemon,
            address,
            _dir: dir,
        }
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

/// Serves `org.freedesktop.Notifications` on `address` until the process ends; each `Notify`
/// goes to `shown`. Returns once the name is owned. With `token`, each click is preceded by
/// `ActivationToken(id, token)`, as Plasma sends it.
fn fake_notification_server(
    address: &str,
    shown: mpsc::Sender<Shown>,
    token: Option<&'static str>,
) {
    let (ready_tx, ready_rx) = mpsc::channel();
    let address = address.to_owned();
    std::thread::spawn(move || {
        zbus::block_on(async move {
            let connection = zbus::connection::Builder::address(address.as_str())
                .build()
                .await
                .expect("connect to the private bus");
            connection
                .request_name(SERVICE)
                .await
                .expect("own the notification service name");
            let mut calls = zbus::MessageStream::from(&connection);
            ready_tx.send(connection.clone()).expect("ready");
            while let Some(Ok(call)) = calls.next().await {
                let header = call.header();
                if header.message_type() != Type::MethodCall
                    || header.interface().map(|i| i.as_str()) != Some(SERVICE)
                {
                    continue;
                }
                let member = header.member().map(|m| m.as_str().to_owned());
                let replied = match member.as_deref() {
                    Some("GetCapabilities") => {
                        connection
                            .reply(&header, &(vec!["actions", "body", "body-markup"],))
                            .await
                    }
                    Some("GetServerInformation") => {
                        connection
                            .reply(&header, &("fake", "flaxative-tests", "1.0", "1.2"))
                            .await
                    }
                    Some("Notify") => {
                        type Body = (
                            String,
                            u32,
                            String,
                            String,
                            String,
                            Vec<String>,
                            HashMap<String, OwnedVariant>,
                            i32,
                        );
                        let (app_name, _, _, summary, _, actions, hints, _): Body =
                            call.body().deserialize().expect("a Notify call");
                        let _ = shown.send(Shown {
                            app_name,
                            summary,
                            actions,
                            hints,
                        });
                        connection.reply(&header, &(ID,)).await
                    }
                    Some("CloseNotification") => connection.reply(&header, &()).await,
                    _ => continue,
                };
                replied.expect("reply");
            }
        });
    });
    let connection = ready_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the fake server is up");
    // A click on notification `ID`, sent until the process ends: the client starts listening
    // for it only after `Notify` has returned, so a single signal could come too early.
    std::thread::spawn(move || {
        loop {
            if let Some(token) = token {
                let _ = zbus::block_on(connection.emit_signal(
                    None::<&str>,
                    PATH,
                    SERVICE,
                    "ActivationToken",
                    &(ID, token),
                ));
                // A token for another notification is not this click's.
                let _ = zbus::block_on(connection.emit_signal(
                    None::<&str>,
                    PATH,
                    SERVICE,
                    "ActivationToken",
                    &(ID + 1, "someone-elses-token"),
                ));
            }
            let _ = zbus::block_on(connection.emit_signal(
                None::<&str>,
                PATH,
                SERVICE,
                "ActionInvoked",
                &(ID, "default"),
            ));
            std::thread::sleep(Duration::from_millis(100));
        }
    });
}

/// Starts the client side in a child process on `bus`; returns whether it passed, and its
/// output.
fn run_client_side(bus: &Bus, token: Option<&str>) -> (bool, String) {
    let mut command = Command::new(std::env::current_exe().expect("this test binary"));
    command.env_remove(EXPECT_TOKEN);
    if let Some(token) = token {
        command.env(EXPECT_TOKEN, token);
    }
    let output = command
        .args(["client_side", "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, "1")
        .env("DBUS_SESSION_BUS_ADDRESS", &bus.address)
        // The bus is private and its server fake: the off switch `cargo xtask ci` sets
        // (#874) would only keep the notifier from reaching it.
        .env_remove(flaxative_platform::NO_DESKTOP_NOTIFICATIONS_ENV)
        .output()
        .expect("run the client side");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), text)
}

#[test]
fn notification_with_icon_from_a_runtime_blocking_thread() {
    assert!(
        which_dbus_daemon().is_some(),
        "dbus-daemon is needed (Debian/Ubuntu package `dbus`)"
    );
    let bus = Bus::start();
    let (shown_tx, shown_rx) = mpsc::channel();
    fake_notification_server(&bus.address, shown_tx, None);

    let (passed, output) = run_client_side(&bus, None);
    assert!(passed, "the client side failed:\n{output}");

    let shown: Vec<Shown> = shown_rx.try_iter().collect();
    assert_eq!(shown.len(), 2, "{shown:?}");
    for toast in &shown {
        assert_eq!(toast.app_name, APP_DISPLAY_NAME);
        assert_eq!(toast.summary, "ada in #general");
        assert_eq!(toast.actions, ["default", "Open"]);
        let desktop_entry: String = toast.hints["desktop-entry"]
            .try_clone()
            .expect("clone")
            .try_into()
            .expect("a string");
        assert_eq!(desktop_entry, APP_ID);
        assert!(toast.hints.contains_key("category"), "{:?}", toast.hints);
        assert!(toast.hints.contains_key("urgency"), "{:?}", toast.hints);
        // The server says it follows the specification 1.2, which names the hint so.
        assert!(toast.hints.contains_key("image-data"), "{:?}", toast.hints);
    }
}

/// A click reported with Plasma's `ActivationToken` signal carries the token to `OnClick`,
/// so the runtime can raise the window on Wayland (spec §10.2).
#[test]
fn click_carries_activation_token() {
    assert!(
        which_dbus_daemon().is_some(),
        "dbus-daemon is needed (Debian/Ubuntu package `dbus`)"
    );
    let bus = Bus::start();
    let (shown_tx, shown_rx) = mpsc::channel();
    fake_notification_server(&bus.address, shown_tx, Some(TOKEN));

    let (passed, output) = run_client_side(&bus, Some(TOKEN));
    assert!(passed, "the client side failed:\n{output}");
    assert!(!output.contains(TOKEN), "the token was printed:\n{output}");
    assert_eq!(shown_rx.try_iter().count(), 2);
}

fn which_dbus_daemon() -> Option<std::path::PathBuf> {
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join("dbus-daemon"))
            .find(|path| path.exists())
    })
}

/// The client side, in the child process [`run_client_side`] starts: what `notify_worker`
/// does, on a blocking thread of a multi-thread runtime. Does nothing in a plain test run.
#[test]
fn client_side() {
    if std::env::var_os(CHILD).is_none() {
        return;
    }
    let (click_tx, click_rx) = mpsc::channel();
    let click_tx = Mutex::new(click_tx);
    let on_click: OnClick = Arc::new(move |clicked: &Clicked| {
        if let Ok(tx) = click_tx.lock() {
            let token = clicked
                .activation_token
                .as_ref()
                .map(|token| token.as_str().to_owned());
            let _ = tx.send((clicked.notification.message_id, token));
        }
    });
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let done = Arc::new(AtomicBool::new(false));
    let worker = {
        let done = Arc::clone(&done);
        runtime.spawn_blocking(move || {
            let notifier = system_notifier(on_click);
            let icon = avatar();
            for message_id in [1, 2] {
                notifier
                    .notify_with_icon(&notification(message_id), Some(&icon))
                    .expect("the fake service took the notification");
            }
            done.store(true, Ordering::Release);
        })
    };
    let joined = runtime.block_on(worker);
    if let Err(error) = joined {
        let message = error
            .try_into_panic()
            .ok()
            .and_then(|payload| {
                payload
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_owned())
                    .or_else(|| payload.downcast_ref::<String>().cloned())
            })
            .unwrap_or_default();
        panic!("showing a notification on the runtime's blocking thread panicked: {message}");
    }
    assert!(done.load(Ordering::Acquire));
    // The fake server reports a click on each: both come back, with what was shown.
    let expected_token = std::env::var(EXPECT_TOKEN).ok();
    let mut clicked: Vec<(Snowflake, Option<String>)> = (0..2)
        .map(|_| {
            click_rx
                .recv_timeout(Duration::from_secs(10))
                .expect("the click came back")
        })
        .collect();
    clicked.sort_by_key(|(id, _)| id.0);
    let ids: Vec<Snowflake> = clicked.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, [Snowflake(1), Snowflake(2)]);
    // Never printed: compared, and a mismatch only says which side had one.
    for (_, token) in clicked {
        assert!(
            token == expected_token,
            "the click's activation token is not the server's (got one: {}, expected one: {})",
            token.is_some(),
            expected_token.is_some()
        );
    }
}

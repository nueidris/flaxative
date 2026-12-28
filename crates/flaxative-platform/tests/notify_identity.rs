//! What a notification is shown as: the identity the desktop files it under (the desktop
//! entry on Linux, the AppUserModelID on Windows), its hints and its icon (#54, #55). The
//! notifications are built and inspected, never sent: no session bus, no WinRT.
//!
//! `toast_click_round_trip` shows a real notification and waits for a person to click it;
//! it runs only with `FLUXER_DESKTOP_TESTS=1` (a desktop session; not part of
//! `cargo xtask ci`):
//!
//! ```text
//! FLUXER_DESKTOP_TESTS=1 cargo test -p flaxative-platform --test notify_identity -- --nocapture
//! ```

use std::io::Cursor;
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use flaxative_platform::notify::{IconFiles, NotificationIcon, windows_toast};
use flaxative_platform::{Notifier, OnClick, WINDOWS_APP_USER_MODEL_ID, system_notifier};
use fluxer_proto::Snowflake;
use image::{ImageFormat, Rgba, RgbaImage};

use flaxative_platform::notify::Notification;

fn notification() -> Notification {
    Notification {
        title: "ada in #general".to_owned(),
        body: "ping <@1>".to_owned(),
        channel_id: Snowflake(1_554_245_923_565_993_984),
        message_id: Snowflake(1_554_260_000_000_000_000),
        scope: None,
        icon: None,
    }
}

/// A `size` x `size` PNG, as the media proxy sends an avatar at `?size=128&format=png`.
fn avatar_png(size: u32) -> Vec<u8> {
    let image = RgbaImage::from_pixel(size, size, Rgba([88, 101, 242, 255]));
    let mut bytes = Cursor::new(Vec::new());
    image
        .write_to(&mut bytes, ImageFormat::Png)
        .expect("encode png");
    bytes.into_inner()
}

#[cfg(all(unix, not(target_os = "macos")))]
mod freedesktop {
    use flaxative_platform::notify::freedesktop_notification;
    use flaxative_platform::{APP_DISPLAY_NAME, APP_ID};
    use notify_rust::{Hint, Urgency};

    use super::*;

    fn has_image(toast: &notify_rust::Notification) -> bool {
        toast
            .hints
            .iter()
            .any(|hint| matches!(hint, Hint::ImageData(_)))
    }

    #[test]
    fn linux_hints_include_desktop_entry() {
        let toast = freedesktop_notification(&notification(), None);
        assert_eq!(toast.appname, APP_DISPLAY_NAME);
        assert_eq!(toast.summary, "ada in #general");
        // As the original (`NotificationsIpc.ts:291-300`), under Flaxative's own entry.
        assert!(
            toast.hints.contains(&Hint::DesktopEntry(APP_ID.to_owned())),
            "{:?}",
            toast.hints
        );
        assert!(toast.hints.contains(&Hint::Category("im".to_owned())));
        assert!(toast.hints.contains(&Hint::Urgency(Urgency::Normal)));
        assert_eq!(toast.actions, ["default", "Open"]);
        assert!(!has_image(&toast));
    }

    #[test]
    fn linux_icon_attached() {
        let icon = NotificationIcon::from_png(avatar_png(128));
        let toast = freedesktop_notification(&notification(), Some(&icon));
        assert!(has_image(&toast), "{:?}", toast.hints);
    }

    #[test]
    fn linux_icon_from_rgba_attached() {
        let icon = NotificationIcon::from_rgba(2, 2, vec![255; 16]).expect("2 x 2 pixels");
        let toast = freedesktop_notification(&notification(), Some(&icon));
        assert!(has_image(&toast));
    }

    #[test]
    fn linux_undecodable_icon_is_left_out() {
        let icon = NotificationIcon::from_png(b"not a png".to_vec());
        let toast = freedesktop_notification(&notification(), Some(&icon));
        assert!(!has_image(&toast));
        assert!(toast.hints.contains(&Hint::DesktopEntry(APP_ID.to_owned())));
    }
}

#[test]
fn windows_toast_uses_aumid() {
    let icon = Path::new(r"C:\Users\ada\AppData\Local\Temp\flaxative-notification-icons\a.png");
    let toast = windows_toast(&notification(), Some(icon));
    assert_eq!(toast.app_id, WINDOWS_APP_USER_MODEL_ID);
    assert_eq!(toast.title, "ada in #general");
    assert_eq!(toast.body, "ping <@1>");
    assert_eq!(toast.icon.as_deref(), Some(icon));

    let plain = windows_toast(&notification(), None);
    assert_eq!(plain.app_id, WINDOWS_APP_USER_MODEL_ID);
    assert!(plain.icon.is_none());
}

#[test]
fn rgba_icon_needs_the_pixels_it_claims() {
    assert!(NotificationIcon::from_rgba(2, 2, vec![0; 15]).is_none());
    assert!(NotificationIcon::from_rgba(0, 0, Vec::new()).is_none());
    let icon = NotificationIcon::from_rgba(1, 1, vec![1, 2, 3, 4]).expect("one pixel");
    let decoded = image::load_from_memory(icon.png()).expect("a png");
    assert_eq!(decoded.into_rgba8().get_pixel(0, 0), &Rgba([1, 2, 3, 4]));
}

#[test]
fn icon_files_are_written_once_per_image() {
    let dir = tempfile::tempdir().expect("temp dir");
    let files = IconFiles::new(dir.path().join("icons"));
    let red = NotificationIcon::from_png(avatar_png(4));
    let first = files.path_for(&red).expect("written");
    assert!(first.is_absolute());
    assert_eq!(first.extension().and_then(|e| e.to_str()), Some("png"));
    assert_eq!(std::fs::read(&first).expect("read"), red.png());
    assert_eq!(files.path_for(&red).expect("again"), first);

    let other = NotificationIcon::from_png(avatar_png(5));
    assert_ne!(files.path_for(&other).expect("other"), first);
}

#[test]
fn icon_files_are_bounded() {
    let dir = tempfile::tempdir().expect("temp dir");
    let files = IconFiles::new(dir.path().to_path_buf());
    for size in 1..=(IconFiles::MAX_FILES as u32 + 10) {
        files
            .path_for(&NotificationIcon::from_png(avatar_png(size)))
            .expect("written");
    }
    let count = std::fs::read_dir(dir.path()).expect("list").count();
    assert!(count <= IconFiles::MAX_FILES, "{count} files");
}

/// A notifier that only knows the old call still shows notifications with an icon, without
/// it.
#[test]
fn notify_with_icon_falls_back_to_notify() {
    struct Plain(Mutex<Vec<String>>);
    impl Notifier for Plain {
        fn notify(&self, notification: &Notification) -> flaxative_platform::notify::Result<()> {
            self.0
                .lock()
                .expect("lock")
                .push(notification.title.clone());
            Ok(())
        }
    }
    let plain = Plain(Mutex::new(Vec::new()));
    let icon = NotificationIcon::from_png(avatar_png(2));
    plain
        .notify_with_icon(&notification(), Some(&icon))
        .expect("shown");
    assert_eq!(*plain.0.lock().expect("lock"), ["ada in #general"]);
}

#[test]
fn toast_click_round_trip() {
    if std::env::var_os("FLUXER_DESKTOP_TESTS").is_none_or(|value| value != "1") {
        eprintln!("skipped: set FLUXER_DESKTOP_TESTS=1 to show a real notification");
        return;
    }
    if flaxative_platform::desktop_notifications_disabled() {
        eprintln!("skipped: FLUXER_NO_DESKTOP_NOTIFICATIONS turns notifications off");
        return;
    }
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let on_click: OnClick = Arc::new(move |clicked: &flaxative_platform::notify::Clicked| {
        let clicked = &clicked.notification;
        if let Ok(tx) = tx.lock() {
            let _ = tx.send((clicked.channel_id, clicked.message_id));
        }
    });
    let notifier = system_notifier(on_click);
    let icon = NotificationIcon::from_png(avatar_png(128));
    let mut shown = notification();
    shown.body = "Click this notification within 60 seconds".to_owned();
    notifier
        .notify_with_icon(&shown, Some(&icon))
        .expect("the notification service took it");
    eprintln!("click the notification (a blue square icon) within 60 s");
    let clicked = rx
        .recv_timeout(Duration::from_secs(60))
        .expect("the click came back");
    assert_eq!(clicked, (shown.channel_id, shown.message_id));
}

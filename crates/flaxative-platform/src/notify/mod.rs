//! Desktop notifications: showing a [`Notification`] the store asked for
//! (`Effect::Notify`) through the operating system, with the author's avatar as its icon.
//!
//! [`system_notifier`] returns the [`Notifier`] of the OS this was built for: the
//! freedesktop notification service on Linux and the BSDs (`linux`, through `notify-rust`),
//! WinRT toasts on Windows (`windows`, through `tauri-winrt-notification`). Elsewhere it is a
//! notifier that refuses with [`NotifyError::Unsupported`].
//!
//! Notifications carry the client's identity, so the desktop files them under Flaxative
//! (spec §3.11, §17 Q6): on Linux the `desktop-entry` hint [`APP_ID`](crate::APP_ID) (the
//! basename of `flaxative.desktop`), with `category: im`, `urgency: normal` and the
//! `default` action, as the original sends them; on Windows the toast is raised under
//! [`WINDOWS_APP_USER_MODEL_ID`](crate::WINDOWS_APP_USER_MODEL_ID). [`freedesktop_notification`]
//! and [`windows_toast`] build what is shown without showing it, for tests.
//!
//! [`Notifier::notify_with_icon`] takes the icon as a [`NotificationIcon`] (PNG bytes): Linux
//! sends its pixels as the `image-data` hint, Windows needs a file, which [`IconFiles`] writes.
//!
//! [`Notifier::notify`] blocks (a D-Bus call, a WinRT call): call it from a blocking
//! thread. A failure is never fatal; the runtime logs it and goes on.
//!
//! Clicking a notification calls the [`OnClick`] handed to [`system_notifier`] with a
//! [`Clicked`]: the notification that was clicked, whose `channel_id` and `message_id` say
//! where to go, and the activation token the notification server sent with the click (Linux,
//! the `ActivationToken` signal; Desktop shell 30), with which the runtime raises the window on
//! Wayland ([`activation::activate`](crate::activation::activate)); it turns the click into
//! `UserAction::NotificationClicked`.
//!
//! [`sound_allowed`] says whether the desktop lets a notification sound play now (do not
//! disturb, GNOME's banners off; spec §9, `D/NotificationState.ts`): the runtime asks it
//! before a sound plays and reports it as `ShellEvent::SoundAllowed`.

#[cfg(all(unix, not(target_os = "macos")))]
mod linux;
#[cfg(all(unix, not(target_os = "macos")))]
mod state_linux;
mod state_windows;
mod windows;

use std::fmt;
use std::io::{self, Cursor};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;

use image::{ImageFormat, RgbaImage};
use sha2::{Digest, Sha256};

pub use flaxative_core::Notification;
use flaxative_core::shell::ActivationToken;

#[cfg(all(unix, not(target_os = "macos")))]
pub use linux::freedesktop_notification;
pub use state_windows::UserNotificationState;
pub use windows::{WindowsToast, windows_toast};

/// Whether the desktop lets a notification sound play now; true when it cannot be known.
///
/// Linux and the BSDs: not while the notification server is inhibited (do not disturb) or
/// GNOME's banners are off (`state_linux`). Windows: not while away, presenting or in quiet
/// hours, as `SHQueryUserNotificationState` says ([`UserNotificationState`], Desktop shell 24).
/// Elsewhere, true. Blocks on D-Bus round trips of at most a
/// second each: call it from a blocking thread, and cache the answer (the original keeps it
/// for 1 s, `POLICY_CACHE_TTL_MS`).
#[must_use]
pub fn sound_allowed() -> bool {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        state_linux::sound_allowed(None)
    }
    #[cfg(windows)]
    {
        state_windows::sound_allowed()
    }
    #[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
    {
        true
    }
}

/// [`sound_allowed`] asked of the bus at `address` (a D-Bus address) instead of the
/// session's: for tests.
#[cfg(all(unix, not(target_os = "macos")))]
#[must_use]
pub fn sound_allowed_on_bus(address: &str) -> bool {
    state_linux::sound_allowed(Some(address))
}

/// The name notifications are shown under.
pub use crate::APP_DISPLAY_NAME;

/// How many shown notifications are watched for a click at once. One thread waits per
/// notification until it is clicked or closed; past this many, further notifications are
/// still shown but a click on them does nothing.
pub const MAX_WATCHED: usize = 32;

/// A notification could not be shown.
#[derive(Debug, thiserror::Error)]
pub enum NotifyError {
    /// The notification service is not there (no session bus, no notification daemon) or
    /// refused the notification.
    #[error("the notification service refused: {0}")]
    Backend(String),
    /// This build has no notification backend for the operating system.
    #[error("desktop notifications are not supported on this system")]
    Unsupported,
}

/// What the functions of this module return.
pub type Result<T> = std::result::Result<T, NotifyError>;

/// Shows desktop notifications.
pub trait Notifier: Send + Sync {
    /// Shows `notification`. Blocks until the system has taken it.
    ///
    /// # Errors
    ///
    /// The system has no notification service or it refused; see [`NotifyError`].
    fn notify(&self, notification: &Notification) -> Result<()>;

    /// Shows `notification` with `icon` (the author's avatar, #54). An icon the system
    /// cannot use is left out; the notification is still shown. Notifiers without icons
    /// (test fakes) show it through [`notify`](Self::notify).
    ///
    /// # Errors
    ///
    /// As [`notify`](Self::notify).
    fn notify_with_icon(
        &self,
        notification: &Notification,
        icon: Option<&NotificationIcon>,
    ) -> Result<()> {
        let _ = icon;
        self.notify(notification)
    }
}

/// A notification's icon: a PNG, as the media proxy sends an avatar at
/// `?size=128&format=png`. Cheap to clone.
#[derive(Clone, PartialEq, Eq)]
pub struct NotificationIcon {
    png: Arc<[u8]>,
}

impl NotificationIcon {
    /// Largest edge sent to the notification service; a bigger icon is scaled down.
    pub const MAX_EDGE: u32 = 256;

    /// An icon from PNG bytes. They are not checked here: an icon that does not decode is
    /// left out of the notification.
    #[must_use]
    pub fn from_png(png: impl Into<Arc<[u8]>>) -> Self {
        Self { png: png.into() }
    }

    /// An icon from `width` x `height` RGBA pixels (as the image cache decodes them),
    /// encoded as PNG. `None` when the pixels do not fill the size exactly, or it is empty.
    #[must_use]
    pub fn from_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Option<Self> {
        let expected = u64::from(width) * u64::from(height) * 4;
        if width == 0 || height == 0 || u64::try_from(rgba.len()).ok()? != expected {
            return None;
        }
        let image = RgbaImage::from_raw(width, height, rgba)?;
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, ImageFormat::Png).ok()?;
        Some(Self::from_png(png.into_inner()))
    }

    /// The PNG bytes.
    #[must_use]
    pub fn png(&self) -> &[u8] {
        &self.png
    }

    /// The pixels, at most [`MAX_EDGE`](Self::MAX_EDGE) on each side; `None` when the bytes
    /// are not a PNG of a sane size.
    #[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
    pub(crate) fn pixels(&self) -> Option<RgbaImage> {
        let mut reader = image::ImageReader::with_format(Cursor::new(&*self.png), ImageFormat::Png);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(4096);
        limits.max_image_height = Some(4096);
        limits.max_alloc = Some(64 * 1024 * 1024);
        reader.limits(limits);
        let image = reader.decode().ok()?.into_rgba8();
        if image.width().max(image.height()) <= Self::MAX_EDGE {
            return Some(image);
        }
        let scale = f64::from(Self::MAX_EDGE) / f64::from(image.width().max(image.height()));
        // Both edges shrink, so the products fit in u32.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let (width, height) = (
            ((f64::from(image.width()) * scale).round() as u32).max(1),
            ((f64::from(image.height()) * scale).round() as u32).max(1),
        );
        Some(image::imageops::thumbnail(&image, width, height))
    }
}

impl fmt::Debug for NotificationIcon {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NotificationIcon")
            .field("png_bytes", &self.png.len())
            .finish()
    }
}

/// Icons as files, for a notification system that takes a path (Windows toasts): each
/// icon is written once, as `<sha256 of its bytes>.png`, and at most
/// [`MAX_FILES`](Self::MAX_FILES) are kept (the ones used longest ago go first).
#[derive(Clone, Debug)]
pub struct IconFiles {
    dir: PathBuf,
}

impl IconFiles {
    /// How many icon files are kept.
    pub const MAX_FILES: usize = 64;

    /// Icons under `dir`, created when the first icon is written.
    #[must_use]
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// Icons under the system's temporary directory (`flaxative-notification-icons`).
    #[must_use]
    pub fn in_temp_dir() -> Self {
        Self::new(std::env::temp_dir().join(format!("{}-notification-icons", crate::APP_NAME)))
    }

    /// The absolute path of `icon`'s file, written if it is not there yet.
    ///
    /// # Errors
    ///
    /// The folder or the file could not be written.
    pub fn path_for(&self, icon: &NotificationIcon) -> io::Result<PathBuf> {
        std::fs::create_dir_all(&self.dir)?;
        let dir = std::path::absolute(&self.dir)?;
        let digest = Sha256::digest(icon.png());
        let name: String = digest[..16]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let path = dir.join(format!("{name}.png"));
        if path.is_file() {
            // Used again: the last to be pruned.
            if let Ok(file) = std::fs::File::options().write(true).open(&path) {
                let _ = file.set_modified(SystemTime::now());
            }
            return Ok(path);
        }
        let partial = dir.join(format!(".{name}.png.part"));
        std::fs::write(&partial, icon.png())?;
        std::fs::rename(&partial, &path)?;
        self.prune(&dir, &path);
        Ok(path)
    }

    /// Removes the icons used longest ago beyond [`MAX_FILES`](Self::MAX_FILES), never
    /// `keep`.
    fn prune(&self, dir: &Path, keep: &Path) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut icons: Vec<(SystemTime, PathBuf)> = entries
            .filter_map(std::result::Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "png") && path != keep)
            .map(|path| {
                let used = std::fs::metadata(&path)
                    .and_then(|meta| meta.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                (used, path)
            })
            .collect();
        // `keep` is one of the files kept.
        let excess = (icons.len() + 1).saturating_sub(Self::MAX_FILES);
        icons.sort();
        for (_, path) in icons.into_iter().take(excess) {
            if let Err(error) = std::fs::remove_file(&path) {
                tracing::debug!(%error, "cannot remove an old notification icon");
            }
        }
    }
}

/// A click on a shown notification.
#[derive(Clone, Debug)]
pub struct Clicked {
    /// The notification clicked: its `channel_id` and `message_id` say where to go.
    pub notification: Notification,
    /// The token the notification server sent with the click (the `ActivationToken` signal
    /// of the notification specification 1.2, Plasma's among others), to raise the window on
    /// Wayland. `None` from servers that send none, and on Windows. Never logged: its
    /// `Debug` prints `…`.
    pub activation_token: Option<ActivationToken>,
}

/// Called with each [`Clicked`], on a thread that belongs to this module or the system.
pub type OnClick = Arc<dyn Fn(&Clicked) + Send + Sync>;

/// How a watched notification ended.
#[cfg_attr(not(any(all(unix, not(target_os = "macos")), test)), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    /// The user clicked it (its default action), with the server's activation token if any.
    Clicked(Option<ActivationToken>),
    /// It was closed or answered otherwise, or the server could no longer be heard.
    Dismissed,
}

/// The environment variable that turns desktop notifications off for the whole process
/// (#874): set to anything but `0` or nothing, [`system_notifier`] returns a
/// [`SilentNotifier`] and never reaches the system's notification service. `cargo xtask ci`
/// sets it for every step it runs, so no test or gate run shows a notification on the
/// desktop it runs on.
pub const NO_DESKTOP_NOTIFICATIONS_ENV: &str = "FLUXER_NO_DESKTOP_NOTIFICATIONS";

/// Whether [`NO_DESKTOP_NOTIFICATIONS_ENV`] turns desktop notifications off.
#[must_use]
pub fn desktop_notifications_disabled() -> bool {
    std::env::var_os(NO_DESKTOP_NOTIFICATIONS_ENV)
        .is_some_and(|value| !value.is_empty() && value != "0")
}

/// How many notifiers of the system's notification service [`system_notifier`] has made in
/// this process. For tests, which check that none was made.
static SYSTEM_BACKENDS: AtomicUsize = AtomicUsize::new(0);

/// How many notifiers of the system's notification service [`system_notifier`] has made in
/// this process ([`SilentNotifier`]s are not counted). For tests.
#[doc(hidden)]
#[must_use]
pub fn system_backends_made() -> usize {
    SYSTEM_BACKENDS.load(Ordering::SeqCst)
}

/// How many times [`system_notifier`] has been called in this process.
static SYSTEM_NOTIFIER_CALLS: AtomicUsize = AtomicUsize::new(0);

/// How many times [`system_notifier`] has been called in this process, whatever it returned.
/// For tests, which check that a runtime does not ask for the system's notifier by default.
#[doc(hidden)]
#[must_use]
pub fn system_notifier_calls() -> usize {
    SYSTEM_NOTIFIER_CALLS.load(Ordering::SeqCst)
}

/// A notifier that shows nothing and always succeeds: what tests and headless runs get
/// unless they bring a notifier of their own (#874).
#[derive(Clone, Copy, Debug, Default)]
pub struct SilentNotifier;

impl SilentNotifier {
    /// A factory for `Runtime::with_notifier` and the like: ignores the click handler,
    /// since nothing is ever shown to be clicked.
    #[must_use]
    pub fn factory(on_click: OnClick) -> Box<dyn Notifier> {
        drop(on_click);
        Box::new(Self)
    }
}

impl Notifier for SilentNotifier {
    fn notify(&self, _notification: &Notification) -> Result<()> {
        tracing::debug!("desktop notifications are off; a notification was not shown");
        Ok(())
    }
}

/// The notifier of this operating system, or a [`SilentNotifier`] when
/// [`NO_DESKTOP_NOTIFICATIONS_ENV`] is set.
#[must_use]
pub fn system_notifier(on_click: OnClick) -> Box<dyn Notifier> {
    SYSTEM_NOTIFIER_CALLS.fetch_add(1, Ordering::SeqCst);
    if desktop_notifications_disabled() {
        tracing::info!("{NO_DESKTOP_NOTIFICATIONS_ENV} is set: desktop notifications are off");
        return SilentNotifier::factory(on_click);
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        SYSTEM_BACKENDS.fetch_add(1, Ordering::SeqCst);
        Box::new(linux::LinuxNotifier::new(on_click))
    }
    #[cfg(windows)]
    {
        SYSTEM_BACKENDS.fetch_add(1, Ordering::SeqCst);
        Box::new(windows::WindowsNotifier::new(on_click))
    }
    #[cfg(not(any(all(unix, not(target_os = "macos")), windows)))]
    {
        drop(on_click);
        Box::new(Unsupported)
    }
}

/// The notifier of a system without a backend.
#[cfg(not(any(all(unix, not(target_os = "macos")), windows)))]
struct Unsupported;

#[cfg(not(any(all(unix, not(target_os = "macos")), windows)))]
impl Notifier for Unsupported {
    fn notify(&self, _notification: &Notification) -> Result<()> {
        Err(NotifyError::Unsupported)
    }
}

/// Waits for clicks on shown notifications, one thread each, at most [`MAX_WATCHED`].
#[cfg_attr(not(any(all(unix, not(target_os = "macos")), test)), allow(dead_code))]
pub(crate) struct Clicks {
    on_click: OnClick,
    watched: Arc<AtomicUsize>,
}

#[cfg_attr(not(any(all(unix, not(target_os = "macos")), test)), allow(dead_code))]
impl Clicks {
    pub(crate) fn new(on_click: OnClick) -> Self {
        Self {
            on_click,
            watched: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Runs `wait` on a new thread; it blocks until the notification is answered or closed
    /// and returns how. A click calls the handler with `notification` and the click's token.
    /// Returns whether the notification is being watched.
    pub(crate) fn watch<W>(&self, notification: &Notification, wait: W) -> bool
    where
        W: FnOnce() -> Answer + Send + 'static,
    {
        let claimed = self
            .watched
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |watched| {
                (watched < MAX_WATCHED).then_some(watched + 1)
            })
            .is_ok();
        if !claimed {
            tracing::debug!("too many open notifications; a click on this one is not followed");
            return false;
        }
        let slot = Slot(Arc::clone(&self.watched));
        let on_click = Arc::clone(&self.on_click);
        let notification = notification.clone();
        let spawned = std::thread::Builder::new()
            .name("fluxer-notify-click".to_owned())
            .spawn(move || {
                // Freed when the thread ends, however it ends.
                let _slot = slot;
                if let Answer::Clicked(activation_token) = wait() {
                    on_click(&Clicked {
                        notification,
                        activation_token,
                    });
                }
            });
        if let Err(error) = &spawned {
            tracing::debug!(%error, "cannot watch a notification for clicks");
        }
        spawned.is_ok()
    }
}

/// One of the [`MAX_WATCHED`] places; given back on drop.
#[cfg_attr(not(any(all(unix, not(target_os = "macos")), test)), allow(dead_code))]
struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use fluxer_proto::Snowflake;

    use super::*;

    const WAIT: Duration = Duration::from_secs(10);

    fn notification(channel: u64) -> Notification {
        Notification {
            title: "ada in #general".to_owned(),
            body: "ping".to_owned(),
            channel_id: Snowflake(channel),
            message_id: Snowflake(2),
            scope: None,
            icon: None,
        }
    }

    /// A click handler that reports the channel of each clicked notification.
    fn clicks() -> (Clicks, mpsc::Receiver<Snowflake>) {
        let (tx, rx) = mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        let on_click: OnClick = Arc::new(move |clicked: &Clicked| {
            if let Ok(tx) = tx.lock() {
                let _ = tx.send(clicked.notification.channel_id);
            }
        });
        (Clicks::new(on_click), rx)
    }

    fn wait_until_idle(clicks: &Clicks) {
        let deadline = std::time::Instant::now() + WAIT;
        while clicks.watched.load(Ordering::Acquire) != 0 {
            assert!(std::time::Instant::now() < deadline, "watchers never ended");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_click_calls_the_handler_with_the_notification() {
        let (clicks, clicked) = clicks();
        assert!(clicks.watch(&notification(7), || Answer::Clicked(None)));
        assert_eq!(clicked.recv_timeout(WAIT), Ok(Snowflake(7)));
    }

    #[test]
    fn a_closed_notification_calls_nothing() {
        let (clicks, clicked) = clicks();
        assert!(clicks.watch(&notification(7), || Answer::Dismissed));
        wait_until_idle(&clicks);
        assert!(clicked.try_recv().is_err());
    }

    #[test]
    fn at_most_max_watched_notifications_are_watched() {
        let (clicks, clicked) = clicks();
        // Notifications that stay open until `release` is dropped.
        let (release, open) = mpsc::channel::<()>();
        let open = Arc::new(std::sync::Mutex::new(open));
        for _ in 0..MAX_WATCHED {
            let open = Arc::clone(&open);
            assert!(clicks.watch(&notification(1), move || {
                let _ = open.lock().map(|open| open.recv());
                Answer::Dismissed
            }));
        }
        assert!(!clicks.watch(&notification(2), || Answer::Clicked(None)));

        drop(release);
        wait_until_idle(&clicks);
        assert!(clicked.try_recv().is_err());
        // The places are free again.
        assert!(clicks.watch(&notification(3), || Answer::Clicked(None)));
        assert_eq!(clicked.recv_timeout(WAIT), Ok(Snowflake(3)));
    }

    #[test]
    fn a_click_carries_the_servers_activation_token() {
        let (tx, rx) = mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        let on_click: OnClick = Arc::new(move |clicked: &Clicked| {
            if let Ok(tx) = tx.lock() {
                let _ = tx.send(clicked.activation_token.clone());
            }
        });
        let clicks = Clicks::new(on_click);
        let token = ActivationToken::new("kwin-1");
        let answer = Answer::Clicked(Some(token.clone()));
        assert!(clicks.watch(&notification(7), move || answer));
        assert_eq!(rx.recv_timeout(WAIT), Ok(Some(token)));
    }

    #[test]
    fn errors_say_what_happened() {
        assert_eq!(
            NotifyError::Backend("no session bus".to_owned()).to_string(),
            "the notification service refused: no session bus"
        );
        assert_eq!(
            NotifyError::Unsupported.to_string(),
            "desktop notifications are not supported on this system"
        );
    }
}

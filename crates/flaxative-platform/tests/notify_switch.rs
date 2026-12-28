//! The process-wide off switch for desktop notifications (#874): with
//! `FLUXER_NO_DESKTOP_NOTIFICATIONS` set, `system_notifier` never makes a notifier of the
//! system's notification service, so tests and gate runs show nothing on the desktop.
//!
//! The variable is read from the process environment, so each case runs in a child process
//! (this test binary again, running only [`child_side`]) with the environment it needs. On
//! Linux the child's session bus is an address where nothing listens: even if the switch did
//! not work, nothing would reach the desktop.

use std::process::Command;
use std::sync::Arc;

use flaxative_platform::notify::{Notification, system_backends_made};
use flaxative_platform::{
    NO_DESKTOP_NOTIFICATIONS_ENV, OnClick, desktop_notifications_disabled, system_notifier,
};
use fluxer_proto::Snowflake;

/// Set in the child process to what it expects: `silent` or `system`.
const CHILD: &str = "FLUXER_NOTIFY_SWITCH_CHILD";

/// Runs [`child_side`] in a child process with the switch set to `switch` (unset for
/// `None`); returns whether it passed, and its output.
fn run_child(switch: Option<&str>, expect: &str) -> (bool, String) {
    let mut command = Command::new(std::env::current_exe().expect("this test binary"));
    command
        .args(["child_side", "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, expect)
        // A bus where nothing listens: a notifier of the real service fails, never shows.
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/nonexistent/fluxer-notify-switch",
        );
    match switch {
        Some(value) => command.env(NO_DESKTOP_NOTIFICATIONS_ENV, value),
        None => command.env_remove(NO_DESKTOP_NOTIFICATIONS_ENV),
    };
    let output = command.output().expect("run the child side");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), text)
}

#[test]
fn the_switch_keeps_the_system_notifier_from_being_made() {
    for value in ["1", "yes"] {
        let (passed, output) = run_child(Some(value), "silent");
        assert!(passed, "with the switch set to {value:?}:\n{output}");
    }
}

/// The check above is not vacuous: without the switch (or with `0`), the system's notifier
/// is made. Not on Windows, where it would show a real toast.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn without_the_switch_the_system_notifier_is_made() {
    for switch in [None, Some("0"), Some("")] {
        let (passed, output) = run_child(switch, "system");
        assert!(passed, "with the switch {switch:?}:\n{output}");
    }
}

/// The child side, in the child process [`run_child`] starts. Does nothing in a plain test
/// run.
#[test]
fn child_side() {
    let Some(expect) = std::env::var_os(CHILD) else {
        return;
    };
    let on_click: OnClick = Arc::new(|_: &flaxative_platform::notify::Clicked| {});
    let notifier = system_notifier(on_click);
    if expect == "silent" {
        assert!(desktop_notifications_disabled());
        // Checked before anything is shown: a regression fails here, not on the desktop.
        assert_eq!(
            system_backends_made(),
            0,
            "the system's notifier was made while {NO_DESKTOP_NOTIFICATIONS_ENV} is set"
        );
        let notification = Notification {
            title: "ada in #general".to_owned(),
            body: "never shown".to_owned(),
            channel_id: Snowflake(1),
            message_id: Snowflake(2),
            scope: None,
            icon: None,
        };
        notifier
            .notify(&notification)
            .expect("the silent notifier always succeeds");
    } else {
        assert!(!desktop_notifications_disabled());
        assert_eq!(system_backends_made(), 1);
    }
}

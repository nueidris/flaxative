//! Manual check of the desktop notifier: shows one notification the way the client does
//! for a mention and reports a click on it.
//!
//! ```text
//! cargo run -p flaxative-platform --example notify
//! ```

use std::sync::{Arc, mpsc};
use std::time::Duration;

use flaxative_core::Notification;
use flaxative_platform::notify::Clicked;
use flaxative_platform::{OnClick, system_notifier};
use fluxer_proto::Snowflake;

/// How long the example waits for a click before it ends.
const WAIT: Duration = Duration::from_secs(20);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (clicked_tx, clicked_rx) = mpsc::channel();
    let clicked_tx = std::sync::Mutex::new(clicked_tx);
    let on_click: OnClick = Arc::new(move |clicked: &Clicked| {
        if let Ok(tx) = clicked_tx.lock() {
            let _ = tx.send(clicked.notification.channel_id);
        }
    });
    let notifier = system_notifier(on_click);
    notifier.notify(&Notification {
        title: "ada in #general".to_owned(),
        // Must arrive as typed: the body is text, not markup.
        body: "@Charlie look: 1 < 2 && <b>not bold</b>".to_owned(),
        channel_id: Snowflake(1_554_245_923_565_993_984),
        message_id: Snowflake(1_554_260_000_000_000_000),
        scope: None,
        icon: None,
    })?;
    println!(
        "shown; click it within {} s to test the click",
        WAIT.as_secs()
    );
    match clicked_rx.recv_timeout(WAIT) {
        Ok(channel_id) => println!("clicked: would select channel {channel_id}"),
        Err(_) => println!("not clicked"),
    }
    Ok(())
}

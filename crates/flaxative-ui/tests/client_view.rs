//! The UI receives the client (multi-instance plan Task 19): the shell draws the account the
//! client shows, sends what happens on screen for that account on the client's one event
//! queue, and keeps each account's view-local state apart.

use std::sync::Arc;

use flaxative_core::{
    AccountKey, App, ClientAction, ClientEvent, ClientSnapshot, CoreEvent, UserAction,
};
use flaxative_ui::app::{TestDaemon, window_title};
use flaxative_ui::files::{FileError, SoundFileReader};
use flaxative_ui::shell::WindowSystem;
use flaxative_ui::testing::{diff, render};
use flaxative_ui::{Local, Services, UiMessage, WindowEvent, view, view_client};
use flaxative_video::FrameBus;
use fluxer_proto::Message;
use iced::futures::future::BoxFuture;
use iced::{Event, Point, Rectangle, mouse};
use tokio::sync::{mpsc, watch};

mod common;
mod headless;

use common::{
    GENERAL, app_with_history, client_with, dispatch, message, second_world_app,
    second_world_app_with,
};
use headless::Harness;

const GUILD_CREATE: &str = include_str!("../../../fixtures/gateway/guild_create.json");
const MEMBER_LIST: &str = include_str!("../../../fixtures/gateway/guild_member_list_update.json");
const MESSAGE_CREATE: &str = include_str!("../../../fixtures/gateway/message_create.json");
const PRESENCE_UPDATE: &str = include_str!("../../../fixtures/gateway/presence_update.json");

/// Where the message list is in the headless window: right of the rail and the sidebar,
/// under the header.
const IN_THE_LIST: Point = Point::new(600.0, 250.0);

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

fn key(n: u32) -> AccountKey {
    AccountKey::from_stored(n).expect("a key")
}

/// A shell booted on `client`, with what it sends.
struct Booted {
    daemon: TestDaemon,
    sent: mpsc::Receiver<ClientEvent>,
    _snapshots: watch::Sender<Arc<ClientSnapshot>>,
}

impl Booted {
    fn new(client: ClientSnapshot) -> Self {
        let (snapshots_tx, snapshots) = watch::channel(Arc::new(client));
        let (events, sent) = mpsc::channel(256);
        let services = Services::new(Arc::new(NoFiles), FrameBus::new());
        let daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::X11);
        let mut booted = Self {
            daemon,
            sent,
            _snapshots: snapshots_tx,
        };
        // What booting sent (the system's reduced-motion answer) is not what the tests are
        // about.
        let _ = booted.drain();
        booted
    }

    fn show(&mut self, client: ClientSnapshot) {
        self.daemon.update(UiMessage::Snapshot(Arc::new(client)));
    }

    /// The events sent since the last call, but the member list's row window, which the
    /// shell tells each account shown on its own (member list ranges, #195).
    fn drain(&mut self) -> Vec<ClientEvent> {
        let mut sent = Vec::new();
        while let Ok(event) = self.sent.try_recv() {
            if !matches!(
                event,
                ClientEvent::Account(
                    _,
                    flaxative_core::CoreEvent::User(
                        flaxative_core::UserAction::MemberListViewport { .. }
                    )
                )
            ) {
                sent.push(event);
            }
        }
        sent
    }
}

/// When message `n` (from 1) of a long history was sent, ten minutes after the one before
/// from 03:00 UTC on, `minute` minutes later (so that no two messages of a world share a
/// time, and no message of one world has the time of one of the other's), and its time as
/// a message row shows it.
fn sent_at(n: u64, minute: u64) -> (String, String) {
    let hour = 3 + (n - 1) / 6;
    let minute = (n - 1) % 6 * 10 + minute;
    let shown = match hour {
        12 => 12,
        hour if hour > 12 => hour - 12,
        hour => hour,
    };
    let half = if hour >= 12 { "PM" } else { "AM" };
    (
        format!("2026-11-11T{hour:02}:{minute:02}:00Z"),
        format!("{shown}:{minute:02} {half}"),
    )
}

/// The first world's store with #general open on `count` messages (each with a time of its
/// own, [`sent_at`]): far more than the list shows at once.
fn first_world_app(count: u64) -> App {
    let history: Vec<Message> = (1..=count)
        .map(|n| {
            message(
                1_554_249_000_000_000_000 + n,
                common::ADA,
                &sent_at(n, 0).0,
                &format!("first world line {n}"),
            )
        })
        .collect();
    app_with_history(history)
}

/// The second world's store with #lobby (the id of the first world's #general) holding
/// `count` more messages ([`sent_at`], five minutes off the first world's).
fn second_world_app_of(count: u64) -> App {
    let more: Vec<Message> = (1..=count)
        .map(|n| {
            message(
                1_554_310_000_000_000_000 + n,
                1_554_290_000_000_000_002,
                &sent_at(n, 5).0,
                &format!("second world line {n}"),
            )
        })
        .collect();
    second_world_app_with(more)
}

/// The store `fixtures/scenarios/basic.toml` leaves (the screenshot suite's basic scenario):
/// logged in, #general open with its history, the live message, the member list and the
/// presence change.
fn basic_scenario() -> App {
    let mut app = first_world_app(8);
    for frame in [GUILD_CREATE, MEMBER_LIST, MESSAGE_CREATE, PRESENCE_UPDATE] {
        app.apply(CoreEvent::Gateway(dispatch(frame)));
    }
    app
}

/// The view-local state the shell would hold for `app`, with the clock stopped.
fn local_for(app: &App) -> Local {
    // What the view measures while it is built needs the bundled fonts (#1511).
    flaxative_ui::testing::load_fonts();
    let mut local = Local::default();
    local.login.sync(app);
    local.account.messages.now_unix = 1_794_405_900;
    local.account.messages.sync(app);
    local.account.threads.sync(app, &local.account.messages);
    local
}

/// With one account, the client is drawn exactly as the store on its own.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn view_client_with_one_account_equals_view() {
    let app = basic_scenario();
    let local = local_for(&app);
    let alone = render(view(&app, &local), (1280, 720));
    let client = client_with(vec![app.clone()], 0);
    let drawn = render(view_client(&client, &local), (1280, 720));
    let difference = diff(&alone, &drawn).expect("the same size");
    assert!(
        difference.within(0.0),
        "the client with one account is drawn as the store: {}% of the pixels differ",
        difference.percent()
    );
}

/// What the user does on screen is for the account shown, whichever that is, and goes on
/// the client's queue as `ClientEvent::Account`.
#[test]
fn view_event_goes_to_the_shown_account() {
    let first = first_world_app(3);
    let second = second_world_app();
    let mut booted = Booted::new(client_with(vec![first.clone(), second.clone()], 1));
    assert_eq!(booted.daemon.shown(), key(2));

    booted
        .daemon
        .update(UiMessage::Core(CoreEvent::User(UserAction::SelectChannel(
            GENERAL,
        ))));
    booted
        .daemon
        .update(UiMessage::Window(WindowEvent::Unfocused));
    let sent = booted.drain();
    assert!(
        matches!(
            sent.as_slice(),
            [
                ClientEvent::Account(to_select, CoreEvent::User(UserAction::SelectChannel(_))),
                ClientEvent::Account(to_unfocus, CoreEvent::User(UserAction::WindowFocus(false))),
            ] if *to_select == key(2) && *to_unfocus == key(2)
        ),
        "both for the second account, shown: {sent:?}"
    );

    booted.show(client_with(vec![first, second], 0));
    assert_eq!(booted.daemon.shown(), key(1));
    booted
        .daemon
        .update(UiMessage::Core(CoreEvent::User(UserAction::SelectChannel(
            GENERAL,
        ))));
    let sent = booted.drain();
    assert!(
        matches!(
            sent.as_slice(),
            [ClientEvent::Account(to, CoreEvent::User(UserAction::SelectChannel(_)))]
                if *to == key(1)
        ),
        "for the first account once it is shown: {sent:?}"
    );
}

/// Review of plan Task 12: what is done to the accounts and what is done on screen go on
/// one queue, in the order the user did them. A "Switch to" followed by typing is reduced in
/// that order, and what was typed is for the account that was on screen when it was typed
/// (the new front account's snapshot has not come yet).
#[test]
fn account_actions_and_view_events_keep_their_order() {
    let mut booted = Booted::new(client_with(vec![first_world_app(3), second_world_app()], 0));
    booted
        .daemon
        .update(UiMessage::Client(ClientAction::BringToFront(key(2))));
    booted
        .daemon
        .update(UiMessage::Core(CoreEvent::User(UserAction::SelectChannel(
            GENERAL,
        ))));
    booted.daemon.update(UiMessage::Client(ClientAction::Move {
        key: key(2),
        up: true,
    }));
    let sent = booted.drain();
    assert!(
        matches!(
            sent.as_slice(),
            [
                ClientEvent::Client(ClientAction::BringToFront(to_front)),
                ClientEvent::Account(typed_for, CoreEvent::User(UserAction::SelectChannel(_))),
                ClientEvent::Client(ClientAction::Move { up: true, .. }),
            ] if *to_front == key(2) && *typed_for == key(1)
        ),
        "in the order sent, on one queue: {sent:?}"
    );
}

/// The message rows of the frame inside the list, by the time they show (one of `times`),
/// each with where it is.
fn rows_in_view(placed: &[(String, Rectangle)], times: &[String]) -> Vec<(String, f32)> {
    placed
        .iter()
        .filter(|(text, bounds)| {
            times.contains(text) && bounds.y > 40.0 && bounds.y < headless::SIZE.height - 90.0
        })
        .map(|(text, bounds)| (text.clone(), bounds.y))
        .collect()
}

/// Review focus 1: two accounts with a channel of the same id. Scrolling one account's
/// channel up leaves the other's at its end, and the first comes back where it was.
#[test]
fn parked_scroll_is_per_account_with_colliding_channel_ids() {
    let first = first_world_app(60);
    let second = second_world_app_of(60);
    let first_times: Vec<String> = (1..=60).map(|n| sent_at(n, 0).1).collect();
    let second_times: Vec<String> = (1..=60).map(|n| sent_at(n, 5).1).collect();
    let (first_newest, second_newest) = (sent_at(60, 0).1, sent_at(60, 5).1);
    let mut harness = Harness::new();
    let mut booted = Booted::new(client_with(vec![first.clone(), second.clone()], 0));

    // The first account's #general, at its end, then scrolled well up.
    let mut frame = harness.frame(booted.daemon.view());
    let at_end = rows_in_view(&harness.placed(&mut frame), &first_times);
    assert!(
        at_end.iter().any(|(text, _)| *text == first_newest),
        "the list starts at its end: {at_end:?}"
    );
    for _ in 0..6 {
        let _ = harness.event(
            &mut frame,
            IN_THE_LIST,
            &Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Pixels { x: 0.0, y: 180.0 },
            }),
        );
        frame = harness.frame_after(booted.daemon.view(), frame.into_tree());
    }
    let scrolled = rows_in_view(&harness.placed(&mut frame), &first_times);
    assert!(
        !scrolled.is_empty() && !scrolled.iter().any(|(text, _)| *text == first_newest),
        "scrolled up, the newest line is out of view: {scrolled:?}"
    );
    let tree = frame.into_tree();

    // The second account, whose #lobby has the same id: at its end.
    booted.show(client_with(vec![first.clone(), second.clone()], 1));
    let mut frame = harness.frame_after(booted.daemon.view(), tree);
    let frame_tree = {
        let placed = harness.placed(&mut frame);
        let other = rows_in_view(&placed, &second_times);
        assert!(
            other.iter().any(|(text, _)| *text == second_newest),
            "the other account's channel starts at its end: {other:?}"
        );
        assert!(
            rows_in_view(&placed, &first_times).is_empty(),
            "and shows none of the first account's messages"
        );
        frame.into_tree()
    };
    // A frame more, as iced draws them.
    let frame = harness.frame_after(booted.daemon.view(), frame_tree);
    let tree = frame.into_tree();

    // Back to the first account: where it was.
    booted.show(client_with(vec![first, second], 0));
    let mut frame = harness.frame_after(booted.daemon.view(), tree);
    let back = rows_in_view(&harness.placed(&mut frame), &first_times);
    assert_eq!(
        back, scrolled,
        "the first account's channel is where it was"
    );
}

/// The view-local state kept for an account goes with the account.
#[test]
fn removed_account_drops_its_parked_state() {
    let first = first_world_app(3);
    let second = second_world_app();
    let mut booted = Booted::new(client_with(vec![first.clone(), second.clone()], 0));
    assert!(booted.daemon.parked().is_empty());

    booted.show(client_with(vec![first.clone(), second.clone()], 1));
    assert_eq!(booted.daemon.shown(), key(2));
    assert_eq!(
        booted.daemon.parked(),
        vec![key(1)],
        "the first account's is kept"
    );

    // The first account is removed: the second alone, in front.
    let both = client_with(vec![first, second], 1);
    let without_first = ClientSnapshot::from_parts(
        Arc::clone(&both.machine),
        both.accounts
            .iter()
            .filter(|(listed, _)| *listed == key(2))
            .cloned()
            .collect(),
        Some(key(2)),
        None,
    )
    .expect("the snapshot has an account");
    booted.show(without_first);
    assert_eq!(booted.daemon.shown(), key(2));
    assert!(
        booted.daemon.parked().is_empty(),
        "nothing is kept for an account the client no longer has: {:?}",
        booted.daemon.parked()
    );
}

/// The window title names what the account shown has open.
#[test]
fn window_title_follows_the_front_account() {
    let first = first_world_app(3);
    let second = second_world_app();
    let first_title = window_title(&first, "dev");
    let second_title = window_title(&second, "dev");
    assert_ne!(
        first_title, second_title,
        "#general | … and #lobby | Elsewhere"
    );
    assert!(second_title.starts_with("#lobby"), "{second_title}");

    let mut booted = Booted::new(client_with(vec![first.clone(), second.clone()], 1));
    assert_eq!(booted.daemon.title("dev"), second_title);
    booted.show(client_with(vec![first.clone(), second.clone()], 0));
    assert_eq!(booted.daemon.title("dev"), first_title);
    booted.show(client_with(vec![first, second], 1));
    assert_eq!(booted.daemon.title("dev"), second_title);
}

/// Review of PR #1378: the custom status modal's draft (and the status popout's menus) are
/// the account's own. A draft typed for one account is not saved for the account brought to
/// the front while it is open; it is there again when its account comes back.
#[test]
fn custom_status_draft_stays_with_its_account() {
    use flaxative_ui::screens::main::{self, modals::custom_status, status_popout};
    let first = first_world_app(3);
    let second = second_world_app();
    let mut booted = Booted::new(client_with(vec![first.clone(), second.clone()], 0));
    booted
        .daemon
        .update(UiMessage::Main(main::Message::StatusPopout(
            status_popout::Message::CustomStatus,
        )));
    booted
        .daemon
        .update(UiMessage::Main(main::Message::CustomStatus(
            custom_status::Message::Input("first draft".to_owned()),
        )));
    let _ = booted.drain();

    // The second account comes to the front (a notification of it was clicked).
    booted.show(client_with(vec![first.clone(), second.clone()], 1));
    assert!(
        booted.daemon.local().account.status.custom_status.is_none(),
        "the second account has no custom status modal open"
    );
    booted
        .daemon
        .update(UiMessage::Main(main::Message::CustomStatus(
            custom_status::Message::Submit,
        )));
    let sent = booted.drain();
    assert!(
        !sent.iter().any(|event| matches!(
            event,
            ClientEvent::Account(_, CoreEvent::User(UserAction::SetCustomStatus(_)))
        )),
        "the first account's draft is not saved for the second: {sent:?}"
    );

    // Back to the first account: its draft is there, and saved for it.
    booted.show(client_with(vec![first, second], 0));
    booted
        .daemon
        .update(UiMessage::Main(main::Message::CustomStatus(
            custom_status::Message::Submit,
        )));
    let sent = booted.drain();
    assert!(
        matches!(
            sent.as_slice(),
            [ClientEvent::Account(to, CoreEvent::User(UserAction::SetCustomStatus(Some(draft))))]
                if *to == key(1) && draft.text == "first draft"
        ),
        "the draft is saved for its own account: {sent:?}"
    );
}

/// Review of PR #1378: the answer of a task the window started (the files of a drop, a
/// picked or read file) is for the account shown when it started. An event for the store
/// goes to that account even when another is shown by then; an answer for that account's
/// view-local state is dropped while the account is not shown (its state is kept aside).
#[test]
fn deferred_answer_goes_to_the_account_it_was_started_for() {
    use flaxative_ui::screens::main::{self, status_popout};
    let first = first_world_app(3);
    let second = second_world_app();
    let mut booted = Booted::new(client_with(vec![first.clone(), second.clone()], 0));
    booted.show(client_with(vec![first, second], 1));
    let _ = booted.drain();

    booted.daemon.update(UiMessage::ForAccount(
        key(1),
        Box::new(UiMessage::Core(CoreEvent::User(UserAction::SelectChannel(
            GENERAL,
        )))),
    ));
    let sent = booted.drain();
    assert!(
        matches!(
            sent.as_slice(),
            [ClientEvent::Account(to, CoreEvent::User(UserAction::SelectChannel(_)))]
                if *to == key(1)
        ),
        "for the account it was started for: {sent:?}"
    );

    booted.daemon.update(UiMessage::ForAccount(
        key(1),
        Box::new(UiMessage::Main(main::Message::StatusPopout(
            status_popout::Message::CustomStatus,
        ))),
    ));
    assert!(
        booted.daemon.local().account.status.custom_status.is_none(),
        "the first account's answer does not open anything over the second"
    );
    assert!(booted.drain().is_empty(), "and nothing is sent");

    booted.daemon.update(UiMessage::ForAccount(
        key(2),
        Box::new(UiMessage::Main(main::Message::StatusPopout(
            status_popout::Message::CustomStatus,
        ))),
    ));
    assert!(
        booted.daemon.local().account.status.custom_status.is_some(),
        "the shown account's answer is handled"
    );
}

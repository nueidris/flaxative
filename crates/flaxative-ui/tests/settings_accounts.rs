//! Settings → Accounts and the status popout's "Switch accounts" (multi-instance plan Task
//! 22; spec §6.3, §6.5): the tab listed after "Account", a row per account with "Switch to",
//! "Move up", "Move down", "Log out" and "Remove account" (Charles, 2026-11-25: they differ),
//! "Add an account", the settings sidebar naming the
//! account in front among several. The clients are `flaxative-core`'s own, driven with the
//! fixtures of the devserver's two worlds on local addresses; nothing is sent anywhere (the
//! shell's events go into a queue the tests read).

use std::sync::Arc;

use flaxative_core::persist::LocalSettings;
use flaxative_core::settings_tabs::{ACCOUNTS_AFTER, SettingsGroup};
use flaxative_core::{
    AccountKey, AccountsStored, ApiResult, Client, ClientAction, ClientEvent, ClientLoad,
    ClientSnapshot, CoreConfig, CoreEvent, GatewayState, SettingsTab, UserAction,
};
use flaxative_ui::app::TestDaemon;
use flaxative_ui::files::{FileError, SoundFileReader};
use flaxative_ui::screens::main::status_popout;
use flaxative_ui::screens::settings::{self, Outcome, Panel, accounts};
use flaxative_ui::shell::WindowSystem;
use flaxative_ui::widgets::settings_shell::SIDEBAR_ID;
use flaxative_ui::{Services, UiMessage};
use flaxative_video::FrameBus;
use fluxer_proto::{GatewayEvent, LoginResponse, WellKnown};
use iced::futures::future::BoxFuture;
use iced::{Rectangle, mouse};
use secrecy::SecretString;
use serde_json::Value;
use tokio::sync::{mpsc, watch};
use url::Url;
use uuid::Uuid;

mod headless;

use headless::Harness;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_CHARLES: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const LOGIN_DORA: &str = include_str!("../../../fixtures/rest/login_ok_demo2.json");
const READY_DORA: &str = include_str!("../../../fixtures/rest/ready_demo2.json");
const SECOND_WELL_KNOWN: &str = include_str!("../../../fixtures/worlds/second/well_known.json");
const LOGIN_OTTO: &str = include_str!("../../../fixtures/worlds/second/login_ok.json");
const SECOND_READY: &str = include_str!("../../../fixtures/worlds/second/ready.json");

/// The devserver's first world.
fn first() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

/// The devserver's second world.
fn second() -> Url {
    Url::parse("http://localhost:4568/").expect("instance URL")
}

fn key(n: u32) -> AccountKey {
    AccountKey::from_stored(n).expect("a key")
}

/// The discovery document of `instance`: the fixture's endpoints moved there.
fn well_known(instance: &Url) -> WellKnown {
    let base = instance.as_str().trim_end_matches('/');
    let ws = base.replacen("http", "ws", 1);
    let text = if instance.host_str() == Some("localhost") {
        SECOND_WELL_KNOWN
            .replace("wss://elsewhere.example", &ws)
            .replace("https://elsewhere.example", base)
    } else {
        WELL_KNOWN
            .replace("wss://fluxer.forked.io", &ws)
            .replace("https://fluxer.forked.io", base)
    };
    serde_json::from_str(&text).expect("well_known fixture")
}

/// A `READY` dispatch from a fixture frame, or from the `d` of one (`ready_demo2.json`).
fn ready(fixture: &str) -> CoreEvent {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    let d = if frame.get("op").is_some() {
        frame["d"].clone()
    } else {
        frame
    };
    CoreEvent::Gateway(GatewayEvent::from_dispatch("READY", d).expect("well-formed READY"))
}

/// A client from storage with nothing in it, on the first world: the login screen.
fn empty_client() -> Client {
    let mut settings = LocalSettings::new(Uuid::from_u128(7), String::new());
    settings.instance_url = first();
    let load = ClientLoad {
        machine: settings.split().0,
        stored: AccountsStored::default(),
        accounts: Vec::new(),
    };
    Client::from_load(CoreConfig::new(first()), load).0
}

/// Signs account `account` in on `instance` with the login fixture `fixture`, then its
/// `READY` (`ready`) comes.
fn sign_in(client: &mut Client, account: AccountKey, instance: &Url, fixture: &str, ready: &str) {
    let login: LoginResponse = serde_json::from_str(fixture).expect("login fixture");
    for event in [
        CoreEvent::User(UserAction::SetInstance(instance.clone())),
        CoreEvent::User(UserAction::SubmitLogin {
            login: "someone@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        }),
        CoreEvent::Api(ApiResult::Discover(well_known(instance))),
        CoreEvent::Api(ApiResult::Login(login)),
    ] {
        client.apply(ClientEvent::Account(account, event));
    }
    client.apply(ClientEvent::Account(account, self::ready(ready)));
    client.apply(ClientEvent::Account(
        account,
        CoreEvent::GatewayState(GatewayState::Ready {
            session_id: "fixture-session".to_owned(),
        }),
    ));
}

/// `charles` on the first world (`a1`), signed in and in front.
fn one_account() -> Client {
    let mut client = empty_client();
    let a = client.shown().key;
    sign_in(&mut client, a, &first(), LOGIN_CHARLES, READY);
    assert_eq!(client.front(), Some(key(1)));
    client
}

/// Adds an account on `instance` signed in with `login` and `ready`; it comes to the front.
fn add(client: &mut Client, instance: &Url, login: &str, ready: &str) -> AccountKey {
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(instance.clone()),
    }));
    let added = client.adding().expect("an account being added").key;
    sign_in(client, added, instance, login, ready);
    assert_eq!(client.front(), Some(added));
    added
}

/// [`one_account`], `otto` on the second world (`a2`) and `dora` on the first (`a3`), with
/// `a1` brought back to the front.
fn three_accounts() -> Client {
    let mut client = one_account();
    add(&mut client, &second(), LOGIN_OTTO, SECOND_READY);
    add(&mut client, &first(), LOGIN_DORA, READY_DORA);
    client.apply(ClientEvent::Client(ClientAction::BringToFront(key(1))));
    client
}

/// Opens the settings of the account in front of `client` on `tab`.
fn open_settings(client: &mut Client, tab: SettingsTab) {
    let front = client.front().expect("an account in front");
    client.apply(ClientEvent::Account(
        front,
        CoreEvent::User(UserAction::OpenSettings(Some(tab))),
    ));
}

/// The Accounts page of `snapshot`'s account in front, as the window draws it.
fn accounts_page(snapshot: &ClientSnapshot) -> accounts::AccountsModel {
    let (_, app) = snapshot.shown();
    let model = settings::model_in(app, Some(snapshot));
    match model.panels.as_slice() {
        [Panel::Accounts(page)] => (**page).clone(),
        other => panic!("the Accounts tab is its list: {other:?}"),
    }
}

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

    fn drain(&mut self) -> Vec<ClientEvent> {
        let mut sent = Vec::new();
        while let Ok(event) = self.sent.try_recv() {
            sent.push(event);
        }
        sent
    }

    /// The texts the window shows.
    fn texts(&self, harness: &mut Harness) -> Vec<String> {
        let mut frame = harness.frame(self.daemon.view());
        harness.texts(&mut frame)
    }

    /// Clicks the `nth` (from 0) text `label` in the window, hands the shell what that sent
    /// and returns it.
    fn click(&mut self, harness: &mut Harness, label: &str, nth: usize) -> Vec<UiMessage> {
        let messages = {
            let mut frame = harness.frame(self.daemon.view());
            let bounds: Rectangle = harness
                .placed(&mut frame)
                .into_iter()
                .filter(|(text, _)| text == label)
                .nth(nth)
                .map(|(_, bounds)| bounds)
                .unwrap_or_else(|| panic!("{label:?} #{nth} is on screen"));
            harness.click(&mut frame, bounds.center(), mouse::Button::Left)
        };
        for message in messages.clone() {
            self.daemon.update(message);
        }
        messages
    }
}

/// Spec §6.5: "Accounts" is in "Your account", right after "Account" (the original's "My
/// Account"), with one account too.
#[test]
fn accounts_tab_listed_after_my_account() {
    let mut client = one_account();
    open_settings(&mut client, SettingsTab::Notifications);
    let snapshot = client.snapshot();
    let (_, app) = snapshot.shown();
    let model = settings::model_in(app, Some(&snapshot));
    let first_group = model.nav.first().expect("the navigation has groups");
    assert_eq!(first_group.label, SettingsGroup::YourAccount.label());
    let tabs: Vec<SettingsTab> = first_group.items.iter().map(|item| item.tab).collect();
    assert_eq!(ACCOUNTS_AFTER, SettingsTab::AccountSecurity);
    assert_eq!(
        tabs[..3],
        [
            SettingsTab::MyProfile,
            SettingsTab::AccountSecurity,
            SettingsTab::Accounts
        ],
        "{tabs:?}"
    );
    let item = &first_group.items[2];
    assert_eq!(item.label, "Accounts");
    assert!(!item.selected);

    // Drawn: the row is under "Account" in the navigation.
    let mut harness = Harness::new();
    let local = flaxative_ui::Local::default();
    let mut frame = harness.frame(flaxative_ui::view_client(&snapshot, &local));
    let placed = harness.placed(&mut frame);
    let sidebar = harness.containers(&mut frame, SIDEBAR_ID)[0];
    let at = |label: &str| {
        placed
            .iter()
            .find(|(text, bounds)| text == label && sidebar.contains(bounds.center()))
            .map(|(_, bounds)| *bounds)
            .unwrap_or_else(|| panic!("{label:?} in the navigation: {placed:?}"))
    };
    let (account, accounts) = (at("Account"), at("Accounts"));
    assert!(accounts.y > account.y, "{account:?} / {accounts:?}");
    assert!(at("Privacy").y > accounts.y);
}

/// With one account the tab is there with that account's row (front, nowhere to move, no
/// "Switch to") and "Add an account".
#[test]
fn one_account_tab_shows_one_row_and_add() {
    let mut client = one_account();
    open_settings(&mut client, SettingsTab::Accounts);
    let snapshot = client.snapshot();
    let page = accounts_page(&snapshot);
    let [row] = page.rows.as_slice() else {
        panic!("one row: {page:?}");
    };
    assert_eq!(row.row.key, key(1));
    assert_eq!(row.row.username, "charles");
    assert_eq!(row.row.host, "127.0.0.1:4567");
    assert!(row.row.front);
    assert!(!row.row.can_move_up && !row.row.can_move_down);

    // A store on its own draws its one row too.
    let (_, app) = snapshot.shown();
    let solo = settings::model(app);
    assert!(
        matches!(solo.panels.as_slice(), [Panel::Accounts(page)] if page.rows.len() == 1),
        "{:?}",
        solo.panels
    );
    assert_eq!(solo.header, None);

    let mut harness = Harness::new();
    let mut booted = Booted::new(snapshot);
    let texts = booted.texts(&mut harness);
    for wanted in [
        "charles",
        "127.0.0.1:4567",
        accounts::ACTIVE_ACCOUNT,
        accounts::MOVE_UP,
        accounts::MOVE_DOWN,
        accounts::LOG_OUT,
        accounts::REMOVE_ACCOUNT,
        accounts::ADD_AN_ACCOUNT,
    ] {
        assert!(
            texts.iter().any(|text| text == wanted),
            "{wanted:?} on the Accounts tab: {texts:?}"
        );
    }
    assert!(
        !texts.iter().any(|text| text == accounts::SWITCH_TO),
        "nothing to switch to: {texts:?}"
    );
    // "Move up" and "Move down" do nothing with one account.
    for label in [accounts::MOVE_UP, accounts::MOVE_DOWN] {
        let published = booted.click(&mut harness, label, 0);
        assert!(published.is_empty(), "{label:?}: {published:?}");
    }
    assert!(booted.drain().is_empty());

    // "Add an account" starts adding one on the instance of the account in front.
    booted.click(&mut harness, accounts::ADD_AN_ACCOUNT, 0);
    let sent = booted.drain();
    assert!(
        matches!(
            sent.as_slice(),
            [ClientEvent::Client(ClientAction::StartAdding { instance: Some(instance) })]
                if *instance == first()
        ),
        "{sent:?}"
    );
}

/// A row's buttons are about the accounts themselves: "Switch to" brings that account to the
/// front, "Move up" and "Move down" move it in the rail, "Log out" signs it out, "Remove
/// account" removes it once its confirm says "Remove". Each goes to the client as a
/// `ClientAction`, and the client does it.
#[test]
fn rows_switch_move_log_out_and_remove_emit_client_actions() {
    let mut client = three_accounts();
    open_settings(&mut client, SettingsTab::Accounts);
    let snapshot = client.snapshot();
    let page = accounts_page(&snapshot);
    let keys: Vec<AccountKey> = page.rows.iter().map(|row| row.row.key).collect();
    assert_eq!(keys, [key(1), key(2), key(3)]);
    let names: Vec<&str> = page
        .rows
        .iter()
        .map(|row| row.row.username.as_str())
        .collect();
    assert_eq!(names, ["charles", "otto", "dora"]);
    let hosts: Vec<&str> = page.rows.iter().map(|row| row.row.host.as_str()).collect();
    assert_eq!(
        hosts,
        ["127.0.0.1:4567", "localhost:4568", "127.0.0.1:4567"]
    );
    let front: Vec<bool> = page.rows.iter().map(|row| row.row.front).collect();
    assert_eq!(front, [true, false, false]);

    let mut harness = Harness::new();
    let mut booted = Booted::new(snapshot);
    // "Switch to" is on a2's and a3's rows only: the first is a2's.
    booted.click(&mut harness, accounts::SWITCH_TO, 0);
    let sent = booted.drain();
    assert!(
        matches!(
            sent.as_slice(),
            [ClientEvent::Client(ClientAction::BringToFront(to))] if *to == key(2)
        ),
        "{sent:?}"
    );
    // "Move up": a1's is disabled, the second is a2's.
    assert!(booted.click(&mut harness, accounts::MOVE_UP, 0).is_empty());
    booted.click(&mut harness, accounts::MOVE_UP, 1);
    let sent = booted.drain();
    assert!(
        matches!(
            sent.as_slice(),
            [ClientEvent::Client(ClientAction::Move { key: moved, up: true })] if *moved == key(2)
        ),
        "{sent:?}"
    );
    // "Move down" of a1.
    booted.click(&mut harness, accounts::MOVE_DOWN, 0);
    let sent = booted.drain();
    assert!(
        matches!(
            sent.as_slice(),
            [ClientEvent::Client(ClientAction::Move { key: moved, up: false })] if *moved == key(1)
        ),
        "{sent:?}"
    );
    // "Log out" of a2.
    booted.click(&mut harness, accounts::LOG_OUT, 1);
    let sent = booted.drain();
    assert!(
        matches!(
            sent.as_slice(),
            [ClientEvent::Client(ClientAction::LogOut(out))] if *out == key(2)
        ),
        "{sent:?}"
    );
    // "Remove account" of a3: the confirm first, then its "Remove".
    booted.click(&mut harness, accounts::REMOVE_ACCOUNT, 2);
    assert!(booted.drain().is_empty(), "the confirm asks first");
    booted.click(&mut harness, accounts::REMOVE, 0);
    let sent = booted.drain();
    assert!(
        matches!(
            sent.as_slice(),
            [ClientEvent::Client(ClientAction::Remove(removed))] if *removed == key(3)
        ),
        "{sent:?}"
    );

    // The client does each: the rows follow.
    client.apply(ClientEvent::Client(ClientAction::Move {
        key: key(2),
        up: true,
    }));
    client.apply(ClientEvent::Client(ClientAction::Remove(key(3))));
    let page = accounts_page(&client.snapshot());
    let keys: Vec<AccountKey> = page.rows.iter().map(|row| row.row.key).collect();
    assert_eq!(keys, [key(2), key(1)]);
    assert!(!page.rows[0].row.can_move_up && page.rows[0].row.can_move_down);
    client.apply(ClientEvent::Client(ClientAction::BringToFront(key(2))));
    assert_eq!(client.front(), Some(key(2)));
    open_settings(&mut client, SettingsTab::Accounts);
    let page = accounts_page(&client.snapshot());
    assert!(page.rows[0].row.front && !page.rows[1].row.front);
}

/// "Log out" asks nothing first, as "Log out" of Account → "Sign-in details" does not, and
/// keeps the account (Charles, 2026-11-25); "Remove account", which also deletes the
/// account's local data, asks first: "Remove {name}", what is deleted, "Cancel" and "Remove".
/// Cancel closes the confirm and sends nothing.
#[test]
fn remove_asks_first_and_log_out_does_not() {
    let mut client = three_accounts();
    open_settings(&mut client, SettingsTab::Accounts);
    let snapshot = client.snapshot();
    let (_, app) = snapshot.shown();

    // Account's "Log out": the action at once.
    assert!(matches!(
        settings::update(settings::Message::LogOut, app),
        Outcome::Action(UserAction::Logout)
    ));
    // A row's "Log out": that account's logout at once.
    assert!(matches!(
        settings::update(
            settings::Message::Accounts(accounts::Message::LogOut(key(2))),
            app
        ),
        Outcome::Client(ClientAction::LogOut(out)) if out == key(2)
    ));
    // A row's "Remove account" sends nothing: it opens the confirm.
    assert!(matches!(
        settings::update(
            settings::Message::Accounts(accounts::Message::Remove(key(2))),
            app
        ),
        Outcome::None
    ));

    // In the window: one click of "Log out" sends it, and nothing comes up over the page.
    let mut harness = Harness::new();
    let mut booted = Booted::new(snapshot.clone());
    let before = booted.texts(&mut harness);
    booted.click(&mut harness, accounts::LOG_OUT, 1);
    let sent = booted.drain();
    assert!(
        matches!(
            sent.as_slice(),
            [ClientEvent::Client(ClientAction::LogOut(out))] if *out == key(2)
        ),
        "{sent:?}"
    );
    assert_eq!(booted.texts(&mut harness), before, "nothing asks first");

    // "Remove account" of otto's row: the confirm, nothing sent yet.
    booted.click(&mut harness, accounts::REMOVE_ACCOUNT, 1);
    assert!(booted.drain().is_empty());
    let texts = booted.texts(&mut harness);
    for wanted in [
        "Remove otto",
        accounts::REMOVE_DESCRIPTION,
        accounts::CANCEL,
        accounts::REMOVE,
    ] {
        assert!(
            texts.iter().any(|text| text == wanted),
            "{wanted:?} in the confirm: {texts:?}"
        );
    }
    // "Cancel": closed, nothing sent.
    booted.click(&mut harness, accounts::CANCEL, 0);
    assert!(booted.drain().is_empty());
    assert_eq!(booted.texts(&mut harness), before, "the confirm is closed");
    // Again, and "Remove": the removal, and the confirm closes.
    booted.click(&mut harness, accounts::REMOVE_ACCOUNT, 1);
    booted.click(&mut harness, accounts::REMOVE, 0);
    let sent = booted.drain();
    assert!(
        matches!(
            sent.as_slice(),
            [ClientEvent::Client(ClientAction::Remove(removed))] if *removed == key(2)
        ),
        "{sent:?}"
    );
    assert_eq!(booted.texts(&mut harness), before, "the confirm is closed");

    // The client: "Log out" of the account in front keeps it, in front and signed out (its
    // login screen; its row says "Expired" and has no "Log out"); "Remove account" then
    // forgets it and the next one comes to the front.
    client.apply(ClientEvent::Client(ClientAction::LogOut(key(1))));
    assert!(
        client
            .account(key(1))
            .is_some_and(|a| a.app.session.user().is_none())
    );
    assert_eq!(client.front(), Some(key(1)));
    assert_eq!(
        client.machine().accounts[0].health,
        flaxative_core::machine::AccountHealth::Rejected
    );
    client.apply(ClientEvent::Client(ClientAction::Remove(key(1))));
    assert!(client.account(key(1)).is_none());
    assert_eq!(client.front(), Some(key(2)));
}

/// Review of #1455, finding 3: Escape on the confirm of "Remove account" gives the confirm
/// up and leaves the settings open (the key in the window, and the shell's Escape alike);
/// closing the settings, or another tab, gives it up too, so it is not up again when the
/// tab opens next.
#[test]
fn escape_and_leaving_the_tab_give_the_remove_confirm_up() {
    use iced::keyboard::{self, key};
    let mut client = three_accounts();
    open_settings(&mut client, SettingsTab::Accounts);
    let mut harness = Harness::new();
    let mut booted = Booted::new(client.snapshot());
    let closes = |sent: &[ClientEvent]| {
        sent.iter().any(|event| {
            matches!(
                event,
                ClientEvent::Front(CoreEvent::User(UserAction::CloseSettings))
                    | ClientEvent::Account(_, CoreEvent::User(UserAction::CloseSettings))
            )
        })
    };

    // The key in the window: the confirm's own Escape.
    booted.click(&mut harness, accounts::REMOVE_ACCOUNT, 1);
    assert_eq!(
        booted.daemon.local().settings.removing_account,
        Some(key(2))
    );
    let escape = iced::Event::Keyboard(keyboard::Event::KeyPressed {
        modified_key: keyboard::Key::Named(key::Named::Escape),
        key: keyboard::Key::Named(key::Named::Escape),
        physical_key: key::Physical::Code(key::Code::Escape),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: None,
        repeat: false,
    });
    let messages = {
        let mut frame = harness.frame(booted.daemon.view());
        harness.event(&mut frame, iced::Point::new(10.0, 10.0), &escape)
    };
    assert!(!messages.is_empty(), "the confirm takes Escape");
    for message in messages {
        booted.daemon.update(message);
    }
    assert_eq!(booted.daemon.local().settings.removing_account, None);
    assert!(!closes(&booted.drain()), "the settings stay open");

    // The shell's Escape (a key no widget took).
    booted.click(&mut harness, accounts::REMOVE_ACCOUNT, 1);
    booted
        .daemon
        .update(UiMessage::Window(flaxative_ui::WindowEvent::Escape));
    assert_eq!(booted.daemon.local().settings.removing_account, None);
    assert!(!closes(&booted.drain()), "the settings stay open");

    // The settings closed with the confirm up: it is not up when they open again.
    booted.click(&mut harness, accounts::REMOVE_ACCOUNT, 1);
    let front = client.front().expect("a front account");
    client.apply(ClientEvent::Account(
        front,
        CoreEvent::User(UserAction::CloseSettings),
    ));
    booted.show(client.snapshot());
    assert_eq!(booted.daemon.local().settings.removing_account, None);
    open_settings(&mut client, SettingsTab::Accounts);
    booted.show(client.snapshot());
    let texts = booted.texts(&mut harness);
    assert!(!texts.iter().any(|text| text == "Remove otto"), "{texts:?}");

    // Another tab with the confirm up: given up as well.
    booted.click(&mut harness, accounts::REMOVE_ACCOUNT, 1);
    open_settings(&mut client, SettingsTab::Notifications);
    booted.show(client.snapshot());
    assert_eq!(booted.daemon.local().settings.removing_account, None);
    open_settings(&mut client, SettingsTab::Accounts);
    booted.show(client.snapshot());
    let texts = booted.texts(&mut harness);
    assert!(!texts.iter().any(|text| text == "Remove otto"), "{texts:?}");
}

/// Spec §6.5: the header of the settings sidebar names the account when there are several,
/// as the rail labels it; with one account the sidebar is today's.
#[test]
fn header_names_the_account_only_with_several() {
    let mut client = one_account();
    open_settings(&mut client, SettingsTab::AccountSecurity);
    let snapshot = client.snapshot();
    let (_, app) = snapshot.shown();
    assert_eq!(settings::model_in(app, Some(&snapshot)).header, None);
    let mut harness = Harness::new();
    let local = flaxative_ui::Local::default();
    let one = {
        let mut frame = harness.frame(flaxative_ui::view_client(&snapshot, &local));
        harness.placed(&mut frame)
    };

    // Two accounts, the second (otto on `localhost:4568`) in front: its label.
    add(&mut client, &second(), LOGIN_OTTO, SECOND_READY);
    open_settings(&mut client, SettingsTab::AccountSecurity);
    let snapshot = client.snapshot();
    let (_, app) = snapshot.shown();
    assert_eq!(
        settings::model_in(app, Some(&snapshot)).header.as_deref(),
        Some("localhost:4568")
    );
    let (several, sidebar) = {
        let mut frame = harness.frame(flaxative_ui::view_client(&snapshot, &local));
        (
            harness.placed(&mut frame),
            harness.containers(&mut frame, SIDEBAR_ID)[0],
        )
    };
    let header = several
        .iter()
        .find(|(text, bounds)| text == "localhost:4568" && sidebar.contains(bounds.center()))
        .map(|(_, bounds)| *bounds)
        .unwrap_or_else(|| panic!("the header names the account: {several:?}"));
    // Over the navigation's first group, which moves down by the line.
    let first_group = |placed: &[(String, Rectangle)]| {
        placed
            .iter()
            .find(|(text, _)| text == "YOUR ACCOUNT")
            .map(|(_, bounds)| *bounds)
            .expect("the first group's heading")
    };
    let group = first_group(&several);
    assert!(
        header.y < group.y,
        "over the navigation: {header:?} {group:?}"
    );
    // With one account no such line: the navigation is where it was.
    assert!(!one.iter().any(|(text, _)| text == "127.0.0.1:4567"));
    assert!(first_group(&one).y < group.y);

    // a1 in front: its label.
    client.apply(ClientEvent::Client(ClientAction::BringToFront(key(1))));
    open_settings(&mut client, SettingsTab::AccountSecurity);
    let snapshot = client.snapshot();
    let (_, app) = snapshot.shown();
    assert_eq!(
        settings::model_in(app, Some(&snapshot)).header.as_deref(),
        Some("127.0.0.1:4567")
    );
}

/// "Switch accounts" in the status popout, after the status button as in the original,
/// closes the popout and opens Settings → Accounts.
#[test]
fn switch_accounts_opens_the_accounts_tab() {
    let mut client = one_account();
    client.apply(ClientEvent::Account(
        key(1),
        CoreEvent::User(UserAction::OpenStatusPopout),
    ));
    let snapshot = client.snapshot();
    let (_, app) = snapshot.shown();
    let mut state = status_popout::State::default();
    let model = status_popout::model(app, &state).expect("the popout is open");
    assert_eq!(model.switch_accounts, status_popout::SWITCH_ACCOUNTS);
    assert_eq!(status_popout::SWITCH_ACCOUNTS, "Switch accounts");

    let actions = status_popout::update(&mut state, status_popout::Message::SwitchAccounts, app);
    assert!(
        matches!(
            actions.as_slice(),
            [
                UserAction::CloseStatusPopout,
                UserAction::OpenSettings(Some(SettingsTab::Accounts)),
            ]
        ),
        "{actions:?}"
    );
    for action in actions {
        client.apply(ClientEvent::Account(key(1), CoreEvent::User(action)));
    }
    let snapshot = client.snapshot();
    let (_, app) = snapshot.shown();
    assert!(!app.presence.popout_open);
    assert_eq!(app.ui.settings, Some(SettingsTab::Accounts));
    assert_eq!(accounts_page(&snapshot).rows.len(), 1);

    // Drawn: the row is between the status button and "Copy user ID".
    let mut harness = Harness::new();
    let media = flaxative_ui::screens::main::media::State::default();
    let mut frame = harness.frame(status_popout::view(&model, &media, None).map(|_| ()));
    let placed = harness.placed(&mut frame);
    let y = |label: &str| {
        placed
            .iter()
            .find(|(text, _)| text == label)
            .map(|(_, bounds)| bounds.y)
            .unwrap_or_else(|| panic!("{label:?} in the popout: {placed:?}"))
    };
    let switch = y(status_popout::SWITCH_ACCOUNTS);
    assert!(y(&model.status_label) < switch);
    assert!(switch < y(status_popout::COPY_USER_ID));
}

/// Integration review of Tasks 22, 23 and 28: every way to another account goes the rail's
/// way, also while an account is being added. A "Switch to" click that left the page after
/// "Add an account" (the adding's screen not drawn yet) gives the adding up first, as a press
/// in the rail beside the adding does (`UiMessage::LeaveAdding`, `Shell::leave_adding`) and
/// as the tray's account row does in `flaxative-core` (`CancelAdding`, then `BringToFront`); the
/// client ends the same way after each: that account in front, the adding gone. "Add an
/// account" while one is being added sends nothing, as the rail's ⊕ does.
#[test]
fn switch_to_while_adding_goes_the_rails_way() {
    use flaxative_core::shell::{ShellAction, TrayAction};
    use flaxative_ui::screens::main;

    let adding_from_settings = || {
        let mut client = three_accounts();
        open_settings(&mut client, SettingsTab::Accounts);
        client.apply(ClientEvent::Client(ClientAction::StartAdding {
            instance: None,
        }));
        assert_eq!(client.adding().map(|adding| adding.key), Some(key(4)));
        client
    };
    let client = adding_from_settings();
    let mut booted = Booted::new(client.snapshot());
    assert_eq!(booted.daemon.shown(), key(4), "the adding is shown");

    // Settings → Accounts' "Switch to" of a2.
    booted
        .daemon
        .update(UiMessage::Settings(settings::Message::Accounts(
            accounts::Message::SwitchTo(key(2)),
        )));
    let by_settings = booted.drain();
    assert!(
        matches!(
            by_settings.as_slice(),
            [
                ClientEvent::Client(ClientAction::CancelAdding),
                ClientEvent::Client(ClientAction::BringToFront(to)),
            ] if *to == key(2)
        ),
        "the adding is given up, then a2 comes to the front: {by_settings:?}"
    );

    // A press in a2's rail group beside the adding: the same two, then the press.
    booted.daemon.update(UiMessage::LeaveAdding {
        then: Some((key(2), main::Message::SelectGuild(None))),
    });
    let by_rail = booted.drain();
    assert!(
        matches!(
            by_rail.as_slice(),
            [
                ClientEvent::Client(ClientAction::CancelAdding),
                ClientEvent::Client(ClientAction::BringToFront(to)),
                ClientEvent::Account(at, CoreEvent::User(UserAction::SelectGuild(None))),
            ] if *to == key(2) && *at == key(2)
        ),
        "the rail sends the same two first: {by_rail:?}"
    );

    // The client ends alike after the settings' events, the rail's and the tray's row.
    let mut ends = Vec::new();
    for events in [by_settings, by_rail] {
        let mut client = adding_from_settings();
        for event in events {
            client.apply(event);
        }
        ends.push((client.front(), client.adding().map(|adding| adding.key)));
    }
    let mut by_tray = adding_from_settings();
    by_tray.apply(ClientEvent::Machine(CoreEvent::User(UserAction::Shell(
        ShellAction::Tray(TrayAction::Account(key(2))),
    ))));
    ends.push((by_tray.front(), by_tray.adding().map(|adding| adding.key)));
    assert_eq!(ends, vec![(Some(key(2)), None); 3]);

    // "Add an account" while one is being added: nothing, from the page as from the rail.
    booted
        .daemon
        .update(UiMessage::Settings(settings::Message::Accounts(
            accounts::Message::AddAccount,
        )));
    booted
        .daemon
        .update(UiMessage::Main(main::Message::AddAccount));
    assert!(booted.drain().is_empty());
}

/// #1391: Accessibility → "Saturation" with another account than the appearance account in
/// front shows the saturation the window draws (the appearance account's) and writes it
/// there: the pick goes out as an appearance pick, which the client sends to that account.
#[test]
fn saturation_slider_is_the_appearance_accounts() {
    use flaxative_core::selectors::settings_pages;
    use flaxative_core::settings::appearance::AppearanceAction;
    use flaxative_core::settings::{PrefsChange, SettingsAction};
    use flaxative_ui::screens::settings::accessibility::{self as page, AccessibilityPanel};

    let mut client = three_accounts();
    client.apply(ClientEvent::Account(
        key(1),
        CoreEvent::User(UserAction::Settings(SettingsAction::WritePrefs(vec![
            PrefsChange::SaturationFactor(0.5),
        ]))),
    ));
    client.apply(ClientEvent::Client(ClientAction::BringToFront(key(2))));
    let shown = Arc::clone(&client.shown().app);
    let saturation = |app: &flaxative_core::App| match page::model(app, "visual") {
        Some(AccessibilityPanel::Visual(visual)) => visual.saturation,
        other => panic!("{other:?}"),
    };
    assert_eq!(saturation(&shown), 50, "the window's, a1's");
    let mut state = page::State::default();
    page::apply_local(&mut state, page::Message::Saturation(20));
    let actions = page::update(&mut state, page::Message::SaturationReleased, &shown);
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::Settings(SettingsAction::Appearance(
                AppearanceAction::SetSaturation(factor)
            ))] if (factor - 0.2).abs() < f64::EPSILON
        ),
        "{actions:?}"
    );
    for action in actions {
        client.apply(ClientEvent::Front(CoreEvent::User(action)));
    }
    let a1 = settings_pages::own_appearance(&client.account(key(1)).expect("a1").app);
    let a2 = settings_pages::own_appearance(&client.account(key(2)).expect("a2").app);
    assert!((a1.saturation_factor - 0.2).abs() < f64::EPSILON);
    assert!((a2.saturation_factor - 1.0).abs() < f64::EPSILON);
    assert_eq!(saturation(&client.shown().app), 20);
    // Released where the window already is: nothing.
    page::apply_local(&mut state, page::Message::Saturation(20));
    assert!(
        page::update(
            &mut state,
            page::Message::SaturationReleased,
            &client.shown().app
        )
        .is_empty()
    );
}

/// Integration review of Tasks 22 and 23 (decision 11): the window draws every screen of
/// the accounts with the appearance account's look (the first in rail order), whichever
/// account is in front: Settings → Accounts of another account, the add-account screen, a
/// refused account's screen and the main screen with the grouped rail.
#[test]
fn accounts_screens_draw_with_the_appearance_accounts_look() {
    use flaxative_core::selectors::settings_pages;
    use flaxative_core::settings::{PrefsChange, SettingsAction};
    use flaxative_ui::screens::main::account_state::{self, AccountState};
    use flaxative_ui::theme::{Theme, ThemeId};
    use fluxer_proto::Theme as Choice;
    use fluxer_proto::models::UserSettingsPatch;

    let write = |client: &mut Client, account: AccountKey, action: SettingsAction| {
        client.apply(ClientEvent::Account(
            account,
            CoreEvent::User(UserAction::Settings(action)),
        ));
    };
    let mut client = three_accounts();
    // a1 Light, Dense, at half saturation; a2 Coal, Comfy.
    write(
        &mut client,
        key(1),
        SettingsAction::Write(Box::new(UserSettingsPatch {
            theme: Some(Choice::Light),
            message_display_compact: Some(true),
            ..UserSettingsPatch::default()
        })),
    );
    write(
        &mut client,
        key(1),
        SettingsAction::WritePrefs(vec![PrefsChange::SaturationFactor(0.5)]),
    );
    write(
        &mut client,
        key(2),
        SettingsAction::Write(Box::new(UserSettingsPatch {
            theme: Some(Choice::Coal),
            message_display_compact: Some(false),
            ..UserSettingsPatch::default()
        })),
    );
    let first = settings_pages::own_appearance(&client.account(key(1)).expect("a1").app);
    let second = settings_pages::own_appearance(&client.account(key(2)).expect("a2").app);
    assert_eq!((first.theme, first.compact), (Choice::Light, true));
    assert_eq!((second.theme, second.compact), (Choice::Coal, false));
    let look = Theme::new(ThemeId::Light, 0.5);
    let zoom = f32::from(first.zoom) / 100.0;

    // a2 in front on Settings → Accounts.
    client.apply(ClientEvent::Client(ClientAction::BringToFront(key(2))));
    open_settings(&mut client, SettingsTab::Accounts);
    let mut harness = Harness::new();
    let mut booted = Booted::new(client.snapshot());
    let check = |booted: &Booted, screen: &str| {
        let snapshot = booted.daemon.client();
        let (_, shown) = snapshot.shown();
        assert_eq!(settings_pages::appearance(shown), first, "{screen}");
        assert_eq!(booted.daemon.theme(), look, "{screen}");
        assert!(
            (booted.daemon.scale_factor() - zoom).abs() < f32::EPSILON,
            "{screen}"
        );
    };
    assert_eq!(booted.daemon.shown(), key(2));
    assert!(
        booted
            .texts(&mut harness)
            .iter()
            .any(|text| text == accounts::ADD_AN_ACCOUNT)
    );
    check(&booted, "a2's Settings → Accounts");

    // The main screen of a2 with the grouped rail.
    client.apply(ClientEvent::Account(
        key(2),
        CoreEvent::User(UserAction::CloseSettings),
    ));
    booted
        .daemon
        .update(UiMessage::Snapshot(Arc::new(client.snapshot())));
    assert_eq!(booted.daemon.client().shown().1.ui.settings, None);
    check(&booted, "a2's main screen");

    // Adding an account from a2.
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: None,
    }));
    booted
        .daemon
        .update(UiMessage::Snapshot(Arc::new(client.snapshot())));
    assert_eq!(booted.daemon.shown(), key(4));
    check(&booted, "the add-account screen");
    client.apply(ClientEvent::Client(ClientAction::CancelAdding));

    // a2's token refused: its screen.
    client.apply(ClientEvent::Account(
        key(2),
        CoreEvent::GatewayState(GatewayState::AuthFailed),
    ));
    let snapshot = client.snapshot();
    assert!(matches!(
        account_state::state(&snapshot),
        Some(AccountState::Rejected { .. })
    ));
    booted
        .daemon
        .update(UiMessage::Snapshot(Arc::new(snapshot)));
    check(&booted, "a2's refused screen");
}

/// Integration review of Tasks 22 and 23: the settings sidebar's header (22) and Themes'
/// "This account" (23) are about the same account, the one in front. With the appearance
/// account in front the header names it and the section holds its sync switch; with another
/// in front the header names that one and the section says the window follows the
/// appearance account, by its own label.
#[test]
fn header_and_this_account_name_the_same_account() {
    use flaxative_ui::screens::settings::themes::{self, ThisAccount};

    let mut client = three_accounts();
    for (front, header) in [
        // a1 and a3 share an origin: the rail labels them by username.
        (key(1), "charles"),
        (key(2), "localhost:4568"),
        (key(3), "dora"),
    ] {
        client.apply(ClientEvent::Client(ClientAction::BringToFront(front)));
        open_settings(&mut client, SettingsTab::Themes);
        let snapshot = client.snapshot();
        let (shown, app) = snapshot.shown();
        assert_eq!(shown, front);
        let label = |key: AccountKey| {
            snapshot
                .machine
                .accounts
                .iter()
                .find(|brief| brief.key == key)
                .map(|brief| brief.label.clone())
                .expect("a listed account")
        };
        let named = settings::model_in(app, Some(&snapshot)).header;
        assert_eq!(named.as_deref(), Some(label(front).as_str()));
        assert_eq!(named.as_deref(), Some(header), "the rail's label");
        let section = themes::this_account(app);
        if front == key(1) {
            assert_eq!(section, Some(ThisAccount::Sync));
        } else {
            assert_eq!(
                section,
                Some(ThisAccount::FollowsWindow {
                    label: label(key(1))
                })
            );
        }
        // The page as the window draws it says the same.
        let mut harness = Harness::new();
        let local = flaxative_ui::Local::default();
        let mut frame = harness.frame(flaxative_ui::view_client(&snapshot, &local));
        let texts = harness.texts(&mut frame);
        assert!(texts.iter().any(|text| text == header), "{texts:?}");
        let follows = themes::follows_hint(&label(key(1)));
        assert_eq!(texts.contains(&follows), front != key(1), "{texts:?}");
    }
}

/// #1379: the settings screen's drafts are window-wide state that belong to the account shown;
/// when the window shows another account they go (and the answers of their file work are
/// for the account that asked, so nothing waits for them).
#[test]
fn settings_drafts_go_when_the_shown_account_changes() {
    use flaxative_ui::screens::settings::advanced_chat;
    let mut state = settings::State::default();
    state.add_game.name = "A game".to_owned();
    state.add_game.picked = Some("game.exe".to_owned());
    state.chat_confirm = Some(advanced_chat::Confirm::TrustAllLinks(true));
    state.chat_group = Some(advanced_chat::Group::MediaButtons);
    state.encoder_controls = true;
    let told = state.leave_account();
    assert!(told.is_empty(), "no trimmer plays: {told:?}");
    assert_eq!(state.add_game, Default::default());
    assert_eq!(state.chat_confirm, None);
    assert_eq!(state.chat_group, None);
    // What is the window's (a dialog of the client's own settings) stays.
    assert!(state.encoder_controls);
}

/// #1379: the soundboard's upload, edit and delete dialogs and its sound menu close when
/// the window shows another account; the popout stays open.
#[test]
fn soundboard_dialogs_close_when_the_shown_account_changes() {
    use flaxative_ui::screens::main::soundboard;
    let mut state = soundboard::State::default();
    state.open = true;
    state.confirm = Some(soundboard::PendingDelete {
        guild_id: fluxer_proto::Snowflake(1),
        sound_id: fluxer_proto::Snowflake(2),
    });
    assert!(state.leave_account().is_empty());
    assert!(state.open);
    assert_eq!(state.confirm, None);
    assert!(state.upload.is_none() && state.edit.is_none() && state.menu.is_none());
}

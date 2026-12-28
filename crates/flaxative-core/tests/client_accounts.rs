//! Several accounts in one client (multi-instance plan, Task 16; spec §6.2–§6.5, §10.2,
//! §10.3): adding one, removing one, ordering them, bringing one to the front, an account
//! that is not fine, and what each is called.
//!
//! Accounts are added through `ClientAction::StartAdding` and the login fixtures of the
//! devserver's two worlds: the first world on `127.0.0.1` (personas `charles` and `dora`),
//! the second on `localhost` (`otto`), whose fixtures reuse the first world's guild id and a
//! channel id under other names. Every instance here is a local one: nothing in `flaxative-core`
//! sends anything, and no test names the live instance.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use flaxative_core::client::health::health;
use flaxative_core::machine::AccountHealth;
use flaxative_core::selectors::accounts::group_label;
use flaxative_core::{
    AccountKey, AccountLocal, AccountRecord, AccountsStored, ApiRequest, ApiResult, App, Client,
    ClientAction, ClientEvent, ClientLoad, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    GatewayState, LoadedAccount, LocalSettings, Machine, MachineSettings, PersistOp, TimerId,
    UserAction, unread,
};
use fluxer_proto::{GatewayEvent, LoginResponse, Snowflake, UserPrivate, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

/// Effects as `Client::apply` returns them.
type Out = Vec<(Option<AccountKey>, Effect)>;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_CHARLES: &str = include_str!("../../../fixtures/rest/login_ok.json");
const LOGIN_DORA: &str = include_str!("../../../fixtures/rest/login_ok_demo2.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const SECOND_WELL_KNOWN: &str = include_str!("../../../fixtures/worlds/second/well_known.json");
const LOGIN_OTTO: &str = include_str!("../../../fixtures/worlds/second/login_ok.json");
const SECOND_READY: &str = include_str!("../../../fixtures/worlds/second/ready.json");
const MESSAGE_CREATE: &str = include_str!("../../../fixtures/gateway/message_create.json");

/// The guild both worlds' fixtures use ("Forked" on the first, "Elsewhere" on the second).
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// "general" on the first world, "lobby" on the second.
const CHANNEL: Snowflake = Snowflake(1_554_245_923_565_993_984);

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

fn machine_settings() -> MachineSettings {
    let mut settings = LocalSettings::new(Uuid::from_u128(7), String::new());
    settings.instance_url = first();
    settings.split().0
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

/// A login fixture's answer.
fn login(fixture: &str) -> LoginResponse {
    serde_json::from_str(fixture).expect("login fixture")
}

/// The user a login fixture signs in.
fn login_user(fixture: &str) -> UserPrivate {
    let login: Value = serde_json::from_str(fixture).expect("login fixture");
    serde_json::from_value(login["user"].clone()).expect("user")
}

/// The data of a fixture frame.
fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn gateway(t: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch"))
}

/// A client from storage with nothing in it: the login screen (an account being added) on
/// the first world.
fn empty_client() -> Client {
    let load = ClientLoad {
        machine: machine_settings(),
        stored: AccountsStored::default(),
        accounts: Vec::new(),
    };
    Client::from_load(CoreConfig::new(first()), load).0
}

/// Picks `instance` on account `account` (logged out), then signs in there with the login
/// fixture `fixture`. Returns every effect.
fn sign_in(client: &mut Client, account: AccountKey, instance: &Url, fixture: &str) -> Out {
    let mut out = Vec::new();
    for event in [
        CoreEvent::User(UserAction::SetInstance(instance.clone())),
        CoreEvent::User(UserAction::SubmitLogin {
            login: "someone@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        }),
        CoreEvent::Api(ApiResult::Discover(well_known(instance))),
        CoreEvent::Api(ApiResult::Login(login(fixture))),
    ] {
        out.extend(client.apply(ClientEvent::Account(account, event)));
    }
    out
}

/// Starts adding an account on `instance` and signs it in with `fixture`. Returns the key it
/// was added under and every effect.
fn add(client: &mut Client, instance: &Url, fixture: &str) -> (AccountKey, Out) {
    let mut out = client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(instance.clone()),
    }));
    let adding = client.adding().expect("an account is being added").key;
    out.extend(sign_in(client, adding, instance, fixture));
    (adding, out)
}

/// The first account signed in on the login screen of [`empty_client`].
fn first_account(client: &mut Client, instance: &Url, fixture: &str) -> AccountKey {
    let adding = client.shown().key;
    sign_in(client, adding, instance, fixture);
    assert_eq!(client.front(), Some(adding));
    adding
}

/// Two accounts: `charles` on the first world (`a1`) and `otto` on the second (`a2`, in
/// front), each after its own `READY`.
fn two_worlds() -> Client {
    let mut client = empty_client();
    let a = first_account(&mut client, &first(), LOGIN_CHARLES);
    client.apply(ClientEvent::Account(a, gateway("READY", payload(READY))));
    let (b, _) = add(&mut client, &second(), LOGIN_OTTO);
    client.apply(ClientEvent::Account(
        b,
        gateway("READY", payload(SECOND_READY)),
    ));
    assert_eq!((a, b), (key(1), key(2)));
    client
}

fn keys(client: &Client) -> Vec<AccountKey> {
    client
        .accounts()
        .iter()
        .map(|account| account.key)
        .collect()
}

/// The account lists the effects save, in order.
fn saved(effects: &Out) -> Vec<AccountsStored> {
    effects
        .iter()
        .filter_map(|(owner, effect)| match effect {
            Effect::Persist(PersistOp::SaveAccounts(stored)) => {
                assert_eq!(*owner, None, "the account list is the machine's");
                Some(stored.clone())
            }
            _ => None,
        })
        .collect()
}

fn app(client: &Client, n: u32) -> &App {
    &client.account(key(n)).expect("the account").app
}

/// Everything of a store but the machine it reads: what an account's own events may change.
fn account_state(app: &App) -> String {
    let mut app = app.clone();
    app.machine = Arc::new(Machine::default());
    format!("{app:?}")
}

/// Whether some effect is an API request `req` (by its `Debug`) for `owner`.
fn requested(effects: &Out, owner: AccountKey, req: &ApiRequest) -> Option<usize> {
    let wanted = format!("{req:?}");
    effects.iter().position(|(key, effect)| {
        *key == Some(owner)
            && matches!(effect, Effect::Api { req, .. } if format!("{req:?}") == wanted)
    })
}

fn cleared(effects: &Out, owner: AccountKey) -> Option<usize> {
    effects.iter().position(|(key, effect)| {
        *key == Some(owner) && matches!(effect, Effect::Persist(PersistOp::ClearToken))
    })
}

/// The ordinary direct-row intent is separate from expected tab selections and normal
/// account events. These fixtures drive the actual Client and account reducers offline.
#[test]
fn ordinary_tab_routes_preserve_pin_right_holder_guild_context_and_drafts() {
    use flaxative_core::desktop_tabs::{DesktopTabAction as Tab, DesktopTabSide, OrdinaryRouteNotice};
    const NEWS: Snowflake = Snowflake(1_554_245_923_565_993_985);
    const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
    let mut client = two_worlds();
    let a = key(1);
    let b = key(2);
    let act = |client: &mut Client, action| client.apply(ClientEvent::Client(ClientAction::DesktopTab(action)));
    let select = |client: &mut Client, channel| act(client, Tab::NavigateOrdinary { account: a, channel });
    client.apply(ClientEvent::Client(ClientAction::BringToFront(a)));
    client.apply(ClientEvent::Account(a, CoreEvent::User(UserAction::SelectGuild(Some(GUILD)))));
    client.apply(ClientEvent::Account(a, CoreEvent::User(UserAction::SelectChannel(CHANNEL))));
    for (channel_id, text) in [(CHANNEL, "first draft"), (NEWS, "second draft"), (DM, "dm draft")] {
        client.apply(ClientEvent::Account(a, CoreEvent::User(UserAction::DraftChanged { channel_id, text: text.to_owned() })));
    }
    let drafts = app(&client, 1).ui.drafts.clone();
    let other_selected = app(&client, 2).ui.selected_channel;
    act(&mut client, Tab::SetEnabled(true));
    let left = client.machine().settings.as_ref().unwrap().desktop_tabs.active.unwrap();
    act(&mut client, Tab::TogglePin(left));
    act(&mut client, Tab::CreateGroup);
    let group = client.machine().settings.as_ref().unwrap().desktop_tabs.tabs[0].group;
    assert!(group.is_some());
    select(&mut client, NEWS);
    let tabs = &client.machine().settings.as_ref().unwrap().desktop_tabs;
    assert_eq!(tabs.tabs.len(), 2);
    assert_eq!(tabs.tabs[0].channel, CHANNEL);
    assert!(tabs.tabs[0].pinned);
    let right = tabs.active.unwrap();
    assert_ne!(right, left);
    assert_eq!(tabs.tabs[1].channel, NEWS);
    assert_eq!(tabs.tabs[1].group, group);
    assert!(!tabs.tabs[1].pinned);
    assert_eq!(app(&client, 1).ui.selected_channel, Some(NEWS));

    act(&mut client, Tab::OpenSplit { left, right });
    act(&mut client, Tab::FocusSplit(DesktopTabSide::Left));
    select(&mut client, NEWS);
    let tabs = &client.machine().settings.as_ref().unwrap().desktop_tabs;
    assert_eq!(tabs.active, Some(left));
    assert_eq!(tabs.focused_tab(), Some(right));
    assert_eq!(tabs.tabs[0].channel, CHANNEL);
    assert_eq!(tabs.tabs[1].channel, NEWS);
    assert_eq!(app(&client, 1).ui.selected_channel, Some(CHANNEL));
    assert!(matches!(client.machine().ui.ordinary_tab_notice, Some((owner, _, OrdinaryRouteNotice::FocusComposer)) if owner == a));

    act(&mut client, Tab::TogglePin(left));
    select(&mut client, DM);
    let tabs = &client.machine().settings.as_ref().unwrap().desktop_tabs;
    assert_eq!(tabs.active, Some(left));
    assert_eq!(tabs.tabs[0].channel, DM);
    assert_eq!(tabs.tabs[1].channel, NEWS);
    assert_eq!(tabs.split_focus, DesktopTabSide::Left);
    assert_eq!(app(&client, 1).ui.selected_channel, Some(DM));
    assert_eq!(app(&client, 1).ui.selected_guild, None);
    assert_eq!(app(&client, 1).ui.drafts, drafts);
    let before = (*tabs).clone();
    act(&mut client, Tab::NavigateOrdinary { account: b, channel: CHANNEL });
    assert_eq!(&client.machine().settings.as_ref().unwrap().desktop_tabs, &before);
    assert_eq!(app(&client, 2).ui.selected_channel, other_selected);
    assert_eq!(client.front(), Some(a));
}

#[test]
fn ordinary_tab_pin_at_cap_refuses_before_account_selection() {
    use flaxative_core::desktop_tabs::{DesktopTabAction as Tab, OrdinaryRouteNotice, MAX_DESKTOP_TABS};
    const NEWS: Snowflake = Snowflake(1_554_245_923_565_993_985);
    let mut client = two_worlds();
    let a = key(1);
    let act = |client: &mut Client, action| client.apply(ClientEvent::Client(ClientAction::DesktopTab(action)));
    client.apply(ClientEvent::Client(ClientAction::BringToFront(a)));
    client.apply(ClientEvent::Account(a, CoreEvent::User(UserAction::SelectGuild(Some(GUILD)))));
    client.apply(ClientEvent::Account(a, CoreEvent::User(UserAction::SelectChannel(CHANNEL))));
    act(&mut client, Tab::SetEnabled(true));
    let pinned = client.machine().settings.as_ref().unwrap().desktop_tabs.active.unwrap();
    act(&mut client, Tab::TogglePin(pinned));
    for _ in 1..MAX_DESKTOP_TABS { act(&mut client, Tab::OpenCurrent); }
    act(&mut client, Tab::Select(pinned));
    let before = client.machine().settings.as_ref().unwrap().desktop_tabs.clone();
    assert_eq!(before.tabs.len(), MAX_DESKTOP_TABS);
    let effects = act(&mut client, Tab::NavigateOrdinary { account: a, channel: NEWS });
    assert_eq!(client.machine().settings.as_ref().unwrap().desktop_tabs, before);
    assert_eq!(app(&client, 1).ui.selected_channel, Some(CHANNEL));
    assert!(matches!(client.machine().ui.ordinary_tab_notice, Some((owner, _, OrdinaryRouteNotice::CapRefused)) if owner == a));
    assert!(!effects.iter().any(|(_, effect)| matches!(effect, Effect::Persist(PersistOp::SaveMachineSettings(_)))));
}

#[test]
fn disabled_location_tabs_do_not_redirect_account_switches_or_mutate_saved_tabs() {
    use flaxative_core::desktop_tabs::DesktopTabAction as Tab;
    let mut client = two_worlds();
    let a = key(1);
    let b = key(2);
    let quiet = Snowflake(1_554_245_927_860_961_281);
    client.apply(ClientEvent::Client(ClientAction::BringToFront(a)));
    client.apply(ClientEvent::Account(
        a,
        CoreEvent::User(UserAction::SelectChannel(CHANNEL)),
    ));
    client.apply(ClientEvent::Client(ClientAction::DesktopTab(
        Tab::SetEnabled(true),
    )));
    let current = client
        .machine()
        .settings
        .as_ref()
        .unwrap()
        .desktop_tabs
        .clone();
    assert_eq!(current.tabs.len(), 1);
    assert_eq!(current.tabs[0].channel, CHANNEL);
    client.apply(ClientEvent::Client(ClientAction::DesktopTab(
        Tab::SetEnabled(false),
    )));
    let stored = client
        .machine()
        .settings
        .as_ref()
        .unwrap()
        .desktop_tabs
        .clone();
    assert!(!stored.enabled);
    assert_eq!(stored.tabs, current.tabs);
    client.apply(ClientEvent::Account(
        a,
        CoreEvent::User(UserAction::SelectChannel(quiet)),
    ));
    assert_eq!(app(&client, 1).ui.selected_channel, Some(quiet));
    client.apply(ClientEvent::Client(ClientAction::BringToFront(b)));
    client.apply(ClientEvent::Client(ClientAction::BringToFront(a)));
    assert_eq!(app(&client, 1).ui.selected_channel, Some(quiet));
    assert_eq!(
        client.machine().settings.as_ref().unwrap().desktop_tabs,
        stored
    );
}

#[test]
fn add_second_account_appends_and_fronts() {
    let mut client = empty_client();
    let a = first_account(&mut client, &first(), LOGIN_CHARLES);
    // The instance field is prefilled with the front account's instance.
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: None,
    }));
    let adding = client.adding().expect("adding").key;
    assert_eq!(adding, key(2));
    assert_eq!(
        client.adding().expect("adding").app.session.instance,
        first()
    );
    // While it is being added, it is shown and the front account stays as it was.
    assert_eq!(client.shown().key, adding);
    assert_eq!(client.front(), Some(a));
    assert_eq!(keys(&client), vec![a]);

    let effects = sign_in(&mut client, adding, &second(), LOGIN_OTTO);
    assert_eq!(keys(&client), vec![a, adding]);
    assert_eq!(client.front(), Some(adding));
    assert_eq!(client.machine().front, Some(adding));
    assert!(client.adding().is_none());
    // Saved, connected, its token filed under its user, all under its own key.
    let lists = saved(&effects);
    assert_eq!(lists.len(), 1, "{effects:?}");
    let otto = login_user(LOGIN_OTTO);
    assert_eq!(
        lists[0].accounts[1],
        AccountRecord {
            key: adding,
            instance: second(),
            user_id: Some(otto.id),
            username: Some(otto.username),
            avatar: otto.avatar,
            collapsed: false,
        }
    );
    assert_eq!(lists[0].front, Some(adding));
    for (owner, effect) in &effects {
        if matches!(
            effect,
            Effect::ConnectGateway { .. }
                | Effect::Persist(PersistOp::SaveToken(_) | PersistOp::RekeyToken { .. })
        ) {
            assert_eq!(*owner, Some(adding), "{effect:?}");
        }
    }
    assert!(
        effects
            .iter()
            .any(|(_, e)| matches!(e, Effect::ConnectGateway { .. })),
        "{effects:?}"
    );
    // The first account is still signed in.
    assert!(app(&client, 1).session.user().is_some());
}

#[test]
fn add_same_user_twice_only_fronts() {
    let mut client = two_worlds();
    client.apply(ClientEvent::Client(ClientAction::BringToFront(key(1))));
    // `otto` again, on the second world: nothing is added; `a2` comes to the front.
    let (adding, effects) = add(&mut client, &second(), LOGIN_OTTO);
    assert_eq!(adding, key(3));
    assert_eq!(keys(&client), vec![key(1), key(2)]);
    assert!(client.adding().is_none());
    assert_eq!(client.front(), Some(key(2)));
    // No token is stored and no gateway connected for it; only the front is saved.
    assert!(
        !effects.iter().any(|(_, e)| matches!(
            e,
            Effect::ConnectGateway { .. } | Effect::Persist(PersistOp::SaveToken(_))
        )),
        "{effects:?}"
    );
    let lists = saved(&effects);
    assert_eq!(
        lists.last().map(|l| l.accounts.len()),
        Some(2),
        "{effects:?}"
    );
    assert_eq!(lists.last().and_then(|l| l.front), Some(key(2)));
    // The same user id on the other world is another account.
    let (other, _) = add(&mut client, &first(), LOGIN_OTTO);
    assert_eq!(keys(&client), vec![key(1), key(2), other]);
}

/// The tokens of every `RevokeLogin` among `effects`, with the account each goes under.
fn revoked(effects: &Out) -> Vec<(Option<AccountKey>, String)> {
    use secrecy::ExposeSecret;
    effects
        .iter()
        .filter_map(|(key, effect)| match effect {
            Effect::Api {
                req: ApiRequest::RevokeLogin { token, .. },
                ..
            } => Some((*key, token.expose_secret().to_owned())),
            _ => None,
        })
        .collect()
}

#[test]
fn a_login_that_only_fronts_revokes_its_session() {
    // #1366: the session the server issued for a login the client discards is ended on the
    // server, with that login's own token, under the key of the account it was made on.
    let mut client = two_worlds();
    client.apply(ClientEvent::Client(ClientAction::BringToFront(key(1))));
    // A real server issues a new session to every login.
    let otto_again = LOGIN_OTTO.replace(
        "flx_FIXTUREfixtureFIXTUREfixtureOTHER",
        "flx_FIXTUREfixtureFIXTUREfixtureAGAIN",
    );
    let (adding, effects) = add(&mut client, &second(), &otto_again);
    assert_eq!(client.front(), Some(key(2)));
    assert_eq!(
        revoked(&effects),
        vec![(
            Some(adding),
            "flx_FIXTUREfixtureFIXTUREfixtureAGAIN".to_owned()
        )]
    );
    // No plain `Logout`: that one would go with a listed account's own token.
    assert!(
        !effects.iter().any(|(_, e)| matches!(
            e,
            Effect::Api {
                req: ApiRequest::Logout,
                ..
            }
        )),
        "{effects:?}"
    );
    // A rejected account's screen signing in as a user signed in elsewhere: the same.
    let mut client = rejected();
    let again = LOGIN_CHARLES.replace(
        "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0",
        "flx_FIXTUREfixtureFIXTUREfixtureAGAIN0",
    );
    let effects = sign_in(&mut client, key(2), &first(), &again);
    assert_eq!(client.front(), Some(key(1)));
    assert_eq!(
        revoked(&effects),
        vec![(
            Some(key(2)),
            "flx_FIXTUREfixtureFIXTUREfixtureAGAIN0".to_owned()
        )]
    );
    // A server that answers with the session the account holds already (the devserver
    // does): it is kept.
    let mut client = two_worlds();
    let (_, effects) = add(&mut client, &first(), LOGIN_CHARLES);
    assert_eq!(client.front(), Some(key(1)));
    assert!(revoked(&effects).is_empty(), "{effects:?}");
    // A login the signed-out account of that user takes is kept, not revoked.
    let mut client = rejected();
    let (_, effects) = add(&mut client, &second(), LOGIN_OTTO);
    assert_eq!(client.front(), Some(key(2)));
    assert!(app(&client, 2).session.user().is_some());
    assert!(revoked(&effects).is_empty(), "{effects:?}");
}

#[test]
fn cancel_adding_stores_nothing() {
    let mut client = two_worlds();
    let mut effects = client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(first()),
    }));
    let adding = client.adding().expect("adding").key;
    effects.extend(client.apply(ClientEvent::Account(
        adding,
        CoreEvent::User(UserAction::SubmitLogin {
            login: "someone@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        }),
    )));
    effects.extend(client.apply(ClientEvent::Client(ClientAction::CancelAdding)));
    assert!(client.adding().is_none());
    assert_eq!(client.shown().key, key(2));
    assert_eq!(keys(&client), vec![key(1), key(2)]);
    assert!(
        !effects.iter().any(|(_, e)| matches!(e, Effect::Persist(_))),
        "nothing is stored: {effects:?}"
    );
    // Its answer, arriving late, is dropped.
    let late = client.apply(ClientEvent::Account(
        adding,
        CoreEvent::Api(ApiResult::Discover(well_known(&first()))),
    ));
    assert!(late.is_empty(), "{late:?}");
    // Its key is burnt.
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: None,
    }));
    assert_eq!(client.adding().map(|a| a.key), Some(key(4)));
}

/// Every dispatch among the gateway fixtures, as `(t, d)`.
fn gateway_fixtures() -> Vec<(String, String, Value)> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/gateway");
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .expect("fixtures/gateway")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    names.sort();
    names
        .into_iter()
        .filter_map(|path| {
            let text = std::fs::read_to_string(&path).ok()?;
            let frame: Value = serde_json::from_str(&text).ok()?;
            let t = frame.get("t")?.as_str()?.to_owned();
            let name = path.file_name()?.to_string_lossy().into_owned();
            Some((name, t, frame.get("d")?.clone()))
        })
        .collect()
}

#[test]
fn event_for_a_never_changes_b() {
    let fixtures = gateway_fixtures();
    assert!(fixtures.len() > 50, "the gateway fixtures are found");
    let mut client = two_worlds();
    for (name, t, d) in fixtures {
        let Ok(event) = GatewayEvent::from_dispatch(&t, d) else {
            continue;
        };
        let before = account_state(app(&client, 2));
        client.apply(ClientEvent::Account(key(1), CoreEvent::Gateway(event)));
        assert_eq!(
            account_state(app(&client, 2)),
            before,
            "{name} on a1 changed a2"
        );
    }
}

#[test]
fn colliding_ids_stay_apart() {
    let mut client = two_worlds();
    // The same guild and channel ids on both, under their own names.
    let name = |n: u32| -> Option<String> {
        app(&client, n)
            .channels
            .by_id
            .get(&CHANNEL)
            .and_then(|channel| channel.name.clone())
    };
    assert_eq!(name(1).as_deref(), Some("general"));
    assert_eq!(name(2).as_deref(), Some("lobby"));
    assert!(app(&client, 1).guilds.by_id.contains_key(&GUILD));
    assert!(app(&client, 2).guilds.by_id.contains_key(&GUILD));
    let unread_a = unread(app(&client, 1), CHANNEL);
    let a_before = account_state(app(&client, 1));
    let mut message = payload(MESSAGE_CREATE);
    message["id"] = json!("1554260000000000000");
    message["channel_id"] = json!(CHANNEL.0.to_string());
    message["guild_id"] = json!(GUILD.0.to_string());
    assert!(!unread(app(&client, 2), CHANNEL) || unread_a);
    client.apply(ClientEvent::Account(
        key(2),
        gateway("MESSAGE_CREATE", message),
    ));
    assert!(unread(app(&client, 2), CHANNEL), "b's lobby is unread");
    assert_eq!(unread(app(&client, 1), CHANNEL), unread_a);
    assert_eq!(account_state(app(&client, 1)), a_before);
}

/// `d` with its arrays truncated to their first element.
fn truncated(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().take(1).map(truncated).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| (key.clone(), truncated(value)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// `d` with every id-like string replaced by `id`.
fn with_ids(value: &Value, id: &str) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(|v| with_ids(v, id)).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| {
                    let value = if (key == "id" || key.ends_with("_id")) && value.is_string() {
                        json!(id)
                    } else {
                        with_ids(value, id)
                    };
                    (key.clone(), value)
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

#[test]
fn garbage_for_b_never_panics_and_leaves_a_unchanged() {
    let mut client = two_worlds();
    let a_guilds: Vec<String> = app(&client, 1)
        .guilds
        .by_id
        .keys()
        .map(|id| id.0.to_string())
        .collect();
    for (name, t, d) in gateway_fixtures() {
        let mut variants = vec![truncated(&d)];
        if let Value::Object(map) = &d {
            // Each member missing in turn.
            for missing in map.keys() {
                let mut without = map.clone();
                without.remove(missing);
                variants.push(Value::Object(without));
            }
        }
        for guild in &a_guilds {
            variants.push(with_ids(&d, guild));
        }
        for variant in variants {
            let Ok(event) = GatewayEvent::from_dispatch(&t, variant) else {
                continue;
            };
            let before = account_state(app(&client, 1));
            client.apply(ClientEvent::Account(key(2), CoreEvent::Gateway(event)));
            assert_eq!(
                account_state(app(&client, 1)),
                before,
                "{name} on a2 changed a1"
            );
        }
    }
}

// The historical first-world READY belongs to "charlie", not the "charles" login fixture.
// Deletion eligibility deliberately checks the record and the current user's identity.
fn deletion_ready(ready_fixture: &str, login_fixture: &str) -> CoreEvent {
    let mut ready = payload(ready_fixture);
    let login: Value = serde_json::from_str(login_fixture).expect("login fixture");
    ready["user"] = login["user"].clone();
    gateway("READY", ready)
}

fn assert_deletion_identity(client: &Client, key: AccountKey, fixture: &str) {
    let expected = login_user(fixture).id;
    let record = client.records().iter().find(|record| record.key == key).expect("listed");
    let session = &client.account(key).expect("account").app.session;
    assert_eq!(record.user_id, Some(expected), "record must name the signed-in user");
    assert_eq!(session.user().expect("signed in").id, expected, "READY must match the login");
    assert_eq!(record.instance, session.instance, "session must use the listed installation");
}

fn deletion_worlds() -> Client {
    let mut client = empty_client();
    let a = first_account(&mut client, &first(), LOGIN_CHARLES);
    client.apply(ClientEvent::Account(a, deletion_ready(READY, LOGIN_CHARLES)));
    let (b, _) = add(&mut client, &second(), LOGIN_OTTO);
    client.apply(ClientEvent::Account(b, deletion_ready(SECOND_READY, LOGIN_OTTO)));
    assert_eq!((a, b), (key(1), key(2)));
    assert_deletion_identity(&client, a, LOGIN_CHARLES);
    assert_deletion_identity(&client, b, LOGIN_OTTO);
    client
}

fn deletion_requested(client: &mut Client, owner: AccountKey) -> EffectId {
    use flaxative_core::settings::{AccountAction, SettingsAction};
    client.apply(ClientEvent::Account(
        owner,
        CoreEvent::Gateway(GatewayEvent::GuildDelete {
            id: GUILD,
            unavailable: false,
        }),
    ));
    let action = |step| {
        ClientEvent::Account(
            owner,
            CoreEvent::User(UserAction::Settings(SettingsAction::Account(step))),
        )
    };
    client.apply(action(AccountAction::OpenDelete));
    let effects = client.apply(action(AccountAction::ConfirmDelete));
    effects
        .iter()
        .find_map(|(key, effect)| match effect {
            Effect::Api {
                id,
                req: ApiRequest::DeleteAccount { .. },
                ..
            } if *key == Some(owner) => Some(*id),
            _ => None,
        })
        .expect("confirmed delete request")
}

fn deletion_success(owner: AccountKey) -> ClientEvent {
    ClientEvent::Account(
        owner,
        CoreEvent::Api(ApiResult::AccountDeleted(Default::default())),
    )
}

fn pending_deletion(owner: AccountKey, fixture: &str) -> ClientEvent {
    let mut me = login_user(fixture);
    me.pending_deletion_at = Some("2026-12-30T12:00:00Z".parse().expect("timestamp"));
    ClientEvent::Account(
        owner,
        CoreEvent::Gateway(GatewayEvent::UserUpdate(Box::new(me))),
    )
}

#[test]
fn deletion_gateway_forgets_only_the_own_record_and_ignores_late_success() {
    let mut client = deletion_worlds();
    let a = key(1);
    let b = key(2);
    deletion_requested(&mut client, a);
    let before = account_state(app(&client, 2));
    let foreign = client.apply(pending_deletion(a, LOGIN_DORA));
    assert!(cleared(&foreign, a).is_none());
    assert!(app(&client, 1).session.user().is_some());
    let effects = client.apply(pending_deletion(a, LOGIN_CHARLES));
    assert_eq!(keys(&client), vec![b]);
    assert_eq!(client.front(), Some(b));
    assert_eq!(account_state(app(&client, 2)), before);
    assert!(cleared(&effects, a).is_some());
    assert!(cleared(&effects, b).is_none());
    assert!(requested(&effects, a, &ApiRequest::Logout).is_none());
    assert_eq!(saved(&effects).len(), 1);
    assert!(client.apply(deletion_success(a)).is_empty());
    assert!(client.apply(pending_deletion(a, LOGIN_CHARLES)).is_empty());
}

#[test]
fn server_deletion_of_background_account_preserves_other_accounts_focused_split() {
    use flaxative_core::desktop_tabs::{DesktopTabAction as Tab, DesktopTabSide};
    const NOTES: Snowflake = Snowflake(1_554_296_000_000_000_010);
    let mut client = deletion_worlds();
    let a = key(1);
    let b = key(2);
    client.apply(ClientEvent::Account(
        b,
        CoreEvent::User(UserAction::SelectGuild(Some(GUILD))),
    ));
    client.apply(ClientEvent::Account(
        b,
        CoreEvent::User(UserAction::SelectChannel(CHANNEL)),
    ));
    client.apply(ClientEvent::Client(ClientAction::DesktopTab(Tab::SetEnabled(true))));
    let left = client.machine().settings.as_ref().unwrap().desktop_tabs.active.unwrap();
    client.apply(ClientEvent::Client(ClientAction::DesktopTab(Tab::TogglePin(left))));
    client.apply(ClientEvent::Client(ClientAction::DesktopTab(
        Tab::NavigateOrdinary { account: b, channel: NOTES },
    )));
    let right = client.machine().settings.as_ref().unwrap().desktop_tabs.active.unwrap();
    assert_ne!(right, left);
    client.apply(ClientEvent::Client(ClientAction::DesktopTab(
        Tab::OpenSplit { left, right },
    )));
    client.apply(ClientEvent::Client(ClientAction::DesktopTab(
        Tab::FocusSplit(DesktopTabSide::Right),
    )));
    let before = client.machine().settings.as_ref().unwrap().desktop_tabs.clone();
    assert_eq!(before.split_focus, DesktopTabSide::Right);
    assert!(before.shown_split().is_some());

    let effects = client.apply(pending_deletion(a, LOGIN_CHARLES));
    let after = client.machine().settings.as_ref().unwrap().desktop_tabs.clone();
    assert_eq!(keys(&client), vec![b]);
    assert_eq!(after, before);
    assert!(after.shown_split().is_some());
    assert!(cleared(&effects, b).is_none());
}

#[test]
fn deletion_legacy_success_removes_last_account_without_logout() {
    let mut client = empty_client();
    let a = first_account(&mut client, &first(), LOGIN_CHARLES);
    client.apply(ClientEvent::Account(a, deletion_ready(READY, LOGIN_CHARLES)));
    assert_deletion_identity(&client, a, LOGIN_CHARLES);
    deletion_requested(&mut client, a);
    let effects = client.apply(deletion_success(a));
    assert!(keys(&client).is_empty());
    assert_eq!(client.shown().app.session.instance, first());
    assert!(cleared(&effects, a).is_some());
    assert!(requested(&effects, a, &ApiRequest::Logout).is_none());
    assert!(saved(&effects).last().expect("saved").accounts.is_empty());
}

#[test]
fn deletion_success_after_revocation_is_scoped_to_the_pending_request() {
    let mut client = deletion_worlds();
    let a = key(1);
    deletion_requested(&mut client, a);
    let revoked = client.apply(ClientEvent::Account(
        a,
        CoreEvent::GatewayState(GatewayState::AuthFailed),
    ));
    assert!(cleared(&revoked, a).is_some());
    assert_eq!(keys(&client), vec![a, key(2)]);
    let effects = client.apply(deletion_success(a));
    assert_eq!(keys(&client), vec![key(2)]);
    assert!(cleared(&effects, a).is_none());
    assert!(requested(&effects, a, &ApiRequest::Logout).is_none());
}

#[test]
fn deletion_failure_disable_and_unsolicited_success_keep_the_record() {
    let mut client = deletion_worlds();
    let a = key(1);
    client.apply(deletion_success(a));
    assert!(app(&client, 1).session.user().is_some());
    let id = deletion_requested(&mut client, a);
    client.apply(ClientEvent::Account(
        a,
        CoreEvent::EffectFailed {
            id,
            error: CoreError::Unauthorized,
        },
    ));
    client.apply(deletion_success(a));
    client.apply(ClientEvent::Account(
        key(2),
        CoreEvent::Api(ApiResult::AccountDisabled),
    ));
    assert_eq!(keys(&client), vec![a, key(2)]);
    assert!(app(&client, 2).session.user().is_none());
}

#[test]
fn deletion_gateway_without_local_request_preserves_other_tabs_and_pending_choice() {
    use flaxative_core::desktop_tabs::DesktopTabAction as Tab;
    let mut client = deletion_worlds();
    let a = key(1);
    let b = key(2);
    client.apply(ClientEvent::Client(ClientAction::DesktopTab(
        Tab::SetEnabled(true),
    )));
    for owner in [a, b] {
        client.apply(ClientEvent::Client(ClientAction::BringToFront(owner)));
        if owner == b {
            client.apply(ClientEvent::Client(ClientAction::DesktopTab(Tab::BeginNew)));
        }
        client.apply(ClientEvent::Account(
            owner,
            CoreEvent::User(UserAction::SelectChannel(CHANNEL)),
        ));
    }
    client.apply(ClientEvent::Client(ClientAction::DesktopTab(Tab::BeginNew)));
    let before = client
        .machine()
        .settings
        .as_ref()
        .unwrap()
        .desktop_tabs
        .clone();
    assert!(before.tabs.iter().any(|tab| tab.account == a));
    assert!(before.tabs.iter().any(|tab| tab.account == b));
    assert!(before.pending_new_tab);
    let effects = client.apply(pending_deletion(a, LOGIN_CHARLES));
    let after = client
        .machine()
        .settings
        .as_ref()
        .unwrap()
        .desktop_tabs
        .clone();
    assert_eq!(keys(&client), vec![b]);
    assert!(cleared(&effects, b).is_none());
    assert_eq!(after.active, before.active);
    assert!(after.pending_new_tab);
    assert_eq!(
        after.tabs,
        before
            .tabs
            .into_iter()
            .filter(|tab| tab.account == b)
            .collect::<Vec<_>>()
    );
}

#[test]
fn deletion_success_after_changing_instance_and_back_is_stale() {
    let mut client = deletion_worlds();
    let a = key(1);
    deletion_requested(&mut client, a);
    client.apply(ClientEvent::Account(
        a,
        CoreEvent::GatewayState(GatewayState::AuthFailed),
    ));
    for instance in [second(), first()] {
        client.apply(ClientEvent::Account(
            a,
            CoreEvent::User(UserAction::SetInstance(instance)),
        ));
        client.apply(deletion_success(a));
        assert_eq!(keys(&client), vec![a, key(2)]);
    }
}

#[test]
fn deletion_with_mismatched_ready_identity_keeps_the_record() {
    // Deliberately keep the historic mismatched fixture as a negative control.
    let mut client = two_worlds();
    let a = key(1);
    let recorded = login_user(LOGIN_CHARLES).id;
    let current = app(&client, 1).session.user().expect("signed in").clone();
    let record = client.records().iter().find(|record| record.key == a).expect("listed");
    assert_eq!(record.user_id, Some(recorded));
    assert_ne!(recorded, current.id, "this fixture must have mismatched identities");
    let mut current_pending = current.clone();
    current_pending.pending_deletion_at = Some("2026-12-30T12:00:00Z".parse().expect("timestamp"));
    let before = account_state(app(&client, 2));
    deletion_requested(&mut client, a);
    for event in [
        pending_deletion(a, LOGIN_CHARLES),
        ClientEvent::Account(a, CoreEvent::Gateway(GatewayEvent::UserUpdate(Box::new(current_pending)))),
        deletion_success(a),
    ] {
        let effects = client.apply(event);
        assert_eq!(keys(&client), vec![a, key(2)]);
        let record = client.records().iter().find(|record| record.key == a).expect("listed");
        assert_eq!(record.user_id, Some(recorded));
        assert_eq!(app(&client, 1).session.user().expect("still signed in").id, current.id);
        assert_eq!(account_state(app(&client, 2)), before);
        assert!(cleared(&effects, a).is_none());
        assert!(cleared(&effects, key(2)).is_none());
    }
}

#[test]
fn remove_signs_out_only_that_account() {
    let mut client = two_worlds();
    client.apply(ClientEvent::Client(ClientAction::BringToFront(key(1))));
    let effects = client.apply(ClientEvent::Client(ClientAction::Remove(key(2))));
    // The server's logout, then the token, under its key; then the list without it.
    let logout = requested(&effects, key(2), &ApiRequest::Logout).expect("logged out");
    let clear = cleared(&effects, key(2)).expect("token cleared");
    let lists = saved(&effects);
    let save = effects
        .iter()
        .position(|(_, e)| matches!(e, Effect::Persist(PersistOp::SaveAccounts(_))))
        .expect("saved");
    assert!(logout < clear && clear < save, "{effects:?}");
    assert_eq!(lists.len(), 1);
    assert_eq!(
        lists[0].accounts.iter().map(|r| r.key).collect::<Vec<_>>(),
        vec![key(1)]
    );
    assert_eq!(lists[0].front, Some(key(1)));
    // Nothing for the other account.
    assert!(
        effects.iter().all(|(owner, _)| *owner != Some(key(1))),
        "{effects:?}"
    );
    assert_eq!(keys(&client), vec![key(1)]);
    assert!(client.account(key(2)).is_none());
    assert!(app(&client, 1).session.user().is_some());
    assert_eq!(client.front(), Some(key(1)));
    assert!(client.adding().is_none());
}

#[test]
fn remove_last_shows_login() {
    let mut client = empty_client();
    let a = first_account(&mut client, &second(), LOGIN_OTTO);
    let effects = client.apply(ClientEvent::Client(ClientAction::Remove(a)));
    assert!(requested(&effects, a, &ApiRequest::Logout).is_some());
    assert!(cleared(&effects, a).is_some());
    assert!(client.accounts().is_empty());
    assert_eq!(client.front(), None);
    assert_eq!(client.machine().front, None);
    // The login screen, under a new key, on the instance signed out of.
    let adding = client.adding().expect("the login screen");
    assert_eq!(adding.key, key(2));
    assert_eq!(adding.app.session.instance, second());
    assert!(adding.app.session.user().is_none());
    assert_eq!(client.shown().key, key(2));
    // The list is empty and keeps that instance for the next start (review of Task 15, S1).
    let lists = saved(&effects);
    assert_eq!(lists.len(), 1, "{effects:?}");
    assert!(lists[0].accounts.is_empty());
    assert_eq!(lists[0].last_instance, Some(second()));
    // Back is not possible: there is nothing to go back to.
    client.apply(ClientEvent::Client(ClientAction::CancelAdding));
    assert_eq!(client.adding().map(|a| a.key), Some(key(2)));

    // The next start's login screen is on it.
    let load = ClientLoad {
        machine: machine_settings(),
        stored: lists[0].clone(),
        accounts: Vec::new(),
    };
    let (restarted, _) = Client::from_load(CoreConfig::new(first()), load);
    assert_eq!(restarted.shown().app.session.instance, second());
    // Signing in records an account and forgets that instance.
    let mut restarted = restarted;
    let shown = restarted.shown().key;
    let effects = sign_in(&mut restarted, shown, &second(), LOGIN_OTTO);
    assert_eq!(
        saved(&effects).last().map(|l| l.last_instance.clone()),
        Some(None)
    );
}

/// "Log out" of the account in front (Charles, 2026-11-25): it is signed out and stays,
/// listed and in front (its screen is its login screen with "Remove this account"), with
/// its record; the list is not written, and the other account is untouched.
#[test]
fn logout_signs_out_only_the_front_account_and_keeps_it() {
    let mut client = two_worlds();
    assert_eq!(client.front(), Some(key(2)));
    let effects = client.apply(ClientEvent::Front(CoreEvent::User(UserAction::Logout)));
    assert!(requested(&effects, key(2), &ApiRequest::Logout).is_some());
    assert!(cleared(&effects, key(2)).is_some());
    assert!(requested(&effects, key(1), &ApiRequest::Logout).is_none());
    assert!(
        effects.iter().all(|(owner, _)| *owner != Some(key(1))),
        "{effects:?}"
    );
    assert!(saved(&effects).is_empty(), "{effects:?}");
    assert_eq!(keys(&client), vec![key(1), key(2)]);
    // The front stays on the account signed out of: its login screen.
    assert_eq!(client.front(), Some(key(2)));
    assert_eq!(client.shown().key, key(2));
    assert!(client.adding().is_none());
    assert!(app(&client, 2).session.user().is_none());
    assert!(app(&client, 1).session.user().is_some());
    assert_eq!(client.records()[1].key, key(2));
    assert!(client.records()[1].user_id.is_some());
    let health: Vec<AccountHealth> = client.machine().accounts.iter().map(|b| b.health).collect();
    assert_eq!(health[1], AccountHealth::Rejected);
    assert_ne!(health[0], AccountHealth::Rejected);
}

/// The Accounts tab's "Log out" of an account that is not in front: that account's own
/// logout; the front and the account in front stay as they are.
#[test]
fn log_out_action_signs_out_that_account_only() {
    let mut client = two_worlds();
    let effects = client.apply(ClientEvent::Client(ClientAction::LogOut(key(1))));
    assert!(requested(&effects, key(1), &ApiRequest::Logout).is_some());
    assert!(cleared(&effects, key(1)).is_some());
    assert!(
        effects.iter().all(|(owner, _)| *owner != Some(key(2))),
        "{effects:?}"
    );
    assert!(saved(&effects).is_empty(), "{effects:?}");
    assert_eq!(keys(&client), vec![key(1), key(2)]);
    assert_eq!(client.front(), Some(key(2)));
    assert!(app(&client, 1).session.user().is_none());
    assert!(app(&client, 2).session.user().is_some());
    // Signed out already: a second "Log out" does nothing; one for a key the client does
    // not list does nothing either.
    let effects = client.apply(ClientEvent::Client(ClientAction::LogOut(key(1))));
    assert!(
        effects
            .iter()
            .all(|(_, effect)| !matches!(effect, Effect::Api { .. } | Effect::Persist(_))),
        "{effects:?}"
    );
    let effects = client.apply(ClientEvent::Client(ClientAction::LogOut(key(9))));
    assert!(
        effects
            .iter()
            .all(|(_, effect)| !matches!(effect, Effect::Api { .. } | Effect::Persist(_))),
        "{effects:?}"
    );
    // "Remove account" then forgets it.
    let effects = client.apply(ClientEvent::Client(ClientAction::Remove(key(1))));
    assert!(cleared(&effects, key(1)).is_some());
    assert_eq!(
        saved(&effects)
            .last()
            .map(|list| list.accounts.iter().map(|r| r.key).collect::<Vec<_>>()),
        Some(vec![key(2)])
    );
    assert_eq!(keys(&client), vec![key(2)]);
}

#[test]
fn move_up_and_down_reorders_and_saves() {
    let mut client = two_worlds();
    let (c, _) = add(&mut client, &first(), LOGIN_DORA);
    assert_eq!(keys(&client), vec![key(1), key(2), c]);
    let effects = client.apply(ClientEvent::Client(ClientAction::Move { key: c, up: true }));
    assert_eq!(keys(&client), vec![key(1), c, key(2)]);
    let lists = saved(&effects);
    assert_eq!(lists.len(), 1);
    assert_eq!(
        lists[0].accounts.iter().map(|r| r.key).collect::<Vec<_>>(),
        vec![key(1), c, key(2)]
    );
    client.apply(ClientEvent::Client(ClientAction::Move {
        key: key(1),
        up: false,
    }));
    assert_eq!(keys(&client), vec![c, key(1), key(2)]);
    // Past either end nothing moves and nothing is saved.
    let effects = client.apply(ClientEvent::Client(ClientAction::Move { key: c, up: true }));
    assert!(saved(&effects).is_empty());
    let effects = client.apply(ClientEvent::Client(ClientAction::Move {
        key: key(2),
        up: false,
    }));
    assert!(saved(&effects).is_empty());
    assert_eq!(keys(&client), vec![c, key(1), key(2)]);
    // The briefs follow the rail's order.
    let briefs: Vec<AccountKey> = client.machine().accounts.iter().map(|b| b.key).collect();
    assert_eq!(briefs, vec![c, key(1), key(2)]);
}

#[test]
fn bring_to_front_saves_the_front() {
    let mut client = two_worlds();
    let effects = client.apply(ClientEvent::Client(ClientAction::BringToFront(key(1))));
    assert_eq!(client.front(), Some(key(1)));
    assert_eq!(client.machine().front, Some(key(1)));
    assert_eq!(saved(&effects).last().and_then(|l| l.front), Some(key(1)));
    // A later save writes that front, not the one before (review of Task 14).
    let effects = client.apply(ClientEvent::Client(ClientAction::Move {
        key: key(2),
        up: true,
    }));
    assert_eq!(saved(&effects).last().and_then(|l| l.front), Some(key(1)));
}

fn collapsed_briefs(client: &Client) -> Vec<bool> {
    client
        .machine()
        .accounts
        .iter()
        .map(|b| b.collapsed)
        .collect()
}

/// #1576: collapsing a rail group is kept with the account's record and saved with the
/// list (the machine's), carried to the rail by the briefs; nothing comes to the front.
/// Saying it again saves nothing; an account the client does not list is ignored.
#[test]
fn set_collapsed_keeps_the_group_in_its_record_and_saves() {
    let mut client = two_worlds();
    assert_eq!(client.front(), Some(key(2)));
    assert_eq!(collapsed_briefs(&client), vec![false, false]);

    let effects = client.apply(ClientEvent::Client(ClientAction::SetCollapsed {
        key: key(1),
        collapsed: true,
    }));
    let lists = saved(&effects);
    assert_eq!(lists.len(), 1, "{effects:?}");
    assert_eq!(
        lists[0]
            .accounts
            .iter()
            .map(|r| r.collapsed)
            .collect::<Vec<_>>(),
        vec![true, false]
    );
    assert_eq!(lists[0].front, Some(key(2)), "the front does not move");
    assert_eq!(client.front(), Some(key(2)));
    assert_eq!(collapsed_briefs(&client), vec![true, false]);
    assert!(client.records()[0].collapsed);
    // Every store sees the new briefs (the machine is shared).
    assert!(app(&client, 2).machine.accounts[0].collapsed);
    // Nothing is asked of a server, and the only thing written is the list.
    for (_, effect) in &effects {
        assert!(!matches!(effect, Effect::Api { .. }), "{effect:?}");
        assert!(
            !matches!(effect, Effect::Persist(op) if !matches!(op, PersistOp::SaveAccounts(_))),
            "{effect:?}"
        );
    }

    // Again: nothing to save.
    let effects = client.apply(ClientEvent::Client(ClientAction::SetCollapsed {
        key: key(1),
        collapsed: true,
    }));
    assert!(saved(&effects).is_empty());
    // An account the client does not list.
    let effects = client.apply(ClientEvent::Client(ClientAction::SetCollapsed {
        key: key(9),
        collapsed: true,
    }));
    assert!(saved(&effects).is_empty());

    // Reordering and the record following its user keep it.
    client.apply(ClientEvent::Client(ClientAction::Move {
        key: key(2),
        up: true,
    }));
    assert_eq!(collapsed_briefs(&client), vec![false, true]);

    // Expanding saves it open.
    let effects = client.apply(ClientEvent::Client(ClientAction::SetCollapsed {
        key: key(1),
        collapsed: false,
    }));
    let lists = saved(&effects);
    assert_eq!(lists.len(), 1);
    assert!(lists[0].accounts.iter().all(|r| !r.collapsed));
    assert_eq!(collapsed_briefs(&client), vec![false, false]);
}

/// #1576: navigating the front account into a community of its collapsed group opens the
/// group (saved, as a press on its label), so the selection always shows; so does bringing
/// forward an account whose community is selected. A DM, the label's own press and what is
/// not navigation leave it collapsed.
#[test]
fn navigating_into_a_collapsed_group_opens_it() {
    let mut client = two_worlds();
    let set = |client: &mut Client, n: u32, collapsed: bool| {
        client.apply(ClientEvent::Client(ClientAction::SetCollapsed {
            key: key(n),
            collapsed,
        }))
    };
    // a2 in front, on its DMs, collapsed: a DM does not open it.
    client.apply(ClientEvent::Account(
        key(2),
        CoreEvent::User(UserAction::SelectGuild(None)),
    ));
    set(&mut client, 2, true);
    let effects = client.apply(ClientEvent::Account(
        key(2),
        CoreEvent::User(UserAction::SelectGuild(None)),
    ));
    assert!(saved(&effects).is_empty());
    assert_eq!(collapsed_briefs(&client), vec![false, true]);

    // Into its community (a click, a keybind, the quick switcher are this action).
    let effects = client.apply(ClientEvent::Account(
        key(2),
        CoreEvent::User(UserAction::OpenGuild(GUILD)),
    ));
    let lists = saved(&effects);
    assert_eq!(lists.len(), 1, "{effects:?}");
    assert!(!lists[0].accounts[1].collapsed);
    assert_eq!(collapsed_briefs(&client), vec![false, false]);

    // Collapsing it with the community selected keeps it so; what is not navigation too.
    set(&mut client, 2, true);
    assert_eq!(collapsed_briefs(&client), vec![false, true]);
    let effects = client.apply(ClientEvent::Account(
        key(2),
        CoreEvent::User(UserAction::DraftChanged {
            channel_id: CHANNEL,
            text: "hm".to_owned(),
        }),
    ));
    assert!(saved(&effects).is_empty());
    assert_eq!(collapsed_briefs(&client), vec![false, true]);

    // a1, not in front, opens a community: it is not shown, so its group stays collapsed;
    // brought to the front, the selection shows and the group opens.
    set(&mut client, 1, true);
    client.apply(ClientEvent::Account(
        key(1),
        CoreEvent::User(UserAction::OpenGuild(GUILD)),
    ));
    assert_eq!(collapsed_briefs(&client), vec![true, true]);
    let effects = client.apply(ClientEvent::Client(ClientAction::BringToFront(key(1))));
    assert_eq!(client.front(), Some(key(1)));
    assert!(
        saved(&effects)
            .last()
            .is_some_and(|list| !list.accounts[0].collapsed)
    );
    assert_eq!(collapsed_briefs(&client), vec![false, true]);
}

/// #1576: a client loaded with a collapsed record starts with that group collapsed: the
/// state survives a restart through the saved list.
#[test]
fn collapsed_group_is_restored_at_start() {
    let mut client = two_worlds();
    let effects = client.apply(ClientEvent::Client(ClientAction::SetCollapsed {
        key: key(2),
        collapsed: true,
    }));
    let stored = saved(&effects).pop().expect("the list is saved");

    let load = ClientLoad {
        machine: machine_settings(),
        stored,
        accounts: Vec::new(),
    };
    let restarted = Client::from_load(CoreConfig::new(first()), load).0;
    assert_eq!(collapsed_briefs(&restarted), vec![false, true]);
    assert!(restarted.records()[1].collapsed);
    assert_eq!(restarted.front(), Some(key(2)));
}

/// #1576: a removed account takes its collapsed state with its record; added again it
/// starts open.
#[test]
fn a_removed_accounts_collapse_goes_with_it() {
    let mut client = two_worlds();
    client.apply(ClientEvent::Client(ClientAction::SetCollapsed {
        key: key(1),
        collapsed: true,
    }));
    client.apply(ClientEvent::Client(ClientAction::Remove(key(1))));
    let (again, effects) = add(&mut client, &first(), LOGIN_CHARLES);
    assert_ne!(again, key(1));
    let lists = saved(&effects);
    assert!(
        lists
            .last()
            .expect("the list is saved")
            .accounts
            .iter()
            .all(|r| !r.collapsed)
    );
    assert_eq!(collapsed_briefs(&client), vec![false, false]);
}

/// `a2` (`otto`) with a draft, its token refused by the gateway.
fn rejected() -> Client {
    let mut client = two_worlds();
    client.apply(ClientEvent::Account(
        key(2),
        CoreEvent::User(UserAction::DraftChanged {
            channel_id: CHANNEL,
            text: "half a thought".to_owned(),
        }),
    ));
    let effects = client.apply(ClientEvent::Account(
        key(2),
        CoreEvent::GatewayState(GatewayState::AuthFailed),
    ));
    assert!(saved(&effects).is_empty(), "{effects:?}");
    client
}

#[test]
fn rejected_token_keeps_the_account_and_its_data() {
    let client = rejected();
    assert_eq!(keys(&client), vec![key(1), key(2)]);
    let b = app(&client, 2);
    assert!(b.session.user().is_none());
    assert_eq!(health(b), AccountHealth::Rejected);
    assert_eq!(client.machine().accounts[1].health, AccountHealth::Rejected);
    assert_eq!(b.session.instance, second());
    assert!(b.local.is_some(), "its half of the settings stays");
    // The other account is not affected.
    assert!(app(&client, 1).session.user().is_some());
    assert_ne!(client.machine().accounts[0].health, AccountHealth::Rejected);
}

/// Plan Task 21: the snapshot the UI draws carries the records, so the rejected account's
/// login screen can prefill who it was signed in as.
#[test]
fn snapshot_carries_the_records_of_a_rejected_account() {
    let client = rejected();
    let snapshot = client.snapshot();
    assert_eq!(snapshot.records, client.records());
    let b = snapshot.record(key(2)).expect("a2's record");
    assert_eq!(b.username.as_deref(), Some("otto"));
    assert_eq!(b.instance, second());
    assert!(snapshot.record(key(9)).is_none());
}

#[test]
fn relogin_as_same_user_is_accepted_into_the_account() {
    let mut client = rejected();
    let effects = sign_in(&mut client, key(2), &second(), LOGIN_OTTO);
    assert_eq!(keys(&client), vec![key(1), key(2)]);
    assert!(client.adding().is_none());
    assert!(app(&client, 2).session.user().is_some());
    for (owner, effect) in &effects {
        if matches!(
            effect,
            Effect::ConnectGateway { .. } | Effect::Persist(PersistOp::SaveToken(_))
        ) {
            assert_eq!(*owner, Some(key(2)), "{effect:?}");
        }
    }
    // Nothing new is recorded.
    for list in saved(&effects) {
        assert_eq!(list.accounts.len(), 2);
    }
}

#[test]
fn relogin_as_another_user_adds_instead_of_replacing() {
    let mut client = rejected();
    let local_before = app(&client, 2).local.clone();
    let record_before = client.machine().accounts[1].clone();
    // `charles` on `a2`'s login screen, on the second world: another user there.
    let effects = sign_in(&mut client, key(2), &second(), LOGIN_CHARLES);
    let c = key(3);
    assert_eq!(keys(&client), vec![key(1), key(2), c]);
    assert_eq!(client.front(), Some(c));
    assert!(app(&client, 3).session.user().is_some());
    // The rejected account and its data are as they were (its login screen aside).
    let b = app(&client, 2);
    assert!(b.session.user().is_none());
    assert_eq!(b.local, local_before);
    assert_eq!(client.machine().accounts[1].key, record_before.key);
    assert_eq!(record_before.label, "localhost:4568");
    // Two accounts on that origin now: each is called by its user.
    assert_eq!(client.machine().accounts[1].label, "otto");
    assert_eq!(client.machine().accounts[2].label, "charles");
    // The new account's token, gateway and record are its own.
    for (owner, effect) in &effects {
        if matches!(
            effect,
            Effect::ConnectGateway { .. }
                | Effect::Persist(PersistOp::SaveToken(_) | PersistOp::RekeyToken { .. })
        ) {
            assert_eq!(*owner, Some(c), "{effect:?}");
        }
    }
    let lists = saved(&effects);
    let last = lists.last().expect("saved");
    let otto = login_user(LOGIN_OTTO);
    let charles = login_user(LOGIN_CHARLES);
    assert_eq!(
        last.accounts[1].user_id,
        Some(otto.id),
        "a2's record is kept"
    );
    assert_eq!(last.accounts[2].key, c);
    assert_eq!(last.accounts[2].user_id, Some(charles.id));
    assert_eq!(last.accounts[2].instance, second());
    // Nothing of a2's half follows into the new account.
    let new = app(&client, 3).local.as_ref().expect("its half");
    assert!(new.drafts.is_empty());
}

#[test]
fn removing_the_only_account_being_added_keeps_the_login_screen() {
    // Review of plan Task 16: as "Back", removing the account being added with no account
    // listed leaves the login screen; a client always has an account or one being added.
    let mut client = empty_client();
    let adding = client.shown().key;
    let effects = client.apply(ClientEvent::Client(ClientAction::Remove(adding)));
    assert!(saved(&effects).is_empty(), "{effects:?}");
    assert_eq!(client.adding().map(|a| a.key), Some(adding));
    assert_eq!(client.shown().key, adding);
    // Removing it next to a listed account cancels it, as before.
    let mut client = two_worlds();
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: None,
    }));
    let adding = client.adding().expect("an account is being added").key;
    client.apply(ClientEvent::Client(ClientAction::Remove(adding)));
    assert!(client.adding().is_none());
    assert_eq!(keys(&client), vec![key(1), key(2)]);
}

#[test]
fn a_rejected_account_keeps_its_mark_until_it_signs_in_again() {
    // Review of plan Task 16 (spec §6.4, §10.2): a listed account whose record names a user
    // but which is signed out is rejected, also after a restart.
    let record_of = |n: u32, instance: &Url, user: Option<&UserPrivate>| AccountRecord {
        key: key(n),
        instance: instance.clone(),
        user_id: user.map(|user| user.id),
        username: user.map(|user| user.username.clone()),
        avatar: None,
        collapsed: false,
    };
    let kept = |n: u32, instance: &Url, token: bool| LoadedAccount {
        key: key(n),
        token: token.then(|| SecretString::from("flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0")),
        local: AccountLocal::new(instance.clone()),
        cached_ready: None,
        token_unreadable: false,
    };
    let charles = login_user(LOGIN_CHARLES);
    let otto = login_user(LOGIN_OTTO);
    let load = ClientLoad {
        machine: machine_settings(),
        stored: AccountsStored {
            accounts: vec![
                record_of(1, &first(), Some(&charles)),
                record_of(2, &second(), Some(&otto)),
            ],
            front: Some(key(1)),
            next_key: 3,
            last_instance: None,
        },
        accounts: vec![kept(1, &first(), true), kept(2, &second(), false)],
    };
    let (mut client, _) = Client::from_load(CoreConfig::new(first()), load);
    let healths = |client: &Client| -> Vec<AccountHealth> {
        client.machine().accounts.iter().map(|b| b.health).collect()
    };
    assert_eq!(
        healths(&client),
        vec![AccountHealth::Connecting, AccountHealth::Rejected]
    );
    // A login on its screen keeps the mark until it succeeds.
    let mut steps = vec![
        CoreEvent::User(UserAction::SubmitLogin {
            login: "someone@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        }),
        CoreEvent::Api(ApiResult::Discover(well_known(&second()))),
    ];
    for event in steps.drain(..) {
        client.apply(ClientEvent::Account(key(2), event));
        assert_eq!(healths(&client)[1], AccountHealth::Rejected);
    }
    client.apply(ClientEvent::Account(
        key(2),
        CoreEvent::Api(ApiResult::Login(login(LOGIN_OTTO))),
    ));
    assert!(app(&client, 2).session.user().is_some());
    assert_eq!(healths(&client)[1], AccountHealth::Connecting);
}

#[test]
fn signing_in_again_after_auth_failed_is_not_rejected() {
    // Review of plan Task 16: the gateway's `AuthFailed` of the rejected session is not the
    // new one's.
    let mut client = rejected();
    sign_in(&mut client, key(2), &second(), LOGIN_OTTO);
    assert_eq!(health(app(&client, 2)), AccountHealth::Connecting);
    assert_eq!(
        client.machine().accounts[1].health,
        AccountHealth::Connecting
    );
    // Another user on its screen: the new account is not rejected either, and a2 still is.
    let mut client = rejected();
    sign_in(&mut client, key(2), &second(), LOGIN_CHARLES);
    assert_eq!(health(app(&client, 3)), AccountHealth::Connecting);
    let healths: Vec<AccountHealth> = client.machine().accounts.iter().map(|b| b.health).collect();
    assert_eq!(
        healths[1..],
        [AccountHealth::Rejected, AccountHealth::Connecting]
    );
}

#[test]
fn relogin_as_a_user_signed_in_elsewhere_fronts_that_account() {
    let mut client = rejected();
    client.apply(ClientEvent::Client(ClientAction::BringToFront(key(2))));
    // `charles` of the first world, on a2's login screen pointed at the first world.
    let effects = sign_in(&mut client, key(2), &first(), LOGIN_CHARLES);
    assert_eq!(keys(&client), vec![key(1), key(2)]);
    assert_eq!(client.front(), Some(key(1)));
    assert!(app(&client, 2).session.user().is_none());
    assert!(
        !effects.iter().any(|(_, e)| matches!(
            e,
            Effect::ConnectGateway { .. } | Effect::Persist(PersistOp::SaveToken(_))
        )),
        "{effects:?}"
    );
}

#[test]
fn a_record_takes_a_login_only_on_its_own_base_url() {
    // The same user id on the same origin under another path may be another installation's
    // (#29): refused, and the record stays on its own.
    let mut client = rejected();
    let with_path = Url::parse("http://localhost:4568/app").expect("url");
    sign_in(&mut client, key(2), &with_path, LOGIN_OTTO);
    assert_eq!(keys(&client), vec![key(1), key(2)]);
    assert!(app(&client, 2).session.user().is_none());
    assert_eq!(client.records()[1].instance, second());

    sign_in(&mut client, key(2), &second(), LOGIN_OTTO);
    assert_eq!(keys(&client), vec![key(1), key(2)]);
    assert!(app(&client, 2).session.user().is_some());
}

#[test]
fn labels_are_hosts_without_www() {
    let records = [
        record(1, "https://www.example.org/", None),
        record(2, "https://chat.example.net/", None),
    ];
    assert_eq!(
        group_label(&records, key(1)),
        ("example.org".to_owned(), None)
    );
    assert_eq!(
        group_label(&records, key(2)),
        ("chat.example.net".to_owned(), None)
    );
    // In the client: the briefs of the two worlds.
    let client = two_worlds();
    let labels: Vec<(String, Option<String>)> = client
        .machine()
        .accounts
        .iter()
        .map(|b| (b.label.clone(), b.tooltip.clone()))
        .collect();
    assert_eq!(
        labels,
        vec![
            ("127.0.0.1:4567".to_owned(), None),
            ("localhost:4568".to_owned(), None)
        ]
    );
}

fn record(n: u32, instance: &str, username: Option<&str>) -> AccountRecord {
    AccountRecord {
        key: key(n),
        instance: Url::parse(instance).expect("url"),
        user_id: None,
        username: username.map(str::to_owned),
        avatar: None,
        collapsed: false,
    }
}

#[test]
fn labels_are_usernames_when_two_share_an_origin() {
    let records = [
        record(1, "https://www.example.org/", Some("ada")),
        record(2, "https://www.example.org/other", Some("bob")),
        record(3, "https://example.net/", Some("cyd")),
    ];
    assert_eq!(
        group_label(&records, key(1)),
        ("ada".to_owned(), Some("example.org".to_owned()))
    );
    assert_eq!(
        group_label(&records, key(2)),
        ("bob".to_owned(), Some("example.org".to_owned()))
    );
    assert_eq!(
        group_label(&records, key(3)),
        ("example.net".to_owned(), None)
    );
    // In the client: charles and dora on the first world.
    let mut client = empty_client();
    first_account(&mut client, &first(), LOGIN_CHARLES);
    add(&mut client, &first(), LOGIN_DORA);
    let labels: Vec<(String, Option<String>)> = client
        .machine()
        .accounts
        .iter()
        .map(|b| (b.label.clone(), b.tooltip.clone()))
        .collect();
    assert_eq!(
        labels,
        vec![
            ("charles".to_owned(), Some("127.0.0.1:4567".to_owned())),
            ("dora".to_owned(), Some("127.0.0.1:4567".to_owned()))
        ]
    );
}

#[test]
fn same_host_other_port_is_two_labels_by_host_and_port() {
    let records = [
        record(1, "http://127.0.0.1:4567/", Some("ada")),
        record(2, "http://127.0.0.1:4569/", Some("bob")),
    ];
    assert_eq!(
        group_label(&records, key(1)),
        ("127.0.0.1:4567".to_owned(), None)
    );
    assert_eq!(
        group_label(&records, key(2)),
        ("127.0.0.1:4569".to_owned(), None)
    );
}

#[test]
fn health_follows_gateway_states() {
    let other_port = Url::parse("http://127.0.0.1:4569/").expect("url");
    let record_of = |n: u32, instance: &Url| AccountRecord {
        key: key(n),
        instance: instance.clone(),
        user_id: None,
        username: None,
        avatar: None,
        collapsed: false,
    };
    let kept = |n: u32, instance: &Url| LoadedAccount {
        key: key(n),
        token: Some(SecretString::from(
            "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0",
        )),
        local: AccountLocal::new(instance.clone()),
        cached_ready: None,
        token_unreadable: false,
    };
    let load = ClientLoad {
        machine: machine_settings(),
        stored: AccountsStored {
            accounts: vec![record_of(1, &first()), record_of(2, &other_port)],
            front: Some(key(1)),
            next_key: 3,
            last_instance: None,
        },
        accounts: vec![kept(1, &first()), kept(2, &other_port)],
    };
    let (mut client, effects) = Client::from_load(CoreConfig::new(first()), load);
    let briefs = |client: &Client| -> Vec<AccountHealth> {
        client.machine().accounts.iter().map(|b| b.health).collect()
    };
    // Both check their stored token.
    assert_eq!(
        briefs(&client),
        vec![AccountHealth::Connecting, AccountHealth::Connecting]
    );
    // a2's instance cannot be reached: the existing network-failure state.
    let discover = effects
        .iter()
        .find_map(|(owner, effect)| match effect {
            Effect::Api {
                id,
                req: ApiRequest::Discover,
            } if *owner == Some(key(2)) => Some(*id),
            _ => None,
        })
        .expect("a2 discovers");
    client.apply(ClientEvent::Account(
        key(2),
        CoreEvent::EffectFailed {
            id: discover,
            error: CoreError::Network("connection refused".to_owned()),
        },
    ));
    assert_eq!(health(app(&client, 2)), AccountHealth::Unreachable);
    // a1 signs in: connecting until the gateway's session is live.
    client.apply(ClientEvent::Account(
        key(1),
        CoreEvent::Api(ApiResult::Discover(well_known(&first()))),
    ));
    client.apply(ClientEvent::Account(
        key(1),
        CoreEvent::Api(ApiResult::Me(Box::new(login_user(LOGIN_CHARLES)))),
    ));
    assert_eq!(health(app(&client, 1)), AccountHealth::Connecting);
    let state = |client: &mut Client, state: GatewayState| {
        client.apply(ClientEvent::Account(key(1), CoreEvent::GatewayState(state)));
    };
    state(&mut client, GatewayState::Connecting);
    assert_eq!(health(app(&client, 1)), AccountHealth::Connecting);
    state(
        &mut client,
        GatewayState::Ready {
            session_id: "s".to_owned(),
        },
    );
    assert_eq!(health(app(&client, 1)), AccountHealth::Online);
    assert_eq!(
        briefs(&client),
        vec![AccountHealth::Online, AccountHealth::Unreachable]
    );
    state(&mut client, GatewayState::Reconnecting);
    assert_eq!(health(app(&client, 1)), AccountHealth::Connecting);
    state(&mut client, GatewayState::AuthFailed);
    assert_eq!(health(app(&client, 1)), AccountHealth::Rejected);
    assert_eq!(
        briefs(&client),
        vec![AccountHealth::Rejected, AccountHealth::Unreachable]
    );
}

#[test]
fn five_accounts_have_unique_keys_and_ids() {
    let mut client = empty_client();
    let mut effects = Vec::new();
    let a = client.shown().key;
    effects.extend(sign_in(&mut client, a, &first(), LOGIN_CHARLES));
    let third = Url::parse("http://127.0.0.1:4569/").expect("url");
    let fourth = Url::parse("http://localhost:4567/").expect("url");
    for (instance, fixture) in [
        (first(), LOGIN_DORA),
        (second(), LOGIN_OTTO),
        (third, LOGIN_CHARLES),
        (fourth, LOGIN_OTTO),
    ] {
        let (_, more) = add(&mut client, &instance, fixture);
        effects.extend(more);
    }
    assert_eq!(keys(&client), (1..=5).map(key).collect::<Vec<_>>());
    let list = saved(&effects).pop().expect("saved");
    let identities: BTreeSet<(String, Option<Snowflake>)> = list
        .accounts
        .iter()
        .map(|r| (r.instance.origin().ascii_serialization(), r.user_id))
        .collect();
    assert_eq!(identities.len(), 5, "{identities:?}");
    assert_eq!(list.next_key, 6);
    // Every account's requests and timers have ids of their own.
    let mut ids = BTreeSet::new();
    for (_, effect) in &effects {
        let id = match effect {
            Effect::Api {
                id: EffectId(id), ..
            } => *id,
            Effect::Schedule {
                id: TimerId(id), ..
            } => *id,
            _ => continue,
        };
        assert!(ids.insert(id), "id {id} handed out twice: {effects:?}");
    }
    assert!(ids.len() >= 5);
}

#[test]
fn two_accounts_never_share_an_effect_id() {
    // Review of PR #1344: ids come from the client's one counter, not each store's.
    let mut client = two_worlds();
    let mut ids = Vec::new();
    for account in [key(1), key(2), key(1), key(2)] {
        let effects = client.apply(ClientEvent::Account(
            account,
            CoreEvent::User(UserAction::DraftChanged {
                channel_id: CHANNEL,
                text: "typing".to_owned(),
            }),
        ));
        for (_, effect) in effects {
            match effect {
                Effect::Api {
                    id: EffectId(id), ..
                }
                | Effect::Schedule {
                    id: TimerId(id), ..
                } => ids.push(id),
                _ => {}
            }
        }
    }
    let unique: BTreeSet<u64> = ids.iter().copied().collect();
    assert_eq!(unique.len(), ids.len(), "{ids:?}");
}

#[test]
fn keys_are_never_reused_after_remove() {
    let mut client = two_worlds();
    client.apply(ClientEvent::Client(ClientAction::Remove(key(2))));
    let (c, _) = add(&mut client, &second(), LOGIN_OTTO);
    assert_eq!(c, key(3));
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: None,
    }));
    client.apply(ClientEvent::Client(ClientAction::CancelAdding));
    let (d, effects) = add(&mut client, &first(), LOGIN_DORA);
    assert_eq!(d, key(5));
    assert_eq!(keys(&client), vec![key(1), c, d]);
    assert_eq!(saved(&effects).pop().map(|l| l.next_key), Some(6));
}

#[test]
fn a_timer_of_a_removed_account_goes_to_the_account_shown() {
    // Review of PR #1347: a machine timer set through an account removed since (the
    // updater's check, the rejoin's expiry) is not lost.
    let mut client = two_worlds();
    client.apply(ClientEvent::Client(ClientAction::Remove(key(2))));
    let before = app(&client, 1).account_events_applied();
    client.apply(ClientEvent::Account(
        key(2),
        CoreEvent::Timer(TimerId(9_999)),
    ));
    assert_eq!(app(&client, 1).account_events_applied(), before + 1);
    // Any other event for it is dropped.
    client.apply(ClientEvent::Account(
        key(2),
        CoreEvent::GatewayState(GatewayState::Connecting),
    ));
    assert_eq!(app(&client, 1).account_events_applied(), before + 1);
}

#[test]
fn the_account_being_added_hosts_a_machine_event() {
    let mut client = two_worlds();
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: None,
    }));
    let adding = client.adding().expect("adding").key;
    client.apply(ClientEvent::Machine(CoreEvent::Idle(
        flaxative_core::IdleState {
            idle_for: Duration::from_secs(60),
        },
    )));
    assert_eq!(client.machine().idle_for, Duration::from_secs(60));
    for account in [key(1), key(2), adding] {
        let app = &client.account(account).expect("account").app;
        assert!(Arc::ptr_eq(&app.machine, client.machine()), "{account}");
    }
    // The account being added reads the client's clock too (review of PR #1348).
    let clock = flaxative_core::notif_settings::Clock::Fixed(
        fluxer_proto::Timestamp::from_unix_millis(1_795_287_600_000).expect("timestamp"),
    );
    client.set_clock(clock);
    assert_eq!(
        client.adding().expect("adding").app.notif_settings.clock(),
        clock
    );
}

#[test]
fn removing_b_keeps_the_microphone_test_of_a() {
    // Review of PR #1347 (#1345): another account's logout does not stop the machine's
    // microphone test or reset push-to-talk.
    let mut client = two_worlds();
    client.apply(ClientEvent::Client(ClientAction::BringToFront(key(1))));
    client.apply(ClientEvent::Front(CoreEvent::User(
        UserAction::OpenSettings(None),
    )));
    client.apply(ClientEvent::Front(CoreEvent::User(
        UserAction::StartMicTest,
    )));
    assert!(client.machine().voice.mic_test);
    let transmit = format!("{:?}", client.machine().voice.transmit);
    client.apply(ClientEvent::Client(ClientAction::Remove(key(2))));
    assert!(client.machine().voice.mic_test, "a's test runs on");
    assert_eq!(format!("{:?}", client.machine().voice.transmit), transmit);
    // The front account's own sign-out ends it.
    client.apply(ClientEvent::Front(CoreEvent::User(UserAction::Logout)));
    assert!(!client.machine().voice.mic_test);
}

// ---- the command line's instance (#1360; spec §6.3, §6.4, §10) ----------------------------

/// Every `Persist` effect among `effects` of account `owner`.
fn persisted_by(effects: &Out, owner: AccountKey) -> Vec<String> {
    effects
        .iter()
        .filter(|(key, effect)| *key == Some(owner) && matches!(effect, Effect::Persist(_)))
        .map(|(_, effect)| format!("{effect:?}"))
        .collect()
}

#[test]
fn the_command_line_instance_fronts_the_account_on_it() {
    let mut client = two_worlds();
    let records = client.records().to_vec();
    assert_eq!(client.front(), Some(key(2)));
    let effects = client.apply(ClientEvent::Client(ClientAction::StartOn {
        instance: first(),
    }));
    assert_eq!(client.front(), Some(key(1)));
    assert!(client.adding().is_none());
    assert_eq!(keys(&client), vec![key(1), key(2)]);
    // Only the front is saved: no record moves or changes.
    let lists = saved(&effects);
    assert!(!lists.is_empty(), "the front is saved: {effects:?}");
    for list in lists {
        assert_eq!(list.accounts, records);
        assert_eq!(list.front, Some(key(1)));
    }
    assert!(persisted_by(&effects, key(2)).is_empty(), "{effects:?}");
}

#[test]
fn the_command_line_instance_without_an_account_starts_adding_there() {
    // A client whose one account (`charles`) is on the first world, started on the second.
    let mut client = empty_client();
    let a = first_account(&mut client, &first(), LOGIN_CHARLES);
    client.apply(ClientEvent::Account(a, gateway("READY", payload(READY))));
    let records = client.records().to_vec();
    let mut effects = client.apply(ClientEvent::Client(ClientAction::StartOn {
        instance: second(),
    }));
    // As "Add an account" with the instance prefilled: the first account stays listed, in
    // front behind the login screen, signed in.
    let adding = client.adding().expect("an account being added").key;
    assert_eq!(adding, key(2));
    assert_eq!(client.shown().key, adding);
    assert_eq!(
        client.adding().expect("adding").app.session.instance,
        second()
    );
    assert_eq!(keys(&client), vec![a]);
    assert_eq!(client.front(), Some(a));
    assert!(app(&client, 1).session.user().is_some());
    assert!(saved(&effects).is_empty(), "{effects:?}");

    // Signed in there: a second account; the first one's record, token and files untouched.
    effects.extend(sign_in(&mut client, adding, &second(), LOGIN_OTTO));
    assert_eq!(keys(&client), vec![a, adding]);
    assert_eq!(client.front(), Some(adding));
    assert!(persisted_by(&effects, a).is_empty(), "{effects:?}");
    let last = saved(&effects).pop().expect("the list is saved");
    assert_eq!(last.accounts[0], records[0]);
    assert_eq!(last.accounts[1].key, adding);
    assert_eq!(last.accounts[1].instance, second());
}

#[test]
fn the_command_line_instance_then_the_first_instance_as_the_same_user_fronts_it() {
    // #1360: picking the original instance back on that login screen and signing in as the
    // same user brings the recorded account to the front; nothing of it is removed.
    let mut client = empty_client();
    let a = first_account(&mut client, &first(), LOGIN_CHARLES);
    client.apply(ClientEvent::Account(a, gateway("READY", payload(READY))));
    let records = client.records().to_vec();
    let mut effects = client.apply(ClientEvent::Client(ClientAction::StartOn {
        instance: second(),
    }));
    let adding = client.adding().expect("adding").key;
    effects.extend(sign_in(&mut client, adding, &first(), LOGIN_CHARLES));
    assert!(client.adding().is_none());
    assert_eq!(keys(&client), vec![a]);
    assert_eq!(client.front(), Some(a));
    assert!(app(&client, 1).session.user().is_some());
    assert!(persisted_by(&effects, a).is_empty(), "{effects:?}");
    // The given-up login stores no token (its half, kept in memory only, names no file: the
    // list never named it).
    assert!(
        !persisted_by(&effects, adding)
            .iter()
            .any(|op| op.contains("Token")),
        "{effects:?}"
    );
    for list in saved(&effects) {
        assert_eq!(list.accounts, records);
    }
}

#[test]
fn the_command_line_instance_never_moves_a_record_without_a_user() {
    // #1360 (N5): a record that names no user yet (an upgraded install with no cached READY)
    // stays on its instance, with its token; an account is being added on the given one.
    let record = AccountRecord {
        key: key(1),
        instance: first(),
        user_id: None,
        username: None,
        avatar: None,
        collapsed: false,
    };
    let load = ClientLoad {
        machine: machine_settings(),
        stored: AccountsStored {
            accounts: vec![record.clone()],
            front: Some(key(1)),
            next_key: 2,
            last_instance: None,
        },
        accounts: vec![LoadedAccount {
            key: key(1),
            token: Some(SecretString::from("flx_first_world_token")),
            local: AccountLocal::new(first()),
            cached_ready: None,
            token_unreadable: false,
        }],
    };
    let (mut client, _) = Client::from_load(CoreConfig::new(first()), load);
    let effects = client.apply(ClientEvent::Client(ClientAction::StartOn {
        instance: second(),
    }));
    assert_eq!(client.records(), [record]);
    assert_eq!(app(&client, 1).session.instance, first());
    assert!(app(&client, 1).session.token().is_some());
    assert_eq!(
        client.adding().expect("adding").app.session.instance,
        second()
    );
    assert!(saved(&effects).is_empty(), "{effects:?}");
    assert!(persisted_by(&effects, key(1)).is_empty(), "{effects:?}");
}

#[test]
fn the_command_line_instance_of_the_account_being_added_keeps_it() {
    // No account listed: the login screen is on the given instance already (storage names it
    // as the last instance); nothing is discarded or started anew.
    let mut client = empty_client();
    let adding = client.shown().key;
    let effects = client.apply(ClientEvent::Client(ClientAction::StartOn {
        instance: first(),
    }));
    assert_eq!(client.adding().map(|adding| adding.key), Some(adding));
    assert!(effects.is_empty(), "{effects:?}");
    // On another instance, the login screen moves there.
    client.apply(ClientEvent::Client(ClientAction::StartOn {
        instance: second(),
    }));
    assert_eq!(
        client.adding().expect("adding").app.session.instance,
        second()
    );
    assert!(keys(&client).is_empty());
}

#[test]
fn a_relogin_as_another_user_writes_nothing_under_the_rejected_account() {
    // #1359: after a rejection, a login as another user on that account's login screen
    // becomes a new account; every write of that login (token, half, cache) is the new
    // account's, so storage files none of it under the rejected account's key.
    let mut client = rejected();
    let mut effects = sign_in(&mut client, key(2), &second(), LOGIN_CHARLES);
    let c = key(3);
    effects.extend(client.apply(ClientEvent::Account(
        c,
        gateway("READY", payload(SECOND_READY)),
    )));
    effects.extend(client.apply(ClientEvent::Account(
        c,
        CoreEvent::User(UserAction::DraftChanged {
            channel_id: CHANNEL,
            text: "a new user's draft".to_owned(),
        }),
    )));
    assert!(persisted_by(&effects, key(2)).is_empty(), "{effects:?}");
    let own = persisted_by(&effects, c);
    for wanted in ["SaveToken", "RekeyToken", "CacheReady"] {
        assert!(
            own.iter().any(|op| op.contains(wanted)),
            "{wanted}: {own:?}"
        );
    }
    let last = saved(&effects).pop().expect("saved");
    assert_eq!(last.accounts[1].user_id, Some(login_user(LOGIN_OTTO).id));
}

#[test]
fn the_command_line_instance_is_picked_on_a_login_screen_without_a_user_or_token() {
    // An upgraded install that was signed out (a record without a user, no token) is only a
    // login screen: the instance is picked on it, as the one-account build did, rather than
    // leaving an empty account behind an account being added.
    let load = ClientLoad {
        machine: machine_settings(),
        stored: AccountsStored {
            accounts: vec![AccountRecord {
                key: key(1),
                instance: first(),
                user_id: None,
                username: None,
                avatar: None,
                collapsed: false,
            }],
            front: Some(key(1)),
            next_key: 2,
            last_instance: None,
        },
        accounts: Vec::new(),
    };
    let (mut client, _) = Client::from_load(CoreConfig::new(first()), load);
    client.apply(ClientEvent::Client(ClientAction::StartOn {
        instance: second(),
    }));
    assert!(client.adding().is_none());
    assert_eq!(app(&client, 1).session.instance, second());
    assert_eq!(client.records()[0].instance, second());
    // Its login there fills that record.
    let effects = sign_in(&mut client, key(1), &second(), LOGIN_OTTO);
    assert_eq!(keys(&client), vec![key(1)]);
    let last = saved(&effects).pop().expect("saved");
    assert_eq!(last.accounts[0].instance, second());
    assert_eq!(last.accounts[0].user_id, Some(login_user(LOGIN_OTTO).id));
}

/// An upgraded install signed out on the first world: record 1 names no user and has no
/// token, but its half holds a draft and a trusted domain (review of #1408, F1).
fn signed_out_upgrade_with_data() -> Client {
    let mut local = AccountLocal::new(first());
    local
        .drafts
        .insert(CHANNEL, "the released build's draft".to_owned());
    local.trusted_domains.push("trusted.example".to_owned());
    let load = ClientLoad {
        machine: machine_settings(),
        stored: AccountsStored {
            accounts: vec![AccountRecord {
                key: key(1),
                instance: first(),
                user_id: None,
                username: None,
                avatar: None,
                collapsed: false,
            }],
            front: Some(key(1)),
            next_key: 2,
            last_instance: None,
        },
        accounts: vec![LoadedAccount {
            key: key(1),
            token: None,
            local,
            cached_ready: None,
            token_unreadable: false,
        }],
    };
    Client::from_load(CoreConfig::new(first()), load).0
}

#[test]
fn an_instance_run_then_back_on_the_first_instance_keeps_a_signed_out_records_data() {
    // Review of #1408, F1: `--instance B` on a signed-out upgraded install picks B on its login
    // screen; the user picks A back and signs in. The login takes over record 1: its half
    // stays, and no list without it is ever saved (storage would delete its folder).
    let mut client = signed_out_upgrade_with_data();
    let mut effects = client.apply(ClientEvent::Client(ClientAction::StartOn {
        instance: second(),
    }));
    assert_eq!(client.records()[0].instance, second());
    effects.extend(sign_in(&mut client, key(1), &first(), LOGIN_CHARLES));
    assert_eq!(keys(&client), vec![key(1)]);
    assert!(client.adding().is_none());
    assert!(app(&client, 1).session.user().is_some());
    let lists = saved(&effects);
    assert!(!lists.is_empty(), "{effects:?}");
    for list in &lists {
        assert!(
            list.accounts.iter().any(|record| record.key == key(1)),
            "{list:?}"
        );
    }
    let last = lists.last().expect("saved");
    assert_eq!(last.accounts.len(), 1);
    assert_eq!(last.accounts[0].instance, first());
    assert_eq!(last.accounts[0].user_id, Some(login_user(LOGIN_CHARLES).id));
    let local = app(&client, 1).local.as_ref().expect("its half");
    assert_eq!(
        local.drafts.get(&CHANNEL).map(String::as_str),
        Some("the released build's draft")
    );
    assert_eq!(local.trusted_domains, vec!["trusted.example".to_owned()]);
}

#[test]
fn a_record_without_a_user_follows_its_login_screens_instance() {
    // Review of #1408, F1: core and storage never disagree on such a record's instance: the
    // core's record follows the login screen as storage's does, and saves the list.
    let mut client = signed_out_upgrade_with_data();
    let effects = client.apply(ClientEvent::Account(
        key(1),
        CoreEvent::User(UserAction::SetInstance(second())),
    ));
    assert_eq!(client.records()[0].instance, second());
    assert_eq!(
        saved(&effects)
            .last()
            .map(|list| list.accounts[0].instance.clone()),
        Some(second())
    );
    // Signing in there takes over the record; nothing is dropped.
    let effects = sign_in(&mut client, key(1), &second(), LOGIN_OTTO);
    assert_eq!(keys(&client), vec![key(1)]);
    for list in saved(&effects) {
        assert_eq!(list.accounts.len(), 1, "{list:?}");
        assert_eq!(list.accounts[0].key, key(1));
    }
}

#[test]
fn an_unreadable_token_is_not_taken_for_a_login_screen() {
    // Review of #1408, F4: the keyring failed at the start (locked, refused): the record
    // without a user may have a token under its instance; the command line's instance does
    // not move it, an account is being added there instead.
    let mut client = {
        let load = ClientLoad {
            machine: machine_settings(),
            stored: AccountsStored {
                accounts: vec![AccountRecord {
                    key: key(1),
                    instance: first(),
                    user_id: None,
                    username: None,
                    avatar: None,
                    collapsed: false,
                }],
                front: Some(key(1)),
                next_key: 2,
                last_instance: None,
            },
            accounts: vec![LoadedAccount {
                key: key(1),
                token: None,
                local: AccountLocal::new(first()),
                cached_ready: None,
                token_unreadable: true,
            }],
        };
        Client::from_load(CoreConfig::new(first()), load).0
    };
    let effects = client.apply(ClientEvent::Client(ClientAction::StartOn {
        instance: second(),
    }));
    assert_eq!(client.records()[0].instance, first());
    assert_eq!(app(&client, 1).session.instance, first());
    assert_eq!(
        client.adding().expect("adding").app.session.instance,
        second()
    );
    assert!(saved(&effects).is_empty(), "{effects:?}");
}

/// Review of #1455, note 10: after a deliberate "Log out" of the only account, a login on its
/// screen as another user of the SAME instance (no origin difference to divert it) is a new
/// account; the signed-out one keeps its key, its record and its user, and nothing touches
/// its token.
#[test]
fn another_user_of_the_same_instance_after_a_log_out_adds_an_account() {
    let mut client = empty_client();
    let a = first_account(&mut client, &first(), LOGIN_CHARLES);
    client.apply(ClientEvent::Account(a, gateway("READY", payload(READY))));
    let charles = client.records()[0].user_id.expect("charles is recorded");
    client.apply(ClientEvent::Front(CoreEvent::User(UserAction::Logout)));
    assert_eq!(keys(&client), vec![a]);
    let effects = sign_in(&mut client, a, &first(), LOGIN_DORA);
    let b = key(2);
    assert_eq!(keys(&client), vec![a, b]);
    assert_eq!(client.front(), Some(b));
    assert!(app(&client, 1).session.user().is_none());
    assert!(
        app(&client, 2)
            .session
            .user()
            .is_some_and(|dora| dora.id != charles)
    );
    let records: Vec<(AccountKey, Option<Snowflake>)> = client
        .records()
        .iter()
        .map(|record| (record.key, record.user_id))
        .collect();
    assert_eq!(records[0], (a, Some(charles)));
    assert_eq!(records[1].0, b);
    assert!(
        effects.iter().all(|(owner, effect)| *owner != Some(a)
            || !matches!(
                effect,
                Effect::Persist(
                    PersistOp::SaveToken(_) | PersistOp::ClearToken | PersistOp::RekeyToken { .. }
                )
            )),
        "{effects:?}"
    );
    assert!(
        effects.iter().any(|(owner, effect)| *owner == Some(b)
            && matches!(effect, Effect::Persist(PersistOp::SaveToken(_)))),
        "the new login's token is the new account's: {effects:?}"
    );
}

/// Review of #1455, note 4, today's behaviour pinned: the command line's instance
/// (`StartOn`) on a one-account install that logged out. The signed-out record names its
/// user, so it is not "only a login screen" (#1408's exception is for records without a
/// user): with another origin an account is being added there (the signed-out one stays
/// listed behind it, "Back" returns to it); with its own origin it is simply in front.
#[test]
fn start_on_with_a_logged_out_record_adds_an_account_on_another_instance() {
    let mut client = empty_client();
    let a = first_account(&mut client, &first(), LOGIN_CHARLES);
    client.apply(ClientEvent::Account(a, gateway("READY", payload(READY))));
    client.apply(ClientEvent::Front(CoreEvent::User(UserAction::Logout)));

    client.apply(ClientEvent::Client(ClientAction::StartOn {
        instance: first(),
    }));
    assert!(
        client.adding().is_none(),
        "its own instance: nothing is added"
    );
    assert_eq!(client.shown().key, a);

    client.apply(ClientEvent::Client(ClientAction::StartOn {
        instance: second(),
    }));
    let adding = client.adding().expect("an account is being added");
    assert_ne!(adding.key, a);
    assert_eq!(adding.app.session.instance, second());
    assert_eq!(
        keys(&client),
        vec![a],
        "the signed-out account stays listed"
    );
    assert_eq!(app(&client, 1).session.instance, first());
    client.apply(ClientEvent::Client(ClientAction::CancelAdding));
    assert_eq!(client.shown().key, a);
}

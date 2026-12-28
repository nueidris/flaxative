//! Notifications, the badge and the window's attention across accounts (multi-instance plan,
//! Task 24; spec §7): a notification carries its account, its title names the account when
//! there are several, a click brings that account to the front at the message, each
//! account's mutes are its own, the machine's switch silences all, and the badge is the sum.
//!
//! Two accounts on the devserver's two worlds, as `client_accounts.rs` builds them: `charles`
//! on the first world (`127.0.0.1`, `a1`) and `otto` on the second (`localhost`, `a2`). The
//! second world's fixtures reuse the first world's guild id and the channel id of "general"
//! under other names ("Elsewhere", "lobby"), so a notification of the wrong account shows as
//! a wrong name. Every instance here is a local one: nothing in `flaxative-core` sends anything.

use flaxative_core::shell::{
    BadgeState, ShellCommand, ShellState, TrayAction, TrayItem, TrayModel,
};
use flaxative_core::{
    AccountKey, AccountsStored, ApiResult, Client, ClientAction, ClientEvent, ClientLoad,
    CoreConfig, CoreEvent, Effect, LocalSettings, MachineSettings, Notification, UserAction,
    WindowCommand,
};
use fluxer_proto::{GatewayEvent, LoginResponse, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

/// Effects as `Client::apply` returns them.
type Out = Vec<(Option<AccountKey>, Effect)>;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_CHARLES: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const SECOND_WELL_KNOWN: &str = include_str!("../../../fixtures/worlds/second/well_known.json");
const LOGIN_OTTO: &str = include_str!("../../../fixtures/worlds/second/login_ok.json");
const SECOND_READY: &str = include_str!("../../../fixtures/worlds/second/ready.json");
const MESSAGE_CREATE: &str = include_str!("../../../fixtures/gateway/message_create.json");
const GUILD_SETTINGS: &str =
    include_str!("../../../fixtures/gateway/user_guild_settings_update.json");

/// The guild both worlds' fixtures use ("Forked" on the first, "Elsewhere" on the second).
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// "general" on the first world, "lobby" on the second.
const CHANNEL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The message of `message_create.json`.
const MESSAGE: Snowflake = Snowflake(1_554_250_000_000_000_002);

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

fn login(fixture: &str) -> LoginResponse {
    serde_json::from_str(fixture).expect("login fixture")
}

/// The data of a fixture frame.
fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn gateway(t: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch"))
}

/// A client from storage with nothing in it: the login screen on the first world.
fn empty_client() -> Client {
    let load = ClientLoad {
        machine: machine_settings(),
        stored: AccountsStored::default(),
        accounts: Vec::new(),
    };
    Client::from_load(CoreConfig::new(first()), load).0
}

/// Signs account `account` in on `instance` with the login fixture `fixture`.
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

/// One account: `charles` on the first world (`a1`), after its `READY`.
fn one_world() -> Client {
    let mut client = empty_client();
    let a = client.shown().key;
    sign_in(&mut client, a, &first(), LOGIN_CHARLES);
    client.apply(ClientEvent::Account(a, gateway("READY", payload(READY))));
    assert_eq!(a, key(1));
    assert_eq!(client.front(), Some(a));
    client
}

/// Two accounts: `charles` on the first world (`a1`) and `otto` on the second (`a2`, in
/// front), each after its own `READY`.
fn two_worlds() -> Client {
    let mut client = one_world();
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(second()),
    }));
    let b = client.adding().expect("an account is being added").key;
    sign_in(&mut client, b, &second(), LOGIN_OTTO);
    client.apply(ClientEvent::Account(
        b,
        gateway("READY", payload(SECOND_READY)),
    ));
    assert_eq!(b, key(2));
    assert_eq!(client.front(), Some(b));
    client
}

/// `MESSAGE_CREATE` of ada in channel [`CHANNEL`] (`message_create.json`).
fn message_create() -> CoreEvent {
    gateway("MESSAGE_CREATE", payload(MESSAGE_CREATE))
}

/// The notifications of `effects`, each with the account it is for.
fn notifications(effects: &Out) -> Vec<(Option<AccountKey>, Notification)> {
    effects
        .iter()
        .filter_map(|(owner, effect)| match effect {
            Effect::Notify(notification) => Some((*owner, notification.clone())),
            _ => None,
        })
        .collect()
}

/// The badges `effects` set, in order.
fn badges(effects: &Out) -> Vec<BadgeState> {
    effects
        .iter()
        .filter_map(|(_, effect)| match effect {
            Effect::Shell(ShellCommand::SetBadge(badge)) => Some(*badge),
            _ => None,
        })
        .collect()
}

fn shell(client: &Client) -> &ShellState {
    &client.machine().shell
}

/// The guild of [`GUILD`] muted for good on `account`, as `USER_GUILD_SETTINGS_UPDATE` says.
fn mute_guild(client: &mut Client, account: AccountKey) {
    let mut d = payload(GUILD_SETTINGS);
    d["guild_id"] = json!(GUILD.to_string());
    d["message_notifications"] = json!(0);
    d["muted"] = json!(true);
    d["mute_config"] = Value::Null;
    d["channel_overrides"] = json!({});
    client.apply(ClientEvent::Account(
        account,
        gateway("USER_GUILD_SETTINGS_UPDATE", d),
    ));
}

/// Opens channel [`CHANNEL`] of [`GUILD`] on `account`.
fn open_channel(client: &mut Client, account: AccountKey) {
    for action in [
        UserAction::SelectGuild(Some(GUILD)),
        UserAction::SelectChannel(CHANNEL),
    ] {
        client.apply(ClientEvent::Account(account, CoreEvent::User(action)));
    }
    let app = &client.account(account).expect("the account").app;
    assert_eq!(app.ui.selected_channel, Some(CHANNEL));
}

#[test]
fn message_on_background_account_notifies_with_its_key() {
    let mut client = two_worlds();
    let (a, b) = (key(1), key(2));
    // `a` looks at the channel the message is in, but `a` is not in front: the user does not
    // see it, so it notifies, for `a`.
    open_channel(&mut client, a);
    client.apply(ClientEvent::Client(ClientAction::BringToFront(b)));
    assert_eq!(client.front(), Some(b));
    assert!(client.machine().ui.window_focused);
    let effects = client.apply(ClientEvent::Account(a, message_create()));
    let sent = notifications(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0].0, Some(a));
    assert_eq!(sent[0].1.channel_id, CHANNEL);
    assert_eq!(sent[0].1.message_id, MESSAGE);

    // In front and looking at the channel, it does not.
    client.apply(ClientEvent::Client(ClientAction::BringToFront(a)));
    let mut again = payload(MESSAGE_CREATE);
    again["id"] = json!("1554250000000000102");
    let effects = client.apply(ClientEvent::Account(a, gateway("MESSAGE_CREATE", again)));
    assert!(notifications(&effects).is_empty(), "{effects:?}");

    // The other account's message, in the channel of the same id, is the other account's.
    let effects = client.apply(ClientEvent::Account(b, message_create()));
    let sent = notifications(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0].0, Some(b));
}

/// The acks `effects` send for `account`, as (channel, message).
fn acks(effects: &Out, account: AccountKey) -> Vec<(Snowflake, Snowflake)> {
    effects
        .iter()
        .filter_map(|(owner, effect)| match effect {
            Effect::Api {
                req:
                    flaxative_core::ApiRequest::Ack {
                        channel_id,
                        message_id,
                    },
                ..
            } if *owner == Some(account) => Some((*channel_id, *message_id)),
            _ => None,
        })
        .collect()
}

/// `MESSAGE_CREATE` of ada in channel [`CHANNEL`] with the message id `id`.
fn message_create_id(id: u64) -> CoreEvent {
    let mut d = payload(MESSAGE_CREATE);
    d["id"] = json!(id.to_string());
    gateway("MESSAGE_CREATE", d)
}

#[test]
fn background_account_does_not_ack_its_open_channel() {
    // #1372: only the account in front reads anything. `a` has "general" open at the bottom
    // of its newest messages; while `b` is in front, a message there stays unread on `a`.
    let mut client = two_worlds();
    let (a, b) = (key(1), key(2));
    client.apply(ClientEvent::Client(ClientAction::BringToFront(a)));
    open_channel(&mut client, a);
    let mut older = payload(MESSAGE_CREATE);
    older["id"] = json!("1554249000000000001");
    let older: fluxer_proto::Message = serde_json::from_value(older).expect("a message");
    for event in [
        CoreEvent::Api(ApiResult::Messages {
            channel_id: CHANNEL,
            before: None,
            items: vec![older],
        }),
        CoreEvent::User(UserAction::ViewportAtBottom {
            channel_id: CHANNEL,
            at_bottom: true,
        }),
    ] {
        client.apply(ClientEvent::Account(a, event));
    }
    assert!(client.machine().ui.window_focused);

    // In front: a message arriving at the bottom is read at once.
    let effects = client.apply(ClientEvent::Account(
        a,
        message_create_id(1_554_250_000_000_000_101),
    ));
    assert_eq!(
        acks(&effects, a),
        vec![(CHANNEL, Snowflake(1_554_250_000_000_000_101))]
    );

    // Behind `b`: it notifies and is not acked, and refocusing the window does not ack it.
    client.apply(ClientEvent::Client(ClientAction::BringToFront(b)));
    let effects = client.apply(ClientEvent::Account(
        a,
        message_create_id(1_554_250_000_000_000_102),
    ));
    assert!(acks(&effects, a).is_empty(), "{effects:?}");
    assert_eq!(notifications(&effects).len(), 1, "{effects:?}");
    for focused in [false, true] {
        let effects = client.apply(ClientEvent::Machine(CoreEvent::User(
            UserAction::WindowFocus(focused),
        )));
        assert!(acks(&effects, a).is_empty(), "{effects:?}");
    }

    // Back in front: the user sees it now, so it is read.
    let effects = client.apply(ClientEvent::Client(ClientAction::BringToFront(a)));
    assert_eq!(
        acks(&effects, a),
        vec![(CHANNEL, Snowflake(1_554_250_000_000_000_102))],
        "{effects:?}"
    );
}

#[test]
fn title_is_suffixed_only_with_several_accounts() {
    // One account: the title as today.
    let mut client = one_world();
    let effects = client.apply(ClientEvent::Account(key(1), message_create()));
    let sent = notifications(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0].1.title, "ada in #general");

    // Two: each names its account's group.
    let mut client = two_worlds();
    let effects = client.apply(ClientEvent::Account(key(1), message_create()));
    let sent = notifications(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0].1.title, "ada in #general · 127.0.0.1:4567");
    let effects = client.apply(ClientEvent::Account(key(2), message_create()));
    let sent = notifications(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert!(
        sent[0].1.title.ends_with("lobby · localhost:4568"),
        "{}",
        sent[0].1.title
    );

    // Back to one: no suffix again.
    client.apply(ClientEvent::Client(ClientAction::Remove(key(2))));
    let mut again = payload(MESSAGE_CREATE);
    again["id"] = json!("1554250000000000102");
    let effects = client.apply(ClientEvent::Account(
        key(1),
        gateway("MESSAGE_CREATE", again),
    ));
    let sent = notifications(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0].1.title, "ada in #general");
}

#[test]
fn notification_text_labelled() {
    // The exact text of a labelled notification on the two-world fixture (plan decision 18):
    // a notification is drawn by the system, so this is its golden.
    let mut client = two_worlds();
    let effects = client.apply(ClientEvent::Account(key(1), message_create()));
    let sent = notifications(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0].1.title, "ada in #general · 127.0.0.1:4567");
    assert_eq!(sent[0].1.body, "hello from the gateway");

    let effects = client.apply(ClientEvent::Account(key(2), message_create()));
    let sent = notifications(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0].1.title, "Ada L. in #lobby · localhost:4568");
    assert_eq!(sent[0].1.body, "hello from the gateway");
}

#[test]
fn click_brings_the_account_forward_at_the_message() {
    let mut client = two_worlds();
    let (a, b) = (key(1), key(2));
    assert_eq!(client.front(), Some(b));
    // The settings are open on `a`: they cover the message, so they close first.
    client.apply(ClientEvent::Account(
        a,
        CoreEvent::User(UserAction::OpenSettings(None)),
    ));
    assert!(client.account(a).expect("a").app.ui.settings.is_some());
    let effects = client.apply(ClientEvent::Client(ClientAction::NotificationClicked {
        key: a,
        channel_id: CHANNEL,
        message_id: MESSAGE,
        scope: None,
    }));
    assert_eq!(client.front(), Some(a));
    assert_eq!(client.machine().front, Some(a));
    let app = &client.account(a).expect("a").app;
    assert_eq!(app.ui.settings, None);
    assert_eq!(app.ui.selected_guild, Some(GUILD));
    assert_eq!(app.ui.selected_channel, Some(CHANNEL));
    // The window is raised, for the account clicked.
    assert!(
        effects.iter().any(|(owner, effect)| *owner == Some(a)
            && matches!(effect, Effect::Window(WindowCommand::Raise))),
        "{effects:?}"
    );

    // A click for an account the client does not have does nothing.
    let before = client.front();
    let effects = client.apply(ClientEvent::Client(ClientAction::NotificationClicked {
        key: key(9),
        channel_id: CHANNEL,
        message_id: MESSAGE,
        scope: None,
    }));
    assert_eq!(client.front(), before);
    assert!(
        !effects
            .iter()
            .any(|(_, effect)| matches!(effect, Effect::Window(_))),
        "{effects:?}"
    );
}

#[test]
fn bot_dm_toast_opens_direct_messages_after_channel_cache_refresh() {
    let mut client = two_worlds();
    let (a, b) = (key(1), key(2));
    open_channel(&mut client, a);
    open_channel(&mut client, b);
    let dm = Snowflake(1_554_246_065_299_914_752);
    let mut message = payload(MESSAGE_CREATE);
    message["channel_id"] = json!(dm.to_string());
    message["author"]["bot"] = json!(true);
    let fields = message.as_object_mut().expect("message object");
    fields.remove("guild_id");
    fields.remove("member");
    let effects = client.apply(ClientEvent::Account(a, gateway("MESSAGE_CREATE", message)));
    let (owner, notice) = notifications(&effects).pop().expect("the bot DM toast");
    assert_eq!(owner, Some(a));
    assert_eq!(notice.scope, Some(flaxative_core::NotificationScope::DirectMessages));
    // The platform still holds the toast while READY replaces the private-channel cache.
    let mut refresh = payload(READY);
    refresh["private_channels"] = json!([]);
    client.apply(ClientEvent::Account(a, gateway("READY", refresh)));
    let before = &client.account(a).expect("a").app;
    assert_eq!(before.ui.selected_guild, Some(GUILD));
    assert_eq!(before.ui.selected_channel, Some(CHANNEL));
    assert!(!before.channels.by_id.contains_key(&dm));
    assert_eq!(client.front(), Some(b));

    let effects = client.apply(ClientEvent::Client(ClientAction::NotificationClicked {
        key: owner.expect("toast account"),
        channel_id: notice.channel_id,
        message_id: notice.message_id,
        scope: notice.scope,
    }));
    assert_eq!(client.front(), Some(a));
    let app = &client.account(a).expect("a").app;
    assert_eq!(app.ui.selected_guild, None, "the server rail and title must leave the old guild");
    assert_eq!(app.ui.selected_channel, Some(dm));
    let jump = app.chat.nav.jump.expect("the clicked message");
    assert_eq!((jump.channel_id, jump.message_id), (dm, notice.message_id));
    let other = &client.account(b).expect("b").app;
    assert_eq!(other.ui.selected_guild, Some(GUILD));
    assert_eq!(other.ui.selected_channel, Some(CHANNEL));
    assert!(effects.iter().any(|(owner, effect)| {
        *owner == Some(a) && matches!(effect, Effect::Window(WindowCommand::Raise))
    }));

    client.apply(ClientEvent::Account(
        a,
        CoreEvent::User(UserAction::SelectGuild(Some(GUILD))),
    ));
    let app = &client.account(a).expect("a").app;
    assert_eq!(app.ui.selected_channel, Some(CHANNEL), "the DM must not replace the server's history");
}

#[test]
fn dm_toast_on_the_front_account_leaves_the_guild() {
    for tabs in [false, true] {
        let mut client = one_world();
        let a = key(1);
        open_channel(&mut client, a);
        client.apply(ClientEvent::Client(ClientAction::DesktopTab(
            flaxative_core::desktop_tabs::DesktopTabAction::SetEnabled(tabs),
        )));
        let dm = Snowflake(1_554_246_065_299_914_752);
        let mut message = payload(MESSAGE_CREATE);
        message["channel_id"] = json!(dm.to_string());
        message["author"]["bot"] = json!(true);
        let fields = message.as_object_mut().expect("message object");
        fields.remove("guild_id");
        fields.remove("member");
        let effects = client.apply(ClientEvent::Account(a, gateway("MESSAGE_CREATE", message)));
        let (owner, notice) = notifications(&effects).pop().expect("the DM toast");
        assert_eq!(owner, Some(a));
        assert_eq!(notice.scope, Some(flaxative_core::NotificationScope::DirectMessages));
        client.apply(ClientEvent::Client(ClientAction::NotificationClicked {
            key: owner.expect("toast account"),
            channel_id: notice.channel_id,
            message_id: notice.message_id,
            scope: notice.scope,
        }));
        let ui = &client.account(a).expect("a").app.ui;
        assert_eq!((ui.selected_guild, ui.selected_channel), (None, Some(dm)), "tabs: {tabs}");
        assert_eq!(ui.last_channel_per_guild.get(&Some(GUILD)), Some(&CHANNEL));
        if tabs {
            let tabs = &client.machine().settings.as_ref().expect("settings").desktop_tabs;
            let active = tabs.active.expect("active tab");
            assert!(tabs.tabs.iter().any(|tab| tab.id == active && tab.account == a && tab.channel == dm));
        }
    }
}

#[test]
fn a_dm_opened_from_inside_a_guild_leaves_it() {
    let mut client = one_world();
    let a = key(1);
    open_channel(&mut client, a);
    let dm = Snowflake(1_554_246_065_299_914_752);
    client.apply(ClientEvent::Account(
        a,
        CoreEvent::User(UserAction::SelectChannel(dm)),
    ));
    let ui = &client.account(a).expect("a").app.ui;
    assert_eq!((ui.selected_guild, ui.selected_channel), (None, Some(dm)));
    client.apply(ClientEvent::Account(
        a,
        CoreEvent::User(UserAction::SelectGuild(Some(GUILD))),
    ));
    let ui = &client.account(a).expect("a").app.ui;
    assert_eq!((ui.selected_guild, ui.selected_channel), (Some(GUILD), Some(CHANNEL)));
}

#[test]
fn click_while_adding_shows_the_clicked_account() {
    // "Add an account" is open (its login screen is shown) when a notification of `a` is
    // clicked: the account being added is given up, as the tray's account rows do, so the
    // window shows `a` at the message rather than the login screen.
    let mut client = two_worlds();
    let (a, b) = (key(1), key(2));
    assert_eq!(client.front(), Some(b));
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(first()),
    }));
    let adding = client.adding().expect("an account is being added").key;
    assert_eq!(client.shown().key, adding);
    client.apply(ClientEvent::Client(ClientAction::NotificationClicked {
        key: a,
        channel_id: CHANNEL,
        message_id: MESSAGE,
        scope: None,
    }));
    assert!(
        client.adding().is_none(),
        "the account being added is given up"
    );
    assert_eq!(client.front(), Some(a));
    assert_eq!(client.shown().key, a);
    assert_eq!(
        client.account(a).expect("a").app.ui.selected_channel,
        Some(CHANNEL)
    );
}

#[test]
fn click_on_colliding_channel_opens_the_right_account() {
    // Both accounts have a channel of id CHANNEL ("general" on `a`, "lobby" on `b`); a click
    // on `a`'s notification opens `a`'s and leaves `b` where it was.
    let mut client = two_worlds();
    let (a, b) = (key(1), key(2));
    let b_selected = client.account(b).expect("b").app.ui.selected_channel;
    let b_guild = client.account(b).expect("b").app.ui.selected_guild;
    let effects = client.apply(ClientEvent::Account(a, message_create()));
    let (owner, notification) = notifications(&effects).pop().expect("a notification");
    assert_eq!(owner, Some(a));
    client.apply(ClientEvent::Client(ClientAction::NotificationClicked {
        key: owner.expect("a key"),
        channel_id: notification.channel_id,
        message_id: notification.message_id,
        scope: None,
    }));
    assert_eq!(client.front(), Some(a));
    let a_app = &client.account(a).expect("a").app;
    assert_eq!(a_app.ui.selected_channel, Some(CHANNEL));
    assert_eq!(
        a_app
            .channels
            .by_id
            .get(&CHANNEL)
            .and_then(|channel| channel.name.as_deref()),
        Some("general")
    );
    let b_app = &client.account(b).expect("b").app;
    assert_eq!(b_app.ui.selected_channel, b_selected);
    assert_eq!(b_app.ui.selected_guild, b_guild);
}

#[test]
fn mute_on_a_does_not_mute_b() {
    // The guild id is the same on both worlds; muting it on `a` mutes `a`'s only.
    let mut client = two_worlds();
    let (a, b) = (key(1), key(2));
    mute_guild(&mut client, a);
    let effects = client.apply(ClientEvent::Account(a, message_create()));
    assert!(notifications(&effects).is_empty(), "{effects:?}");
    let effects = client.apply(ClientEvent::Account(b, message_create()));
    let sent = notifications(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0].0, Some(b));
}

#[test]
fn machine_notification_switch_silences_all() {
    let mut client = two_worlds();
    client.apply(ClientEvent::Front(CoreEvent::User(
        UserAction::SetNotificationsEnabled(false),
    )));
    for account in [key(1), key(2)] {
        let effects = client.apply(ClientEvent::Account(account, message_create()));
        assert!(notifications(&effects).is_empty(), "{account}: {effects:?}");
    }
    client.apply(ClientEvent::Front(CoreEvent::User(
        UserAction::SetNotificationsEnabled(true),
    )));
    let mut again = payload(MESSAGE_CREATE);
    again["id"] = json!("1554250000000000102");
    for account in [key(1), key(2)] {
        let effects = client.apply(ClientEvent::Account(
            account,
            gateway("MESSAGE_CREATE", again.clone()),
        ));
        assert_eq!(notifications(&effects).len(), 1, "{account}: {effects:?}");
    }
}

#[test]
fn badge_is_the_sum_over_accounts() {
    // `a`'s READY has one mention ("general"), `b`'s none.
    let mut client = one_world();
    assert_eq!(shell(&client).badge, BadgeState::Count(1));
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(second()),
    }));
    let b = client.adding().expect("adding").key;
    // The account being added, logged out, does not take the badge away.
    let effects = sign_in(&mut client, b, &second(), LOGIN_OTTO);
    assert!(!badges(&effects).contains(&BadgeState::None), "{effects:?}");
    client.apply(ClientEvent::Account(
        b,
        gateway("READY", payload(SECOND_READY)),
    ));
    assert_eq!(shell(&client).badge, BadgeState::Count(1));

    // A mention on `b` adds one, whichever account is in front, and an event on `a` alone
    // keeps the sum.
    let mut mention = payload(MESSAGE_CREATE);
    mention["id"] = json!("1554300000000000102");
    mention["mentions"] = json!([{
        "id": "1554290000000000001",
        "username": "otto",
        "discriminator": "0000",
        "global_name": null,
    }]);
    let effects = client.apply(ClientEvent::Account(b, gateway("MESSAGE_CREATE", mention)));
    assert_eq!(badges(&effects), vec![BadgeState::Count(2)], "{effects:?}");
    assert_eq!(shell(&client).badge, BadgeState::Count(2));
    assert!(
        effects.iter().any(|(owner, effect)| owner.is_none()
            && matches!(effect, Effect::Shell(ShellCommand::SetBadge(_)))),
        "the badge is the machine's: {effects:?}"
    );
    client.apply(ClientEvent::Client(ClientAction::BringToFront(key(1))));
    let effects = client.apply(ClientEvent::Account(
        key(1),
        CoreEvent::User(UserAction::SelectGuild(None)),
    ));
    assert!(badges(&effects).is_empty(), "{effects:?}");
    assert_eq!(shell(&client).badge, BadgeState::Count(2));
    // A machine event keeps it too.
    let effects = client.apply(ClientEvent::Machine(CoreEvent::User(
        UserAction::WindowFocus(false),
    )));
    assert!(badges(&effects).is_empty(), "{effects:?}");
    assert_eq!(shell(&client).badge, BadgeState::Count(2));

    // Removing `b` takes its mention away.
    let effects = client.apply(ClientEvent::Client(ClientAction::Remove(b)));
    assert_eq!(badges(&effects), vec![BadgeState::Count(1)], "{effects:?}");
    assert_eq!(shell(&client).badge, BadgeState::Count(1));
}

#[test]
fn background_mention_raises_window_attention_as_today() {
    let mut client = two_worlds();
    let (a, b) = (key(1), key(2));
    assert_eq!(client.front(), Some(b));
    client.apply(ClientEvent::Machine(CoreEvent::User(
        UserAction::WindowFocus(false),
    )));
    let effects = client.apply(ClientEvent::Account(a, message_create()));
    assert_eq!(notifications(&effects).len(), 1, "{effects:?}");
    assert!(
        effects
            .iter()
            .any(|(_, effect)| matches!(effect, Effect::Window(WindowCommand::Attention))),
        "{effects:?}"
    );
    assert!(shell(&client).attention.requested);
    // The next focus ends it, once.
    let effects = client.apply(ClientEvent::Machine(CoreEvent::User(
        UserAction::WindowFocus(true),
    )));
    assert!(
        effects
            .iter()
            .any(|(_, effect)| matches!(effect, Effect::Window(WindowCommand::StopAttention))),
        "{effects:?}"
    );
    assert!(!shell(&client).attention.requested);
}

#[test]
fn one_account_under_another_key_keeps_its_badge() {
    // One stored account whose key is not the first (an earlier one was removed): loaded with
    // its cached `READY`, its badge and tray are as they are under the first key.
    let loaded = |n: u32| {
        let me: fluxer_proto::ReadyPayload =
            serde_json::from_value(payload(READY)).expect("READY payload");
        let stored = AccountsStored {
            accounts: vec![flaxative_core::AccountRecord {
                key: key(n),
                instance: first(),
                user_id: Some(me.user.id),
                username: Some(me.user.username.clone()),
                avatar: me.user.avatar.clone(),
                collapsed: false,
            }],
            front: Some(key(n)),
            next_key: n + 1,
            last_instance: None,
        };
        let account = flaxative_core::LoadedAccount {
            key: key(n),
            token: Some(SecretString::from(
                "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0",
            )),
            local: flaxative_core::AccountLocal::new(first()),
            cached_ready: Some(Box::new(me)),
            token_unreadable: false,
        };
        let load = ClientLoad {
            machine: machine_settings(),
            stored,
            accounts: vec![account],
        };
        Client::from_load(CoreConfig::new(first()), load)
    };
    let (mut under_first, first_effects) = loaded(1);
    let (mut under_third, third_effects) = loaded(3);
    assert_eq!(shell(&under_third).badge, shell(&under_first).badge);
    assert_eq!(badges(&third_effects), badges(&first_effects));
    assert_eq!(
        shell(&under_third).tray_model,
        shell(&under_first).tray_model
    );
    // And once restored, with the tray and the live `READY`: the mention of "general".
    for (client, n) in [(&mut under_first, 1), (&mut under_third, 3)] {
        client.apply(ClientEvent::Machine(CoreEvent::Shell(
            flaxative_core::ShellEvent::TrayAvailability(
                flaxative_core::shell::TrayAvailability::Available,
            ),
        )));
        let ready: fluxer_proto::ReadyPayload =
            serde_json::from_value(payload(READY)).expect("READY payload");
        for event in [
            CoreEvent::Api(ApiResult::Discover(well_known(&first()))),
            CoreEvent::Api(ApiResult::Me(Box::new(ready.user))),
            gateway("READY", payload(READY)),
        ] {
            client.apply(ClientEvent::Account(key(n), event));
        }
    }
    assert_eq!(shell(&under_first).badge, BadgeState::Count(1));
    assert_eq!(shell(&under_third).badge, BadgeState::Count(1));
    assert!(shell(&under_third).tray_model.is_some());
    // The same tray, but for the key its one account has: "Accounts ▸" names the account by
    // its key (plan Task 28; review of PR #1395).
    assert_eq!(
        shell(&under_third).tray_model,
        shell(&under_first)
            .tray_model
            .clone()
            .map(|model| rekeyed(model, key(1), key(3)))
    );
}

/// `model` with the account `from` named `to`: its account list and its rows.
fn rekeyed(mut model: TrayModel, from: AccountKey, to: AccountKey) -> TrayModel {
    fn rows(items: &mut [TrayItem], from: AccountKey, to: AccountKey) {
        for item in items {
            match item {
                TrayItem::Radio { action, .. } | TrayItem::Action { action, .. }
                    if *action == TrayAction::Account(from) =>
                {
                    *action = TrayAction::Account(to);
                }
                TrayItem::Submenu { items: inner, .. } => rows(inner, from, to),
                _ => {}
            }
        }
    }
    for account in &mut model.accounts {
        if account.key == from {
            account.key = to;
        }
    }
    rows(&mut model.menu, from, to);
    model
}

/// Finding 7 of the branch review: while "Add an account" covers the window, the one account
/// behind it is not seen: a message in its open channel is not acked (it is once the screen
/// is left), it notifies, and the badge is set once, by the client, not also by the account.
#[test]
fn an_account_behind_add_an_account_is_not_read() {
    let mut client = one_world();
    let a = key(1);
    open_channel(&mut client, a);
    let mut older = payload(MESSAGE_CREATE);
    older["id"] = json!("1554249000000000001");
    let older: fluxer_proto::Message = serde_json::from_value(older).expect("a message");
    for event in [
        CoreEvent::Api(ApiResult::Messages {
            channel_id: CHANNEL,
            before: None,
            items: vec![older],
        }),
        CoreEvent::User(UserAction::ViewportAtBottom {
            channel_id: CHANNEL,
            at_bottom: true,
        }),
    ] {
        client.apply(ClientEvent::Account(a, event));
    }
    // Shown: read at once.
    let effects = client.apply(ClientEvent::Account(
        a,
        message_create_id(1_554_250_000_000_000_101),
    ));
    assert_eq!(
        acks(&effects, a),
        vec![(CHANNEL, Snowflake(1_554_250_000_000_000_101))]
    );
    // Behind "Add an account": not read, one badge.
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: None,
    }));
    assert_ne!(client.shown().key, a);
    let mut mention = payload(MESSAGE_CREATE);
    mention["id"] = json!("1554250000000000102");
    mention["content"] = json!("<@1554240000000000001> look");
    mention["mentions"] = json!([{
        "id": "1554240000000000001",
        "username": "charlie",
        "discriminator": "0001",
    }]);
    let effects = client.apply(ClientEvent::Account(a, gateway("MESSAGE_CREATE", mention)));
    assert!(acks(&effects, a).is_empty(), "{effects:?}");
    assert_eq!(badges(&effects).len(), 1, "{effects:?}");
    // Not looked at, so it notifies.
    assert_eq!(notifications(&effects).len(), 1, "{effects:?}");
    for focused in [false, true] {
        let effects = client.apply(ClientEvent::Machine(CoreEvent::User(
            UserAction::WindowFocus(focused),
        )));
        assert!(acks(&effects, a).is_empty(), "{effects:?}");
    }
    // "Back": the account is seen again, and its open channel is read.
    let effects = client.apply(ClientEvent::Client(ClientAction::CancelAdding));
    assert_eq!(
        acks(&effects, a),
        vec![(CHANNEL, Snowflake(1_554_250_000_000_000_102))],
        "{effects:?}"
    );
}

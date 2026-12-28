//! Desktop notifications as the store decides them (Foundation plan, Task 23), driven only
//! through `App::apply`: which `MESSAGE_CREATE` dispatches produce an `Effect::Notify`, and
//! what it says. Showing it is `flaxative-platform`'s job.

use flaxative_core::media_urls::default_avatar_index;
use flaxative_core::{
    ApiResult, App, Auth, AvatarSource, CoreConfig, CoreEvent, Effect, LocalSettings, Notification,
    PersistResult, UserAction,
};
use fluxer_proto::{GatewayEvent, LoginResponse, Message, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// The logged-in user of the `READY` fixture ("charlie"), owner of the guild.
const ME: u64 = 1_554_240_000_000_000_001;
/// Another member: username "ada", display name "Ada L.", nickname "ada" in the guild.
const ADA: u64 = 1_554_240_000_000_000_002;
/// The guild of the `READY` fixture.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Guild text channel "general" of the `READY` fixture.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// Guild text channel "staff" of the `READY` fixture.
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
/// DM of the `READY` fixture.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// A channel the client has never heard of.
const UNKNOWN: Snowflake = Snowflake(1_999_999_999_999_999_999);
/// Id for a message newer than anything in the fixtures.
const NEW: u64 = 1_554_260_000_000_000_000;

fn ready() -> ReadyPayload {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

/// A store whose settings are loaded, that is logged in and has received `READY`.
fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned()),
        cached_ready: None,
    }));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    assert_eq!(app.session.user().map(|user| user.id), Some(Snowflake(ME)));
    for channel in [TEXT, STAFF, DM] {
        assert!(app.channels.by_id.contains_key(&channel), "{channel}");
    }
    assert!(app.machine.ui.window_focused);
    assert_eq!(app.ui.selected_channel, None);
    app
}

/// A user object as messages carry it, with the display names of the `READY` fixture.
fn user(id: u64, username: &str) -> Value {
    let global_name = match id {
        ME => Some("Charlie"),
        ADA => Some("Ada L."),
        _ => None,
    };
    json!({
        "id": id.to_string(),
        "username": username,
        "discriminator": "0000",
        "global_name": global_name,
    })
}

/// A message by ada; `extra` overrides or adds fields.
fn message(channel: Snowflake, content: &str, extra: Value) -> Message {
    let mut value = json!({
        "id": NEW.to_string(),
        "channel_id": channel.to_string(),
        "author": user(ADA, "ada"),
        "type": 0,
        "content": content,
        "timestamp": "2026-11-11T14:00:00.000Z",
    });
    if let (Some(fields), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
        fields.extend(extra.clone());
    }
    serde_json::from_value(value).expect("message")
}

/// A message by ada that mentions the logged-in user.
fn mention(channel: Snowflake, content: &str) -> Message {
    message(
        channel,
        content,
        json!({ "mentions": [user(ME, "charlie")] }),
    )
}

/// The guild of the `READY` fixture notifies only for mentions
/// (`USER_GUILD_SETTINGS_UPDATE` shaped as `fixtures/gateway/user_guild_settings_update.json`).
fn only_mentions(app: &mut App) {
    let frame: Value = serde_json::from_str(include_str!(
        "../../../fixtures/gateway/user_guild_settings_update.json"
    ))
    .expect("settings fixture");
    let mut d = frame["d"].clone();
    d["message_notifications"] = json!(1);
    d["muted"] = json!(false);
    d["mute_config"] = Value::Null;
    d["suppress_everyone"] = json!(false);
    d["channel_overrides"] = json!({});
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("USER_GUILD_SETTINGS_UPDATE", d).expect("typed dispatch"),
    ));
}

fn create(message: Message) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(message)))
}

fn act(app: &mut App, action: UserAction) {
    app.apply(CoreEvent::User(action));
}

fn notifications(effects: &[Effect]) -> Vec<&Notification> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Notify(notification) => Some(notification),
            _ => None,
        })
        .collect()
}

/// The one notification `message` produces.
fn notified(app: &mut App, message: Message) -> Notification {
    let effects = app.apply(create(message));
    match notifications(&effects).as_slice() {
        [notification] => (*notification).clone(),
        other => panic!("expected exactly one notification, got {other:?}"),
    }
}

fn assert_silent(app: &mut App, message: Message) {
    let effects = app.apply(create(message));
    assert!(notifications(&effects).is_empty(), "{effects:?}");
}

#[test]
fn mention_in_unselected_channel_notifies() {
    let mut app = app();
    let notification = notified(&mut app, mention(TEXT, "ping"));
    assert_eq!(
        notification,
        Notification {
            // Ada's nickname in this guild.
            title: "ada in #general".to_owned(),
            body: "ping".to_owned(),
            channel_id: TEXT,
            message_id: Snowflake(NEW),
            scope: Some(flaxative_core::NotificationScope::Guild(GUILD)),
            icon: Some(AvatarSource::Default(default_avatar_index(Snowflake(ADA)))),
        }
    );

    // Also while another channel is open in the focused window.
    act(&mut app, UserAction::SelectChannel(STAFF));
    assert_eq!(notified(&mut app, mention(TEXT, "ping")), notification);
}

#[test]
fn message_in_selected_focused_channel_does_not_notify() {
    let mut app = app();
    act(&mut app, UserAction::SelectChannel(TEXT));
    assert_silent(&mut app, mention(TEXT, "ping"));

    // The channel is open but the window is not in front: the user is not looking at it.
    act(&mut app, UserAction::WindowFocus(false));
    assert_eq!(notified(&mut app, mention(TEXT, "ping")).channel_id, TEXT);

    act(&mut app, UserAction::WindowFocus(true));
    assert_silent(&mut app, mention(TEXT, "ping"));
}

#[test]
fn dm_notifies_even_without_mention() {
    let mut app = app();
    let notification = notified(&mut app, message(DM, "hello there", json!({})));
    assert_eq!(
        notification,
        Notification {
            // No guild, so no nickname: the display name ada chose.
            title: "Ada L.".to_owned(),
            body: "hello there".to_owned(),
            channel_id: DM,
            message_id: Snowflake(NEW),
            scope: Some(flaxative_core::NotificationScope::DirectMessages),
            icon: Some(AvatarSource::Default(default_avatar_index(Snowflake(ADA)))),
        }
    );
}

#[test]
fn notifications_disabled_suppresses() {
    let mut app = app();
    act(&mut app, UserAction::SetNotificationsEnabled(false));
    assert_silent(&mut app, mention(TEXT, "ping"));
    assert_silent(&mut app, message(DM, "hello there", json!({})));

    act(&mut app, UserAction::SetNotificationsEnabled(true));
    assert_eq!(notified(&mut app, mention(TEXT, "ping")).channel_id, TEXT);
}

#[test]
fn guild_message_without_mention_does_not_notify() {
    let mut app = app();
    // At the original's default level (all messages) every message notifies (Daily use 13);
    // at "Only mentions" one without a mention does not.
    assert_eq!(
        notified(&mut app, message(TEXT, "just chatting", json!({}))).channel_id,
        TEXT
    );
    only_mentions(&mut app);
    assert_silent(&mut app, message(TEXT, "just chatting", json!({})));
    // Someone else is mentioned.
    assert_silent(
        &mut app,
        message(
            TEXT,
            "hey bob",
            json!({ "mentions": [user(1_554_240_000_000_000_003, "relay")] }),
        ),
    );
}

#[test]
fn everyone_mention_notifies() {
    let mut app = app();
    let notification = notified(
        &mut app,
        message(
            TEXT,
            "@everyone meeting",
            json!({ "mention_everyone": true }),
        ),
    );
    assert_eq!(notification.title, "ada in #general");
    assert_eq!(notification.body, "@everyone meeting");
}

#[test]
fn own_message_does_not_notify() {
    let mut app = app();
    let own = json!({ "author": user(ME, "charlie"), "mentions": [user(ME, "charlie")] });
    assert_silent(&mut app, message(TEXT, "note to self", own.clone()));
    assert_silent(&mut app, message(DM, "sent from my phone", own));
}

#[test]
fn message_for_unknown_channel_does_not_notify() {
    let mut app = app();
    assert_silent(&mut app, mention(UNKNOWN, "ping"));
}

#[test]
fn system_message_does_not_notify() {
    let mut app = app();
    // A pin announcement in a DM.
    assert_silent(&mut app, message(DM, "", json!({ "type": 6 })));
}

#[test]
fn logged_out_store_does_not_notify() {
    let mut app = app();
    act(&mut app, UserAction::Logout);
    assert_silent(&mut app, message(DM, "hello there", json!({})));
}

#[test]
fn body_names_mentions_instead_of_ids() {
    let mut app = app();
    let content = format!(
        "<@{ME}> and <@!{ADA}>: see <#{STAFF}>, <@&1554245932155928576> <:party:123> <a:wave:456> <@999> **now**"
    );
    let notification = notified(&mut app, mention(TEXT, &content));
    assert_eq!(
        notification.body,
        "@Charlie and @ada: see #staff, @Moderators :party: :wave: <@999> **now**"
    );
}

#[test]
fn body_is_truncated_to_200_characters() {
    let mut app = app();
    let notification = notified(&mut app, mention(TEXT, &"é".repeat(300)));
    assert_eq!(notification.body.chars().count(), 200);
    assert!(notification.body.ends_with('…'), "{}", notification.body);
    assert!(notification.body.starts_with(&"é".repeat(199)));

    // Exactly at the limit: untouched.
    let notification = notified(&mut app, mention(TEXT, &"x".repeat(200)));
    assert_eq!(notification.body, "x".repeat(200));
}

#[test]
fn body_falls_back_to_the_attachment_name() {
    let mut app = app();
    let attachment = json!({ "attachments": [{ "id": "1", "filename": "cat.png" }] });
    let notification = notified(&mut app, message(DM, "", attachment));
    assert_eq!(notification.body, "Attachment: cat.png");

    // Nothing to show at all: the notification still says who wrote.
    let notification = notified(&mut app, message(DM, "  \n ", json!({})));
    assert_eq!(notification.title, "Ada L.");
    assert_eq!(notification.body, "");
}

//! Notification icons and clicks (Daily use 24, spec §3.11, #54, #55), driven only through
//! `App::apply`: the icon a notification carries (`NotificationIconURL.ts`) and what a click
//! on it does (`desk/main/NotificationsIpc.ts:175-183`).

use flaxative_core::media_urls::default_avatar_index;
use flaxative_core::{
    ApiResult, App, AvatarSource, CoreConfig, CoreEvent, Effect, LocalSettings, Notification,
    PersistResult, UserAction, WindowCommand,
};
use fluxer_proto::{GatewayEvent, Message, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// The logged-in user of the `READY` fixture ("charlie").
const ME: u64 = 1_554_240_000_000_000_001;
/// Another member of the guild: "ada", nickname "ada".
const ADA: u64 = 1_554_240_000_000_000_002;
/// The guild of the `READY` fixture.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Guild text channel "general".
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// Guild text channel "staff".
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
/// The DM of the `READY` fixture.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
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
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    assert_eq!(app.session.user().map(|user| user.id), Some(Snowflake(ME)));
    app
}

/// A message by ada with the avatar `avatar`.
fn message(channel: Snowflake, avatar: Option<&str>) -> Message {
    serde_json::from_value(json!({
        "id": NEW.to_string(),
        "channel_id": channel.to_string(),
        "author": {
            "id": ADA.to_string(),
            "username": "ada",
            "discriminator": "0000",
            "global_name": "Ada L.",
            "avatar": avatar,
        },
        "type": 0,
        "content": "hello",
        "timestamp": "2026-11-11T14:00:00.000Z",
    }))
    .expect("message")
}

/// Ada's member in the guild, as `GUILD_MEMBER_UPDATE` sends it, with `extra` fields.
fn member_update(extra: Value) -> CoreEvent {
    let mut d = json!({
        "guild_id": GUILD.to_string(),
        "user": { "id": ADA.to_string(), "username": "ada", "discriminator": "0000" },
        "nick": "ada",
        "avatar": null,
        "roles": [],
        "joined_at": "2026-10-02T18:04:11.000Z",
        "mute": false,
        "deaf": false,
    });
    if let (Some(fields), Some(extra)) = (d.as_object_mut(), extra.as_object()) {
        fields.extend(extra.clone());
    }
    CoreEvent::Gateway(
        GatewayEvent::from_dispatch("GUILD_MEMBER_UPDATE", d).expect("typed dispatch"),
    )
}

fn notified(app: &mut App, message: Message) -> Notification {
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        message,
    ))));
    let notifications: Vec<&Notification> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Notify(notification) => Some(notification),
            _ => None,
        })
        .collect();
    match notifications.as_slice() {
        [notification] => (*notification).clone(),
        other => panic!("expected exactly one notification, got {other:?}"),
    }
}

fn url(text: &str) -> AvatarSource {
    AvatarSource::Url(Url::parse(text).expect("URL"))
}

#[test]
fn icon_member_then_user_then_default_png_128() {
    let mut app = app();
    let ada_default = AvatarSource::Default(default_avatar_index(Snowflake(ADA)));

    // No member avatar: the user's avatar, as a still PNG at 128 px.
    assert_eq!(
        notified(&mut app, message(TEXT, Some("a1b2c3"))).icon,
        Some(url(&format!(
            "https://fluxer.forked.io/media/avatars/{ADA}/a1b2c3.png?size=128"
        )))
    );
    // An animated avatar is asked for as its first frame.
    assert_eq!(
        notified(&mut app, message(TEXT, Some("a_a1b2c3"))).icon,
        Some(url(&format!(
            "https://fluxer.forked.io/media/avatars/{ADA}/a1b2c3.png?size=128"
        )))
    );
    // Without any avatar: the default one.
    assert_eq!(
        notified(&mut app, message(TEXT, None)).icon,
        Some(ada_default.clone())
    );

    // The member's own avatar for the guild comes first.
    app.apply(member_update(json!({ "avatar": "a_beef01" })));
    assert_eq!(
        notified(&mut app, message(TEXT, Some("a1b2c3"))).icon,
        Some(url(&format!(
            "https://fluxer.forked.io/media/guilds/{}/users/{ADA}/avatars/beef01.png?size=128",
            GUILD.0
        )))
    );
    // ...but not in a DM, which has no guild.
    assert_eq!(
        notified(&mut app, message(DM, Some("a1b2c3"))).icon,
        Some(url(&format!(
            "https://fluxer.forked.io/media/avatars/{ADA}/a1b2c3.png?size=128"
        )))
    );

    // A member whose avatar is unset for the guild (`AVATAR_UNSET`) shows the default one.
    app.apply(member_update(json!({ "avatar": null, "profile_flags": 1 })));
    assert_eq!(
        notified(&mut app, message(TEXT, Some("a1b2c3"))).icon,
        Some(ada_default)
    );

    // A hash that is not one is never put into a URL.
    app.apply(member_update(json!({ "avatar": null })));
    assert_eq!(
        notified(&mut app, message(TEXT, Some("../../evil"))).icon,
        Some(AvatarSource::Default(default_avatar_index(Snowflake(ADA))))
    );
}

#[test]
fn click_selects_jumps_and_raises() {
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::SelectGuild(None)));
    app.apply(CoreEvent::User(UserAction::SelectChannel(DM)));

    // A guild channel: its guild and the channel are selected, the message jumped to, and
    // the window raised.
    let effects = app.apply(CoreEvent::User(UserAction::NotificationClicked {
        channel_id: TEXT,
        message_id: Snowflake(NEW),
        scope: None,
    }));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Window(WindowCommand::Raise))),
        "{effects:?}"
    );
    assert_eq!(
        effects
            .iter()
            .filter(|effect| matches!(effect, Effect::Window(_)))
            .count(),
        1
    );
    assert_eq!(app.ui.selected_guild, Some(GUILD));
    assert_eq!(app.ui.selected_channel, Some(TEXT));
    // The message is not loaded: the page around it is fetched (a jump).
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Api {
                req: flaxative_core::ApiRequest::FetchMessages {
                    channel_id: TEXT,
                    around: Some(around),
                    ..
                },
                ..
            } if *around == Snowflake(NEW)
        )),
        "{effects:?}"
    );

    // Another channel of the same guild: the guild stays.
    app.apply(CoreEvent::User(UserAction::NotificationClicked {
        channel_id: STAFF,
        message_id: Snowflake(NEW),
        scope: None,
    }));
    assert_eq!(app.ui.selected_guild, Some(GUILD));
    assert_eq!(app.ui.selected_channel, Some(STAFF));

    // A DM: the DM list.
    let effects = app.apply(CoreEvent::User(UserAction::NotificationClicked {
        channel_id: DM,
        message_id: Snowflake(NEW),
        scope: None,
    }));
    assert_eq!(app.ui.selected_guild, None);
    assert_eq!(app.ui.selected_channel, Some(DM));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Window(WindowCommand::Raise)))
    );
}

#[test]
fn a_legacy_unscoped_click_does_not_guess_its_unknown_channel_is_a_dm() {
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(TEXT)));
    let unknown = Snowflake(NEW + 1);
    assert!(!app.channels.by_id.contains_key(&unknown));
    let effects = app.apply(CoreEvent::User(UserAction::NotificationClicked {
        channel_id: unknown,
        message_id: Snowflake(NEW),
        scope: None,
    }));
    assert_eq!(app.ui.selected_guild, Some(GUILD));
    assert_eq!(app.ui.selected_channel, Some(unknown));
    let jump = app.chat.nav.jump.expect("the legacy channel's jump");
    assert_eq!((jump.channel_id, jump.message_id), (unknown, Snowflake(NEW)));
    assert!(effects.iter().any(|effect| matches!(effect, Effect::Window(WindowCommand::Raise))));
}

#[test]
fn click_while_logged_out_only_raises() {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let effects = app.apply(CoreEvent::User(UserAction::NotificationClicked {
        channel_id: TEXT,
        message_id: Snowflake(NEW),
        scope: None,
    }));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Window(WindowCommand::Raise)))
    );
    assert_eq!(app.ui.selected_channel, None);
}

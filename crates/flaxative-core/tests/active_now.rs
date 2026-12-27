//! The Friends sidebar consumes the existing account's READY, relationships and voice events.

use flaxative_core::social::active_now::{self, RoomAction};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, UserAction};
use fluxer_proto::{GatewayEvent, Permissions, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const ME: Snowflake = Snowflake(1554240000000000001);
const ADA: Snowflake = Snowflake(1554240000000000002);
const BEA: Snowflake = Snowflake(1554240000000000003);
const GUILD: Snowflake = Snowflake(1554245914976059392);
const ROOM: Snowflake = Snowflake(1554245927860961280);
const DM: Snowflake = Snowflake(1554246065299914752);
const UNKNOWN: Snowflake = Snowflake(1554246065299914753);

fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").unwrap(),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("synthetic"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(include_str!("../../../fixtures/rest/well_known.json")).unwrap(),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(include_str!("../../../fixtures/rest/login_ok.json")).unwrap(),
    )));
    let ready: Value =
        serde_json::from_str(include_str!("../../../fixtures/gateway/ready.json")).unwrap();
    dispatch(&mut app, "READY", ready["d"].clone());
    app
}

fn dispatch(app: &mut App, event: &str, body: Value) {
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch(event, body).unwrap(),
    ));
}

fn relationships(app: &mut App, share: bool) {
    app.apply(CoreEvent::Api(ApiResult::Relationships(
        serde_json::from_value(json!([
            { "id": ADA, "type": 1, "friend_shares_voice_activity": share },
            // The server can send true for non-friends. It does not make them eligible.
            { "id": BEA, "type": 2, "friend_shares_voice_activity": true },
        ]))
        .unwrap(),
    )));
}

fn voice(
    app: &mut App,
    user: Snowflake,
    connection: &str,
    room: Option<Snowflake>,
    guild: Option<Snowflake>,
    stream: bool,
) {
    dispatch(
        app,
        "VOICE_STATE_UPDATE",
        json!({
            "user_id": user, "channel_id": room, "guild_id": guild, "connection_id": connection,
            "self_stream": stream,
        }),
    );
}

#[test]
fn shows_known_shared_room_once_and_drops_it_on_revoke_or_leave() {
    let mut app = app();
    relationships(&mut app, false);
    voice(&mut app, ADA, "ada-one", Some(ROOM), Some(GUILD), true);
    voice(&mut app, ADA, "ada-two", Some(ROOM), Some(GUILD), false);
    voice(&mut app, BEA, "blocked", Some(ROOM), Some(GUILD), true);
    assert!(active_now::activities(&app).is_empty());

    relationships(&mut app, true);
    voice(&mut app, ADA, "unknown-room", Some(UNKNOWN), None, false);
    voice(
        &mut app,
        ADA,
        "wrong-guild-for-dm",
        Some(DM),
        Some(GUILD),
        false,
    );
    let cards = active_now::activities(&app);
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].target.channel_id, ROOM);
    assert_eq!(cards[0].channel_name, "Hangout");
    assert_eq!(cards[0].action, Some(RoomAction::Join));
    assert!(cards[0].streaming);
    assert_eq!(
        cards[0]
            .participants
            .iter()
            .map(|p| p.id)
            .collect::<Vec<_>>(),
        [ADA]
    );

    relationships(&mut app, false);
    assert!(active_now::activities(&app).is_empty());
    relationships(&mut app, true);
    voice(&mut app, ADA, "ada-one", None, Some(GUILD), false);
    voice(&mut app, ADA, "ada-two", None, Some(GUILD), false);
    assert!(active_now::activities(&app).is_empty());
}

#[test]
fn hidden_rooms_do_not_disclose_activity_and_full_rooms_cannot_be_joined() {
    let mut app = app();
    relationships(&mut app, true);
    voice(&mut app, ADA, "ada-one", Some(ROOM), Some(GUILD), false);
    let record = app.guilds.by_id.get_mut(&GUILD).unwrap();
    record.guild.owner_id = ADA;
    record.members.get_mut(&ME).unwrap().roles.clear();
    record.roles.get_mut(&GUILD).unwrap().permissions = Permissions::empty();
    assert!(active_now::activities(&app).is_empty());

    let role = app
        .guilds
        .by_id
        .get_mut(&GUILD)
        .unwrap()
        .roles
        .get_mut(&GUILD)
        .unwrap();
    role.permissions = Permissions::VIEW_CHANNEL;
    assert_eq!(active_now::activities(&app)[0].action, None);
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .unwrap()
        .roles
        .get_mut(&GUILD)
        .unwrap()
        .permissions |= Permissions::CONNECT;
    assert_eq!(
        active_now::activities(&app)[0].action,
        Some(RoomAction::Join)
    );
    app.channels.by_id.get_mut(&ROOM).unwrap().user_limit = Some(1);
    assert_eq!(active_now::activities(&app)[0].action, None);
}

#[test]
fn own_room_can_seed_activity_but_peer_to_peer_is_never_offered_as_joinable() {
    let mut app = app();
    relationships(&mut app, false);
    voice(
        &mut app,
        ME,
        "another-device",
        Some(ROOM),
        Some(GUILD),
        false,
    );
    assert_eq!(active_now::activities(&app)[0].target.channel_id, ROOM);
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        json!({
            "user_id": ME, "channel_id": ROOM, "guild_id": GUILD,
            "connection_id": "another-device", "p2p": true,
        }),
    );
    assert_eq!(active_now::activities(&app)[0].action, None);
}

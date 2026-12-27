//! Shared-key end-to-end encryption, off by default (Voice plan, Task 23; spec §8): the
//! experimental setting decides what `IDENTIFY` says, whether a channel's key reaches the
//! room, and the message a channel that requires encryption fails with.

use flaxative_core::voice::{
    E2EE_REQUIRED_MESSAGE, StoredValue, UNSUPPORTED_MESSAGE, VoiceCommand, VoiceConnection,
    VoiceFailure, VoiceSettingChange, VoiceSettings,
};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, UserAction};
use fluxer_proto::gateway::{GatewayError, GatewayErrorCode};
use fluxer_proto::{GatewayEvent, Snowflake};
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");
const VOICE_GATEWAY_ERROR: &str =
    include_str!("../../../fixtures/gateway/voice_gateway_error.json");

// Ids of `fixtures/gateway/ready.json`.
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);

/// `d` of a fixture frame.
fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn set_e2ee(app: &mut App, on: bool) -> Vec<Effect> {
    user(
        app,
        UserAction::SetVoiceSetting(VoiceSettingChange::ExperimentalE2ee(on)),
    )
}

/// Logs in with the login fixtures; returns the effects of the successful login.
fn log_in(app: &mut App) -> Vec<Effect> {
    user(
        app,
        UserAction::SubmitLogin {
            login: "charlie@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )))
}

fn ready(app: &mut App) {
    let event = GatewayEvent::from_dispatch("READY", payload(READY)).expect("READY fixture");
    app.apply(CoreEvent::Gateway(event));
}

/// The gateway connections `effects` open: (URL, token, `e2ee_capable`).
fn gateway_connects(effects: &[Effect]) -> Vec<(String, String, bool)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::ConnectGateway {
                url,
                token,
                e2ee_capable,
            } => Some((
                url.to_string(),
                token.expose_secret().to_owned(),
                *e2ee_capable,
            )),
            _ => None,
        })
        .collect()
}

/// The key of the one `Connect` in `effects`.
fn connect_key(effects: &[Effect]) -> Option<String> {
    let keys: Vec<Option<String>> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Voice(VoiceCommand::Connect { e2ee_key, .. }) => {
                Some(e2ee_key.as_ref().map(|key| key.expose_secret().to_owned()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(keys.len(), 1, "one Connect expected: {effects:?}");
    keys.into_iter().next().flatten()
}

fn join_hangout(app: &mut App) {
    user(
        app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    );
}

fn server_update(app: &mut App) -> Vec<Effect> {
    let event = GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", payload(VOICE_SERVER_UPDATE))
        .expect("VOICE_SERVER_UPDATE fixture");
    app.apply(CoreEvent::Gateway(event))
}

#[test]
fn the_setting_is_off_by_default_and_stored() {
    let settings = VoiceSettings::default();
    assert!(!settings.experimental_e2ee);

    let on = VoiceSettings {
        experimental_e2ee: true,
        ..VoiceSettings::default()
    };
    let stored = on.stored();
    assert!(
        stored.contains(&("experimental_e2ee", StoredValue::Bool(true))),
        "{stored:?}"
    );
    assert_eq!(VoiceSettings::from_stored(stored), on);
    // A file from before the setting, or with nonsense in it, leaves it off.
    assert!(!VoiceSettings::from_stored([]).experimental_e2ee);
    assert!(
        !VoiceSettings::from_stored([("experimental_e2ee", StoredValue::Int(1))]).experimental_e2ee
    );
}

#[test]
fn identify_capability_follows_setting() {
    let mut app = new_app();

    // Off by default: the client identifies as not capable, like today's other non-capable
    // clients.
    let connects = gateway_connects(&log_in(&mut app));
    assert_eq!(connects.len(), 1, "{connects:?}");
    let (url, token, capable) = connects[0].clone();
    assert!(!capable);
    ready(&mut app);

    // Switching it on identifies again, as capable, on the same gateway with the same token.
    let effects = set_e2ee(&mut app, true);
    assert!(app.machine.voice.settings.experimental_e2ee);
    assert_eq!(
        gateway_connects(&effects),
        [(url.clone(), token.clone(), true)]
    );

    // Saying it again changes nothing.
    assert!(gateway_connects(&set_e2ee(&mut app, true)).is_empty());

    // And off again.
    assert_eq!(
        gateway_connects(&set_e2ee(&mut app, false)),
        [(url.clone(), token, false)]
    );

    // Logged out there is no gateway to tell; the next login identifies with the setting.
    let effects = user(&mut app, UserAction::Logout);
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::DisconnectGateway)),
        "{effects:?}"
    );
    assert!(gateway_connects(&set_e2ee(&mut app, true)).is_empty());
    let connects = gateway_connects(&log_in(&mut app));
    assert_eq!(connects.len(), 1, "{connects:?}");
    assert_eq!(connects[0].0, url);
    assert!(connects[0].2, "the login after switching it on is capable");
}

#[test]
fn a_channel_key_reaches_the_room_only_with_the_setting_on() {
    let mut app = new_app();
    log_in(&mut app);
    ready(&mut app);

    // Off: the key of the fixture is ignored, the room is joined as a non-capable client.
    join_hangout(&mut app);
    let effects = server_update(&mut app);
    assert_eq!(connect_key(&effects), None);
    user(&mut app, UserAction::LeaveVoice);

    // On: the key goes to the room.
    set_e2ee(&mut app, true);
    ready(&mut app);
    join_hangout(&mut app);
    let effects = server_update(&mut app);
    assert_eq!(connect_key(&effects).as_deref(), Some("fixture-shared-key"));
}

#[test]
fn e2ee_required_error_message() {
    assert_eq!(
        E2EE_REQUIRED_MESSAGE,
        "This channel requires end-to-end encryption, which is experimental in this client. \
         Enable it in Advanced settings."
    );

    let mut app = new_app();
    log_in(&mut app);
    ready(&mut app);
    join_hangout(&mut app);
    let error: GatewayError =
        serde_json::from_value(payload(VOICE_GATEWAY_ERROR)).expect("gateway error fixture");
    assert_eq!(error.code, GatewayErrorCode::VoiceE2eeRequired);
    app.apply(CoreEvent::GatewayError(error));

    let VoiceConnection::Failed { reason, .. } = &app.voice.connection else {
        panic!("the join should have failed: {:?}", app.voice.connection);
    };
    assert_eq!(reason, &VoiceFailure::E2eeRequired);
    assert_eq!(reason.message(), Some(E2EE_REQUIRED_MESSAGE));

    // Other failures keep the plain "Connection failed".
    assert_eq!(VoiceFailure::Timeout.message(), None);
    assert_eq!(
        VoiceFailure::Gateway(GatewayErrorCode::VoiceChannelFull).message(),
        None
    );
    assert_eq!(VoiceFailure::Room("refused".to_owned()).message(), None);
}

#[test]
fn e2ee_required_with_the_setting_on_does_not_say_to_enable_it() {
    let mut app = new_app();
    log_in(&mut app);
    set_e2ee(&mut app, true);
    ready(&mut app);
    join_hangout(&mut app);
    let error: GatewayError =
        serde_json::from_value(payload(VOICE_GATEWAY_ERROR)).expect("gateway error fixture");
    app.apply(CoreEvent::GatewayError(error));

    let VoiceConnection::Failed { reason, .. } = &app.voice.connection else {
        panic!("the join should have failed: {:?}", app.voice.connection);
    };
    assert_eq!(reason, &VoiceFailure::Unsupported);
    assert_eq!(reason.message(), Some(UNSUPPORTED_MESSAGE));
    // The refusal does not switch the user's encryption off.
    assert!(app.machine.voice.settings.experimental_e2ee);
}

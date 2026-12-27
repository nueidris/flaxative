//! The voice connection machine and its ports (Voice plan, Task 7; spec §5.2 from "Join"
//! through "Effective mute"), driven through `App::apply` with the scrubbed fixtures in
//! `fixtures/`.

use std::time::Duration;

use flaxative_core::notif_settings::Clock;
use flaxative_core::selectors::voice_channel_participants;
use flaxative_core::voice::stream::CODEC_ADVERTISEMENT_GRACE;
use flaxative_core::voice::{
    AudioCommand, AudioEvent, Chime, DisconnectReason, JOIN_TIMEOUT, LocalVoiceState, TrackSource,
    VoiceCommand, VoiceConnection, VoiceEvent, VoiceFailure, VoiceTarget, effective_deaf,
    effective_mute,
};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, PersistOp, PersistResult,
    TimerId, UserAction,
};
use fluxer_proto::gateway::{GatewayError, GatewayErrorCode};
use fluxer_proto::{Envelope, GatewayEvent, Opcode, Snowflake, Timestamp};
use proptest::prelude::*;
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");
const VOICE_SERVER_UPDATE_P2P: &str =
    include_str!("../../../fixtures/gateway/voice_server_update_p2p.json");
const VOICE_SERVER_UPDATE_FLUXER_VOICE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update_fluxer_voice.json");
const VOICE_GATEWAY_ERROR: &str =
    include_str!("../../../fixtures/gateway/voice_gateway_error.json");

// Ids of `fixtures/gateway/ready.json`.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);

// Not in any fixture.
const STAGE: Snowflake = Snowflake(1_554_249_000_000_000_001);
const OTHER_GUILD: Snowflake = Snowflake(1_554_249_000_000_000_004);
const ELSEWHERE: Snowflake = Snowflake(1_554_249_000_000_000_005);

/// The connection id of the `VOICE_SERVER_UPDATE` fixture.
const MINE: &str = "amber-kestrel";
const THEIRS: &str = "quiet-otter";

const HANGOUT_TARGET: VoiceTarget = VoiceTarget {
    guild_id: Some(FORKED),
    channel_id: HANGOUT,
};
const STAGE_TARGET: VoiceTarget = VoiceTarget {
    guild_id: Some(FORKED),
    channel_id: STAGE,
};

/// `d` of a fixture frame.
fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

/// Feeds one dispatch to the store.
fn dispatch(app: &mut App, t: &str, d: Value) -> Vec<Effect> {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    assert!(
        !matches!(event, GatewayEvent::Unknown { .. }),
        "{t} is not a typed dispatch"
    );
    app.apply(CoreEvent::Gateway(event))
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn room(app: &mut App, event: VoiceEvent) -> Vec<Effect> {
    app.apply(CoreEvent::Voice(event))
}

/// Logs in with the login fixtures and feeds the `READY` fixture; nobody is in voice.
fn log_in(app: &mut App) {
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charlie@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    dispatch(app, "READY", payload(READY));
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));
}

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

/// A logged-in app that received the `READY` fixture.
fn ready_app() -> App {
    let mut app = new_app();
    log_in(&mut app);
    app
}

fn join(app: &mut App, target: VoiceTarget) -> Vec<Effect> {
    user(
        app,
        UserAction::JoinVoice {
            guild_id: target.guild_id,
            channel_id: target.channel_id,
        },
    )
}

/// `d` of a `VOICE_SERVER_UPDATE` for a channel of "Forked".
fn server_update_json(channel: Snowflake, connection: &str, token: &str) -> Value {
    json!({
        "token": token,
        "endpoint": "wss://fluxer.example/livekit",
        "guild_id": FORKED.0.to_string(),
        "channel_id": channel.0.to_string(),
        "connection_id": connection,
    })
}

fn server_update(app: &mut App, d: Value) -> Vec<Effect> {
    dispatch(app, "VOICE_SERVER_UPDATE", d)
}

/// `d` of a `VOICE_STATE_UPDATE` for a connection in "Forked".
fn state_json(channel: Option<Snowflake>, user: Snowflake, connection: &str) -> Value {
    json!({
        "guild_id": FORKED.0.to_string(),
        "channel_id": channel.map(|channel| channel.0.to_string()),
        "user_id": user.0.to_string(),
        "connection_id": connection,
        "mute": false,
        "deaf": false,
        "self_mute": false,
        "self_deaf": false,
        "self_video": false,
        "self_stream": false,
    })
}

fn state_update(app: &mut App, d: Value) -> Vec<Effect> {
    dispatch(app, "VOICE_STATE_UPDATE", d)
}

/// Joins "Hangout" and goes all the way to `Connected` as connection [`MINE`], the server
/// having announced the connection's voice state as it does.
fn connected_app() -> App {
    let mut app = ready_app();
    join(&mut app, HANGOUT_TARGET);
    state_update(&mut app, state_json(Some(HANGOUT), CHARLIE, MINE));
    server_update(&mut app, payload(VOICE_SERVER_UPDATE));
    room(&mut app, VoiceEvent::Connected);
    assert_connected(&app, HANGOUT_TARGET);
    app
}

#[track_caller]
fn assert_connected(app: &App, target: VoiceTarget) {
    match &app.voice.connection {
        VoiceConnection::Connected {
            target: actual,
            connection_id,
            ..
        } => {
            assert_eq!(*actual, target);
            assert_eq!(connection_id, MINE);
        }
        other => panic!("expected Connected, got {other:?}"),
    }
}

/// The op 4 frames among the effects, as their `d`.
fn op4(effects: &[Effect]) -> Vec<Value> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendGateway(Envelope {
                op: Opcode::VoiceStateUpdate,
                d,
                ..
            }) => Some(d.clone().expect("op 4 has a payload")),
            _ => None,
        })
        .collect()
}

fn voice_commands(effects: &[Effect]) -> Vec<&VoiceCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Voice(command) => Some(command),
            _ => None,
        })
        .collect()
}

fn audio_commands(effects: &[Effect]) -> Vec<&AudioCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Audio(command) => Some(command),
            _ => None,
        })
        .collect()
}

fn chimes(effects: &[Effect]) -> Vec<Chime> {
    audio_commands(effects)
        .into_iter()
        .filter_map(|command| match command {
            AudioCommand::PlayChime(chime) => Some(*chime),
            _ => None,
        })
        .collect()
}

/// What the microphone track was last told, if anything.
fn mic_muted(effects: &[Effect]) -> Option<bool> {
    voice_commands(effects)
        .into_iter()
        .filter_map(|command| match command {
            VoiceCommand::SetMicrophoneMuted(muted) => Some(*muted),
            _ => None,
        })
        .next_back()
}

fn timers(effects: &[Effect]) -> Vec<(TimerId, Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

fn disconnects(effects: &[Effect]) -> usize {
    voice_commands(effects)
        .into_iter()
        .filter(|command| matches!(command, VoiceCommand::Disconnect))
        .count()
}

fn gateway_error(code: GatewayErrorCode) -> CoreEvent {
    CoreEvent::GatewayError(GatewayError {
        code,
        message: String::new(),
    })
}

fn failure(app: &App) -> Option<(VoiceTarget, VoiceFailure)> {
    match &app.voice.connection {
        VoiceConnection::Failed { target, reason } => Some((*target, reason.clone())),
        _ => None,
    }
}

#[test]
fn join_sends_op4_then_connects_on_server_update() {
    let mut app = ready_app();

    let effects = join(&mut app, HANGOUT_TARGET);
    // The fork's `sendVoiceStateConnect` form: no connection id yet.
    assert_eq!(
        op4(&effects),
        vec![json!({
            "guild_id": FORKED.0.to_string(),
            "channel_id": HANGOUT.0.to_string(),
            "self_mute": false,
            "self_deaf": false,
            "self_video": false,
            "self_stream": false,
            "viewer_stream_keys": [],
            "connection_id": null,
        })]
    );
    assert!(voice_commands(&effects).is_empty(), "{effects:?}");
    let [(timer, after)] = timers(&effects)[..] else {
        panic!("one timer expected: {effects:?}");
    };
    assert_eq!(after, Duration::from_secs(15));
    assert_eq!(JOIN_TIMEOUT, Duration::from_secs(15));
    assert!(matches!(
        &app.voice.connection,
        VoiceConnection::AwaitingServer {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
            since,
            moving: None,
        } if *since == timer
    ));

    let effects = server_update(&mut app, payload(VOICE_SERVER_UPDATE));
    let [
        VoiceCommand::Connect {
            url,
            token,
            e2ee_key,
            max_bitrate,
            stereo,
        },
    ] = voice_commands(&effects)[..]
    else {
        panic!("one Connect expected: {effects:?}");
    };
    // The path prefix of the endpoint is kept.
    assert_eq!(url.as_str(), "wss://fluxer.example/livekit");
    assert_eq!(token.expose_secret(), "fixture.livekit.jwt");
    // The microphone at Hangout's bitrate (#1561), in one channel (#1562).
    assert_eq!(*max_bitrate, 64_000);
    assert!(!stereo);
    // The fixture's channel key is not used: end-to-end encryption is an experimental
    // setting, off by default (Voice 23, `tests/voice_e2ee.rs`).
    assert!(e2ee_key.is_none());
    assert!(op4(&effects).is_empty(), "{effects:?}");
    match &app.voice.connection {
        VoiceConnection::Connecting {
            target,
            connection_id,
            endpoint,
        } => {
            assert_eq!(*target, HANGOUT_TARGET);
            assert_eq!(connection_id, MINE);
            assert_eq!(endpoint, "wss://fluxer.example/livekit");
        }
        other => panic!("expected Connecting, got {other:?}"),
    }
    // Neither secret reaches a log through the effect.
    let printed = format!("{effects:?}");
    assert!(!printed.contains("fixture.livekit.jwt"), "{printed}");
    assert!(!printed.contains("fixture-shared-key"), "{printed}");

    let effects = room(&mut app, VoiceEvent::Connected);
    assert_connected(&app, HANGOUT_TARGET);
    // The track is published muted; the store says what it should be.
    assert_eq!(mic_muted(&effects), Some(false));
    assert!(
        audio_commands(&effects)
            .iter()
            .any(|command| matches!(command, AudioCommand::StartCapture(_))),
        "{effects:?}"
    );

    // The join timer fires long after: nothing happens.
    let effects = app.apply(CoreEvent::Timer(timer));
    assert!(effects.is_empty(), "{effects:?}");
    assert_connected(&app, HANGOUT_TARGET);
}

/// The original's self-join chime (`VoiceRoomEventBinder.ts`, `RoomEvent.Connected` →
/// `playSelfJoinChimeOnce`): `user-join` once the room of a fresh join is joined, also while
/// deafened; never for a room that replaces the one the client is in.
#[test]
fn joining_plays_the_self_join_chime_when_the_room_is_joined() {
    let mut app = ready_app();
    let effects = join(&mut app, HANGOUT_TARGET);
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    // The real server answers with VOICE_SERVER_UPDATE first and announces the connection's
    // voice state only once the media server confirmed it.
    let effects = server_update(&mut app, payload(VOICE_SERVER_UPDATE));
    assert!(
        chimes(&effects).is_empty(),
        "nothing before the room is joined"
    );
    let effects = room(&mut app, VoiceEvent::Connected);
    assert_connected(&app, HANGOUT_TARGET);
    assert_eq!(chimes(&effects), vec![Chime::UserJoin]);
    // The server's announcement of this very connection is no second join sound.
    let effects = state_update(&mut app, state_json(Some(HANGOUT), CHARLIE, MINE));
    assert!(chimes(&effects).is_empty(), "{effects:?}");

    // A fresh token for the same connection replaces the room silently.
    let effects = server_update(&mut app, server_update_json(HANGOUT, MINE, "refreshed.jwt"));
    assert_eq!(voice_commands(&effects).len(), 1, "{effects:?}");
    let effects = room(&mut app, VoiceEvent::Connected);
    assert!(chimes(&effects).is_empty(), "{effects:?}");

    // Deafened, the user still hears that they are in.
    user(&mut app, UserAction::LeaveVoice);
    user(&mut app, UserAction::ToggleSelfDeaf);
    join(&mut app, HANGOUT_TARGET);
    server_update(&mut app, payload(VOICE_SERVER_UPDATE));
    let effects = room(&mut app, VoiceEvent::Connected);
    assert_eq!(chimes(&effects), vec![Chime::UserJoin]);

    // A join that fails is no join sound.
    user(&mut app, UserAction::LeaveVoice);
    join(&mut app, HANGOUT_TARGET);
    server_update(&mut app, payload(VOICE_SERVER_UPDATE));
    let effects = room(
        &mut app,
        VoiceEvent::ConnectFailed {
            error: "refused".to_owned(),
        },
    );
    assert!(!chimes(&effects).contains(&Chime::UserJoin), "{effects:?}");
}

/// Moving while deafened is silent, as the original suppresses `user-move` then.
#[test]
fn moving_while_deafened_is_silent() {
    let mut app = connected_app();
    user(&mut app, UserAction::ToggleSelfDeaf);
    let effects = join(&mut app, STAGE_TARGET);
    assert!(chimes(&effects).is_empty(), "{effects:?}");
}

#[test]
fn join_times_out_after_15s() {
    let mut app = ready_app();
    let effects = join(&mut app, HANGOUT_TARGET);
    let [(timer, after)] = timers(&effects)[..] else {
        panic!("one timer expected: {effects:?}");
    };
    assert_eq!(after, Duration::from_secs(15));

    // Someone else's timer is not the timeout.
    app.apply(CoreEvent::Timer(TimerId(timer.0 + 1000)));
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::AwaitingServer { .. }
    ));

    let effects = app.apply(CoreEvent::Timer(timer));
    assert_eq!(failure(&app), Some((HANGOUT_TARGET, VoiceFailure::Timeout)));
    // No room was ever asked for and the server never gave a connection to leave.
    assert!(voice_commands(&effects).is_empty(), "{effects:?}");
    assert!(op4(&effects).is_empty(), "{effects:?}");

    // The answer comes too late: the attempt is over.
    let effects = server_update(&mut app, payload(VOICE_SERVER_UPDATE));
    assert!(effects.is_empty(), "{effects:?}");
    assert!(failure(&app).is_some());

    // "Try again" starts over.
    let effects = user(&mut app, UserAction::RetryVoice);
    assert_eq!(op4(&effects).len(), 1, "{effects:?}");
    assert_eq!(op4(&effects)[0]["connection_id"], Value::Null);
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::AwaitingServer {
            channel_id: HANGOUT,
            ..
        }
    ));
    let [(second, _)] = timers(&effects)[..] else {
        panic!("one timer expected: {effects:?}");
    };
    // The first attempt's timer does not end the second attempt.
    app.apply(CoreEvent::Timer(timer));
    assert!(failure(&app).is_none());
    app.apply(CoreEvent::Timer(second));
    assert!(failure(&app).is_some());

    // "Dismiss" forgets the failure.
    let effects = user(&mut app, UserAction::DismissVoiceError);
    assert!(effects.is_empty(), "{effects:?}");
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));
}

#[test]
fn gateway_error_12_fails_with_code() {
    let mut app = ready_app();

    // Nothing was asked for: an error is not about voice.
    let effects = app.apply(gateway_error(GatewayErrorCode::VoiceChannelFull));
    assert!(effects.is_empty(), "{effects:?}");
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));

    // A refusal with a modal ends the first join without a panel (#634): only the modal.
    join(&mut app, HANGOUT_TARGET);
    let effects = app.apply(gateway_error(GatewayErrorCode::VoiceChannelFull));
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));
    assert!(flaxative_core::voice::voice_refusal(&app).is_some());
    assert!(voice_commands(&effects).is_empty(), "{effects:?}");
    user(&mut app, UserAction::DismissVoiceError);

    // One without a modal fails with its code ("Connection failed" and "Try again").
    join(&mut app, HANGOUT_TARGET);
    let effects = app.apply(gateway_error(GatewayErrorCode::VoiceTokenFailed));
    assert_eq!(
        failure(&app),
        Some((
            HANGOUT_TARGET,
            VoiceFailure::Gateway(GatewayErrorCode::VoiceTokenFailed)
        ))
    );
    assert!(voice_commands(&effects).is_empty(), "{effects:?}");

    // The fixture frame: an end-to-end encrypted channel gets its own failure.
    user(&mut app, UserAction::RetryVoice);
    let error: GatewayError =
        serde_json::from_value(payload(VOICE_GATEWAY_ERROR)).expect("gateway error fixture");
    app.apply(CoreEvent::GatewayError(error));
    assert_eq!(
        failure(&app),
        Some((HANGOUT_TARGET, VoiceFailure::E2eeRequired))
    );

    // A code this client has never heard of fails the join all the same.
    user(&mut app, UserAction::RetryVoice);
    app.apply(gateway_error(GatewayErrorCode::Unknown(
        "VOICE_FROM_THE_FUTURE".to_owned(),
    )));
    assert!(matches!(
        failure(&app),
        Some((_, VoiceFailure::Gateway(GatewayErrorCode::Unknown(_))))
    ));

    // While connected, an error about something else (a mute sent too fast) changes nothing,
    // but one that says the connection is gone ends it.
    let mut app = connected_app();
    let effects = app.apply(gateway_error(GatewayErrorCode::VoiceUpdateRateLimited));
    assert!(effects.is_empty(), "{effects:?}");
    assert_connected(&app, HANGOUT_TARGET);
    let effects = app.apply(gateway_error(GatewayErrorCode::VoiceConnectionNotFound));
    assert_eq!(disconnects(&effects), 1, "{effects:?}");
    assert_eq!(
        failure(&app),
        Some((
            HANGOUT_TARGET,
            VoiceFailure::Gateway(GatewayErrorCode::VoiceConnectionNotFound)
        ))
    );
}

#[test]
fn leave_disconnects_room_then_sends_null_channel() {
    let mut app = connected_app();

    let effects = user(&mut app, UserAction::LeaveVoice);
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));
    // The fork's `sendVoiceStateDisconnect` form.
    assert_eq!(
        op4(&effects),
        vec![json!({
            "guild_id": FORKED.0.to_string(),
            "channel_id": null,
            "self_mute": true,
            "self_deaf": true,
            "self_video": false,
            "self_stream": false,
            "viewer_stream_keys": [],
            "connection_id": MINE,
        })]
    );
    let room_left = effects
        .iter()
        .position(|effect| matches!(effect, Effect::Voice(VoiceCommand::Disconnect)))
        .expect("the room is left");
    let gateway_told = effects
        .iter()
        .position(|effect| matches!(effect, Effect::SendGateway(_)))
        .expect("the gateway is told");
    assert!(room_left < gateway_told, "{effects:?}");
    assert!(
        audio_commands(&effects).contains(&&AudioCommand::StopCapture),
        "{effects:?}"
    );
    assert_eq!(chimes(&effects), vec![Chime::VoiceDisconnect]);

    // The server confirms, and the room reports that it closed: both are old news.
    let effects = state_update(&mut app, state_json(None, CHARLIE, MINE));
    assert!(effects.is_empty(), "{effects:?}");
    let effects = room(
        &mut app,
        VoiceEvent::Disconnected {
            reason: DisconnectReason::ClientInitiated,
        },
    );
    assert!(effects.is_empty(), "{effects:?}");
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));

    // Leaving again does nothing.
    let effects = user(&mut app, UserAction::LeaveVoice);
    assert!(effects.is_empty(), "{effects:?}");

    // Leaving before the server answered: there is no room and no connection to give up.
    join(&mut app, HANGOUT_TARGET);
    let effects = user(&mut app, UserAction::LeaveVoice);
    assert!(effects.is_empty(), "{effects:?}");
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));

    // Leaving while the room is being joined.
    join(&mut app, HANGOUT_TARGET);
    server_update(&mut app, payload(VOICE_SERVER_UPDATE));
    let effects = user(&mut app, UserAction::LeaveVoice);
    assert_eq!(disconnects(&effects), 1, "{effects:?}");
    assert_eq!(op4(&effects).len(), 1, "{effects:?}");
    assert_eq!(op4(&effects)[0]["connection_id"], json!(MINE));
    // The original plays the disconnect sound whatever the state of the room: a user who
    // gives up on a join that takes long hears it too.
    assert_eq!(chimes(&effects), vec![Chime::VoiceDisconnect]);
}

#[test]
fn move_keeps_connection_id() {
    let mut app = connected_app();

    let effects = join(&mut app, STAGE_TARGET);
    assert_eq!(
        op4(&effects),
        vec![json!({
            "guild_id": FORKED.0.to_string(),
            "channel_id": STAGE.0.to_string(),
            "self_mute": false,
            "self_deaf": false,
            "self_video": false,
            "self_stream": false,
            "viewer_stream_keys": [],
            "connection_id": MINE,
        })]
    );
    // The room stays up until the server says where to go. The move is heard at once, as
    // in the original (`disconnectForChannelMove` plays `user-move`).
    assert!(voice_commands(&effects).is_empty(), "{effects:?}");
    assert_eq!(chimes(&effects), vec![Chime::UserMove]);
    assert_eq!(app.voice.connection.connection_id(), Some(MINE));
    assert_eq!(app.voice.connection.target(), Some(STAGE_TARGET));

    state_update(&mut app, state_json(Some(STAGE), CHARLIE, MINE));
    let effects = server_update(&mut app, server_update_json(STAGE, MINE, "stage.jwt"));
    let [VoiceCommand::Connect { token, .. }] = voice_commands(&effects)[..] else {
        panic!("one Connect expected: {effects:?}");
    };
    assert_eq!(token.expose_secret(), "stage.jwt");
    assert!(op4(&effects).is_empty(), "{effects:?}");

    let effects = room(&mut app, VoiceEvent::Connected);
    assert_connected(&app, STAGE_TARGET);
    // The move sound played at the click; joining the new room is not a join sound.
    assert!(chimes(&effects).is_empty(), "{effects:?}");

    // A move the server refuses leaves the user where they were.
    let effects = join(&mut app, HANGOUT_TARGET);
    assert_eq!(op4(&effects).len(), 1);
    let effects = app.apply(gateway_error(GatewayErrorCode::VoiceChannelFull));
    assert!(voice_commands(&effects).is_empty(), "{effects:?}");
    assert!(op4(&effects).is_empty(), "{effects:?}");
    assert_connected(&app, STAGE_TARGET);

    // So does one the server never answers.
    let effects = join(&mut app, HANGOUT_TARGET);
    let [(timer, _)] = timers(&effects)[..] else {
        panic!("one timer expected: {effects:?}");
    };
    let effects = app.apply(CoreEvent::Timer(timer));
    assert!(voice_commands(&effects).is_empty(), "{effects:?}");
    assert_connected(&app, STAGE_TARGET);

    // Joining the channel one is in does nothing.
    let effects = join(&mut app, STAGE_TARGET);
    assert!(effects.is_empty(), "{effects:?}");

    // Another guild is not a move: leave, then join afresh.
    let elsewhere = VoiceTarget {
        guild_id: Some(OTHER_GUILD),
        channel_id: ELSEWHERE,
    };
    let effects = join(&mut app, elsewhere);
    assert_eq!(disconnects(&effects), 1, "{effects:?}");
    let frames = op4(&effects);
    assert_eq!(frames.len(), 2, "{effects:?}");
    assert_eq!(frames[0]["channel_id"], Value::Null);
    assert_eq!(frames[0]["connection_id"], json!(MINE));
    assert_eq!(frames[1]["guild_id"], json!(OTHER_GUILD.0.to_string()));
    assert_eq!(frames[1]["channel_id"], json!(ELSEWHERE.0.to_string()));
    assert_eq!(frames[1]["connection_id"], Value::Null);
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::AwaitingServer { moving: None, .. }
    ));
}

/// A move as the gateway answers it (issue #1540): it takes the connection out of the channel
/// it comes from (`VOICE_STATE_UPDATE` without a channel, same connection id), sends
/// `VOICE_SERVER_UPDATE` for the new channel, in either order as they arrive, and announces the
/// state in the new channel once the media server saw the client there. The announcement
/// without a channel is the move, not a kick: the client ends in the new channel's room.
#[test]
fn move_survives_the_gateway_leave_announcement() {
    let mut app = connected_app();

    // The leave first, as it reached the reporter's client 27 ms after the op 4.
    join(&mut app, STAGE_TARGET);
    let effects = state_update(&mut app, state_json(None, CHARLIE, MINE));
    assert_eq!(disconnects(&effects), 0, "{effects:?}");
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    assert!(op4(&effects).is_empty(), "{effects:?}");
    assert!(
        matches!(
            &app.voice.connection,
            VoiceConnection::AwaitingServer { moving: Some(from), channel_id, .. }
                if from.left && *channel_id == STAGE
        ),
        "{:?}",
        app.voice.connection
    );
    let effects = server_update(&mut app, server_update_json(STAGE, MINE, "stage.jwt"));
    assert!(
        matches!(voice_commands(&effects)[..], [VoiceCommand::Connect { .. }]),
        "{effects:?}"
    );
    let effects = room(&mut app, VoiceEvent::Connected);
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    assert_connected(&app, STAGE_TARGET);
    state_update(&mut app, state_json(Some(STAGE), CHARLIE, MINE));
    assert_connected(&app, STAGE_TARGET);
    assert_eq!(
        app.voice.own_state().and_then(|state| state.channel_id),
        Some(STAGE)
    );

    // The server update first, the leave after it.
    join(&mut app, HANGOUT_TARGET);
    server_update(&mut app, server_update_json(HANGOUT, MINE, "hangout.jwt"));
    let effects = state_update(&mut app, state_json(None, CHARLIE, MINE));
    assert_eq!(disconnects(&effects), 0, "{effects:?}");
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connecting { .. }
    ));
    room(&mut app, VoiceEvent::Connected);
    state_update(&mut app, state_json(Some(HANGOUT), CHARLIE, MINE));
    assert_connected(&app, HANGOUT_TARGET);

    // Once the move is over, a connection taken out of its channel is gone again.
    let effects = state_update(&mut app, state_json(None, CHARLIE, MINE));
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));
    assert_eq!(disconnects(&effects), 1, "{effects:?}");

    // A move while the room of the first join is still being joined: that join is given up
    // (op 4 leave with its connection id) and the other channel joined afresh.
    let mut app = ready_app();
    join(&mut app, HANGOUT_TARGET);
    server_update(&mut app, payload(VOICE_SERVER_UPDATE));
    let effects = join(&mut app, STAGE_TARGET);
    let frames = op4(&effects);
    assert_eq!(frames.len(), 2, "{effects:?}");
    assert_eq!(frames[0]["channel_id"], Value::Null);
    assert_eq!(frames[0]["connection_id"], json!(MINE));
    assert_eq!(frames[1]["channel_id"], json!(STAGE.0.to_string()));
    assert_eq!(frames[1]["connection_id"], Value::Null);
    server_update(&mut app, server_update_json(STAGE, MINE, "stage.jwt"));
    room(&mut app, VoiceEvent::Connected);
    assert_connected(&app, STAGE_TARGET);
}

/// A move that fails after the server took the connection out of the channel it came from
/// cannot go back there: it ends in "Connection failed", with the room left, never silently.
#[test]
fn move_failing_after_the_leave_reports_the_failure() {
    // Refused.
    let mut app = connected_app();
    join(&mut app, STAGE_TARGET);
    state_update(&mut app, state_json(None, CHARLIE, MINE));
    let effects = app.apply(gateway_error(GatewayErrorCode::VoiceChannelFull));
    assert_eq!(disconnects(&effects), 1, "{effects:?}");
    assert_eq!(chimes(&effects), vec![Chime::VoiceDisconnect]);
    assert_eq!(
        failure(&app),
        Some((
            STAGE_TARGET,
            VoiceFailure::Gateway(GatewayErrorCode::VoiceChannelFull)
        ))
    );

    // Not answered.
    let mut app = connected_app();
    let effects = join(&mut app, STAGE_TARGET);
    let [(timer, _)] = timers(&effects)[..] else {
        panic!("one timer expected: {effects:?}");
    };
    state_update(&mut app, state_json(None, CHARLIE, MINE));
    let effects = app.apply(CoreEvent::Timer(timer));
    assert_eq!(disconnects(&effects), 1, "{effects:?}");
    assert_eq!(failure(&app), Some((STAGE_TARGET, VoiceFailure::Timeout)));

    // Refused before the leave (no permission, channel full): the user stays where they were,
    // and a later leave announcement is a kick again.
    let mut app = connected_app();
    join(&mut app, STAGE_TARGET);
    let effects = app.apply(gateway_error(GatewayErrorCode::VoicePermissionDenied));
    assert_eq!(disconnects(&effects), 0, "{effects:?}");
    assert_connected(&app, HANGOUT_TARGET);
    state_update(&mut app, state_json(None, CHARLIE, MINE));
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));
}

/// The gateway session of `READY.json`.
const SESSION: &str = "c0ffee5e55104d1e8a2b1f0e9d8c7b6a";
/// An earlier connection of this same gateway session.
const EARLIER: &str = "zesty-lynx";

/// A plain join of "Hangout" up to `Connected` as [`MINE`], answered in the real gateway's
/// order: the server update, the room, then the state once LiveKit confirmed the connection.
fn plainly_joined_app() -> App {
    let mut app = ready_app();
    join(&mut app, HANGOUT_TARGET);
    server_update(&mut app, payload(VOICE_SERVER_UPDATE));
    room(&mut app, VoiceEvent::Connected);
    let mut mine = state_json(Some(HANGOUT), CHARLIE, MINE);
    mine["session_id"] = json!(SESSION);
    state_update(&mut app, mine);
    assert_connected(&app, HANGOUT_TARGET);
    assert_eq!(own_rows(&app), [MINE.to_owned()]);
    app
}

/// This user's connections listed under "Hangout" in the sidebar.
fn own_rows(app: &App) -> Vec<String> {
    voice_channel_participants(app, HANGOUT)
        .into_iter()
        .filter(|row| row.user_id == CHARLIE)
        .map(|row| row.connection_id)
        .collect()
}

/// #1543: the gateway restores a connection left less than a minute ago when LiveKit
/// confirms it late (`try_restore_from_recently_disconnected`) and announces it again. When
/// that earlier connection of the same session lands after the client's own, it must not
/// take the own row out of the channel; when it then leaves, the own row is still there.
#[test]
fn an_earlier_connection_of_the_session_announced_late_keeps_the_own_row() {
    let mut app = plainly_joined_app();

    let mut earlier = state_json(Some(HANGOUT), CHARLIE, EARLIER);
    earlier["session_id"] = json!(SESSION);
    state_update(&mut app, earlier);
    assert_connected(&app, HANGOUT_TARGET);
    assert!(
        own_rows(&app).contains(&MINE.to_owned()),
        "{:?}",
        own_rows(&app)
    );

    let mut left = state_json(None, CHARLIE, EARLIER);
    left["session_id"] = json!(SESSION);
    state_update(&mut app, left);
    assert_eq!(own_rows(&app), [MINE.to_owned()]);
    assert_connected(&app, HANGOUT_TARGET);
}

/// #1543: a snapshot (`GUILD_SYNC`, `GUILD_CREATE`, `READY`) that lists the client's own
/// connection and an earlier one of the same session keeps the own one, whichever order the
/// server's map gives them in.
#[test]
fn a_snapshot_with_an_earlier_connection_of_the_session_keeps_the_own_row() {
    for own_first in [true, false] {
        let mut app = plainly_joined_app();
        let mut mine = state_json(Some(HANGOUT), CHARLIE, MINE);
        mine["session_id"] = json!(SESSION);
        let mut earlier = state_json(Some(HANGOUT), CHARLIE, EARLIER);
        earlier["session_id"] = json!(SESSION);
        let listed = if own_first {
            vec![mine, earlier]
        } else {
            vec![earlier, mine]
        };
        let mut guild = payload(READY)["guilds"][0].clone();
        assert_eq!(guild["id"], json!(FORKED.0.to_string()));
        guild["voice_states"] = Value::Array(listed);
        dispatch(&mut app, "GUILD_SYNC", guild);
        assert!(
            own_rows(&app).contains(&MINE.to_owned()),
            "own first: {own_first}: {:?}",
            own_rows(&app)
        );

        let mut left = state_json(None, CHARLIE, EARLIER);
        left["session_id"] = json!(SESSION);
        state_update(&mut app, left);
        assert_eq!(own_rows(&app), [MINE.to_owned()], "own first: {own_first}");
    }
}

/// Without a connection of its own the client still drops a session's connection whose
/// leave was lost (the original's `removeStaleSessionConnections`), and with one it still
/// drops the session's earlier connection when its own is announced.
#[test]
fn the_own_connection_replaces_an_earlier_one_of_the_session() {
    let mut app = ready_app();
    let mut earlier = state_json(Some(HANGOUT), CHARLIE, EARLIER);
    earlier["session_id"] = json!(SESSION);
    state_update(&mut app, earlier);
    assert_eq!(own_rows(&app), [EARLIER.to_owned()]);

    join(&mut app, HANGOUT_TARGET);
    server_update(&mut app, payload(VOICE_SERVER_UPDATE));
    room(&mut app, VoiceEvent::Connected);
    let mut mine = state_json(Some(HANGOUT), CHARLIE, MINE);
    mine["session_id"] = json!(SESSION);
    state_update(&mut app, mine);
    assert_eq!(own_rows(&app), [MINE.to_owned()]);
}

#[test]
fn kicked_by_moderator_goes_idle_and_plays_disconnect_chime() {
    let mut app = connected_app();

    // Someone else leaving is not about this client.
    state_update(&mut app, state_json(Some(HANGOUT), ADA, THEIRS));
    let effects = state_update(&mut app, state_json(None, ADA, THEIRS));
    assert!(voice_commands(&effects).is_empty(), "{effects:?}");
    assert_connected(&app, HANGOUT_TARGET);

    let effects = state_update(&mut app, state_json(None, CHARLIE, MINE));
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));
    assert_eq!(disconnects(&effects), 1, "{effects:?}");
    assert_eq!(chimes(&effects), vec![Chime::VoiceDisconnect]);
    assert!(
        audio_commands(&effects).contains(&&AudioCommand::StopCapture),
        "{effects:?}"
    );
    // The server already knows: no op 4.
    assert!(op4(&effects).is_empty(), "{effects:?}");

    // Moved by a moderator: the connection follows, and the server update that comes with
    // the move connects the new channel's room.
    let mut app = connected_app();
    let effects = state_update(&mut app, state_json(Some(STAGE), CHARLIE, MINE));
    assert!(voice_commands(&effects).is_empty(), "{effects:?}");
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    assert_connected(&app, STAGE_TARGET);
    let effects = server_update(&mut app, server_update_json(STAGE, MINE, "stage.jwt"));
    assert!(
        matches!(voice_commands(&effects)[..], [VoiceCommand::Connect { .. }]),
        "{effects:?}"
    );
    assert_eq!(app.voice.connection.target(), Some(STAGE_TARGET));
}

#[test]
fn resume_resends_op4() {
    let mut app = connected_app();
    user(&mut app, UserAction::ToggleSelfMute);
    let expected = json!({
        "guild_id": FORKED.0.to_string(),
        "channel_id": HANGOUT.0.to_string(),
        "self_mute": true,
        "self_deaf": false,
        "self_video": false,
        "self_stream": false,
        "viewer_stream_keys": [],
        "connection_id": MINE,
    });

    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::Resumed));
    assert_eq!(op4(&effects), vec![expected.clone()]);
    // The room stays up meanwhile.
    assert!(voice_commands(&effects).is_empty(), "{effects:?}");
    assert_connected(&app, HANGOUT_TARGET);

    // A new session (`READY`) that still lists the connection does the same.
    let effects = dispatch(&mut app, "READY", ready_listing(MINE));
    assert_eq!(op4(&effects), vec![expected]);
    assert!(disconnects(&effects) == 0, "{effects:?}");
    assert_connected(&app, HANGOUT_TARGET);

    // Not in voice: nothing to re-send.
    let mut app = ready_app();
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::Resumed));
    assert!(op4(&effects).is_empty(), "{effects:?}");

    // The join itself may have been lost with the old connection: it is sent again.
    join(&mut app, HANGOUT_TARGET);
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::Resumed));
    assert_eq!(op4(&effects).len(), 1, "{effects:?}");
    assert_eq!(op4(&effects)[0]["connection_id"], Value::Null);
    assert_eq!(op4(&effects)[0]["channel_id"], json!(HANGOUT.0.to_string()));
}

/// The `READY` fixture with this client's connection `connection` in Hangout.
fn ready_listing(connection: &str) -> Value {
    let mut ready = payload(READY);
    let forked = ready["guilds"]
        .as_array_mut()
        .expect("guilds")
        .iter_mut()
        .find(|guild| guild["id"] == json!(FORKED.0.to_string()))
        .expect("Forked in READY");
    let mut state = state_json(Some(HANGOUT), CHARLIE, connection);
    state["session_id"] = json!("an-earlier-session");
    forked["voice_states"]
        .as_array_mut()
        .expect("voice states")
        .push(state);
    ready
}

#[test]
fn a_new_ready_without_the_connection_joins_again() {
    // The server ended the connection with the gateway session (#1410): the new `READY`
    // lists Forked without it. An op 4 naming it would be refused, so the client joins
    // Hangout again, the room staying up until the new one replaces it.
    let mut app = connected_app();
    let effects = dispatch(&mut app, "READY", payload(READY));
    let sent = op4(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0]["connection_id"], Value::Null);
    assert_eq!(sent[0]["channel_id"], json!(HANGOUT.0.to_string()));
    assert_eq!(disconnects(&effects), 0, "{effects:?}");
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    assert!(
        !audio_commands(&effects).contains(&&AudioCommand::StopCapture),
        "{effects:?}"
    );
    assert!(app.voice.connection.is_live());
    assert_eq!(app.voice.connection.target(), Some(HANGOUT_TARGET));
    assert!(
        app.voice.states.by_connection(MINE).is_none(),
        "the lost connection is not listed"
    );

    // The server's removal of the old connection, still arriving, changes nothing.
    let effects = state_update(&mut app, state_json(None, CHARLIE, MINE));
    assert_eq!(disconnects(&effects), 0, "{effects:?}");
    assert!(app.voice.connection.is_live());

    // The answer, on a new connection: the room is replaced, not left, without a chime.
    state_update(&mut app, state_json(Some(HANGOUT), CHARLIE, THEIRS));
    let effects = server_update(&mut app, server_update_json(HANGOUT, THEIRS, "again.jwt"));
    assert!(
        matches!(voice_commands(&effects)[..], [VoiceCommand::Connect { .. }]),
        "{effects:?}"
    );
    room(&mut app, VoiceEvent::Connected);
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    assert!(matches!(
        &app.voice.connection,
        VoiceConnection::Connected { target, connection_id, .. }
            if *target == HANGOUT_TARGET && connection_id == THEIRS
    ));

    // No answer at all: the call ends as a move that left its channel does.
    let mut app = connected_app();
    let effects = dispatch(&mut app, "READY", payload(READY));
    let timer = timers(&effects)
        .iter()
        .find(|(_, after)| *after == Duration::from_secs(15))
        .map(|(timer, _)| *timer)
        .expect("the join's timeout");
    let effects = app.apply(CoreEvent::Timer(timer));
    assert_eq!(failure(&app), Some((HANGOUT_TARGET, VoiceFailure::Timeout)));
    assert_eq!(disconnects(&effects), 1, "{effects:?}");
}

#[test]
fn fresh_server_update_reconnects_without_leaving() {
    let mut app = connected_app();

    let effects = server_update(&mut app, server_update_json(HANGOUT, MINE, "refreshed.jwt"));
    let [
        VoiceCommand::Connect {
            url,
            token,
            e2ee_key,
            max_bitrate,
            stereo,
        },
    ] = voice_commands(&effects)[..]
    else {
        panic!("exactly one Connect and no Disconnect expected: {effects:?}");
    };
    assert_eq!(url.as_str(), "wss://fluxer.example/livekit");
    assert_eq!(token.expose_secret(), "refreshed.jwt");
    assert_eq!(*max_bitrate, 64_000);
    assert!(!stereo);
    assert!(e2ee_key.is_none());
    assert!(op4(&effects).is_empty(), "{effects:?}");
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    assert!(
        !audio_commands(&effects).contains(&&AudioCommand::StopCapture),
        "{effects:?}"
    );
    assert_eq!(app.voice.connection.connection_id(), Some(MINE));
    assert_eq!(app.voice.connection.target(), Some(HANGOUT_TARGET));

    let effects = room(&mut app, VoiceEvent::Connected);
    assert_connected(&app, HANGOUT_TARGET);
    // The new room's track starts muted like the first one's did.
    assert_eq!(mic_muted(&effects), Some(false));
    // Capture never stopped, so it is not started twice.
    assert!(
        !audio_commands(&effects)
            .iter()
            .any(|command| matches!(command, AudioCommand::StartCapture(_))),
        "{effects:?}"
    );
}

#[test]
fn deafen_implies_mute_and_undeafen_restores() {
    let mut app = ready_app();
    assert_eq!(app.machine.voice.local, LocalVoiceState::default());
    assert!(!effective_mute(&app) && !effective_deaf(&app));

    // Not muted before: deafening mutes, undeafening unmutes again.
    let effects = user(&mut app, UserAction::ToggleSelfDeaf);
    assert_eq!(
        app.machine.voice.local,
        LocalVoiceState {
            self_mute: true,
            self_deaf: true
        }
    );
    assert!(effective_mute(&app) && effective_deaf(&app));
    assert_eq!(chimes(&effects), vec![Chime::Deafen]);
    let effects = user(&mut app, UserAction::ToggleSelfDeaf);
    assert_eq!(app.machine.voice.local, LocalVoiceState::default());
    assert!(!effective_mute(&app) && !effective_deaf(&app));
    assert_eq!(chimes(&effects), vec![Chime::Undeafen]);

    // Muted before: undeafening leaves the microphone muted.
    let effects = user(&mut app, UserAction::ToggleSelfMute);
    assert_eq!(chimes(&effects), vec![Chime::Mute]);
    user(&mut app, UserAction::ToggleSelfDeaf);
    user(&mut app, UserAction::ToggleSelfDeaf);
    assert_eq!(
        app.machine.voice.local,
        LocalVoiceState {
            self_mute: true,
            self_deaf: false
        }
    );
    let effects = user(&mut app, UserAction::ToggleSelfMute);
    assert_eq!(chimes(&effects), vec![Chime::Unmute]);
    assert_eq!(app.machine.voice.local, LocalVoiceState::default());

    // Unmuting while deafened undeafens too, as the original does.
    user(&mut app, UserAction::ToggleSelfDeaf);
    let effects = user(&mut app, UserAction::ToggleSelfMute);
    assert_eq!(app.machine.voice.local, LocalVoiceState::default());
    assert_eq!(chimes(&effects), vec![Chime::Unmute]);
    // Nothing of this went anywhere: the client is not in voice.
    assert!(op4(&effects).is_empty() && voice_commands(&effects).is_empty());

    // In voice, the gateway and the track follow.
    let mut app = connected_app();
    let effects = user(&mut app, UserAction::ToggleSelfDeaf);
    let frames = op4(&effects);
    assert_eq!(frames.len(), 1, "{effects:?}");
    assert_eq!(frames[0]["self_mute"], json!(true));
    assert_eq!(frames[0]["self_deaf"], json!(true));
    assert_eq!(frames[0]["channel_id"], json!(HANGOUT.0.to_string()));
    assert_eq!(frames[0]["connection_id"], json!(MINE));
    assert_eq!(mic_muted(&effects), Some(true));

    let effects = user(&mut app, UserAction::ToggleSelfDeaf);
    let frames = op4(&effects);
    assert_eq!(frames[0]["self_mute"], json!(false));
    assert_eq!(frames[0]["self_deaf"], json!(false));
    assert_eq!(mic_muted(&effects), Some(false));

    // A join carries the flags the user set beforehand.
    let mut app = ready_app();
    user(&mut app, UserAction::ToggleSelfDeaf);
    let effects = join(&mut app, HANGOUT_TARGET);
    assert_eq!(op4(&effects)[0]["self_mute"], json!(true));
    assert_eq!(op4(&effects)[0]["self_deaf"], json!(true));
    // Changed while the server has not answered: sent as soon as there is a connection.
    user(&mut app, UserAction::ToggleSelfDeaf);
    let effects = server_update(&mut app, payload(VOICE_SERVER_UPDATE));
    let frames = op4(&effects);
    assert_eq!(frames.len(), 1, "{effects:?}");
    assert_eq!(frames[0]["self_deaf"], json!(false));
    assert_eq!(frames[0]["connection_id"], json!(MINE));
    let effects = room(&mut app, VoiceEvent::Connected);
    assert_eq!(mic_muted(&effects), Some(false));
}

#[test]
fn server_mute_blocks_unmute_of_track() {
    let mut app = connected_app();

    let mut muted = state_json(Some(HANGOUT), CHARLIE, MINE);
    muted["mute"] = json!(true);
    let effects = state_update(&mut app, muted.clone());
    assert_eq!(mic_muted(&effects), Some(true));
    assert!(effective_mute(&app));
    assert!(!effective_deaf(&app));
    // The server's mute is not the user's.
    assert!(!app.machine.voice.local.self_mute);
    assert_connected(&app, HANGOUT_TARGET);

    // Muting and unmuting oneself tells the gateway but leaves the track muted.
    let effects = user(&mut app, UserAction::ToggleSelfMute);
    assert_eq!(op4(&effects).len(), 1);
    assert_eq!(mic_muted(&effects), None, "{effects:?}");
    let effects = user(&mut app, UserAction::ToggleSelfMute);
    assert_eq!(op4(&effects).len(), 1);
    assert_eq!(mic_muted(&effects), None, "{effects:?}");
    assert!(effective_mute(&app));

    // The moderator lifts the mute.
    let effects = state_update(&mut app, state_json(Some(HANGOUT), CHARLIE, MINE));
    assert_eq!(mic_muted(&effects), Some(false));
    assert!(!effective_mute(&app));

    // No permission to speak, and a server deafen, mute the track as well.
    let mut suppressed = state_json(Some(HANGOUT), CHARLIE, MINE);
    suppressed["suppress"] = json!(true);
    let effects = state_update(&mut app, suppressed);
    assert_eq!(mic_muted(&effects), Some(true));
    assert!(effective_mute(&app) && !effective_deaf(&app));
    let mut deafened = state_json(Some(HANGOUT), CHARLIE, MINE);
    deafened["deaf"] = json!(true);
    let effects = state_update(&mut app, deafened);
    assert_eq!(mic_muted(&effects), None, "still muted: {effects:?}");
    assert!(effective_mute(&app) && effective_deaf(&app));

    // Another device of the same user being muted is not this connection's business.
    let mut app = connected_app();
    let mut other_device = state_json(Some(HANGOUT), CHARLIE, THEIRS);
    other_device["mute"] = json!(true);
    let effects = state_update(&mut app, other_device);
    assert_eq!(mic_muted(&effects), None, "{effects:?}");
    assert!(!effective_mute(&app));
}

fn at(millis: i64) -> Timestamp {
    Timestamp::from_unix_millis(millis).expect("a time")
}

/// The endpoint and the time the room was joined of a live connection.
#[track_caller]
fn endpoint_and_since(app: &App) -> (String, Timestamp) {
    match &app.voice.connection {
        VoiceConnection::Connected {
            endpoint, since, ..
        }
        | VoiceConnection::Reconnecting {
            endpoint, since, ..
        } => (endpoint.clone(), *since),
        other => panic!("expected a live connection, got {other:?}"),
    }
}

/// A live connection keeps its room's LiveKit endpoint (#122) and the time the room was
/// joined, by the store's clock (#109): a reconnection keeps both, the room of another
/// channel starts the time again, and a refused move goes back to what the connection had.
#[test]
fn live_connection_keeps_its_endpoint_and_when_it_was_joined() {
    let mut app = ready_app();
    let fixture = payload(VOICE_SERVER_UPDATE)["endpoint"]
        .as_str()
        .expect("the fixture's endpoint")
        .to_owned();
    app.notif_settings.set_clock(Clock::Fixed(at(1_000_000)));
    join(&mut app, HANGOUT_TARGET);
    state_update(&mut app, state_json(Some(HANGOUT), CHARLIE, MINE));
    server_update(&mut app, payload(VOICE_SERVER_UPDATE));
    app.notif_settings.set_clock(Clock::Fixed(at(1_500_000)));
    room(&mut app, VoiceEvent::Connected);
    assert_eq!(endpoint_and_since(&app), (fixture.clone(), at(1_500_000)));

    app.notif_settings.set_clock(Clock::Fixed(at(2_000_000)));
    room(&mut app, VoiceEvent::Reconnecting);
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Reconnecting { .. }
    ));
    assert_eq!(endpoint_and_since(&app), (fixture.clone(), at(1_500_000)));
    room(&mut app, VoiceEvent::Reconnected);
    assert_connected(&app, HANGOUT_TARGET);
    assert_eq!(endpoint_and_since(&app), (fixture.clone(), at(1_500_000)));

    // A move: the new channel's room, from when it is joined.
    join(&mut app, STAGE_TARGET);
    state_update(&mut app, state_json(Some(STAGE), CHARLIE, MINE));
    let mut stage = server_update_json(STAGE, MINE, "stage.jwt");
    stage["endpoint"] = json!("wss://stage.example:7443/livekit");
    server_update(&mut app, stage);
    app.notif_settings.set_clock(Clock::Fixed(at(3_000_000)));
    room(&mut app, VoiceEvent::Connected);
    assert_connected(&app, STAGE_TARGET);
    let moved = ("wss://stage.example:7443/livekit".to_owned(), at(3_000_000));
    assert_eq!(endpoint_and_since(&app), moved);

    // A move the server refuses: still the same room, endpoint and time.
    app.notif_settings.set_clock(Clock::Fixed(at(4_000_000)));
    join(&mut app, HANGOUT_TARGET);
    app.apply(gateway_error(GatewayErrorCode::VoiceChannelFull));
    assert_connected(&app, STAGE_TARGET);
    assert_eq!(endpoint_and_since(&app), moved);
}

#[test]
fn room_disconnect_goes_reconnecting_then_failed() {
    let mut app = connected_app();

    let effects = room(&mut app, VoiceEvent::Reconnecting);
    assert!(effects.is_empty(), "{effects:?}");
    assert!(matches!(
        &app.voice.connection,
        VoiceConnection::Reconnecting { target, connection_id, .. }
            if *target == HANGOUT_TARGET && connection_id == MINE
    ));

    let effects = room(&mut app, VoiceEvent::Reconnected);
    assert!(op4(&effects).is_empty(), "{effects:?}");
    assert_connected(&app, HANGOUT_TARGET);

    room(&mut app, VoiceEvent::Reconnecting);
    let effects = room(
        &mut app,
        VoiceEvent::Disconnected {
            reason: DisconnectReason::ConnectionLost,
        },
    );
    assert!(matches!(
        failure(&app),
        Some((HANGOUT_TARGET, VoiceFailure::Room(_)))
    ));
    // The server is told that the connection is over, so nobody sees a ghost in the channel.
    let frames = op4(&effects);
    assert_eq!(frames.len(), 1, "{effects:?}");
    assert_eq!(frames[0]["channel_id"], Value::Null);
    assert_eq!(frames[0]["connection_id"], json!(MINE));
    assert!(
        audio_commands(&effects).contains(&&AudioCommand::StopCapture),
        "{effects:?}"
    );
    assert_eq!(chimes(&effects), vec![Chime::VoiceDisconnect]);
    // The room is already gone.
    assert_eq!(disconnects(&effects), 0, "{effects:?}");

    // "Try again" is a fresh join.
    let effects = user(&mut app, UserAction::RetryVoice);
    assert_eq!(op4(&effects)[0]["connection_id"], Value::Null);
    assert_eq!(op4(&effects)[0]["channel_id"], json!(HANGOUT.0.to_string()));

    // The room cannot be reached at all.
    let mut app = ready_app();
    join(&mut app, HANGOUT_TARGET);
    server_update(&mut app, payload(VOICE_SERVER_UPDATE));
    let effects = room(
        &mut app,
        VoiceEvent::ConnectFailed {
            error: "signal connection refused".to_owned(),
        },
    );
    assert_eq!(
        failure(&app),
        Some((
            HANGOUT_TARGET,
            VoiceFailure::Room("signal connection refused".to_owned())
        ))
    );
    assert_eq!(op4(&effects).len(), 1, "{effects:?}");
    assert!(chimes(&effects).is_empty(), "{effects:?}");
}

#[test]
fn server_update_for_other_connection_is_ignored() {
    let mut app = connected_app();
    let effects = server_update(&mut app, server_update_json(HANGOUT, THEIRS, "other.jwt"));
    assert!(effects.is_empty(), "{effects:?}");
    assert_connected(&app, HANGOUT_TARGET);

    // The peer-to-peer form is never asked for and never acted on.
    let effects = server_update(&mut app, payload(VOICE_SERVER_UPDATE_P2P));
    assert!(effects.is_empty(), "{effects:?}");
    assert_connected(&app, HANGOUT_TARGET);

    // Not in voice at all.
    let mut app = ready_app();
    let effects = server_update(&mut app, payload(VOICE_SERVER_UPDATE));
    assert!(effects.is_empty(), "{effects:?}");
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));

    // Waiting for "Stage": the answer to an earlier join of "Hangout" is not it.
    join(&mut app, STAGE_TARGET);
    let effects = server_update(&mut app, payload(VOICE_SERVER_UPDATE));
    assert!(effects.is_empty(), "{effects:?}");
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::AwaitingServer {
            channel_id: STAGE,
            ..
        }
    ));

    // A move waits for its own connection.
    let mut app = connected_app();
    join(&mut app, STAGE_TARGET);
    let effects = server_update(&mut app, server_update_json(STAGE, THEIRS, "other.jwt"));
    assert!(effects.is_empty(), "{effects:?}");
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::AwaitingServer { .. }
    ));
}

#[test]
fn unusable_endpoint_fails_the_join() {
    let mut app = ready_app();
    join(&mut app, HANGOUT_TARGET);
    let mut d = server_update_json(HANGOUT, MINE, "fixture.jwt");
    d["endpoint"] = json!("not a url");
    let effects = server_update(&mut app, d);
    assert!(matches!(
        failure(&app),
        Some((HANGOUT_TARGET, VoiceFailure::Room(_)))
    ));
    assert!(voice_commands(&effects).is_empty(), "{effects:?}");
    // The server made a connection for this client; it is given back.
    assert_eq!(op4(&effects).len(), 1, "{effects:?}");
    assert_eq!(op4(&effects)[0]["connection_id"], json!(MINE));
}

/// The one op 4 in `effects` gives connection [`MINE`] back, and no room is joined.
#[track_caller]
fn assert_given_back(effects: &[Effect]) {
    let sent = op4(effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0]["channel_id"], Value::Null);
    assert_eq!(sent[0]["connection_id"], json!(MINE));
    assert!(
        !voice_commands(effects)
            .iter()
            .any(|command| matches!(command, VoiceCommand::Connect { .. })),
        "{effects:?}"
    );
}

#[test]
fn a_fluxer_voice_call_fails_the_join_without_reaching_livekit() {
    let mut app = ready_app();
    let effects = join(&mut app, HANGOUT_TARGET);
    // The client never claims the engine.
    assert_eq!(op4(&effects)[0].get("fluxer_voice"), None);

    let effects = server_update(&mut app, payload(VOICE_SERVER_UPDATE_FLUXER_VOICE));
    assert_eq!(
        failure(&app),
        Some((HANGOUT_TARGET, VoiceFailure::Unsupported))
    );
    assert_given_back(&effects);
    assert!(voice_commands(&effects).is_empty(), "{effects:?}");
    assert!(chimes(&effects).is_empty(), "{effects:?}");

    // Trying again when the call is on LiveKit works as ever.
    user(&mut app, UserAction::RetryVoice);
    server_update(&mut app, payload(VOICE_SERVER_UPDATE));
    room(&mut app, VoiceEvent::Connected);
    assert_connected(&app, HANGOUT_TARGET);
}

#[test]
fn a_live_call_that_goes_to_fluxer_voice_is_left() {
    // Another connection's update is not this client's business.
    let mut app = connected_app();
    let mut d = payload(VOICE_SERVER_UPDATE_FLUXER_VOICE);
    d["connection_id"] = json!(THEIRS);
    let effects = server_update(&mut app, d);
    assert!(effects.is_empty(), "{effects:?}");
    assert_connected(&app, HANGOUT_TARGET);

    let effects = server_update(&mut app, payload(VOICE_SERVER_UPDATE_FLUXER_VOICE));
    assert_eq!(
        failure(&app),
        Some((HANGOUT_TARGET, VoiceFailure::Unsupported))
    );
    assert_given_back(&effects);
    assert_eq!(disconnects(&effects), 1, "{effects:?}");
    assert_eq!(chimes(&effects), [Chime::VoiceDisconnect]);

    // A move answered with the new engine leaves the old room too.
    let mut app = connected_app();
    join(&mut app, STAGE_TARGET);
    let mut d = payload(VOICE_SERVER_UPDATE_FLUXER_VOICE);
    d["channel_id"] = json!(STAGE.0.to_string());
    let effects = server_update(&mut app, d);
    assert_eq!(
        failure(&app),
        Some((STAGE_TARGET, VoiceFailure::Unsupported))
    );
    assert_given_back(&effects);
    assert_eq!(disconnects(&effects), 1, "{effects:?}");
}

#[test]
fn local_state_is_saved_and_loaded() {
    let mut app = new_app();
    let mut settings = LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned());
    // A settings file from before voice has no such section: nothing is muted.
    assert_eq!(settings.voice, LocalVoiceState::default());
    settings.voice = LocalVoiceState {
        self_mute: true,
        self_deaf: false,
    };
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    log_in(&mut app);
    assert!(app.machine.voice.local.self_mute);
    assert!(effective_mute(&app));
    // The stored choice goes out with the join.
    let effects = join(&mut app, HANGOUT_TARGET);
    assert_eq!(op4(&effects)[0]["self_mute"], json!(true));
    user(&mut app, UserAction::LeaveVoice);

    let saved = |effects: &[Effect]| {
        effects.iter().find_map(|effect| match effect {
            Effect::Persist(PersistOp::SaveMachineSettings(settings)) => Some(settings.voice),
            _ => None,
        })
    };
    let effects = user(&mut app, UserAction::ToggleSelfDeaf);
    assert_eq!(
        saved(&effects),
        Some(LocalVoiceState {
            self_mute: true,
            self_deaf: true
        })
    );
    let effects = user(&mut app, UserAction::ToggleSelfDeaf);
    assert_eq!(
        saved(&effects),
        Some(LocalVoiceState {
            self_mute: true,
            self_deaf: false
        })
    );
    // Something that is not a setting writes nothing.
    let effects = user(&mut app, UserAction::LeaveVoice);
    assert!(saved(&effects).is_none());
}

#[test]
fn logout_leaves_the_room() {
    let mut app = connected_app();
    let effects = user(&mut app, UserAction::Logout);
    assert_eq!(disconnects(&effects), 1, "{effects:?}");
    assert!(
        audio_commands(&effects).contains(&&AudioCommand::StopCapture),
        "{effects:?}"
    );
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));
    assert!(app.session.user().is_none());

    // Logged out, nothing about voice is acted on.
    let effects = join(&mut app, HANGOUT_TARGET);
    assert!(op4(&effects).is_empty(), "{effects:?}");
    let effects = room(&mut app, VoiceEvent::Connected);
    assert!(effects.is_empty(), "{effects:?}");
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));
}

#[test]
fn events_of_later_tasks_are_accepted() {
    let mut app = connected_app();
    // A participant joining is answered with the codec advertisement (`voice_settings.rs`)
    // and given its time to advertise (`stream_codec.rs`), nothing else.
    let effects = app.apply(CoreEvent::Voice(VoiceEvent::ParticipantJoined {
        identity: format!("user_{}_{THEIRS}", ADA.0),
    }));
    assert!(
        matches!(
            effects.as_slice(),
            [
                Effect::Voice(VoiceCommand::PublishData { .. }),
                Effect::Schedule { after, .. },
            ] if *after == CODEC_ADVERTISEMENT_GRACE
        ),
        "{effects:?}"
    );
    for event in [
        CoreEvent::Voice(VoiceEvent::Rtt(Duration::from_millis(23))),
        CoreEvent::Audio(AudioEvent::LocalLevel {
            rms: 0.1,
            gate_open: true,
            gate: None,
        }),
        CoreEvent::Audio(AudioEvent::DeviceLost { input: true }),
    ] {
        let effects = app.apply(event);
        assert!(effects.is_empty(), "{effects:?}");
    }
    // A published microphone is the live room's business (`voice_live.rs`); the connection
    // stays as it is.
    app.apply(CoreEvent::Voice(VoiceEvent::TrackPublished {
        identity: format!("user_{}_{THEIRS}", ADA.0),
        sid: "TR_1".to_owned(),
        source: TrackSource::Microphone,
    }));
    assert_connected(&app, HANGOUT_TARGET);
}

/// One step of the random walk. Timers are picked from the ids the store handed out, so
/// stale and live ones both fire.
#[derive(Clone, Debug)]
enum Step {
    Join(u8),
    Leave,
    Retry,
    Dismiss,
    Mute,
    Deafen,
    ServerUpdate {
        channel: u8,
        connection: u8,
        valid: bool,
    },
    OwnState {
        channel: Option<u8>,
        connection: u8,
        flags: u8,
    },
    Error(u8),
    Timer(u8),
    Room(u8),
    Resumed,
    Ready,
    Logout,
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        (0_u8..4).prop_map(Step::Join),
        Just(Step::Leave),
        Just(Step::Retry),
        Just(Step::Dismiss),
        Just(Step::Mute),
        Just(Step::Deafen),
        (0_u8..3, 0_u8..2, any::<bool>()).prop_map(|(channel, connection, valid)| {
            Step::ServerUpdate {
                channel,
                connection,
                valid,
            }
        }),
        (proptest::option::of(0_u8..3), 0_u8..2, 0_u8..8).prop_map(
            |(channel, connection, flags)| Step::OwnState {
                channel,
                connection,
                flags
            }
        ),
        (0_u8..4).prop_map(Step::Error),
        (0_u8..8).prop_map(Step::Timer),
        (0_u8..6).prop_map(Step::Room),
        Just(Step::Resumed),
        Just(Step::Ready),
        Just(Step::Logout),
    ]
}

fn walk_channel(index: u8) -> Snowflake {
    [HANGOUT, STAGE, ELSEWHERE][usize::from(index) % 3]
}

fn walk_target(index: u8) -> VoiceTarget {
    match index % 4 {
        0 => HANGOUT_TARGET,
        1 => STAGE_TARGET,
        2 => VoiceTarget {
            guild_id: Some(OTHER_GUILD),
            channel_id: ELSEWHERE,
        },
        // A DM call.
        _ => VoiceTarget {
            guild_id: None,
            channel_id: ELSEWHERE,
        },
    }
}

fn walk_connection(index: u8) -> &'static str {
    if index.is_multiple_of(2) {
        MINE
    } else {
        THEIRS
    }
}

fn walk_event(step: &Step, issued: &[TimerId]) -> CoreEvent {
    match step {
        Step::Join(target) => {
            let target = walk_target(*target);
            CoreEvent::User(UserAction::JoinVoice {
                guild_id: target.guild_id,
                channel_id: target.channel_id,
            })
        }
        Step::Leave => CoreEvent::User(UserAction::LeaveVoice),
        Step::Retry => CoreEvent::User(UserAction::RetryVoice),
        Step::Dismiss => CoreEvent::User(UserAction::DismissVoiceError),
        Step::Mute => CoreEvent::User(UserAction::ToggleSelfMute),
        Step::Deafen => CoreEvent::User(UserAction::ToggleSelfDeaf),
        Step::ServerUpdate {
            channel,
            connection,
            valid,
        } => {
            let mut d = server_update_json(
                walk_channel(*channel),
                walk_connection(*connection),
                "walk.jwt",
            );
            if !valid {
                d["endpoint"] = json!("::");
            }
            CoreEvent::Gateway(
                GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", d).expect("server update"),
            )
        }
        Step::OwnState {
            channel,
            connection,
            flags,
        } => {
            let mut d = state_json(
                channel.map(walk_channel),
                CHARLIE,
                walk_connection(*connection),
            );
            d["mute"] = json!(flags & 1 != 0);
            d["deaf"] = json!(flags & 2 != 0);
            d["suppress"] = json!(flags & 4 != 0);
            CoreEvent::Gateway(
                GatewayEvent::from_dispatch("VOICE_STATE_UPDATE", d).expect("voice state"),
            )
        }
        Step::Error(code) => gateway_error(match code % 4 {
            0 => GatewayErrorCode::VoiceChannelFull,
            1 => GatewayErrorCode::VoiceE2eeRequired,
            2 => GatewayErrorCode::VoiceConnectionNotFound,
            _ => GatewayErrorCode::VoiceUpdateRateLimited,
        }),
        Step::Timer(index) => CoreEvent::Timer(
            issued
                .get(usize::from(*index) % issued.len().max(1))
                .copied()
                .unwrap_or(TimerId(u64::from(*index))),
        ),
        Step::Room(event) => CoreEvent::Voice(match event % 6 {
            0 => VoiceEvent::Connected,
            1 => VoiceEvent::Reconnecting,
            2 => VoiceEvent::Reconnected,
            3 => VoiceEvent::Disconnected {
                reason: DisconnectReason::ConnectionLost,
            },
            4 => VoiceEvent::Disconnected {
                reason: DisconnectReason::ClientInitiated,
            },
            _ => VoiceEvent::ConnectFailed {
                error: "walk".to_owned(),
            },
        }),
        Step::Resumed => CoreEvent::Gateway(GatewayEvent::Resumed),
        Step::Ready => {
            CoreEvent::Gateway(GatewayEvent::from_dispatch("READY", payload(READY)).expect("ready"))
        }
        Step::Logout => CoreEvent::User(UserAction::Logout),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    /// Whatever arrives in whatever order, the store does not panic and what it tells the
    /// room and the audio engine stays coherent with its state.
    #[test]
    fn any_event_order_never_panics(steps in proptest::collection::vec(step(), 0..60)) {
        let mut app = ready_app();
        let mut issued = Vec::new();
        // What the runtime would have been left with after executing every effect.
        let mut room_up = false;
        let mut capturing = false;
        for step in &steps {
            let effects = app.apply(walk_event(step, &issued));
            for effect in &effects {
                match effect {
                    Effect::Schedule { id, .. } => issued.push(*id),
                    Effect::Voice(VoiceCommand::Connect { .. }) => room_up = true,
                    Effect::Voice(VoiceCommand::Disconnect) => room_up = false,
                    Effect::Audio(AudioCommand::StartCapture(_)) => {
                        prop_assert!(!capturing, "capture started twice after {step:?}");
                        capturing = true;
                    }
                    Effect::Audio(AudioCommand::StopCapture) => capturing = false,
                    _ => {}
                }
            }
            // The room itself ended: the runtime has none either.
            if matches!(
                step,
                Step::Room(event) if matches!(event % 6, 3 | 5)
            ) && !matches!(
                app.voice.connection,
                VoiceConnection::Connecting { .. }
                    | VoiceConnection::Connected { .. }
                    | VoiceConnection::Reconnecting { .. }
                    | VoiceConnection::AwaitingServer { moving: Some(_), .. }
            ) {
                room_up = false;
            }

            let local = app.machine.voice.local;
            prop_assert!(!local.self_deaf || local.self_mute, "deaf without mute after {step:?}");
            prop_assert!(!effective_deaf(&app) || effective_mute(&app));
            match &app.voice.connection {
                VoiceConnection::Idle | VoiceConnection::Failed { .. } => {
                    prop_assert!(!room_up, "a room outlived the connection after {step:?}");
                    prop_assert!(!capturing, "capture outlived the connection after {step:?}");
                    prop_assert!(app.voice.connection.connection_id().is_none());
                }
                VoiceConnection::AwaitingServer { moving: None, .. } => {
                    prop_assert!(!room_up, "a room during a fresh join after {step:?}");
                    prop_assert!(!capturing);
                }
                VoiceConnection::Connected { .. } => {
                    prop_assert!(capturing, "connected without capture after {step:?}");
                }
                _ => {}
            }
            if app.session.user().is_none() {
                prop_assert!(matches!(app.voice.connection, VoiceConnection::Idle));
                break;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The microphone bitrate of the call's channel (#1561)
// ---------------------------------------------------------------------------

/// The `SetMicrophoneBitrate`s among `effects`.
fn mic_bitrates(effects: &[Effect]) -> Vec<u32> {
    voice_commands(effects)
        .into_iter()
        .filter_map(|command| match command {
            VoiceCommand::SetMicrophoneBitrate(bits) => Some(*bits),
            _ => None,
        })
        .collect()
}

/// A `CHANNEL_UPDATE` of `channel` as the store knows it, with `bitrate`.
fn bitrate_update(app: &mut App, channel: Snowflake, bitrate: Option<i32>) -> Vec<Effect> {
    let mut updated = app.channels.by_id[&channel].clone();
    updated.bitrate = bitrate;
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelUpdate(Box::new(
        updated,
    ))))
}

#[test]
fn the_call_channel_bitrate_reaches_the_room_live() {
    let mut app = connected_app();

    // Saved in Channel settings during the call: the room's microphone follows, once.
    assert_eq!(
        mic_bitrates(&bitrate_update(&mut app, HANGOUT, Some(96_000))),
        [96_000]
    );
    assert_eq!(app.channels.by_id[&HANGOUT].bitrate, Some(96_000));
    assert!(mic_bitrates(&bitrate_update(&mut app, HANGOUT, Some(96_000))).is_empty());
    // Lowered.
    assert_eq!(
        mic_bitrates(&bitrate_update(&mut app, HANGOUT, Some(8_000))),
        [8_000]
    );
    // Above the guild's maximum (96 kbit/s without a feature): the maximum.
    assert_eq!(
        mic_bitrates(&bitrate_update(&mut app, HANGOUT, Some(256_000))),
        [96_000]
    );
    // No bitrate: the default (`resolveVoiceChannelBitrate`).
    assert_eq!(
        mic_bitrates(&bitrate_update(&mut app, HANGOUT, None)),
        [64_000]
    );

    // Another channel's change is not the call's.
    let general = Snowflake(1_554_245_923_565_993_984);
    assert!(mic_bitrates(&bitrate_update(&mut app, general, Some(32_000))).is_empty());
    // Nor any user action.
    assert!(mic_bitrates(&user(&mut app, UserAction::ToggleSelfMute)).is_empty());

    // Out of the call, nothing goes to a room.
    user(&mut app, UserAction::LeaveVoice);
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));
    assert!(mic_bitrates(&bitrate_update(&mut app, HANGOUT, Some(32_000))).is_empty());
}

#[test]
fn a_bitrate_change_while_joining_reaches_the_room() {
    let mut app = ready_app();
    join(&mut app, HANGOUT_TARGET);
    // Before the server answers, there is no room to tell.
    assert!(mic_bitrates(&bitrate_update(&mut app, HANGOUT, Some(32_000))).is_empty());
    state_update(&mut app, state_json(Some(HANGOUT), CHARLIE, MINE));
    let effects = server_update(&mut app, payload(VOICE_SERVER_UPDATE));
    let [VoiceCommand::Connect { max_bitrate, .. }] = voice_commands(&effects)[..] else {
        panic!("one Connect expected: {effects:?}");
    };
    assert_eq!(*max_bitrate, 32_000);
    // While the room is being joined: the session holds it for the room.
    assert_eq!(
        mic_bitrates(&bitrate_update(&mut app, HANGOUT, Some(80_000))),
        [80_000]
    );
}

#[test]
fn a_move_joins_at_the_new_channel_bitrate() {
    let mut app = connected_app();
    // A second voice channel at 32 kbit/s.
    let mut quiet = app.channels.by_id[&HANGOUT].clone();
    quiet.id = STAGE;
    quiet.name = Some("Quiet".to_owned());
    quiet.bitrate = Some(32_000);
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelCreate(Box::new(
        quiet,
    ))));

    join(&mut app, STAGE_TARGET);
    // The room is still Hangout's until the server answers: a change of the new channel
    // is not applied to it.
    assert!(mic_bitrates(&bitrate_update(&mut app, STAGE, Some(24_000))).is_empty());
    state_update(&mut app, state_json(Some(STAGE), CHARLIE, MINE));
    let effects = server_update(&mut app, server_update_json(STAGE, MINE, "stage.jwt"));
    let [VoiceCommand::Connect { max_bitrate, .. }] = voice_commands(&effects)[..] else {
        panic!("one Connect expected: {effects:?}");
    };
    assert_eq!(*max_bitrate, 24_000);
    // Hangout's changes no longer reach the room.
    room(&mut app, VoiceEvent::Connected);
    assert!(mic_bitrates(&bitrate_update(&mut app, HANGOUT, Some(96_000))).is_empty());
    assert_eq!(
        mic_bitrates(&bitrate_update(&mut app, STAGE, Some(48_000))),
        [48_000]
    );
}

// ---------------------------------------------------------------------------
// The microphone in two channels (#1562)
// ---------------------------------------------------------------------------

/// The `SetMicrophoneStereo`s among `effects`.
fn mic_stereo(effects: &[Effect]) -> Vec<bool> {
    voice_commands(effects)
        .into_iter()
        .filter_map(|command| match command {
            VoiceCommand::SetMicrophoneStereo(stereo) => Some(*stereo),
            _ => None,
        })
        .collect()
}

fn set_voice(app: &mut App, change: flaxative_core::voice::VoiceSettingChange) -> Vec<Effect> {
    user(app, UserAction::SetVoiceSetting(change))
}

#[test]
fn the_microphone_goes_out_in_stereo_when_captured_in_stereo() {
    use flaxative_core::voice::{VoiceProcessingMode, VoiceSettingChange};

    let mut app = connected_app();
    // Asked for, but the voice profile is mono: nothing to republish.
    assert!(
        mic_stereo(&set_voice(
            &mut app,
            VoiceSettingChange::StereoMicrophone(Some(true))
        ))
        .is_empty()
    );
    // Studio at Hangout's 64 kbit/s: two channels, told once, as the capture is.
    let effects = set_voice(
        &mut app,
        VoiceSettingChange::ProcessingMode(VoiceProcessingMode::Studio),
    );
    assert_eq!(mic_stereo(&effects), [true]);
    assert!(flaxative_core::capture_config(&app).stereo);
    assert!(mic_stereo(&user(&mut app, UserAction::ToggleSelfMute)).is_empty());

    // Below 64 kbit/s the channel does not carry it: back to one, after the new bitrate.
    let effects = bitrate_update(&mut app, HANGOUT, Some(48_000));
    assert_eq!(mic_bitrates(&effects), [48_000]);
    assert_eq!(mic_stereo(&effects), [false]);
    let commands = voice_commands(&effects);
    let bitrate_at = commands
        .iter()
        .position(|c| matches!(c, VoiceCommand::SetMicrophoneBitrate(_)));
    let stereo_at = commands
        .iter()
        .position(|c| matches!(c, VoiceCommand::SetMicrophoneStereo(_)));
    assert!(bitrate_at < stereo_at, "the bitrate first: {effects:?}");
    assert!(mic_stereo(&bitrate_update(&mut app, HANGOUT, Some(56_000))).is_empty());
    assert_eq!(
        mic_stereo(&bitrate_update(&mut app, HANGOUT, Some(96_000))),
        [true]
    );

    // The setting turned off: one channel.
    assert_eq!(
        mic_stereo(&set_voice(
            &mut app,
            VoiceSettingChange::StereoMicrophone(Some(false))
        )),
        [false]
    );

    // A room joined with it on is joined in stereo; out of the call nothing is told.
    set_voice(&mut app, VoiceSettingChange::StereoMicrophone(Some(true)));
    let effects = server_update(&mut app, server_update_json(HANGOUT, MINE, "again.jwt"));
    let [VoiceCommand::Connect { stereo, .. }] = voice_commands(&effects)[..] else {
        panic!("one Connect expected: {effects:?}");
    };
    assert!(*stereo);
    user(&mut app, UserAction::LeaveVoice);
    assert!(
        mic_stereo(&set_voice(
            &mut app,
            VoiceSettingChange::StereoMicrophone(Some(false))
        ))
        .is_empty()
    );
}

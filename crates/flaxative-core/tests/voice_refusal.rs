//! Voice refusals (Daily use 21, spec §3.8): an op 12 that ends a join maps to the
//! original's modal (`MediaEngineFacadeStateMachine.ts:395-497`, `MediaEngineFacade.ts:2625-2698`,
//! `VoiceChannelFullModal.tsx`), a channel at its user limit is refused before any op 4
//! (`VoiceChannelConnector.tsx:55-63`), and `voice::user_limit` is the one source of the limit.
//! Driven through `App::apply` with the fixtures.

use flaxative_core::voice::{
    RefusalKind, RefusalModal, VoiceConnection, VoiceFailure, user_limit, voice_refusal,
};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, UserAction};
use fluxer_proto::gateway::{GatewayError, GatewayErrorCode};
use fluxer_proto::{GatewayEvent, Opcode, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");

// Ids of `fixtures/gateway/ready.json`.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
// Not in any fixture: a second voice channel of "Forked", cloned from "Hangout".
const LOUNGE: Snowflake = Snowflake(1_554_249_000_000_000_021);
const NOWHERE: Snowflake = Snowflake(1_554_249_000_000_000_029);
const BOB: Snowflake = Snowflake(1_554_249_000_000_000_031);

/// The connection id of the `VOICE_SERVER_UPDATE` fixture.
const MINE: &str = "amber-kestrel";

const FULL_TITLE: &str = "Voice channel full";
const FULL_BODY: &str =
    "This voice channel has reached its user limit. Try again later or join a different channel.";

fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn dispatch(app: &mut App, t: &str, d: Value) -> Vec<Effect> {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    app.apply(CoreEvent::Gateway(event))
}

fn ready_app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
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
    dispatch(&mut app, "READY", payload(READY));
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
    // A second voice channel to move to.
    let mut lounge = app.channels.by_id[&HANGOUT].clone();
    lounge.id = LOUNGE;
    lounge.name = Some("Lounge".to_owned());
    app.channels.by_id.insert(LOUNGE, lounge);
    app
}

fn set_limit(app: &mut App, channel: Snowflake, limit: Option<u16>) {
    app.channels
        .by_id
        .get_mut(&channel)
        .expect("channel")
        .user_limit = limit;
}

fn join(app: &mut App, channel_id: Snowflake) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::JoinVoice {
        guild_id: Some(FORKED),
        channel_id,
    }))
}

fn state(app: &mut App, channel: Option<Snowflake>, user: Snowflake, connection: &str) {
    dispatch(
        app,
        "VOICE_STATE_UPDATE",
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
        }),
    );
}

fn refuse(app: &mut App, code: GatewayErrorCode) -> Vec<Effect> {
    app.apply(CoreEvent::GatewayError(GatewayError {
        code,
        message: String::new(),
    }))
}

fn op4s(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| {
            matches!(effect, Effect::SendGateway(envelope) if envelope.op == Opcode::VoiceStateUpdate)
        })
        .count()
}

/// Joins "Hangout" and goes all the way to `Connected` as connection [`MINE`].
fn connected_app() -> App {
    let mut app = ready_app();
    join(&mut app, HANGOUT);
    state(&mut app, Some(HANGOUT), CHARLIE, MINE);
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    app.apply(CoreEvent::Voice(
        flaxative_core::voice::VoiceEvent::Connected,
    ));
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
    app
}

#[test]
fn gateway_failure_full_shows_modal() {
    let mut app = ready_app();
    assert_eq!(voice_refusal(&app), None);
    join(&mut app, HANGOUT);
    let effects = refuse(&mut app, GatewayErrorCode::VoiceChannelFull);
    // The first join ends: no voice panel ("Connection failed") under the modal, as the
    // original aborts it (`preConnectAbortGatewayErrorCodes`, #634); nothing to leave.
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));
    assert!(effects.is_empty(), "{effects:?}");
    let modal = voice_refusal(&app).expect("a refusal modal");
    assert_eq!(modal.kind, RefusalKind::Full);
    assert_eq!(modal.title, FULL_TITLE);
    assert_eq!(modal.body, FULL_BODY);

    // Shown until the existing dismiss.
    let effects = app.apply(CoreEvent::User(UserAction::DismissVoiceError));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(voice_refusal(&app), None);
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));
    // Every refusal with a modal ends a first join so.
    for code in [
        GatewayErrorCode::VoiceMemberTimedOut,
        GatewayErrorCode::VoiceConnectionLimitReached,
        GatewayErrorCode::VoiceChannelNotFound,
    ] {
        join(&mut app, HANGOUT);
        refuse(&mut app, code.clone());
        assert!(
            matches!(app.voice.connection, VoiceConnection::Idle),
            "{code:?}"
        );
        assert!(voice_refusal(&app).is_some(), "{code:?}");
        app.apply(CoreEvent::User(UserAction::DismissVoiceError));
    }

    // A move that the server refuses keeps the room and shows the modal all the same.
    let mut app = connected_app();
    join(&mut app, LOUNGE);
    refuse(&mut app, GatewayErrorCode::VoiceMemberTimedOut);
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
    let modal = voice_refusal(&app).expect("a refusal modal");
    assert_eq!(modal.kind, RefusalKind::TimedOut);
    app.apply(CoreEvent::User(UserAction::DismissVoiceError));
    assert_eq!(voice_refusal(&app), None);
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
}

#[test]
fn permission_denied_is_silent() {
    let mut app = ready_app();
    join(&mut app, HANGOUT);
    let effects = refuse(&mut app, GatewayErrorCode::VoicePermissionDenied);
    assert!(effects.is_empty(), "{effects:?}");
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));
    assert_eq!(voice_refusal(&app), None);

    // A refused move stays where it was, without a modal.
    let mut app = connected_app();
    join(&mut app, LOUNGE);
    refuse(&mut app, GatewayErrorCode::VoicePermissionDenied);
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
    assert_eq!(voice_refusal(&app), None);
}

/// A modal's kind, title and body.
type Expected = (RefusalKind, &'static str, &'static str);

#[test]
fn codes_to_refusal_table() {
    const SOMETHING: &str = "Something went wrong";
    let table: Vec<(GatewayErrorCode, Option<Expected>)> = vec![
        (
            GatewayErrorCode::VoiceChannelFull,
            Some((RefusalKind::Full, FULL_TITLE, FULL_BODY)),
        ),
        (
            GatewayErrorCode::VoiceMemberTimedOut,
            Some((
                RefusalKind::TimedOut,
                SOMETHING,
                "You can't join while you're timed out.",
            )),
        ),
        (
            GatewayErrorCode::VoiceConnectionLimitReached,
            Some((
                RefusalKind::ConnectionLimit,
                SOMETHING,
                "You've reached this voice channel's connection limit.",
            )),
        ),
        (
            GatewayErrorCode::VoiceChannelNotFound,
            Some((
                RefusalKind::Unavailable,
                SOMETHING,
                "This voice channel is no longer available.",
            )),
        ),
        (
            GatewayErrorCode::VoiceInvalidChannelType,
            Some((
                RefusalKind::Unavailable,
                SOMETHING,
                "This voice channel is no longer available.",
            )),
        ),
        (
            GatewayErrorCode::VoiceGuildNotFound,
            Some((
                RefusalKind::Unavailable,
                SOMETHING,
                "This voice channel is no longer available.",
            )),
        ),
        (
            GatewayErrorCode::VoiceP2pUnavailable,
            Some((
                RefusalKind::Other,
                SOMETHING,
                "P2P calls are unavailable right now.",
            )),
        ),
        (
            GatewayErrorCode::VoiceP2pConsentRequired,
            Some((
                RefusalKind::Other,
                SOMETHING,
                "Couldn't join the P2P call. Try again.",
            )),
        ),
        // Aborted silently.
        (GatewayErrorCode::VoicePermissionDenied, None),
        // No modal in the original: "Connection failed" stays the only word.
        (GatewayErrorCode::VoiceTokenFailed, None),
        (GatewayErrorCode::VoiceConnectionNotFound, None),
        (GatewayErrorCode::VoiceUpdateRateLimited, None),
        (GatewayErrorCode::UnknownError, None),
        (
            GatewayErrorCode::Unknown("VOICE_FROM_THE_FUTURE".to_owned()),
            None,
        ),
    ];
    for (code, expected) in table {
        let modal = RefusalModal::for_code(&code);
        assert_eq!(
            modal.map(|modal| (modal.kind, modal.title, modal.body)),
            expected,
            "{code}"
        );
    }
    // Failures that are not gateway refusals have no modal.
    for failure in [
        VoiceFailure::Timeout,
        VoiceFailure::E2eeRequired,
        VoiceFailure::Unsupported,
        VoiceFailure::Room("lost".to_owned()),
    ] {
        assert_eq!(RefusalModal::for_failure(&failure), None, "{failure:?}");
    }
    assert_eq!(
        RefusalModal::for_failure(&VoiceFailure::Gateway(GatewayErrorCode::VoiceChannelFull))
            .map(|modal| modal.kind),
        Some(RefusalKind::Full)
    );
}

#[test]
fn local_precheck_at_limit_sends_no_op4() {
    let mut app = ready_app();
    set_limit(&mut app, HANGOUT, Some(2));
    state(&mut app, Some(HANGOUT), ADA, "ada-1");
    state(&mut app, Some(HANGOUT), BOB, "bob-1");
    assert_eq!(user_limit(&app, HANGOUT), Some(2));

    let effects = join(&mut app, HANGOUT);
    assert_eq!(op4s(&effects), 0, "{effects:?}");
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Schedule { .. })),
        "{effects:?}"
    );
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));
    let modal = voice_refusal(&app).expect("the channel full modal");
    assert_eq!(modal.kind, RefusalKind::Full);
    assert_eq!(modal.title, FULL_TITLE);
    app.apply(CoreEvent::User(UserAction::DismissVoiceError));
    assert_eq!(voice_refusal(&app), None);

    // Below the limit the join goes ahead.
    state(&mut app, None, BOB, "bob-1");
    let effects = join(&mut app, HANGOUT);
    assert_eq!(op4s(&effects), 1, "{effects:?}");
    assert_eq!(voice_refusal(&app), None);

    // Connected elsewhere: a full channel is refused and the room stays.
    let mut app = connected_app();
    set_limit(&mut app, LOUNGE, Some(1));
    state(&mut app, Some(LOUNGE), ADA, "ada-1");
    let effects = join(&mut app, LOUNGE);
    assert_eq!(op4s(&effects), 0, "{effects:?}");
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
    assert_eq!(
        voice_refusal(&app).map(|modal| modal.kind),
        Some(RefusalKind::Full)
    );

    // The client's own connection does not count against the limit of its own channel.
    let mut app = connected_app();
    set_limit(&mut app, HANGOUT, Some(1));
    assert_eq!(app.voice.states.in_channel(HANGOUT).count(), 1);
    let effects = join(&mut app, HANGOUT);
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(voice_refusal(&app), None);
}

#[test]
fn limit_zero_is_unlimited() {
    let mut app = ready_app();
    // `user_limit: 0` in the fixture reads as no limit.
    assert_eq!(app.channels.by_id[&HANGOUT].user_limit, None);
    assert_eq!(user_limit(&app, HANGOUT), None);
    set_limit(&mut app, HANGOUT, Some(0));
    assert_eq!(user_limit(&app, HANGOUT), None);
    set_limit(&mut app, HANGOUT, Some(99));
    assert_eq!(user_limit(&app, HANGOUT), Some(99));
    // Unknown channels and text channels have none.
    assert_eq!(user_limit(&app, NOWHERE), None);
    assert_eq!(user_limit(&app, GENERAL), None);

    // Without a limit, a crowded channel is joined.
    set_limit(&mut app, HANGOUT, Some(0));
    for (index, user) in [ADA, BOB].into_iter().enumerate() {
        state(&mut app, Some(HANGOUT), user, &format!("conn-{index}"));
    }
    let effects = join(&mut app, HANGOUT);
    assert_eq!(op4s(&effects), 1, "{effects:?}");
    assert_eq!(voice_refusal(&app), None);
}

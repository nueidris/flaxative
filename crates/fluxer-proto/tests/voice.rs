//! Voice gateway types against the `voice_*` fixtures in `fixtures/gateway`.

use std::path::PathBuf;

use fluxer_proto::Snowflake;
use fluxer_proto::gateway::{
    CallData, CallDelete, CallVoiceState, ClientProperties, Envelope, GatewayError,
    GatewayErrorCode, GatewayEvent, Opcode, ProtoError, VoiceServerUpdate, VoiceState,
    VoiceStateUpdateParams,
};
use secrecy::ExposeSecret;
use serde_json::{Value, json};

const GUILD: &str = "1554245914976059392";
const VOICE_CHANNEL: &str = "1554245927860961280";
const DM_CHANNEL: &str = "1554250000000000001";

fn fixture_text(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/gateway")
        .join(format!("{name}.json"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn fixture(name: &str) -> Envelope {
    serde_json::from_str(&fixture_text(name)).unwrap_or_else(|e| panic!("parse {name}: {e}"))
}

/// The fixture as a dispatch: its `t` and `d` run through `GatewayEvent::from_dispatch`.
fn dispatch(name: &str) -> GatewayEvent {
    let frame = fixture(name);
    assert_eq!(frame.op, Opcode::Dispatch, "{name} is not a dispatch frame");
    let t = frame.t.expect("dispatch frame has t");
    GatewayEvent::from_dispatch(&t, frame.d.unwrap_or(Value::Null))
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn sf(id: &str) -> Snowflake {
    id.parse().expect("snowflake")
}

#[test]
fn op4_join_serialises_like_the_fork() {
    let join = VoiceStateUpdateParams::join(Some(sf(GUILD)), sf(VOICE_CHANNEL), false, false);
    assert_eq!(
        join,
        VoiceStateUpdateParams {
            guild_id: Some(sf(GUILD)),
            channel_id: Some(sf(VOICE_CHANNEL)),
            self_mute: false,
            self_deaf: false,
            self_video: false,
            self_stream: false,
            viewer_stream_keys: Vec::new(),
            connection_id: None,
        }
    );

    let frame = join.into_envelope();
    assert_eq!(frame.op, Opcode::VoiceStateUpdate);
    // `sendVoiceStateConnect` of the fork: every member written, `connection_id` null on a
    // fresh join, and never a `p2p` member.
    assert_eq!(
        serde_json::to_value(&frame).expect("json"),
        json!({
            "op": 4,
            "d": {
                "guild_id": GUILD,
                "channel_id": VOICE_CHANNEL,
                "self_mute": false,
                "self_deaf": false,
                "self_video": false,
                "self_stream": false,
                "viewer_stream_keys": [],
                "connection_id": null
            }
        })
    );

    // A DM call is the same frame with a null guild; a move or a mute change keeps the
    // connection id the server assigned.
    let dm = VoiceStateUpdateParams {
        connection_id: Some("amber-kestrel".to_owned()),
        self_mute: true,
        ..VoiceStateUpdateParams::join(None, sf(DM_CHANNEL), false, false)
    };
    assert_eq!(
        serde_json::to_value(dm.clone().into_envelope()).expect("json")["d"],
        json!({
            "guild_id": null,
            "channel_id": DM_CHANNEL,
            "self_mute": true,
            "self_deaf": false,
            "self_video": false,
            "self_stream": false,
            "viewer_stream_keys": [],
            "connection_id": "amber-kestrel"
        })
    );

    // The devserver reads what the client writes; members the fork leaves out default.
    let wire = serde_json::to_value(&dm).expect("json");
    assert_eq!(
        serde_json::from_value::<VoiceStateUpdateParams>(wire).expect("read back"),
        dm
    );
    let terse: VoiceStateUpdateParams =
        serde_json::from_value(json!({"guild_id": null, "channel_id": null})).expect("terse");
    assert_eq!(terse.connection_id, None);
    assert!(!terse.self_mute && !terse.self_deaf);
    assert!(terse.viewer_stream_keys.is_empty());
}

#[test]
fn op4_leave_form() {
    let leave = VoiceStateUpdateParams::leave(Some(sf(GUILD)), Some("amber-kestrel".to_owned()));
    // `sendVoiceStateDisconnect` of the fork.
    assert_eq!(
        serde_json::to_value(leave.into_envelope()).expect("json"),
        json!({
            "op": 4,
            "d": {
                "guild_id": GUILD,
                "channel_id": null,
                "self_mute": true,
                "self_deaf": true,
                "self_video": false,
                "self_stream": false,
                "viewer_stream_keys": [],
                "connection_id": "amber-kestrel"
            }
        })
    );

    // null / null / null disconnects every connection of the user.
    let all = VoiceStateUpdateParams::leave(None, None);
    let d = &serde_json::to_value(all.into_envelope()).expect("json")["d"];
    assert_eq!(d["guild_id"], Value::Null);
    assert_eq!(d["channel_id"], Value::Null);
    assert_eq!(d["connection_id"], Value::Null);
}

#[test]
fn voice_state_minimal_and_full_fixture() {
    let GatewayEvent::VoiceStateUpdate(full) = dispatch("voice_state_update") else {
        panic!("not a VOICE_STATE_UPDATE");
    };
    assert_eq!(full.guild_id, Some(sf(GUILD)));
    assert_eq!(full.channel_id, Some(sf(VOICE_CHANNEL)));
    assert_eq!(full.user_id, sf("1554240000000000002"));
    assert_eq!(full.connection_id, "amber-kestrel");
    assert_eq!(
        full.session_id.as_deref(),
        Some("3f6c1d0e5b7a4c2e9d8f0a1b2c3d4e5f")
    );
    assert!(full.self_mute && full.self_stream);
    assert!(!full.mute && !full.deaf && !full.self_deaf && !full.self_video);
    assert!(!full.is_mobile && !full.suppress && !full.e2ee_capable && !full.p2p);
    assert_eq!(
        full.viewer_stream_keys,
        Some(vec![
            "1554245914976059392:1554245927860961280:quiet-otter".to_owned()
        ])
    );
    assert_eq!(full.version, Some(3));
    let member = full.member.as_deref().expect("member");
    assert_eq!(member.user.id(), full.user_id);
    assert_eq!(member.nick.as_deref(), Some("ada"));

    // What the store keeps reads back the same.
    let wire = serde_json::to_value(&*full).expect("json");
    assert_eq!(
        serde_json::from_value::<VoiceState>(wire).expect("read back"),
        *full
    );

    let GatewayEvent::VoiceStateUpdate(minimal) = dispatch("voice_state_update_minimal") else {
        panic!("not a VOICE_STATE_UPDATE");
    };
    assert_eq!(
        *minimal,
        VoiceState {
            guild_id: None,
            channel_id: None,
            user_id: sf("1554240000000000003"),
            connection_id: "quiet-otter".to_owned(),
            session_id: None,
            is_mobile: false,
            mute: false,
            deaf: false,
            self_mute: false,
            self_deaf: false,
            self_video: false,
            self_stream: false,
            viewer_stream_keys: None,
            suppress: false,
            member: None,
            e2ee_capable: false,
            p2p: false,
            version: None,
        }
    );

    // The server's defaults spell absent members as null, and adds members the client does
    // not model (`region_id`, `server_id`); a member object it cannot read is dropped, not
    // the whole state.
    let nulls: VoiceState = serde_json::from_value(json!({
        "guild_id": null,
        "channel_id": null,
        "user_id": "1554240000000000003",
        "connection_id": "quiet-otter",
        "session_id": null,
        "member": null,
        "mute": null,
        "deaf": null,
        "self_mute": null,
        "self_deaf": null,
        "self_video": null,
        "self_stream": null,
        "is_mobile": null,
        "suppress": null,
        "viewer_stream_keys": null,
        "e2ee_capable": null,
        "p2p": null,
        "region_id": null,
        "server_id": null,
        "version": null
    }))
    .expect("nulls");
    assert_eq!(nulls, *minimal);
    let bad_member: VoiceState = serde_json::from_value(json!({
        "user_id": "1554240000000000003",
        "connection_id": "quiet-otter",
        "member": {"nick": 7}
    }))
    .expect("unreadable member");
    assert_eq!(bad_member, *minimal);

    // Without a user or a connection there is nothing to key the state on.
    for d in [
        json!({"connection_id": "quiet-otter"}),
        json!({"user_id": "1554240000000000003"}),
        json!({"user_id": "1554240000000000003", "connection_id": null}),
        json!("nonsense"),
        Value::Null,
    ] {
        let result = GatewayEvent::from_dispatch("VOICE_STATE_UPDATE", d);
        assert!(
            matches!(&result, Err(ProtoError::Malformed { t, .. }) if t == "VOICE_STATE_UPDATE"),
            "{result:?}"
        );
    }
}

#[test]
fn voice_server_update_sfu_and_p2p() {
    let GatewayEvent::VoiceServerUpdate(sfu) = dispatch("voice_server_update") else {
        panic!("not a VOICE_SERVER_UPDATE");
    };
    let VoiceServerUpdate::Sfu {
        token,
        endpoint,
        connection_id,
        guild_id,
        channel_id,
        e2ee_key,
    } = &sfu
    else {
        panic!("not the SFU form: {sfu:?}");
    };
    assert_eq!(token.expose_secret(), "fixture.livekit.jwt");
    assert_eq!(endpoint, "wss://fluxer.example/livekit");
    assert_eq!(connection_id, "amber-kestrel");
    assert_eq!(*guild_id, Some(sf(GUILD)));
    assert_eq!(*channel_id, Some(sf(VOICE_CHANNEL)));
    assert_eq!(
        e2ee_key.as_ref().map(ExposeSecret::expose_secret),
        Some("fixture-shared-key")
    );
    assert_eq!(sfu.connection_id(), Some("amber-kestrel"));

    // A DM call: no guild, no key (absent or null).
    for key in [None, Some(Value::Null)] {
        let mut d = json!({
            "token": "t",
            "endpoint": "wss://fluxer.example/livekit",
            "connection_id": "quiet-otter",
            "channel_id": DM_CHANNEL
        });
        if let Some(key) = key {
            d["e2ee_key"] = key;
        }
        let dm = GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", d).expect("dm form");
        let GatewayEvent::VoiceServerUpdate(VoiceServerUpdate::Sfu {
            guild_id, e2ee_key, ..
        }) = dm
        else {
            panic!("not the SFU form");
        };
        assert_eq!(guild_id, None);
        assert!(e2ee_key.is_none());
    }

    // Equality compares the secrets too.
    let same = dispatch("voice_server_update");
    assert_eq!(GatewayEvent::VoiceServerUpdate(sfu.clone()), same);
    let mut other = fixture("voice_server_update").d.expect("d");
    other["token"] = json!("another.jwt");
    assert_ne!(
        GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", other).expect("other token"),
        same
    );

    // The mesh form is recognised and carries nothing: the client never asks for it.
    assert_eq!(
        dispatch("voice_server_update_p2p"),
        GatewayEvent::VoiceServerUpdate(VoiceServerUpdate::P2p)
    );
    assert_eq!(VoiceServerUpdate::P2p.connection_id(), None);

    // `p2p: false` is the SFU form; an SFU form without its token is malformed.
    let mut explicit = fixture("voice_server_update").d.expect("d");
    explicit["p2p"] = json!(false);
    assert_eq!(
        GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", explicit).expect("p2p false"),
        same
    );
    for d in [
        json!({"endpoint": "wss://x", "connection_id": "c"}),
        json!({"token": "t", "connection_id": "c"}),
        json!({"token": "t", "endpoint": "wss://x"}),
        json!({"p2p": false}),
        json!([]),
    ] {
        assert!(matches!(
            GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", d),
            Err(ProtoError::Malformed { .. })
        ));
    }
}

/// The fixture is synthetic: only the `fluxer_voice` marker is known, not the engine's other
/// members.
#[test]
fn voice_server_update_fluxer_voice_is_never_the_sfu_form() {
    let marked = dispatch("voice_server_update_fluxer_voice");
    let GatewayEvent::VoiceServerUpdate(update) = &marked else {
        panic!("not a VOICE_SERVER_UPDATE");
    };
    assert_eq!(
        *update,
        VoiceServerUpdate::FluxerVoice {
            connection_id: "amber-kestrel".to_owned(),
            guild_id: Some(sf(GUILD)),
            channel_id: Some(sf(VOICE_CHANNEL)),
        }
    );
    assert_eq!(update.connection_id(), Some("amber-kestrel"));
    // The credentials are not kept.
    let text = format!("{marked:?}");
    assert!(!text.contains("fixture.fluxer-voice.token"), "{text}");

    // The marker decides, whatever else the payload has or lacks.
    let mut d = fixture("voice_server_update_fluxer_voice").d.expect("d");
    d["p2p"] = json!(true);
    d["later"] = json!({"nested": true});
    let members = d.as_object_mut().expect("object");
    members.remove("token");
    members.remove("endpoint");
    assert_eq!(
        GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", d).expect("marked"),
        marked
    );

    // False or null is the LiveKit form, as when the member is absent.
    for unmarked in [json!(false), Value::Null] {
        let mut d = fixture("voice_server_update").d.expect("d");
        d["fluxer_voice"] = unmarked;
        assert_eq!(
            GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", d).expect("unmarked"),
            dispatch("voice_server_update")
        );
    }

    // A marker that cannot be read, or a call that cannot be named, is malformed rather than
    // taken for LiveKit.
    let mut unreadable = fixture("voice_server_update").d.expect("d");
    unreadable["fluxer_voice"] = json!("yes");
    for d in [
        unreadable,
        json!({"fluxer_voice": true, "token": "t", "endpoint": "wss://x"}),
    ] {
        assert!(matches!(
            GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", d),
            Err(ProtoError::Malformed { .. })
        ));
    }
}

#[test]
fn voice_server_update_debug_hides_secrets() {
    let event = dispatch("voice_server_update");
    let GatewayEvent::VoiceServerUpdate(update) = &event else {
        panic!("not a VOICE_SERVER_UPDATE");
    };
    for text in [
        format!("{update:?}"),
        format!("{update:#?}"),
        format!("{event:?}"),
    ] {
        assert!(!text.contains("fixture.livekit.jwt"), "{text}");
        assert!(!text.contains("fixture-shared-key"), "{text}");
        // What is safe to log is still there.
        assert!(text.contains("amber-kestrel"), "{text}");
        assert!(text.contains("wss://fluxer.example/livekit"), "{text}");
    }

    // A payload that fails to parse must not echo its secrets through the error either.
    let error = GatewayEvent::from_dispatch(
        "VOICE_SERVER_UPDATE",
        json!({"token": "leaky.jwt", "e2ee_key": "leaky-key", "endpoint": 5, "connection_id": "c"}),
    )
    .expect_err("endpoint is not a string");
    let text = format!("{error} / {error:?}");
    assert!(!text.contains("leaky"), "{text}");
}

#[test]
fn call_events_roundtrip() {
    let GatewayEvent::CallCreate(create) = dispatch("voice_call_create") else {
        panic!("not a CALL_CREATE");
    };
    assert_eq!(
        create,
        CallData {
            channel_id: sf(DM_CHANNEL),
            message_id: Some(sf("1554260000000000001")),
            region: Some("default".to_owned()),
            ringing: vec![sf("1554240000000000001")],
            voice_states: vec![CallVoiceState {
                user_id: sf("1554240000000000002"),
                channel_id: Some(sf(DM_CHANNEL)),
                session_id: Some("3f6c1d0e5b7a4c2e9d8f0a1b2c3d4e5f".to_owned()),
                self_mute: false,
                self_deaf: false,
                self_video: false,
                self_stream: false,
            }],
        }
    );

    let GatewayEvent::CallUpdate(update) = dispatch("voice_call_update") else {
        panic!("not a CALL_UPDATE");
    };
    assert_eq!(update.channel_id, sf(DM_CHANNEL));
    assert_eq!(update.message_id, None);
    assert_eq!(update.region, None);
    assert!(update.ringing.is_empty());
    assert_eq!(update.voice_states.len(), 2);
    assert!(update.voice_states[0].self_mute);
    assert_eq!(update.voice_states[0].channel_id, None);
    assert_eq!(update.voice_states[1].user_id, sf("1554240000000000001"));

    assert_eq!(
        dispatch("voice_call_delete"),
        GatewayEvent::CallDelete(CallDelete {
            channel_id: sf(DM_CHANNEL)
        })
    );

    for call in [create, update] {
        let wire = serde_json::to_value(&call).expect("json");
        assert_eq!(
            serde_json::from_value::<CallData>(wire).expect("read back"),
            call
        );
    }

    // Only the channel is required; nulls read as absent.
    let bare = GatewayEvent::from_dispatch(
        "CALL_CREATE",
        json!({"channel_id": DM_CHANNEL, "ringing": null, "voice_states": null, "region": null}),
    )
    .expect("bare call");
    assert_eq!(
        bare,
        GatewayEvent::CallCreate(CallData {
            channel_id: sf(DM_CHANNEL),
            message_id: None,
            region: None,
            ringing: Vec::new(),
            voice_states: Vec::new(),
        })
    );
    for name in ["CALL_CREATE", "CALL_UPDATE", "CALL_DELETE"] {
        assert!(matches!(
            GatewayEvent::from_dispatch(name, json!({"region": "default"})),
            Err(ProtoError::Malformed { .. })
        ));
    }
}

#[test]
fn ready_with_voice_states() {
    let state = |name: &str| fixture(name).d.expect("d");
    let full = state("voice_state_update");
    let mut second_device = full.clone();
    second_device["connection_id"] = json!("brisk-heron");
    second_device["is_mobile"] = json!(true);

    // READY: the first guild of the Foundation fixture with three people in voice and two
    // entries the client cannot use, which must cost neither the guild nor the session.
    let mut ready = fixture("ready").d.expect("d");
    ready["guilds"][0]["voice_states"] = json!([
        full,
        second_device,
        {"user_id": "1554240000000000003", "connection_id": "quiet-otter",
         "channel_id": VOICE_CHANNEL, "guild_id": GUILD, "self_deaf": true, "self_mute": true},
        {"connection_id": "no-user"},
        "nonsense"
    ]);
    let GatewayEvent::Ready(ready) = GatewayEvent::from_dispatch("READY", ready).expect("READY")
    else {
        panic!("not READY");
    };
    let states = &ready.guilds[0].voice_states;
    assert_eq!(
        states
            .iter()
            .map(|s| s.connection_id.as_str())
            .collect::<Vec<_>>(),
        ["amber-kestrel", "brisk-heron", "quiet-otter"]
    );
    assert!(states[1].is_mobile);
    assert!(states[2].self_deaf);
    assert!(
        states
            .iter()
            .all(|s| s.channel_id == Some(sf(VOICE_CHANNEL)))
    );
    // The unavailable guild and a guild without the member still read as empty.
    assert!(ready.guilds[1].voice_states.is_empty());

    // The typed list writes back as the server sent it.
    let wire = serde_json::to_value(&ready.guilds[0]).expect("json");
    assert_eq!(wire["voice_states"].as_array().map(Vec::len), Some(3));
    assert_eq!(wire["voice_states"][2]["connection_id"], "quiet-otter");

    // GUILD_CREATE carries the same snapshot.
    let mut guild = fixture("guild_create").d.expect("d");
    guild["voice_states"] = json!([state("voice_state_update_minimal")]);
    let GatewayEvent::GuildCreate(guild) =
        GatewayEvent::from_dispatch("GUILD_CREATE", guild).expect("GUILD_CREATE")
    else {
        panic!("not GUILD_CREATE");
    };
    assert_eq!(guild.voice_states.len(), 1);
    assert_eq!(guild.voice_states[0].connection_id, "quiet-otter");

    // null and a non-list read as no voice states.
    for odd in [Value::Null, json!({}), json!("x")] {
        let mut guild = fixture("guild_create").d.expect("d");
        guild["voice_states"] = odd;
        let GatewayEvent::GuildCreate(guild) =
            GatewayEvent::from_dispatch("GUILD_CREATE", guild).expect("GUILD_CREATE")
        else {
            panic!("not GUILD_CREATE");
        };
        assert!(guild.voice_states.is_empty());
    }

    // Capability for encrypted voice is announced in IDENTIFY, by the caller.
    assert!(!ClientProperties::default().e2ee_capable);
    let capable = ClientProperties {
        e2ee_capable: true,
        ..ClientProperties::default()
    };
    assert_eq!(
        serde_json::to_value(&capable).expect("json")["e2ee_capable"],
        json!(true)
    );
}

#[test]
fn unknown_voice_error_code_is_tolerated() {
    let frame = fixture("voice_gateway_error");
    assert_eq!(frame.op, Opcode::GatewayError);
    let error: GatewayError = serde_json::from_value(frame.d.expect("d")).expect("op 12 payload");
    assert_eq!(error.code, GatewayErrorCode::VoiceE2eeRequired);
    assert!(error.message.contains("end-to-end encrypted"));

    // Every code of the fork converts both ways.
    let known = [
        (
            "DM_INVALID_CHANNEL_TYPE",
            GatewayErrorCode::DmInvalidChannelType,
        ),
        ("DM_NOT_RECIPIENT", GatewayErrorCode::DmNotRecipient),
        ("UNKNOWN_ERROR", GatewayErrorCode::UnknownError),
        (
            "VOICE_ACCOUNT_VERIFICATION_REQUIRED",
            GatewayErrorCode::VoiceAccountVerificationRequired,
        ),
        (
            "VOICE_CAMERA_USER_LIMIT",
            GatewayErrorCode::VoiceCameraUserLimit,
        ),
        ("VOICE_CHANNEL_FULL", GatewayErrorCode::VoiceChannelFull),
        (
            "VOICE_CHANNEL_NOT_FOUND",
            GatewayErrorCode::VoiceChannelNotFound,
        ),
        (
            "VOICE_CONNECTION_LIMIT_REACHED",
            GatewayErrorCode::VoiceConnectionLimitReached,
        ),
        (
            "VOICE_CONNECTION_NOT_FOUND",
            GatewayErrorCode::VoiceConnectionNotFound,
        ),
        ("VOICE_E2EE_REQUIRED", GatewayErrorCode::VoiceE2eeRequired),
        (
            "VOICE_GUILD_ID_MISSING",
            GatewayErrorCode::VoiceGuildIdMissing,
        ),
        (
            "VOICE_GUILD_NOT_FOUND",
            GatewayErrorCode::VoiceGuildNotFound,
        ),
        (
            "VOICE_INVALID_CHANNEL_ID",
            GatewayErrorCode::VoiceInvalidChannelId,
        ),
        (
            "VOICE_INVALID_CHANNEL_TYPE",
            GatewayErrorCode::VoiceInvalidChannelType,
        ),
        (
            "VOICE_INVALID_GUILD_ID",
            GatewayErrorCode::VoiceInvalidGuildId,
        ),
        ("VOICE_INVALID_STATE", GatewayErrorCode::VoiceInvalidState),
        (
            "VOICE_INVALID_USER_ID",
            GatewayErrorCode::VoiceInvalidUserId,
        ),
        (
            "VOICE_MEMBER_NOT_FOUND",
            GatewayErrorCode::VoiceMemberNotFound,
        ),
        (
            "VOICE_MEMBER_TIMED_OUT",
            GatewayErrorCode::VoiceMemberTimedOut,
        ),
        (
            "VOICE_MISSING_CONNECTION_ID",
            GatewayErrorCode::VoiceMissingConnectionId,
        ),
        ("VOICE_NONCE_MISMATCH", GatewayErrorCode::VoiceNonceMismatch),
        (
            "VOICE_P2P_CONSENT_REQUIRED",
            GatewayErrorCode::VoiceP2pConsentRequired,
        ),
        (
            "VOICE_P2P_UNAVAILABLE",
            GatewayErrorCode::VoiceP2pUnavailable,
        ),
        (
            "VOICE_PENDING_EXPIRED",
            GatewayErrorCode::VoicePendingExpired,
        ),
        (
            "VOICE_PERMISSION_DENIED",
            GatewayErrorCode::VoicePermissionDenied,
        ),
        ("VOICE_TOKEN_FAILED", GatewayErrorCode::VoiceTokenFailed),
        (
            "VOICE_UNCLAIMED_ACCOUNT",
            GatewayErrorCode::VoiceUnclaimedAccount,
        ),
        (
            "VOICE_UPDATE_RATE_LIMITED",
            GatewayErrorCode::VoiceUpdateRateLimited,
        ),
        ("VOICE_USER_MISMATCH", GatewayErrorCode::VoiceUserMismatch),
        (
            "VOICE_USER_NOT_IN_VOICE",
            GatewayErrorCode::VoiceUserNotInVoice,
        ),
    ];
    for (wire, code) in &known {
        assert_eq!(GatewayErrorCode::from(*wire), *code);
        assert_eq!(code.as_str(), *wire);
        assert_eq!(serde_json::to_value(code).expect("json"), json!(wire));
        assert_eq!(
            serde_json::from_value::<GatewayErrorCode>(json!(wire)).expect("read"),
            *code
        );
    }

    // A code a newer server invents is kept as it came.
    let newer: GatewayError = serde_json::from_value(
        json!({"code": "VOICE_SOMETHING_NEW", "message": "No.", "extra": 1}),
    )
    .expect("unknown code");
    assert_eq!(
        newer.code,
        GatewayErrorCode::Unknown("VOICE_SOMETHING_NEW".to_owned())
    );
    assert_eq!(newer.code.as_str(), "VOICE_SOMETHING_NEW");
    assert_eq!(
        serde_json::to_value(&newer).expect("json"),
        json!({"code": "VOICE_SOMETHING_NEW", "message": "No."})
    );

    // A numeric code and a missing or null message are tolerated as well.
    let numeric: GatewayError = serde_json::from_value(json!({"code": 4017})).expect("numeric");
    assert_eq!(numeric.code, GatewayErrorCode::Unknown("4017".to_owned()));
    assert_eq!(numeric.message, "");
    let null_message: GatewayError =
        serde_json::from_value(json!({"code": "VOICE_CHANNEL_FULL", "message": null}))
            .expect("null message");
    assert_eq!(null_message.code, GatewayErrorCode::VoiceChannelFull);
    assert_eq!(null_message.message, "");

    // Anything else is an error for the caller to log, never a panic.
    for d in [
        json!({}),
        json!({"code": null}),
        json!({"code": {}}),
        json!(12),
    ] {
        assert!(serde_json::from_value::<GatewayError>(d).is_err());
    }
}

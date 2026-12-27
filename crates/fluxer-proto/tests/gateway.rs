//! Gateway envelope, opcodes and events against the fixtures in `fixtures/gateway`.

use std::collections::BTreeSet;
use std::path::PathBuf;

use fluxer_proto::gateway::{
    ClientProperties, CloseCode, DISPATCH_NAMES, Envelope, GatewayEvent, Hello, IDENTIFY_FLAGS,
    Identify, Opcode, PresenceUpdate, ProtoError, ReadyPayload, Resume, TYPED_DISPATCH_NAMES,
    UNTYPED_IN_FOUNDATION,
};
use fluxer_proto::{ChannelType, Snowflake, Theme, UserStatus};
use proptest::prelude::*;
use serde_json::{Value, json};

const FIXTURES: [&str; 12] = [
    "hello",
    "ready",
    "message_create",
    "message_update",
    "message_delete",
    "typing_start",
    "presence_update",
    "guild_create",
    "channel_update",
    "unknown_event",
    "invalid_session",
    "guild_member_list_update",
];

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
fn envelope_roundtrip() {
    for name in FIXTURES {
        let text = fixture_text(name);
        let wire: Value = serde_json::from_str(&text).expect("fixture is JSON");
        let frame: Envelope = serde_json::from_str(&text).expect("fixture is an envelope");
        assert_eq!(
            serde_json::to_value(&frame).expect("serialize"),
            wire,
            "{name}"
        );
    }

    // The server spells out absent members as null; both spellings read the same.
    let explicit: Envelope =
        serde_json::from_value(json!({"op": 11, "d": null, "s": null, "t": null})).expect("nulls");
    let terse: Envelope = serde_json::from_value(json!({"op": 11})).expect("absent members");
    assert_eq!(explicit, terse);
    assert_eq!(
        explicit,
        Envelope {
            op: Opcode::HeartbeatAck,
            d: None,
            s: None,
            t: None
        }
    );

    // `d` is always written (a first heartbeat is `{"op":1,"d":null}`); `s` and `t` only when set.
    assert_eq!(
        serde_json::to_value(Envelope::heartbeat(None)).expect("json"),
        json!({"op": 1, "d": null})
    );
    assert_eq!(
        serde_json::to_value(Envelope::heartbeat(Some(42))).expect("json"),
        json!({"op": 1, "d": 42})
    );
}

#[test]
fn hello_parses_41250() {
    let frame = fixture("hello");
    assert_eq!(frame.op, Opcode::Hello);
    assert_eq!(frame.s, None);
    assert_eq!(frame.t, None);
    let hello: Hello =
        serde_json::from_value(frame.d.expect("hello has d")).expect("hello payload");
    assert_eq!(
        hello,
        Hello {
            heartbeat_interval: 41_250
        }
    );
}

#[test]
fn invalid_session_fixture_carries_resumable_flag() {
    let frame = fixture("invalid_session");
    assert_eq!(frame.op, Opcode::InvalidSession);
    assert_eq!(frame.d, Some(Value::Bool(false)));
}

#[test]
fn ready_fixture_parses_with_guild_properties_nested() {
    let GatewayEvent::Ready(ready) = dispatch("ready") else {
        panic!("READY is not Ready")
    };
    let ready: ReadyPayload = *ready;

    assert_eq!(ready.session_id, "c0ffee5e55104d1e8a2b1f0e9d8c7b6a");
    assert_eq!(ready.user.id, sf("1554240000000000001"));
    assert_eq!(ready.user.username, "charlie");
    assert_eq!(ready.guilds.len(), 2);

    // The guild object proper sits under `properties`; channels, roles and members are siblings.
    let guild = &ready.guilds[0];
    assert_eq!(guild.id, sf("1554245914976059392"));
    let properties = guild
        .properties
        .as_ref()
        .expect("available guild has properties");
    assert_eq!(properties.id, guild.id);
    assert_eq!(properties.name, "Forked");
    assert_eq!(properties.owner_id, ready.user.id);
    assert!(
        properties.roles.is_empty(),
        "roles are not nested in properties"
    );
    assert!(
        properties.channels.is_empty(),
        "channels are not nested in properties"
    );
    assert_eq!(guild.channels.len(), 5);
    assert_eq!(guild.channels[0].r#type, ChannelType::GuildCategory);
    assert_eq!(guild.channels[1].name.as_deref(), Some("general"));
    assert_eq!(guild.roles.len(), 2);
    assert_eq!(
        guild.roles[0].id, guild.id,
        "@everyone role has the guild id"
    );
    assert_eq!(guild.members.len(), 3);
    assert_eq!(guild.member_count, 3);
    assert_eq!(guild.online_count, Some(2));
    // The server always sends the guild's presences empty in READY.
    assert!(guild.presences.is_empty());
    // Members carry only the user's id; the users themselves are in `users`.
    assert!(
        guild
            .members
            .iter()
            .all(|member| member.user.full().is_none())
    );
    assert_eq!(guild.members[1].user.id(), sf("1554240000000000002"));
    assert!(guild.joined_at.is_some());
    assert!(!guild.unavailable);

    // An unavailable guild is `{id, unavailable: true}` and must not fail the whole READY.
    let down = &ready.guilds[1];
    assert_eq!(down.id, sf("1554245914976059393"));
    assert!(down.unavailable);
    assert!(down.properties.is_none());
    assert!(down.channels.is_empty() && down.roles.is_empty() && down.members.is_empty());

    assert_eq!(ready.private_channels.len(), 1);
    assert_eq!(ready.private_channels[0].r#type, ChannelType::Dm);
    // Every member, the logged-in one included, and every DM recipient, once.
    assert_eq!(ready.users.len(), 3);
    assert_eq!(
        ready.user_settings.guild_positions(),
        vec![guild.id, down.id]
    );
    assert_eq!(ready.user_settings.theme(), Theme::Dark);
    assert_eq!(ready.read_states.len(), 2);
    assert_eq!(ready.read_states[0].mention_count, 1);
    assert_eq!(ready.presences.len(), 1);
    assert_eq!(ready.presences[0].status, UserStatus::Idle);
    assert_eq!(ready.relationships.len(), 1);
    assert_eq!(ready.pinned_dms, vec![sf("1554246065299914752")]);
}

#[test]
fn ready_with_only_the_required_members_parses() {
    let user = fixture("ready").d.expect("d")["user"].clone();
    let d = json!({"session_id": "s", "user": user, "guilds": []});
    let GatewayEvent::Ready(ready) =
        GatewayEvent::from_dispatch("READY", d).expect("minimal READY")
    else {
        panic!("READY is not Ready")
    };
    assert!(ready.guilds.is_empty() && ready.private_channels.is_empty() && ready.users.is_empty());
    assert!(
        ready.read_states.is_empty() && ready.presences.is_empty() && ready.pinned_dms.is_empty()
    );
    assert!(ready.user_settings.guild_positions().is_empty());
    assert_eq!(ready.user_settings.theme(), Theme::Dark);
}

#[test]
fn unknown_dispatch_becomes_unknown_variant() {
    let frame = fixture("unknown_event");
    assert_eq!(frame.t.as_deref(), Some("WEBHOOKS_UPDATE"));
    let payload = frame.d.clone().expect("d");
    match dispatch("unknown_event") {
        GatewayEvent::Unknown {
            name,
            payload: kept,
        } => {
            assert_eq!(name, "WEBHOOKS_UPDATE");
            assert_eq!(kept, payload, "payload is passed through untouched");
        }
        other => panic!("expected Unknown, got {other:?}"),
    }

    // A name no client has ever heard of, with a payload of any shape, is the same case.
    for d in [
        Value::Null,
        json!(7),
        json!("text"),
        json!([1, 2]),
        json!({"deep": {"er": []}}),
    ] {
        let event = GatewayEvent::from_dispatch("SOMETHING_FROM_THE_FUTURE", d.clone())
            .expect("never an error");
        assert_eq!(
            event,
            GatewayEvent::Unknown {
                name: "SOMETHING_FROM_THE_FUTURE".into(),
                payload: d
            }
        );
    }
}

#[test]
fn malformed_known_dispatch_is_error_not_panic() {
    let cases = [
        ("MESSAGE_CREATE", json!({"id": "not-a-snowflake"})),
        ("MESSAGE_CREATE", Value::Null),
        ("MESSAGE_DELETE", json!({"id": "1554250000000000002"})),
        ("READY", json!([])),
        (
            "TYPING_START",
            json!({"channel_id": 12, "user_id": true, "timestamp": "soon"}),
        ),
        ("GUILD_CREATE", json!("nope")),
        ("PRESENCE_UPDATE", json!({"status": "online"})),
    ];
    for (t, d) in cases {
        match GatewayEvent::from_dispatch(t, d) {
            Err(ProtoError::Malformed { t: name, source }) => {
                assert_eq!(name, t);
                assert!(!source.to_string().is_empty());
            }
            other => panic!("{t}: expected Malformed, got {other:?}"),
        }
    }
    let error = GatewayEvent::from_dispatch("MESSAGE_DELETE", json!({})).expect_err("malformed");
    assert!(error.to_string().contains("MESSAGE_DELETE"), "{error}");
    assert!(std::error::Error::source(&error).is_some());
}

#[test]
fn identify_serializes_its_flags() {
    assert_eq!(IDENTIFY_FLAGS, 14 | (1 << 30));
    let properties = ClientProperties {
        os: "linux".into(),
        os_version: "7.3.0".into(),
        browser_version: "0.1.0".into(),
        system_locale: "en-CA".into(),
        locale: "en-US".into(),
        build_version: "0.1.0".into(),
        desktop_app_version: "0.1.0".into(),
        desktop_arch: "x86_64".into(),
        desktop_os: "linux".into(),
        ..ClientProperties::default()
    };
    let identify = Identify {
        token: "flx_test".into(),
        properties: properties.clone(),
        presence: None,
        flags: IDENTIFY_FLAGS,
    };
    assert_eq!(
        serde_json::to_value(&identify).expect("json"),
        json!({
            "token": "flx_test",
            "properties": {
                "os": "linux",
                "os_version": "7.3.0",
                "browser": "Flaxative",
                "browser_version": "0.1.0",
                "device": "desktop",
                "system_locale": "en-CA",
                "locale": "en-US",
                "build_version": "0.1.0",
                "desktop_app_version": "0.1.0",
                "desktop_app_channel": "stable",
                "desktop_arch": "x86_64",
                "desktop_os": "linux",
                "e2ee_capable": false
            },
            "flags": 1_073_741_838
        }),
        "an absent presence is left out, as the Electron client does"
    );

    let frame = Envelope::identify(&identify);
    assert_eq!(frame.op, Opcode::Identify);
    assert_eq!((frame.s, frame.t.as_deref()), (None, None));
    assert_eq!(frame.d.as_ref().expect("d")["flags"], json!(1_073_741_838));

    let with_presence = Identify {
        presence: Some(PresenceUpdate {
            status: UserStatus::Idle,
            afk: true,
            mobile: false,
            custom_status: None,
            activities: None,
        }),
        ..identify
    };
    assert_eq!(
        serde_json::to_value(&with_presence).expect("json")["presence"],
        json!({"status": "idle", "afk": true, "mobile": false, "custom_status": null})
    );
    assert_eq!(
        serde_json::from_value::<Identify>(serde_json::to_value(&with_presence).expect("json"))
            .ok(),
        Some(with_presence)
    );
}

#[test]
fn resume_serializes_session_and_seq() {
    let resume = Resume {
        token: "flx_test".into(),
        session_id: "abc".into(),
        seq: 17,
    };
    let frame = Envelope::resume(&resume);
    assert_eq!(frame.op, Opcode::Resume);
    assert_eq!(
        frame.d,
        Some(json!({"token": "flx_test", "session_id": "abc", "seq": 17}))
    );
}

#[test]
fn identify_and_resume_debug_redact_the_token() {
    let identify = Identify {
        token: "flx_supersecret".into(),
        properties: ClientProperties::default(),
        presence: None,
        flags: IDENTIFY_FLAGS,
    };
    let resume = Resume {
        token: "flx_supersecret".into(),
        session_id: "abc".into(),
        seq: 1,
    };
    for text in [format!("{identify:?}"), format!("{resume:?}")] {
        assert!(!text.contains("supersecret"), "{text}");
    }
}

#[test]
fn opcodes_match_the_fork_and_keep_unknown_values() {
    let known: [(u8, Opcode); 18] = [
        (0, Opcode::Dispatch),
        (1, Opcode::Heartbeat),
        (2, Opcode::Identify),
        (3, Opcode::PresenceUpdate),
        (4, Opcode::VoiceStateUpdate),
        (5, Opcode::VoiceServerPing),
        (6, Opcode::Resume),
        (7, Opcode::Reconnect),
        (8, Opcode::RequestGuildMembers),
        (9, Opcode::InvalidSession),
        (10, Opcode::Hello),
        (11, Opcode::HeartbeatAck),
        (12, Opcode::GatewayError),
        (13, Opcode::VoiceSignal),
        (14, Opcode::LazyRequest),
        (15, Opcode::RequestGuildCounts),
        (16, Opcode::RequestChannelMemberCounts),
        (28, Opcode::RequestForumUnreads),
    ];
    for (value, op) in known {
        assert_eq!(Opcode::from(value), op);
        assert_eq!(u8::from(op), value);
        assert_eq!(serde_json::to_value(op).expect("json"), json!(value));
    }
    for value in 0..=u8::MAX {
        assert_eq!(u8::from(Opcode::from(value)), value);
    }
    let frame: Envelope =
        serde_json::from_value(json!({"op": 99, "d": {"x": 1}})).expect("unknown op");
    assert_eq!(frame.op, Opcode::Unknown(99));
    assert_eq!(
        serde_json::to_value(&frame).expect("json"),
        json!({"op": 99, "d": {"x": 1}})
    );
    // An opcode that does not fit the wire type is an error for the frame, never a panic.
    assert!(serde_json::from_value::<Envelope>(json!({"op": 70000})).is_err());
    assert!(serde_json::from_value::<Envelope>(json!({"op": "zero"})).is_err());
}

#[test]
fn close_codes_match_the_fork_and_keep_unknown_values() {
    let known: [(u16, CloseCode); 12] = [
        (4000, CloseCode::UnknownError),
        (4001, CloseCode::UnknownOpcode),
        (4002, CloseCode::DecodeError),
        (4003, CloseCode::NotAuthenticated),
        (4004, CloseCode::AuthenticationFailed),
        (4005, CloseCode::AlreadyAuthenticated),
        (4007, CloseCode::InvalidSeq),
        (4008, CloseCode::RateLimited),
        (4009, CloseCode::SessionTimeout),
        (4010, CloseCode::InvalidShard),
        (4011, CloseCode::ShardingRequired),
        (4012, CloseCode::InvalidApiVersion),
    ];
    for (value, code) in known {
        assert_eq!(CloseCode::from(value), code);
        assert_eq!(u16::from(code), value);
    }
    for value in [1000, 1006, 4006, 4013, u16::MAX] {
        assert_eq!(CloseCode::from(value), CloseCode::Unknown(value));
        assert_eq!(u16::from(CloseCode::Unknown(value)), value);
    }
}

#[test]
fn all_89_dispatch_names_are_classified() {
    let all: BTreeSet<&str> = DISPATCH_NAMES.into_iter().collect();
    assert_eq!(all.len(), 89, "DISPATCH_NAMES has a duplicate");
    let typed: BTreeSet<&str> = TYPED_DISPATCH_NAMES.iter().copied().collect();
    let untyped: BTreeSet<&str> = UNTYPED_IN_FOUNDATION.iter().copied().collect();
    assert_eq!(
        typed.len(),
        TYPED_DISPATCH_NAMES.len(),
        "TYPED_DISPATCH_NAMES has a duplicate"
    );
    assert_eq!(
        untyped.len(),
        UNTYPED_IN_FOUNDATION.len(),
        "UNTYPED_IN_FOUNDATION has a duplicate"
    );

    let both: Vec<_> = typed.intersection(&untyped).collect();
    assert!(both.is_empty(), "typed and untyped at once: {both:?}");
    let covered: BTreeSet<&str> = typed.union(&untyped).copied().collect();
    let missing: Vec<_> = all.difference(&covered).collect();
    assert!(
        missing.is_empty(),
        "neither typed nor listed as untyped: {missing:?}"
    );
    let stray: Vec<_> = untyped.difference(&all).collect();
    assert!(
        stray.is_empty(),
        "listed as untyped but not a fork dispatch name: {stray:?}"
    );

    // The lists must describe what `from_dispatch` does, not just each other.
    for name in all.iter().chain(typed.iter()) {
        let result = GatewayEvent::from_dispatch(name, json!({"id": "1", "probe": true}));
        let is_unknown = matches!(result, Ok(GatewayEvent::Unknown { .. }));
        assert_eq!(is_unknown, untyped.contains(name), "{name}: {result:?}");
        if let Err(error) = &result {
            let text = std::error::Error::source(error)
                .map(ToString::to_string)
                .unwrap_or_default();
            assert!(
                !text.contains("unknown variant"),
                "{name} is listed as typed but has no variant"
            );
        }
    }
}

#[test]
fn message_fixtures_become_typed_events() {
    let channel = sf("1554245923565993984");
    let message = sf("1554250000000000002");

    let GatewayEvent::MessageCreate(created) = dispatch("message_create") else {
        panic!("MESSAGE_CREATE")
    };
    assert_eq!((created.id, created.channel_id), (message, channel));
    assert_eq!(created.content, "hello from the gateway");
    assert_eq!(created.author.username, "ada");
    assert_eq!(created.nonce.as_deref(), Some("1554250000000000999"));

    let GatewayEvent::MessageUpdate(updated) = dispatch("message_update") else {
        panic!("MESSAGE_UPDATE")
    };
    assert_eq!((updated.id, updated.channel_id), (message, channel));
    assert_eq!(
        updated.content.as_deref(),
        Some("hello from the gateway (edited)")
    );
    assert!(updated.edited_timestamp.is_some());
    assert_eq!(updated.embeds, Some(vec![]));

    // A partial update (an embed resolving) carries no content: that is `None`, not `""`.
    let partial = json!({"id": "1554250000000000002", "channel_id": "1554245923565993984", "embeds": [{"type": "link"}]});
    let GatewayEvent::MessageUpdate(partial) =
        GatewayEvent::from_dispatch("MESSAGE_UPDATE", partial).expect("partial")
    else {
        panic!("MESSAGE_UPDATE")
    };
    assert_eq!(partial.content, None);
    assert_eq!(partial.edited_timestamp, None);
    assert_eq!(partial.embeds.map(|e| e.len()), Some(1));

    assert_eq!(
        dispatch("message_delete"),
        GatewayEvent::MessageDelete {
            id: message,
            channel_id: channel,
            guild_id: Some(sf("1554245914976059392"))
        }
    );
    assert_eq!(
        GatewayEvent::from_dispatch(
            "MESSAGE_DELETE_BULK",
            json!({"channel_id": "5", "ids": ["6", "7"]})
        )
        .expect("bulk"),
        GatewayEvent::MessageDeleteBulk {
            ids: vec![Snowflake(6), Snowflake(7)],
            channel_id: Snowflake(5),
            guild_id: None,
        }
    );
    assert_eq!(
        GatewayEvent::from_dispatch(
            "MESSAGE_ACK",
            json!({"channel_id": "5", "message_id": "6", "mention_count": 0, "manual": false, "version": "3"})
        )
        .expect("ack"),
        GatewayEvent::MessageAck { channel_id: Snowflake(5), message_id: Snowflake(6), mention_count: 0 }
    );
}

#[test]
fn typing_presence_guild_and_channel_fixtures_become_typed_events() {
    assert_eq!(
        dispatch("typing_start"),
        GatewayEvent::TypingStart {
            channel_id: sf("1554245923565993984"),
            user_id: sf("1554240000000000002"),
            timestamp: 1_794_492_130,
            guild_id: Some(sf("1554245914976059392")),
        }
    );

    let GatewayEvent::PresenceUpdate(presence) = dispatch("presence_update") else {
        panic!("PRESENCE_UPDATE")
    };
    assert_eq!(presence.user.id(), sf("1554240000000000002"));
    assert_eq!(presence.status, UserStatus::Dnd);
    assert_eq!(presence.guild_id, Some(sf("1554245914976059392")));

    let GatewayEvent::GuildCreate(guild) = dispatch("guild_create") else {
        panic!("GUILD_CREATE")
    };
    assert_eq!(guild.id, sf("1554245914976059393"));
    assert_eq!(
        guild.properties.as_ref().map(|p| p.name.as_str()),
        Some("Second Guild")
    );
    assert_eq!(
        (guild.channels.len(), guild.roles.len(), guild.members.len()),
        (1, 1, 2)
    );
    assert_eq!(guild.member_count, 2);

    let GatewayEvent::ChannelUpdate(channel) = dispatch("channel_update") else {
        panic!("CHANNEL_UPDATE")
    };
    assert_eq!(channel.id, sf("1554245923565993984"));
    assert_eq!(channel.name.as_deref(), Some("general-chat"));
    assert_eq!(channel.r#type, ChannelType::GuildText);
}

#[test]
fn events_without_fixtures_parse_from_the_fork_payload_shapes() {
    let fixture_d = |name: &str| fixture(name).d.expect("d");
    let guild_ready = fixture_d("guild_create");
    let member = guild_ready["members"][1].clone();
    let role = guild_ready["roles"][0].clone();
    let user = member["user"].clone();
    let user_id = sf("1554240000000000002");

    assert_eq!(
        GatewayEvent::from_dispatch("RESUMED", Value::Null).expect("resumed"),
        GatewayEvent::Resumed
    );
    assert_eq!(
        GatewayEvent::from_dispatch("RESUMED", json!({"_trace": ["gateway"]}))
            .expect("resumed with timings"),
        GatewayEvent::Resumed
    );

    let delete = |d| GatewayEvent::from_dispatch("GUILD_DELETE", d).expect("guild delete");
    assert_eq!(
        delete(json!({"id": "9"})),
        GatewayEvent::GuildDelete {
            id: Snowflake(9),
            unavailable: false
        }
    );
    assert_eq!(
        delete(json!({"id": "9", "unavailable": true})),
        GatewayEvent::GuildDelete {
            id: Snowflake(9),
            unavailable: true
        }
    );

    // Member add/update are the member object with `guild_id` beside its own fields.
    let mut flat = member.clone();
    flat["guild_id"] = json!("9");
    for t in ["GUILD_MEMBER_ADD", "GUILD_MEMBER_UPDATE"] {
        let (guild_id, parsed) = match GatewayEvent::from_dispatch(t, flat.clone()).expect(t) {
            GatewayEvent::GuildMemberAdd { guild_id, member }
            | GatewayEvent::GuildMemberUpdate { guild_id, member } => (guild_id, member),
            other => panic!("{t}: {other:?}"),
        };
        assert_eq!(guild_id, Snowflake(9));
        assert_eq!(parsed.user.id(), user_id);
    }
    match GatewayEvent::from_dispatch(
        "GUILD_MEMBER_REMOVE",
        json!({"guild_id": "9", "user": user}),
    )
    .expect("remove")
    {
        GatewayEvent::GuildMemberRemove { guild_id, user } => {
            assert_eq!((guild_id, user.id()), (Snowflake(9), user_id));
        }
        other => panic!("{other:?}"),
    }

    for t in ["GUILD_ROLE_CREATE", "GUILD_ROLE_UPDATE"] {
        let (guild_id, parsed) = match GatewayEvent::from_dispatch(
            t,
            json!({"guild_id": "9", "role": role}),
        )
        .expect(t)
        {
            GatewayEvent::GuildRoleCreate { guild_id, role }
            | GatewayEvent::GuildRoleUpdate { guild_id, role } => (guild_id, role),
            other => panic!("{t}: {other:?}"),
        };
        assert_eq!(guild_id, Snowflake(9));
        assert_eq!(parsed.name, "@everyone");
    }
    assert_eq!(
        GatewayEvent::from_dispatch(
            "GUILD_ROLE_DELETE",
            json!({"guild_id": "9", "role_id": "10"})
        )
        .expect("role"),
        GatewayEvent::GuildRoleDelete {
            guild_id: Snowflake(9),
            role_id: Snowflake(10)
        }
    );

    let properties = guild_ready["properties"].clone();
    assert!(matches!(
        GatewayEvent::from_dispatch("GUILD_UPDATE", properties).expect("guild update"),
        GatewayEvent::GuildUpdate(guild) if guild.name == "Second Guild"
    ));

    let channel = fixture_d("channel_update");
    assert!(matches!(
        GatewayEvent::from_dispatch("CHANNEL_CREATE", channel).expect("channel create"),
        GatewayEvent::ChannelCreate(_)
    ));
    // CHANNEL_DELETE carries as little as `{id, type, guild_id}`.
    assert!(matches!(
        GatewayEvent::from_dispatch("CHANNEL_DELETE", json!({"id": "11", "type": 0, "guild_id": "9"})).expect("delete"),
        GatewayEvent::ChannelDelete(channel) if channel.id == Snowflake(11) && channel.guild_id == Some(Snowflake(9))
    ));

    let ready = fixture_d("ready");
    assert!(matches!(
        GatewayEvent::from_dispatch("USER_UPDATE", ready["user"].clone()).expect("user update"),
        GatewayEvent::UserUpdate(user) if user.username == "charlie"
    ));
    assert!(matches!(
        GatewayEvent::from_dispatch("USER_SETTINGS_UPDATE", ready["user_settings"].clone()).expect("settings"),
        GatewayEvent::UserSettingsUpdate(settings) if settings.theme() == Theme::Dark
    ));
    assert!(matches!(
        GatewayEvent::from_dispatch("READ_STATE_UPDATE", ready["read_states"][0].clone()).expect("read state"),
        GatewayEvent::ReadStateUpdate(state) if state.mention_count == 1
    ));
}

proptest! {
    /// Review Focus 1: no dispatch name and no payload may panic or be anything but an event or
    /// a `Malformed` error naming the dispatch.
    #[test]
    fn arbitrary_dispatch_never_panics(
        known in any::<prop::sample::Index>(),
        made_up in "[A-Z_]{0,24}",
        use_known in any::<bool>(),
        payload in prop_oneof![
            Just(Value::Null),
            any::<bool>().prop_map(Value::from),
            any::<i64>().prop_map(Value::from),
            ".{0,16}".prop_map(Value::from),
            prop::collection::vec(any::<u32>(), 0..4).prop_map(Value::from),
            prop::collection::btree_map("[a-z_]{1,12}", ".{0,8}", 0..6)
                .prop_map(|m| Value::Object(m.into_iter().map(|(k, v)| (k, Value::from(v))).collect())),
        ],
    ) {
        let name = if use_known { DISPATCH_NAMES[known.index(DISPATCH_NAMES.len())].to_owned() } else { made_up };
        match GatewayEvent::from_dispatch(&name, payload) {
            Ok(_) => {},
            Err(ProtoError::Malformed { t, .. }) => prop_assert_eq!(t, name),
        }
    }

    #[test]
    fn arbitrary_frames_never_panic(op in any::<u64>(), s in any::<Option<u64>>(), t in prop::option::of(".{0,12}")) {
        let frame = json!({"op": op, "d": {"k": 1}, "s": s, "t": t, "extra": true});
        if let Ok(parsed) = serde_json::from_value::<Envelope>(frame) {
            prop_assert_eq!(u64::from(u8::from(parsed.op)), op);
            prop_assert_eq!(parsed.s, s);
            prop_assert_eq!(parsed.t, t);
        }
    }
}

/// `d` of the READY fixture, to edit.
fn ready_d() -> Value {
    fixture("ready").d.expect("d")
}

fn parse_ready(d: Value) -> ReadyPayload {
    match GatewayEvent::from_dispatch("READY", d).expect("READY parses") {
        GatewayEvent::Ready(ready) => *ready,
        other => panic!("not Ready: {other:?}"),
    }
}

#[test]
fn ready_member_references_resolve_through_users() {
    let mut ready = parse_ready(ready_d());
    ready.resolve_users();
    let members = &ready.guilds[0].members;
    let names: Vec<&str> = members
        .iter()
        .map(|member| member.user.full().expect("resolved").username.as_str())
        .collect();
    assert_eq!(names, ["charlie", "ada", "relay"]);
    // Written back, a resolved member is a full user again.
    let written = serde_json::to_value(&members[2]).expect("member");
    assert_eq!(written["user"]["username"], "relay");
    assert_eq!(written["user"]["bot"], true);
}

#[test]
fn ready_member_reference_to_an_unknown_user_is_kept() {
    let mut d = ready_d();
    d["guilds"][0]["members"][2]["user"] = json!({"id": "1554240000000000099"});
    let mut ready = parse_ready(d);
    ready.resolve_users();
    let members = &ready.guilds[0].members;
    assert_eq!(members.len(), 3);
    assert_eq!(members[2].user.id(), sf("1554240000000000099"));
    assert!(members[2].user.full().is_none());
    // It round-trips as the reference it was.
    assert_eq!(
        serde_json::to_value(&members[2].user).expect("user"),
        json!({"id": "1554240000000000099"})
    );
}

#[test]
fn a_malformed_entry_costs_that_entry_not_the_ready() {
    let mut d = ready_d();
    // A member without its required `joined_at`, one whose user has no id, a channel of the
    // wrong shape, a user without a name, a guild that is not an object.
    d["guilds"][0]["members"][1]
        .as_object_mut()
        .expect("member")
        .remove("joined_at");
    d["guilds"][0]["members"][2]["user"] = json!({"username": "no id"});
    d["guilds"][0]["channels"][4]["type"] = json!("text");
    d["users"][0] = json!({"id": "1554240000000000002", "username": 5});
    d["guilds"].as_array_mut().expect("guilds").push(json!(42));
    d["private_channels"]
        .as_array_mut()
        .expect("dms")
        .push(json!({"type": 1}));

    let ready = parse_ready(d);
    assert_eq!(
        ready.guilds.len(),
        2,
        "the bad guild is dropped, the others stay"
    );
    let guild = &ready.guilds[0];
    assert_eq!(guild.members.len(), 1, "two bad members dropped");
    assert_eq!(guild.members[0].user.id(), sf("1554240000000000001"));
    assert_eq!(guild.channels.len(), 4, "the bad channel is dropped");
    assert_eq!(ready.users.len(), 2, "the bad user is dropped");
    assert_eq!(ready.private_channels.len(), 1);
}

#[test]
fn a_malformed_guild_object_leaves_a_stub_instead_of_failing_the_ready() {
    let mut d = ready_d();
    d["guilds"][0]["properties"]
        .as_object_mut()
        .expect("properties")
        .remove("name");
    let ready = parse_ready(d);
    assert_eq!(ready.guilds.len(), 2);
    assert!(ready.guilds[0].properties.is_none());
    assert_eq!(ready.guilds[0].channels.len(), 5);
}

#[test]
fn member_remove_and_offline_presence_carry_user_references() {
    let removed = GatewayEvent::from_dispatch(
        "GUILD_MEMBER_REMOVE",
        json!({"guild_id": "9", "user": {"id": "7"}}),
    )
    .expect("remove");
    let GatewayEvent::GuildMemberRemove { guild_id, user } = removed else {
        panic!("not GuildMemberRemove: {removed:?}")
    };
    assert_eq!((guild_id, user.id()), (Snowflake(9), Snowflake(7)));

    // Sent when the server drops a friend or group-DM subscription.
    let offline = GatewayEvent::from_dispatch(
        "PRESENCE_UPDATE",
        json!({"user": {"id": "7"}, "status": "offline", "afk": false, "mobile": false}),
    )
    .expect("presence");
    let GatewayEvent::PresenceUpdate(presence) = offline else {
        panic!("not PresenceUpdate: {offline:?}")
    };
    assert_eq!(presence.user.id(), Snowflake(7));
    assert!(presence.user.full().is_none());
    assert_eq!(presence.status, UserStatus::Offline);
}

//! The pure `GatewayMachine`: every lifecycle rule, driven by inputs and asserted on outputs.
//! No sockets and no clock: time only enters through `Input::Tick`.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use fluxer_gateway::{Compression, GatewayMachine, GatewayState, Input, Output};
use fluxer_proto::gateway::{ClientProperties, IDENTIFY_FLAGS};
use fluxer_proto::{Envelope, GatewayEvent, Opcode};
use proptest::prelude::*;
use secrecy::SecretString;
use serde_json::{Value, json};

const TOKEN: &str = "flx_test_token_not_a_real_one";
const SESSION_ID: &str = "c0ffee5e55104d1e8a2b1f0e9d8c7b6a";

fn machine() -> GatewayMachine {
    GatewayMachine::new(SecretString::from(TOKEN), ClientProperties::default()).with_seed(7)
}

fn fixture(name: &str) -> Envelope {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/gateway")
        .join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path:?}: {e}"))
}

fn hello() -> Envelope {
    fixture("hello.json")
}

fn ready(seq: u64) -> Envelope {
    let mut frame = fixture("ready.json");
    frame.s = Some(seq);
    frame.t = Some("READY".to_owned());
    frame
}

fn dispatch(t: &str, seq: u64, d: Value) -> Envelope {
    Envelope {
        op: Opcode::Dispatch,
        d: Some(d),
        s: Some(seq),
        t: Some(t.to_owned()),
    }
}

/// A machine that opened a socket, got HELLO and READY (seq 1).
fn ready_machine() -> GatewayMachine {
    let mut m = machine();
    m.handle(Input::SocketOpen);
    m.handle(Input::Frame(hello()));
    m.handle(Input::Frame(ready(1)));
    assert_eq!(
        *m.state(),
        GatewayState::Ready {
            session_id: SESSION_ID.to_owned()
        }
    );
    m
}

fn sent(outputs: &[Output]) -> Vec<&Envelope> {
    outputs
        .iter()
        .filter_map(|o| match o {
            Output::Send(frame) => Some(frame),
            _ => None,
        })
        .collect()
}

fn scheduled(outputs: &[Output]) -> Vec<Duration> {
    outputs
        .iter()
        .filter_map(|o| match o {
            Output::ScheduleTick(after) => Some(*after),
            _ => None,
        })
        .collect()
}

/// The single `Reconnect` in `outputs`, as `(resume, after, compression)`.
fn reconnect(outputs: &[Output]) -> (bool, Duration, Compression) {
    let all: Vec<_> = outputs
        .iter()
        .filter_map(|o| match o {
            Output::Reconnect {
                resume,
                after,
                compression,
            } => Some((*resume, *after, *compression)),
            _ => None,
        })
        .collect();
    assert_eq!(
        all.len(),
        1,
        "expected exactly one Reconnect in {outputs:?}"
    );
    all[0]
}

fn has_reconnect(outputs: &[Output]) -> bool {
    outputs
        .iter()
        .any(|o| matches!(o, Output::Reconnect { .. }))
}

#[test]
fn hello_schedules_identify_and_first_heartbeat_in_window() {
    let mut m = machine();
    assert_eq!(*m.state(), GatewayState::Disconnected);
    let out = m.handle(Input::SocketOpen);
    // Besides the state change, a deadline for HELLO.
    assert_eq!(
        out,
        vec![
            Output::StateChanged(GatewayState::Connecting),
            Output::ScheduleTick(Duration::from_secs(20)),
        ]
    );

    let out = m.handle(Input::Frame(hello()));
    let frames = sent(&out);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].op, Opcode::Identify);
    let d = frames[0].d.as_ref().expect("identify payload");
    assert_eq!(d["token"], TOKEN);
    assert_eq!(d["flags"], IDENTIFY_FLAGS);
    assert_eq!(d["properties"]["browser"], "Flaxative");
    assert!(out.contains(&Output::StateChanged(GatewayState::Identifying)));

    // 41250 * 0.8 = 33000, plus a jitter of 0..=min(1500, 41250 * 0.05 = 2062).
    let ticks = scheduled(&out);
    assert_eq!(ticks.len(), 1);
    assert!(
        (Duration::from_millis(33_000)..=Duration::from_millis(34_500)).contains(&ticks[0]),
        "first heartbeat at {:?}",
        ticks[0]
    );
}

#[test]
fn no_hello_within_20s_reconnects() {
    let mut m = machine();
    m.handle(Input::SocketOpen);
    // The only tick asked for while connecting is the HELLO deadline.
    let out = m.handle(Input::Tick(Instant::now()));
    let (resume, _, _) = reconnect(&out);
    assert!(!resume);
    assert_eq!(*m.state(), GatewayState::Reconnecting);
}

#[test]
fn first_heartbeat_jitter_stays_in_window_for_every_seed() {
    for seed in 0..500 {
        let mut m = machine().with_seed(seed);
        m.handle(Input::SocketOpen);
        let ticks = scheduled(&m.handle(Input::Frame(hello())));
        assert!(
            (Duration::from_millis(33_000)..=Duration::from_millis(34_500)).contains(&ticks[0]),
            "seed {seed}: {:?}",
            ticks[0]
        );
    }
}

#[test]
fn heartbeat_carries_last_seq() {
    let mut m = machine();
    m.handle(Input::SocketOpen);
    m.handle(Input::Frame(hello()));

    // Before any dispatch the heartbeat carries null.
    let t0 = Instant::now();
    let out = m.handle(Input::Tick(t0));
    assert_eq!(sent(&out), vec![&Envelope::heartbeat(None)]);
    m.handle(Input::Frame(Envelope::new(Opcode::HeartbeatAck, None)));

    m.handle(Input::Frame(ready(1)));
    m.handle(Input::Frame(dispatch(
        "WEBHOOKS_UPDATE",
        42,
        json!({"id": "1"}),
    )));

    // The next heartbeat is one full interval after the first.
    let out = m.handle(Input::Tick(t0 + Duration::from_millis(41_249)));
    assert!(sent(&out).is_empty(), "not due yet: {out:?}");
    let out = m.handle(Input::Tick(t0 + Duration::from_millis(41_250)));
    assert_eq!(sent(&out), vec![&Envelope::heartbeat(Some(42))]);
}

#[test]
fn heartbeats_repeat_every_interval_while_acked() {
    let mut m = ready_machine();
    let t0 = Instant::now();
    let mut now = t0;
    for _ in 0..5 {
        let out = m.handle(Input::Tick(now));
        assert_eq!(sent(&out).len(), 1, "{out:?}");
        assert!(!has_reconnect(&out));
        // The machine always says when it next needs the clock.
        assert_eq!(scheduled(&out).len(), 1);
        m.handle(Input::Frame(Envelope::new(Opcode::HeartbeatAck, None)));
        now += Duration::from_millis(41_250);
    }
}

#[test]
fn missing_ack_15s_reconnects_with_resume() {
    let mut m = ready_machine();
    let t0 = Instant::now();
    let out = m.handle(Input::Tick(t0));
    assert_eq!(sent(&out), vec![&Envelope::heartbeat(Some(1))]);
    // The machine asks to be woken for the ACK deadline, which comes before the next heartbeat.
    assert_eq!(scheduled(&out), vec![Duration::from_secs(15)]);

    let out = m.handle(Input::Tick(t0 + Duration::from_millis(14_999)));
    assert!(!has_reconnect(&out), "{out:?}");

    let out = m.handle(Input::Tick(t0 + Duration::from_secs(15)));
    let (resume, _, compression) = reconnect(&out);
    assert!(resume);
    assert_eq!(compression, Compression::ZstdStream);
    assert_eq!(*m.state(), GatewayState::Reconnecting);

    // The new socket resumes the session with the last sequence number.
    m.handle(Input::SocketOpen);
    let out = m.handle(Input::Frame(hello()));
    let frames = sent(&out);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].op, Opcode::Resume);
    assert_eq!(
        frames[0].d,
        Some(json!({"token": TOKEN, "session_id": SESSION_ID, "seq": 1}))
    );
    assert_eq!(*m.state(), GatewayState::Resuming);
}

#[test]
fn an_ack_in_time_does_not_reconnect() {
    let mut m = ready_machine();
    let t0 = Instant::now();
    m.handle(Input::Tick(t0));
    m.handle(Input::Frame(Envelope::new(Opcode::HeartbeatAck, None)));
    let out = m.handle(Input::Tick(t0 + Duration::from_secs(15)));
    assert!(!has_reconnect(&out));
    // Woken with nothing due: it re-arms for the next heartbeat.
    assert_eq!(
        scheduled(&out),
        vec![Duration::from_millis(41_250 - 15_000)]
    );
}

#[test]
fn server_heartbeat_request_is_answered_immediately() {
    let mut m = ready_machine();
    let out = m.handle(Input::Frame(Envelope::new(Opcode::Heartbeat, None)));
    assert_eq!(sent(&out), vec![&Envelope::heartbeat(Some(1))]);
}

#[test]
fn op_7_reconnects_with_resume() {
    let mut m = ready_machine();
    let out = m.handle(Input::Frame(Envelope::new(Opcode::Reconnect, None)));
    let (resume, after, _) = reconnect(&out);
    assert!(resume);
    assert!(after <= Duration::from_secs(2), "{after:?}");
    assert_eq!(*m.state(), GatewayState::Reconnecting);
}

#[test]
fn close_4004_is_auth_failed() {
    let mut m = ready_machine();
    let out = m.handle(Input::SocketClosed(Some(4004)));
    assert!(out.contains(&Output::AuthFailed));
    assert!(out.contains(&Output::StateChanged(GatewayState::AuthFailed)));
    assert!(!has_reconnect(&out));
    assert_eq!(*m.state(), GatewayState::AuthFailed);

    // Terminal: nothing the driver feeds afterwards produces a reconnect or a frame.
    for input in [
        Input::SocketClosed(Some(1006)),
        Input::SocketClosed(None),
        Input::DecodeFailed,
        Input::SocketOpen,
        Input::Frame(hello()),
        Input::Frame(Envelope::new(Opcode::Reconnect, None)),
        Input::Tick(Instant::now() + Duration::from_secs(3600)),
    ] {
        assert_eq!(m.handle(input), vec![]);
    }
    assert_eq!(*m.state(), GatewayState::AuthFailed);
}

#[test]
fn invalid_session_false_clears_session() {
    let mut m = ready_machine();
    let out = m.handle(Input::Frame(fixture("invalid_session.json")));
    let (resume, _, _) = reconnect(&out);
    assert!(!resume);

    // The next socket identifies afresh.
    m.handle(Input::SocketOpen);
    let out = m.handle(Input::Frame(hello()));
    assert_eq!(sent(&out)[0].op, Opcode::Identify);
    assert_eq!(*m.state(), GatewayState::Identifying);
}

#[test]
fn invalid_session_true_resumes_after_2500_to_3500_ms() {
    for seed in 0..200 {
        let mut m = ready_machine().with_seed(seed);
        let out = m.handle(Input::Frame(Envelope::new(
            Opcode::InvalidSession,
            Some(json!(true)),
        )));
        let (resume, after, _) = reconnect(&out);
        assert!(resume);
        assert!(
            (Duration::from_millis(2500)..=Duration::from_millis(3500)).contains(&after),
            "seed {seed}: {after:?}"
        );
        m.handle(Input::SocketOpen);
        let out = m.handle(Input::Frame(hello()));
        assert_eq!(sent(&out)[0].op, Opcode::Resume);
    }
}

#[test]
fn close_4007_and_4009_identify_afresh() {
    for code in [4007, 4009] {
        let mut m = ready_machine();
        let out = m.handle(Input::SocketClosed(Some(code)));
        let (resume, _, _) = reconnect(&out);
        assert!(!resume, "close {code}");
        m.handle(Input::SocketOpen);
        let out = m.handle(Input::Frame(hello()));
        assert_eq!(sent(&out)[0].op, Opcode::Identify, "close {code}");
    }
}

#[test]
fn other_closes_resume() {
    for code in [Some(1000), Some(1006), Some(4000), Some(4008), None] {
        let mut m = ready_machine();
        let out = m.handle(Input::SocketClosed(code));
        let (resume, after, _) = reconnect(&out);
        assert!(resume, "close {code:?}");
        // First attempt: 1 s, jittered down to no less than half.
        assert!(
            (Duration::from_millis(500)..=Duration::from_secs(1)).contains(&after),
            "close {code:?}: {after:?}"
        );
    }
}

#[test]
fn decode_failure_reconnects_without_compression() {
    let mut m = ready_machine();
    assert_eq!(m.compression(), Compression::ZstdStream);
    let out = m.handle(Input::DecodeFailed);
    let (resume, _, compression) = reconnect(&out);
    assert!(resume);
    assert_eq!(compression, Compression::None);
    assert_eq!(m.compression(), Compression::None);

    // Compression stays off for every later reconnect: no flip-flopping back into the failure.
    m.handle(Input::SocketOpen);
    m.handle(Input::Frame(hello()));
    let out = m.handle(Input::SocketClosed(Some(1006)));
    assert_eq!(reconnect(&out).2, Compression::None);
}

#[test]
fn repeated_decode_failures_back_off_instead_of_looping() {
    let mut m = ready_machine();
    let mut delays = Vec::new();
    for _ in 0..8 {
        let out = m.handle(Input::DecodeFailed);
        let (_, after, compression) = reconnect(&out);
        assert_eq!(compression, Compression::None);
        delays.push(after);
        m.handle(Input::SocketOpen);
        m.handle(Input::Frame(hello()));
    }
    // Each retry waits at least half of 1 s * 2^n: the eighth is 30 s or more.
    assert!(delays[7] >= Duration::from_secs(30), "{delays:?}");
    assert!(delays.iter().all(|d| *d >= Duration::from_millis(500)));
}

#[test]
fn reconnect_backoff_caps_at_60s() {
    let mut m = ready_machine();
    let mut previous_floor = Duration::ZERO;
    for attempt in 0..40u32 {
        // The connection attempt fails over and over: no HELLO, no READY.
        let out = m.handle(Input::SocketClosed(None));
        let (_, after, _) = reconnect(&out);
        let base = Duration::from_secs(1u64 << attempt.min(6)).min(Duration::from_secs(60));
        assert!(
            after <= base && after >= base / 2,
            "attempt {attempt}: {after:?} outside {:?}..={base:?}",
            base / 2
        );
        assert!(after <= Duration::from_secs(60));
        assert!(base / 2 >= previous_floor);
        previous_floor = base / 2;
        m.handle(Input::SocketOpen);
    }

    // A session that works again resets the backoff.
    m.handle(Input::Frame(hello()));
    m.handle(Input::Frame(dispatch("RESUMED", 2, json!({}))));
    let out = m.handle(Input::SocketClosed(None));
    assert!(reconnect(&out).1 <= Duration::from_secs(1));
}

#[test]
fn resumed_dispatch_returns_to_ready() {
    let mut m = ready_machine();
    m.handle(Input::SocketClosed(Some(1006)));
    m.handle(Input::SocketOpen);
    m.handle(Input::Frame(hello()));
    assert_eq!(*m.state(), GatewayState::Resuming);

    // Dispatches replayed before RESUMED are delivered and advance the sequence.
    let out = m.handle(Input::Frame(dispatch(
        "WEBHOOKS_UPDATE",
        2,
        json!({"id": "1"}),
    )));
    assert!(matches!(
        out.as_slice(),
        [Output::Dispatch {
            seq: 2,
            event: GatewayEvent::Unknown { .. }
        }]
    ));
    assert_eq!(*m.state(), GatewayState::Resuming);

    let out = m.handle(Input::Frame(dispatch("RESUMED", 3, json!({}))));
    let ready = GatewayState::Ready {
        session_id: SESSION_ID.to_owned(),
    };
    assert!(out.contains(&Output::StateChanged(ready.clone())));
    assert!(out.contains(&Output::Dispatch {
        seq: 3,
        event: GatewayEvent::Resumed
    }));
    assert_eq!(*m.state(), ready);
}

/// A machine that sent RESUME on a new socket and was given the clock (`t0`), as it asked.
fn resuming_machine(t0: Instant) -> GatewayMachine {
    let mut m = ready_machine();
    m.handle(Input::SocketClosed(Some(1006)));
    m.handle(Input::SocketOpen);
    let out = m.handle(Input::Frame(hello()));
    assert_eq!(scheduled(&out), vec![Duration::ZERO]);
    let out = m.handle(Input::Tick(t0));
    assert!(sent(&out).is_empty(), "only reads the clock: {out:?}");
    assert_eq!(scheduled(&out), vec![Duration::from_secs(20)]);
    m
}

#[test]
fn an_unanswered_resume_identifies_afresh_after_20s() {
    let t0 = Instant::now();
    let mut m = resuming_machine(t0);
    // Neither an early tick nor an acknowledged heartbeat moves the deadline.
    m.handle(Input::Frame(Envelope::new(Opcode::HeartbeatAck, None)));
    let out = m.handle(Input::Tick(t0 + Duration::from_millis(19_999)));
    assert!(!has_reconnect(&out), "{out:?}");
    assert_eq!(scheduled(&out), vec![Duration::from_millis(1)]);

    let out = m.handle(Input::Tick(t0 + Duration::from_secs(20)));
    let (resume, after, _) = reconnect(&out);
    assert!(!resume);
    // The second attempt since the session last worked: the backoff goes on.
    assert!(
        (Duration::from_secs(1)..=Duration::from_secs(2)).contains(&after),
        "{after:?}"
    );
    m.handle(Input::SocketOpen);
    let out = m.handle(Input::Frame(hello()));
    assert_eq!(sent(&out)[0].op, Opcode::Identify);
}

#[test]
fn a_replay_keeps_the_resume_alive_while_it_advances() {
    let t0 = Instant::now();
    let mut m = resuming_machine(t0);
    m.handle(Input::Frame(dispatch(
        "WEBHOOKS_UPDATE",
        2,
        json!({"id": "1"}),
    )));
    let restarted = t0 + Duration::from_secs(20);
    let out = m.handle(Input::Tick(restarted));
    assert!(!has_reconnect(&out), "{out:?}");

    // A replay that stops half way is given up like one that never started.
    let out = m.handle(Input::Tick(restarted + Duration::from_secs(20)));
    assert!(!reconnect(&out).0);
}

#[test]
fn a_resumed_session_has_no_deadline_and_keeps_its_first_heartbeat() {
    let t0 = Instant::now();
    let mut m = resuming_machine(t0);
    m.handle(Input::Frame(dispatch("RESUMED", 2, json!({}))));

    // The tick asked for the deadline finds nothing due.
    let woken = t0 + Duration::from_secs(20);
    let out = m.handle(Input::Tick(woken));
    assert!(!has_reconnect(&out) && sent(&out).is_empty(), "{out:?}");
    let first = woken + scheduled(&out)[0];
    assert!(
        (Duration::from_millis(33_000)..=Duration::from_millis(34_500)).contains(&(first - t0)),
        "first heartbeat at {:?}",
        first - t0
    );
    let out = m.handle(Input::Tick(first));
    assert_eq!(sent(&out), vec![&Envelope::heartbeat(Some(2))]);
}

#[test]
fn a_missing_ack_while_resuming_keeps_the_session() {
    let mut hello = hello();
    hello.d = Some(json!({"heartbeat_interval": 1_000}));
    let mut m = ready_machine();
    m.handle(Input::SocketClosed(Some(1006)));
    m.handle(Input::SocketOpen);
    m.handle(Input::Frame(hello));
    let t0 = Instant::now();
    m.handle(Input::Tick(t0));
    let out = m.handle(Input::Tick(t0 + Duration::from_secs(1)));
    assert_eq!(sent(&out), vec![&Envelope::heartbeat(Some(1))]);
    let out = m.handle(Input::Tick(t0 + Duration::from_secs(16)));
    assert!(
        reconnect(&out).0,
        "a dead socket says nothing of the session"
    );
}

#[test]
fn ready_dispatch_is_delivered_with_its_seq() {
    let mut m = machine();
    m.handle(Input::SocketOpen);
    m.handle(Input::Frame(hello()));
    let out = m.handle(Input::Frame(ready(1)));
    assert_eq!(
        out[0],
        Output::StateChanged(GatewayState::Ready {
            session_id: SESSION_ID.to_owned()
        })
    );
    assert!(matches!(
        &out[1],
        Output::Dispatch {
            seq: 1,
            event: GatewayEvent::Ready(_)
        }
    ));
}

#[test]
fn malformed_known_dispatch_is_skipped_but_still_counted() {
    let mut m = ready_machine();
    let out = m.handle(Input::Frame(dispatch(
        "MESSAGE_CREATE",
        9,
        json!({"not": "a message"}),
    )));
    assert_eq!(out, vec![]);
    assert_eq!(
        *m.state(),
        GatewayState::Ready {
            session_id: SESSION_ID.to_owned()
        }
    );
    // The sequence number still advanced, so a resume does not replay the bad frame forever.
    let out = m.handle(Input::Tick(Instant::now()));
    assert_eq!(sent(&out), vec![&Envelope::heartbeat(Some(9))]);
}

#[test]
fn frames_after_a_reconnect_decision_are_ignored() {
    let mut m = ready_machine();
    m.handle(Input::Frame(Envelope::new(Opcode::Reconnect, None)));
    // The driver is closing the socket; whatever was still in flight must not be acted on.
    assert_eq!(m.handle(Input::Frame(hello())), vec![]);
    assert_eq!(
        m.handle(Input::Frame(dispatch("RESUMED", 5, json!({})))),
        vec![]
    );
    assert_eq!(m.handle(Input::Tick(Instant::now())), vec![]);
    assert_eq!(*m.state(), GatewayState::Reconnecting);
}

#[test]
fn debug_output_never_contains_the_token() {
    let m = ready_machine();
    let debug = format!("{m:?}");
    assert!(!debug.contains(TOKEN), "{debug}");
}

fn arb_json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        any::<u64>().prop_map(Value::from),
        "[a-zA-Z_]{0,12}".prop_map(Value::from),
    ];
    leaf.prop_recursive(3, 24, 6, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..6).prop_map(Value::from),
            prop::collection::hash_map("[a-z_]{1,10}", inner, 0..6)
                .prop_map(|m| Value::Object(m.into_iter().collect())),
        ]
    })
}

fn arb_envelope() -> impl Strategy<Value = Envelope> {
    let t = prop_oneof![
        Just(None),
        Just(Some("READY".to_owned())),
        Just(Some("RESUMED".to_owned())),
        Just(Some("MESSAGE_CREATE".to_owned())),
        Just(Some("GUILD_CREATE".to_owned())),
        "[A-Z_]{0,16}".prop_map(Some),
    ];
    let d = prop_oneof![
        Just(None),
        Just(Some(json!({"heartbeat_interval": 41250}))),
        Just(Some(json!({"heartbeat_interval": 0}))),
        Just(Some(json!({"heartbeat_interval": u64::MAX}))),
        Just(Some(json!({"session_id": "s"}))),
        arb_json().prop_map(Some),
    ];
    (any::<u8>(), d, proptest::option::of(any::<u64>()), t).prop_map(|(op, d, s, t)| Envelope {
        op: Opcode::from(op % 32),
        d,
        s,
        t,
    })
}

fn arb_input() -> impl Strategy<Value = Input> {
    let base = Instant::now();
    prop_oneof![
        1 => Just(Input::SocketOpen),
        6 => arb_envelope().prop_map(Input::Frame),
        1 => proptest::option::of(any::<u16>()).prop_map(Input::SocketClosed),
        1 => Just(Input::DecodeFailed),
        2 => (0u64..200_000).prop_map(move |ms| Input::Tick(base + Duration::from_millis(ms))),
    ]
}

proptest! {
    #[test]
    fn random_frames_never_panic(
        seed in any::<u64>(),
        inputs in prop::collection::vec(arb_input(), 0..80),
    ) {
        let mut m = machine().with_seed(seed);
        let mut auth_failed = false;
        for input in inputs {
            let out = m.handle(input);
            for o in &out {
                match o {
                    Output::Reconnect { after, .. } => {
                        prop_assert!(!auth_failed, "Reconnect after AuthFailed");
                        prop_assert!(*after <= Duration::from_secs(60));
                    }
                    Output::ScheduleTick(after) => {
                        prop_assert!(*after <= Duration::from_secs(3600));
                    }
                    _ => {}
                }
            }
            if auth_failed {
                prop_assert!(out.is_empty());
            }
            auth_failed |= *m.state() == GatewayState::AuthFailed;
        }
    }
}

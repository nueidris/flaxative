//! `Connection` against an in-process WebSocket server that plays the gateway: the handshake,
//! ordered delivery, reconnect + RESUME, zstd streaming in both directions, and the fallback
//! to an uncompressed transport. Nothing here leaves the loopback interface.

use std::path::PathBuf;
use std::time::Duration;

use fluxer_gateway::compression::{StreamDecoder, StreamEncoder};
use fluxer_gateway::{Compression, Connection, ConnectionEvent, GatewayMachine, GatewayState};
use fluxer_proto::gateway::{
    ClientProperties, GatewayError, GatewayErrorCode, IDENTIFY_FLAGS, PresenceUpdate,
};
use fluxer_proto::{Envelope, GatewayEvent, Opcode, UserStatus};
use futures_util::{SinkExt, StreamExt};
use secrecy::SecretString;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use url::Url;

const TOKEN: &str = "flx_test_token_not_a_real_one";
const SESSION_ID: &str = "c0ffee5e55104d1e8a2b1f0e9d8c7b6a";
const ZSTD_QUERY: &str = "v=1&encoding=json&compress=zstd-stream&stream=1";
const PLAIN_QUERY: &str = "v=1&encoding=json&compress=none";
/// Generous: the slowest step is a 0.5–1 s reconnect backoff.
const STEP: Duration = Duration::from_secs(10);

fn machine() -> GatewayMachine {
    GatewayMachine::new(SecretString::from(TOKEN), ClientProperties::default()).with_seed(7)
}

fn fixture(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/gateway")
        .join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path:?}: {e}"))
}

fn dispatch(fixture_name: &str, t: &str, seq: u64) -> Value {
    let mut frame = fixture(fixture_name);
    frame["t"] = json!(t);
    frame["s"] = json!(seq);
    frame
}

/// The listening side of the fake gateway.
struct Server {
    listener: TcpListener,
    url: Url,
}

impl Server {
    async fn bind() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!("ws://{}/", listener.local_addr().unwrap())).unwrap();
        Self { listener, url }
    }

    /// Accepts the client's next socket and speaks whatever compression its query asked for.
    #[expect(
        clippy::result_large_err,
        reason = "the handshake callback's error type is fixed by tungstenite"
    )]
    async fn accept(&self) -> Peer {
        let (stream, _) = tokio::time::timeout(STEP, self.listener.accept())
            .await
            .expect("the client did not connect")
            .unwrap();
        let mut query = String::new();
        let socket =
            tokio_tungstenite::accept_hdr_async(stream, |request: &Request, response: Response| {
                query = request.uri().query().unwrap_or_default().to_owned();
                Ok(response)
            })
            .await
            .unwrap();
        let codec = query
            .contains("compress=zstd-stream")
            .then(|| (StreamEncoder::new().unwrap(), StreamDecoder::new().unwrap()));
        Peer {
            socket,
            query,
            codec,
        }
    }
}

/// One accepted socket, seen from the server.
struct Peer {
    socket: WebSocketStream<TcpStream>,
    query: String,
    codec: Option<(StreamEncoder, StreamDecoder)>,
}

impl Peer {
    async fn send(&mut self, frame: &Value) {
        let json = frame.to_string();
        let message = match &mut self.codec {
            Some((encoder, _)) => Message::binary(encoder.compress(json.as_bytes()).unwrap()),
            None => Message::text(json),
        };
        self.socket.send(message).await.unwrap();
    }

    /// The client's next frame and whether it travelled as a binary message.
    async fn recv_raw(&mut self) -> (Envelope, bool) {
        loop {
            let message = tokio::time::timeout(STEP, self.socket.next())
                .await
                .expect("the client sent nothing")
                .expect("the client closed the socket")
                .unwrap();
            match message {
                Message::Binary(bytes) => {
                    let (_, decoder) = self.codec.as_mut().expect("binary frame without zstd");
                    let plain = decoder.decompress(&bytes).unwrap();
                    return (serde_json::from_slice(&plain).unwrap(), true);
                }
                Message::Text(text) => {
                    return (serde_json::from_str(text.as_str()).unwrap(), false);
                }
                Message::Ping(_) | Message::Pong(_) => {}
                other => panic!("unexpected message from the client: {other:?}"),
            }
        }
    }

    async fn recv(&mut self) -> Envelope {
        self.recv_raw().await.0
    }

    async fn close(mut self, code: u16) {
        let frame = CloseFrame {
            code: CloseCode::from(code),
            reason: "".into(),
        };
        let _ = self.socket.close(Some(frame)).await;
        // Drain until the client has answered the close, so the TCP stream ends cleanly.
        while let Ok(Some(Ok(_))) = tokio::time::timeout(STEP, self.socket.next()).await {}
    }

    /// HELLO, then READY once the client has identified.
    async fn handshake(&mut self) -> Envelope {
        self.send(&fixture("hello.json")).await;
        let identify = self.recv().await;
        self.send(&dispatch("ready.json", "READY", 1)).await;
        identify
    }
}

async fn next(connection: &mut Connection) -> ConnectionEvent {
    tokio::time::timeout(STEP, connection.next())
        .await
        .expect("no event from the connection")
        .expect("the connection ended")
}

/// Skips events until the given state is reported.
async fn until_state(connection: &mut Connection, wanted: &GatewayState) {
    loop {
        if let ConnectionEvent::State(state) = next(connection).await
            && state == *wanted
        {
            return;
        }
    }
}

fn ready_state() -> GatewayState {
    GatewayState::Ready {
        session_id: SESSION_ID.to_owned(),
    }
}

#[tokio::test]
async fn identify_sent_after_hello_with_compression() {
    let server = Server::bind().await;
    let (connection, mut peer) = tokio::join!(
        Connection::connect(server.url.clone(), machine()),
        server.accept()
    );
    let mut connection = connection.unwrap();
    assert_eq!(peer.query, ZSTD_QUERY);

    peer.send(&fixture("hello.json")).await;
    let (identify, binary) = peer.recv_raw().await;
    assert!(binary, "a compressed connection sends binary messages");
    assert_eq!(identify.op, Opcode::Identify);
    let d = identify.d.unwrap();
    assert_eq!(d["token"], TOKEN);
    assert_eq!(d["flags"], IDENTIFY_FLAGS);
    assert_eq!(d["properties"]["browser"], "Flaxative");
    assert_eq!(d["properties"]["device"], "desktop");

    assert_eq!(
        next(&mut connection).await,
        ConnectionEvent::State(GatewayState::Connecting)
    );
    assert_eq!(
        next(&mut connection).await,
        ConnectionEvent::State(GatewayState::Identifying)
    );
    assert_eq!(*connection.state(), GatewayState::Identifying);
}

#[tokio::test]
async fn dispatch_events_are_yielded_in_order() {
    let server = Server::bind().await;
    let (connection, mut peer) = tokio::join!(
        Connection::connect(server.url.clone(), machine()),
        server.accept()
    );
    let mut connection = connection.unwrap();
    peer.handshake().await;
    peer.send(&dispatch("message_create.json", "MESSAGE_CREATE", 2))
        .await;
    peer.send(&dispatch("unknown_event.json", "WEBHOOKS_UPDATE", 3))
        .await;
    // A known dispatch with a broken payload is skipped, not fatal.
    peer.send(&json!({"op": 0, "t": "MESSAGE_CREATE", "s": 4, "d": {"nope": true}}))
        .await;
    peer.send(&dispatch("typing_start.json", "TYPING_START", 5))
        .await;

    let mut events = Vec::new();
    while events.len() < 7 {
        events.push(next(&mut connection).await);
    }
    assert_eq!(events[0], ConnectionEvent::State(GatewayState::Connecting));
    assert_eq!(events[1], ConnectionEvent::State(GatewayState::Identifying));
    assert_eq!(events[2], ConnectionEvent::State(ready_state()));
    assert!(matches!(
        &events[3],
        ConnectionEvent::Dispatch(1, GatewayEvent::Ready(ready)) if ready.session_id == SESSION_ID
    ));
    assert!(matches!(
        &events[4],
        ConnectionEvent::Dispatch(2, GatewayEvent::MessageCreate(_))
    ));
    assert!(matches!(
        &events[5],
        ConnectionEvent::Dispatch(3, GatewayEvent::Unknown { name, .. }) if name == "WEBHOOKS_UPDATE"
    ));
    assert!(matches!(
        &events[6],
        ConnectionEvent::Dispatch(5, GatewayEvent::TypingStart { .. })
    ));
}

#[tokio::test]
async fn server_close_triggers_reconnect_with_resume_payload() {
    let server = Server::bind().await;
    let (connection, mut peer) = tokio::join!(
        Connection::connect(server.url.clone(), machine()),
        server.accept()
    );
    let mut connection = connection.unwrap();
    peer.handshake().await;
    peer.send(&dispatch("message_create.json", "MESSAGE_CREATE", 2))
        .await;
    until_state(&mut connection, &ready_state()).await;
    assert!(matches!(
        next(&mut connection).await,
        ConnectionEvent::Dispatch(1, _)
    ));
    assert!(matches!(
        next(&mut connection).await,
        ConnectionEvent::Dispatch(2, _)
    ));

    peer.close(4000).await;
    assert_eq!(
        next(&mut connection).await,
        ConnectionEvent::State(GatewayState::Reconnecting)
    );

    // The client comes back by itself and resumes where it was.
    let mut peer = server.accept().await;
    assert_eq!(peer.query, ZSTD_QUERY);
    peer.send(&fixture("hello.json")).await;
    let resume = peer.recv().await;
    assert_eq!(resume.op, Opcode::Resume);
    assert_eq!(
        resume.d,
        Some(json!({"token": TOKEN, "session_id": SESSION_ID, "seq": 2}))
    );

    // Missed dispatches are replayed, then RESUMED brings the session back.
    peer.send(&dispatch("typing_start.json", "TYPING_START", 3))
        .await;
    peer.send(&json!({"op": 0, "t": "RESUMED", "s": 4, "d": {}}))
        .await;
    assert_eq!(
        next(&mut connection).await,
        ConnectionEvent::State(GatewayState::Connecting)
    );
    assert_eq!(
        next(&mut connection).await,
        ConnectionEvent::State(GatewayState::Resuming)
    );
    assert!(matches!(
        next(&mut connection).await,
        ConnectionEvent::Dispatch(3, GatewayEvent::TypingStart { .. })
    ));
    assert_eq!(
        next(&mut connection).await,
        ConnectionEvent::State(ready_state())
    );
    assert_eq!(
        next(&mut connection).await,
        ConnectionEvent::Dispatch(4, GatewayEvent::Resumed)
    );
}

/// Waits out the real 20 s: the driver reads the system clock.
#[tokio::test]
async fn an_unanswered_resume_ends_in_a_new_session() {
    let server = Server::bind().await;
    let (connection, mut peer) = tokio::join!(
        Connection::connect(server.url.clone(), machine()),
        server.accept()
    );
    let mut connection = connection.unwrap();
    peer.handshake().await;
    until_state(&mut connection, &ready_state()).await;
    peer.close(4000).await;

    let mut silent = server.accept().await;
    silent.send(&fixture("hello.json")).await;
    assert_eq!(silent.recv().await.op, Opcode::Resume);
    until_state(&mut connection, &GatewayState::Resuming).await;
    let gave_up = tokio::time::timeout(Duration::from_secs(30), connection.next())
        .await
        .expect("the RESUME deadline");
    assert_eq!(
        gave_up,
        Some(ConnectionEvent::State(GatewayState::Reconnecting))
    );

    let mut peer = server.accept().await;
    assert_eq!(peer.handshake().await.op, Opcode::Identify);
    until_state(&mut connection, &ready_state()).await;
}

#[tokio::test]
async fn zstd_roundtrip_both_directions() {
    let server = Server::bind().await;
    let (connection, mut peer) = tokio::join!(
        Connection::connect(server.url.clone(), machine()),
        server.accept()
    );
    let mut connection = connection.unwrap();
    peer.handshake().await;
    until_state(&mut connection, &ready_state()).await;

    // Server to client: many messages on one stream, one of them far larger than the codec's
    // internal buffer.
    let big = "né ".repeat(150_000);
    peer.send(&json!({"op": 0, "t": "WEBHOOKS_UPDATE", "s": 2, "d": {"name": big}}))
        .await;
    for seq in 3..40u64 {
        peer.send(&dispatch("message_create.json", "MESSAGE_CREATE", seq))
            .await;
    }
    assert!(matches!(
        next(&mut connection).await,
        ConnectionEvent::Dispatch(1, GatewayEvent::Ready(_))
    ));
    match next(&mut connection).await {
        ConnectionEvent::Dispatch(2, GatewayEvent::Unknown { payload, .. }) => {
            assert_eq!(payload["name"], big.as_str());
        }
        other => panic!("unexpected {other:?}"),
    }
    for seq in 3..40u64 {
        assert!(matches!(
            next(&mut connection).await,
            ConnectionEvent::Dispatch(s, GatewayEvent::MessageCreate(_)) if s == seq
        ));
    }

    // Client to server: application frames continue the stream the IDENTIFY started.
    let sent: Vec<Envelope> = (0..20)
        .map(|i| {
            Envelope::new(
                Opcode::LazyRequest,
                Some(
                    json!({"guild_id": "1554243000000000001", "n": i, "pad": "x".repeat(i * 5000)}),
                ),
            )
        })
        .collect();
    for frame in &sent {
        connection.send(frame.clone());
    }
    for frame in &sent {
        let (received, binary) = peer.recv_raw().await;
        assert!(binary);
        assert_eq!(received, *frame);
    }
}

#[tokio::test]
async fn undecodable_stream_reconnects_without_compression() {
    let server = Server::bind().await;
    let (connection, mut peer) = tokio::join!(
        Connection::connect(server.url.clone(), machine()),
        server.accept()
    );
    let mut connection = connection.unwrap();
    peer.handshake().await;
    until_state(&mut connection, &ready_state()).await;

    // Mid-session the compressed stream turns into garbage.
    peer.socket
        .send(Message::binary(b"\xde\xad\xbe\xef not zstd".to_vec()))
        .await
        .unwrap();
    until_state(&mut connection, &GatewayState::Reconnecting).await;

    // The next socket asks for no compression and speaks plain text, and the session resumes.
    let mut peer = server.accept().await;
    assert_eq!(peer.query, PLAIN_QUERY);
    peer.send(&fixture("hello.json")).await;
    let (resume, binary) = peer.recv_raw().await;
    assert!(!binary, "an uncompressed connection sends text messages");
    assert_eq!(resume.op, Opcode::Resume);
    peer.send(&json!({"op": 0, "t": "RESUMED", "s": 2, "d": {}}))
        .await;
    until_state(&mut connection, &ready_state()).await;

    // It stays uncompressed on later reconnects instead of walking back into the failure.
    peer.close(4000).await;
    let peer = server.accept().await;
    assert_eq!(peer.query, PLAIN_QUERY);
}

#[tokio::test]
async fn close_4004_ends_the_connection_with_auth_failed() {
    let server = Server::bind().await;
    let (connection, mut peer) = tokio::join!(
        Connection::connect(server.url.clone(), machine()),
        server.accept()
    );
    let mut connection = connection.unwrap();
    peer.send(&fixture("hello.json")).await;
    peer.recv().await;
    peer.close(4004).await;

    until_state(&mut connection, &GatewayState::AuthFailed).await;
    assert_eq!(
        tokio::time::timeout(STEP, connection.next()).await.unwrap(),
        None
    );
    assert_eq!(*connection.state(), GatewayState::AuthFailed);
    // No reconnect follows.
    assert!(
        tokio::time::timeout(Duration::from_millis(1500), server.listener.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn frames_sent_before_ready_are_dropped() {
    let server = Server::bind().await;
    let (connection, mut peer) = tokio::join!(
        Connection::connect(server.url.clone(), machine()),
        server.accept()
    );
    let mut connection = connection.unwrap();
    connection.send(Envelope::new(
        Opcode::LazyRequest,
        Some(json!({"early": true})),
    ));
    peer.send(&fixture("hello.json")).await;
    assert_eq!(peer.recv().await.op, Opcode::Identify);
    peer.send(&dispatch("ready.json", "READY", 1)).await;
    until_state(&mut connection, &ready_state()).await;
    connection.send(Envelope::new(
        Opcode::LazyRequest,
        Some(json!({"early": false})),
    ));
    // The first frame after IDENTIFY is the one sent once ready.
    let frame = peer.recv().await;
    assert_eq!(frame.d, Some(json!({"early": false})));
}

#[tokio::test]
async fn close_ends_the_session_with_a_normal_close() {
    let server = Server::bind().await;
    let (connection, mut peer) = tokio::join!(
        Connection::connect(server.url.clone(), machine()),
        server.accept()
    );
    let mut connection = connection.unwrap();
    peer.handshake().await;
    until_state(&mut connection, &ready_state()).await;
    connection.close().await;
    loop {
        match tokio::time::timeout(STEP, peer.socket.next())
            .await
            .unwrap()
        {
            Some(Ok(Message::Close(frame))) => {
                assert_eq!(frame.map(|f| u16::from(f.code)), Some(1000));
                break;
            }
            Some(Ok(_)) => {}
            other => panic!("expected a close frame, got {other:?}"),
        }
    }
}

#[tokio::test]
async fn uncompressed_machine_connects_with_compress_none() {
    let server = Server::bind().await;
    let (connection, mut peer) = tokio::join!(
        Connection::connect(
            server.url.clone(),
            machine().with_compression(Compression::None)
        ),
        server.accept()
    );
    let _connection = connection.unwrap();
    assert_eq!(peer.query, PLAIN_QUERY);
    peer.send(&fixture("hello.json")).await;
    let (identify, binary) = peer.recv_raw().await;
    assert!(!binary);
    assert_eq!(identify.op, Opcode::Identify);
}

#[tokio::test]
async fn first_connection_failure_is_an_error() {
    // Bind and drop to get a port nothing listens on.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("ws://{}/", listener.local_addr().unwrap())).unwrap();
    drop(listener);
    assert!(Connection::connect(url, machine()).await.is_err());
    let unsupported = Url::parse("https://gateway.example.test/").unwrap();
    assert!(Connection::connect(unsupported, machine()).await.is_err());
}

#[tokio::test]
async fn op12_is_yielded_as_an_error_event() {
    let server = Server::bind().await;
    let (connection, mut peer) = tokio::join!(
        Connection::connect(server.url.clone(), machine()),
        server.accept()
    );
    let mut connection = connection.unwrap();
    peer.handshake().await;
    until_state(&mut connection, &ready_state()).await;
    assert!(matches!(
        next(&mut connection).await,
        ConnectionEvent::Dispatch(1, _)
    ));
    peer.send(&fixture("voice_channel_full_error.json")).await;
    assert_eq!(
        next(&mut connection).await,
        ConnectionEvent::Error(GatewayError {
            code: GatewayErrorCode::VoiceChannelFull,
            message: "Voice channel is full".to_owned(),
        })
    );
}

#[tokio::test]
async fn presence_goes_with_identify_and_after_resumed() {
    let server = Server::bind().await;
    let (connection, mut peer) = tokio::join!(
        Connection::connect(server.url.clone(), machine()),
        server.accept()
    );
    let mut connection = connection.unwrap();
    let idle = PresenceUpdate {
        status: UserStatus::Idle,
        afk: true,
        mobile: false,
        custom_status: None,
        activities: None,
    };
    let dnd = PresenceUpdate {
        status: UserStatus::Dnd,
        ..idle.clone()
    };
    // Before READY: remembered, carried by IDENTIFY, never sent as op 3.
    connection.send(Envelope::presence_update(&idle));
    tokio::task::yield_now().await;
    peer.send(&fixture("hello.json")).await;
    let identify = peer.recv().await;
    assert_eq!(identify.op, Opcode::Identify);
    assert_eq!(
        identify.d.as_ref().unwrap()["presence"],
        serde_json::to_value(&idle).unwrap()
    );
    peer.send(&dispatch("ready.json", "READY", 1)).await;
    until_state(&mut connection, &ready_state()).await;

    connection.send(Envelope::presence_update(&dnd));
    let frame = peer.recv().await;
    assert_eq!(frame.op, Opcode::PresenceUpdate);
    peer.close(4000).await;
    until_state(&mut connection, &GatewayState::Reconnecting).await;

    // Resumed: the last presence goes out once, right after RESUMED.
    let mut peer = server.accept().await;
    peer.send(&fixture("hello.json")).await;
    assert_eq!(peer.recv().await.op, Opcode::Resume);
    peer.send(&json!({"op": 0, "t": "RESUMED", "s": 2, "d": {}}))
        .await;
    let frame = peer.recv().await;
    assert_eq!(frame.op, Opcode::PresenceUpdate);
    assert_eq!(frame.d, Some(serde_json::to_value(&dnd).unwrap()));
}

//! The gateway connection lifecycle as a pure state machine.
//!
//! [`GatewayMachine`] owns every protocol rule (handshake, heartbeats, resume, close codes,
//! backoff) and does no I/O and reads no clock: a driver feeds it [`Input`]s and carries out
//! the [`Output`]s it returns. [`Connection`](crate::Connection) is that driver; tests drive
//! the machine directly.
//!
//! # Driver contract
//!
//! - Feed [`Input::SocketOpen`] once a WebSocket is established, every decoded frame as
//!   [`Input::Frame`], and [`Input::SocketClosed`] when the socket ends or a connection
//!   attempt fails.
//! - [`Output::ScheduleTick`] asks for one [`Input::Tick`] after the given delay. There is a
//!   single timer: a newer `ScheduleTick` replaces the pending one. A tick that arrives early,
//!   late or unasked after HELLO is harmless; the machine re-evaluates its deadlines against
//!   the instant it is given. Before HELLO the only tick asked for is the HELLO deadline, so a
//!   tick then means the server stayed silent.
//! - On [`Output::Reconnect`] drop the socket *without* reporting it as closed, cancel the
//!   pending tick, wait `after`, connect with `compression` and feed `SocketOpen` (or
//!   `SocketClosed(None)` if the attempt failed, which backs off further).
//! - Hand every frame the application wants sent to the machine as [`Input::Send`]; it answers
//!   with an [`Output::Send`] when the session is ready and drops the frame otherwise.
//! - After [`Output::AuthFailed`] the machine is finished: it returns nothing for any input.
//!
//! # Presence
//!
//! As the original (`GatewaySocket.ts`, `updatePresence`/`resendPresence`), the machine keeps
//! the `d` of the last op 3 handed to it. While the session is not ready (no socket, or before
//! `READY`/`RESUMED`) an op 3 is not sent and not queued: it only replaces the remembered
//! presence. `IDENTIFY` carries the remembered presence, and after `RESUMED` it is sent once
//! more, since the server may have dropped it with the old socket. That re-send is the new
//! socket's first op 3: the store counts it against the gateway's op 3 budget (#1154,
//! `flaxative_core::presence::OP3_BUDGET`), which the machine does not keep.
//!
//! The presence is remembered as it was sent (its raw `d`), never read back through the
//! lenient model, which drops the write-only `steam_app_id` (game icons spec §5.1). A resumed
//! session is the one whose `READY` decided whether the store adds the id, so `RESUMED` re-sends
//! the frame as it was. `IDENTIFY` goes before the new connection's `READY` says whether it has
//! game icons, so its presence leaves every `steam_app_id` out. An op 3 handed over after
//! `IDENTIFY` went and before `READY` is remembered but reaches no server (the server refuses
//! commands before the session starts). So the store sends exactly one op 3 after every
//! `READY`, the frame it wants then, decided with that `READY`'s capability (#1154): it
//! carries what `IDENTIFY` missed, the app id among it.

use std::hash::{BuildHasher, Hasher};
use std::time::{Duration, Instant};

use fluxer_proto::gateway::{
    ClientProperties, GatewayError, Hello, IDENTIFY_FLAGS, Identify, PresenceUpdate, Resume,
};
use fluxer_proto::{CloseCode, Envelope, GatewayEvent, Opcode};
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;

/// How long an open socket may stay silent before HELLO (`GATEWAY_TIMEOUTS.Hello` in the fork).
const HELLO_TIMEOUT: Duration = Duration::from_secs(20);
/// How long the server may take to acknowledge a heartbeat before the connection counts as dead.
const HEARTBEAT_ACK_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a RESUME may go without RESUMED or a replayed dispatch before its session is given
/// up. Heartbeats do not cover this: the server may acknowledge them and never resume.
const RESUME_TIMEOUT: Duration = Duration::from_secs(20);
/// First heartbeat after this fraction of the interval (`GatewaySocket.ts`, `firstHeartbeatDelay`).
const FIRST_HEARTBEAT_NUMERATOR: u64 = 8;
const FIRST_HEARTBEAT_DENOMINATOR: u64 = 10;
/// Upper bound of the first heartbeat's jitter.
const FIRST_HEARTBEAT_MAX_JITTER_MS: u64 = 1500;
/// Bounds on the interval a server may announce, so a nonsensical HELLO can neither make the
/// client spin nor overflow the clock arithmetic.
const MIN_HEARTBEAT_INTERVAL_MS: u64 = 1_000;
const MAX_HEARTBEAT_INTERVAL_MS: u64 = 600_000;
/// Reconnect backoff: `BACKOFF_BASE_MS * 2^n`, capped.
const BACKOFF_BASE_MS: u64 = 1_000;
const BACKOFF_CAP_MS: u64 = 60_000;
/// `2^6` s already exceeds the cap; larger exponents are never needed.
const BACKOFF_MAX_EXPONENT: u32 = 6;
/// Delay before resuming after `INVALID_SESSION` with `d = true`.
const INVALID_SESSION_RESUME_MIN_MS: u64 = 2_500;
const INVALID_SESSION_RESUME_MAX_MS: u64 = 3_500;

/// Transport compression, the `compress` query parameter of the gateway URL.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Compression {
    /// `compress=zstd-stream&stream=1`: one zstd stream per direction, binary frames.
    ZstdStream,
    /// `compress=none`: plain JSON text frames. The fallback after a decode failure.
    None,
}

/// Where the connection is in its lifecycle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GatewayState {
    /// No socket yet.
    Disconnected,
    /// The socket is open; waiting for HELLO.
    Connecting,
    /// IDENTIFY sent; waiting for READY.
    Identifying,
    /// RESUME sent; waiting for RESUMED (missed dispatches are replayed first).
    Resuming,
    /// The session is live.
    Ready {
        /// `session_id` of the READY this session started with.
        session_id: String,
    },
    /// The socket is gone or being dropped; a new one will be opened.
    Reconnecting,
    /// The server rejected the token (close 4004). Terminal: the user must log in again.
    AuthFailed,
}

/// What the driver tells the machine.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    /// A WebSocket was established.
    SocketOpen,
    /// A frame arrived and was decoded.
    Frame(Envelope),
    /// The socket ended, with the close code if the server sent one, or a connection attempt
    /// failed (`None`).
    SocketClosed(Option<u16>),
    /// The transport could not decompress what the server sent.
    DecodeFailed,
    /// The clock, in answer to [`Output::ScheduleTick`].
    Tick(Instant),
    /// A frame the application wants sent (presence, lazy requests, voice state, …). Sent
    /// only while the session is ready, dropped otherwise; an op 3 is also remembered (see
    /// the [module documentation](self#presence)).
    Send(Envelope),
}

/// What the machine tells the driver to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    /// Send this frame. IDENTIFY and RESUME frames hold the token: never log them.
    Send(Envelope),
    /// A dispatch for the application.
    Dispatch {
        /// Sequence number of the frame (the last one seen if the frame had none).
        seq: u64,
        /// The decoded event.
        event: GatewayEvent,
    },
    /// Feed [`Input::Tick`] after this delay; replaces any pending tick.
    ScheduleTick(Duration),
    /// Drop the socket and open a new one.
    Reconnect {
        /// Whether the next handshake will RESUME (a session and sequence number are known)
        /// rather than IDENTIFY afresh.
        resume: bool,
        /// How long to wait before connecting.
        after: Duration,
        /// What to connect with.
        compression: Compression,
    },
    /// The token was rejected; stop. Always accompanied by
    /// `StateChanged(GatewayState::AuthFailed)`.
    AuthFailed,
    /// The lifecycle state changed.
    StateChanged(GatewayState),
    /// The server refused a request made over the gateway (op 12). The connection stays up.
    Error(GatewayError),
}

/// When the next heartbeat goes out.
#[derive(Clone, Copy, Debug)]
enum HeartbeatDue {
    /// On the tick scheduled at HELLO (the machine has not seen the clock on this socket yet).
    NextTick,
    /// This long after the tick asked for at HELLO, which only reads the clock.
    AfterNextTick(Duration),
    /// At this instant.
    At(Instant),
}

/// Heartbeat bookkeeping for the current socket; exists from HELLO until the socket is dropped.
#[derive(Clone, Copy, Debug)]
struct Heartbeat {
    interval: Duration,
    due: HeartbeatDue,
    /// Set while a heartbeat is unacknowledged.
    ack_deadline: Option<Instant>,
}

/// The gateway lifecycle state machine. See the [module documentation](self) for the contract
/// with its driver.
///
/// `Debug` does not reveal the token.
#[derive(Debug)]
pub struct GatewayMachine {
    token: SecretString,
    properties: ClientProperties,
    state: GatewayState,
    compression: Compression,
    session_id: Option<String>,
    last_seq: Option<u64>,
    heartbeat: Option<Heartbeat>,
    /// When to give up on the RESUME sent. `None` outside [`GatewayState::Resuming`], and there
    /// until the next tick starts the wait (again, after a replayed dispatch).
    resume_deadline: Option<Instant>,
    /// Reconnects since the session last worked (READY or RESUMED); the backoff exponent.
    reconnect_attempts: u32,
    /// `d` of the last op 3 handed to the machine, exactly as sent: carried by `IDENTIFY`
    /// without its Steam app ids, re-sent after `RESUMED` as it is.
    presence: Option<Value>,
    rng: SplitMix64,
}

impl GatewayMachine {
    /// A machine for one account. It starts [`GatewayState::Disconnected`] with zstd streaming
    /// compression.
    pub fn new(token: SecretString, properties: ClientProperties) -> Self {
        // Jitter only has to differ between clients and runs; the std hasher's per-process
        // random keys give that without a dependency.
        let seed = std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish();
        Self {
            token,
            properties,
            state: GatewayState::Disconnected,
            compression: Compression::ZstdStream,
            session_id: None,
            last_seq: None,
            heartbeat: None,
            resume_deadline: None,
            reconnect_attempts: 0,
            presence: None,
            rng: SplitMix64(seed),
        }
    }

    /// Fixes the jitter sequence, for reproducible tests.
    #[must_use]
    pub fn with_seed(mut self, seed: u64) -> Self {
        self.rng = SplitMix64(seed);
        self
    }

    /// Chooses the compression to start with (default [`Compression::ZstdStream`]).
    #[must_use]
    pub fn with_compression(mut self, compression: Compression) -> Self {
        self.compression = compression;
        self
    }

    /// The current lifecycle state.
    pub fn state(&self) -> &GatewayState {
        &self.state
    }

    /// The compression the next connection must use. Turns to [`Compression::None`] for good
    /// after a decode failure.
    pub fn compression(&self) -> Compression {
        self.compression
    }

    /// The `d` of the last op 3 handed to the machine, as it was sent, if any: what `RESUMED`
    /// re-sends, and (without its Steam app ids) what the next `IDENTIFY` carries.
    pub fn presence(&self) -> Option<&Value> {
        self.presence.as_ref()
    }

    /// Advances the machine. Never panics, whatever the server sent.
    pub fn handle(&mut self, input: Input) -> Vec<Output> {
        let mut out = Vec::new();
        if self.state == GatewayState::AuthFailed {
            return out;
        }
        match input {
            Input::SocketOpen => {
                self.heartbeat = None;
                self.resume_deadline = None;
                self.set_state(GatewayState::Connecting, &mut out);
                out.push(Output::ScheduleTick(HELLO_TIMEOUT));
            }
            Input::Frame(frame) => {
                if self.socket_is_live() {
                    self.on_frame(frame, &mut out);
                }
            }
            Input::SocketClosed(code) => self.on_close(code, &mut out),
            Input::DecodeFailed => {
                // Never re-enable compression: flip-flopping would loop on the same failure.
                // Once already uncompressed this is an ordinary backed-off reconnect.
                self.compression = Compression::None;
                let after = self.backoff();
                self.reconnect(after, &mut out);
            }
            Input::Tick(now) => self.on_tick(now, &mut out),
            Input::Send(frame) => self.on_send(frame, &mut out),
        }
        out
    }

    /// An application frame: remembered if it is a presence, sent if the session is ready.
    fn on_send(&mut self, frame: Envelope, out: &mut Vec<Output>) {
        if frame.op == Opcode::PresenceUpdate {
            // Checked readable, but kept as it is: the model never reads `steam_app_id`.
            match frame.d.clone() {
                Some(d) if serde_json::from_value::<PresenceUpdate>(d.clone()).is_ok() => {
                    self.presence = Some(d);
                }
                _ => tracing::debug!("op 3 without a readable presence; not remembered"),
            }
        }
        if matches!(self.state, GatewayState::Ready { .. }) {
            out.push(Output::Send(frame));
        } else {
            tracing::debug!(op = ?frame.op, "dropping a frame sent while not ready");
        }
    }

    /// Whether a socket is open and frames on it should be acted on.
    fn socket_is_live(&self) -> bool {
        matches!(
            self.state,
            GatewayState::Connecting
                | GatewayState::Identifying
                | GatewayState::Resuming
                | GatewayState::Ready { .. }
        )
    }

    fn on_frame(&mut self, frame: Envelope, out: &mut Vec<Output>) {
        match frame.op {
            Opcode::Hello => self.on_hello(frame, out),
            Opcode::Dispatch => self.on_dispatch(frame, out),
            Opcode::Heartbeat => out.push(Output::Send(Envelope::heartbeat(self.last_seq))),
            Opcode::HeartbeatAck => {
                if let Some(heartbeat) = &mut self.heartbeat {
                    heartbeat.ack_deadline = None;
                }
            }
            Opcode::Reconnect => {
                let after = self.backoff();
                self.reconnect(after, out);
            }
            Opcode::InvalidSession => {
                let resumable = frame.d.as_ref().and_then(|d| d.as_bool()).unwrap_or(false);
                let after = if resumable {
                    // Counted as an attempt so that the following ordinary reconnects back off.
                    self.reconnect_attempts = self.reconnect_attempts.saturating_add(1);
                    Duration::from_millis(
                        self.rng
                            .uniform(INVALID_SESSION_RESUME_MIN_MS, INVALID_SESSION_RESUME_MAX_MS),
                    )
                } else {
                    self.clear_session();
                    self.backoff()
                };
                self.reconnect(after, out);
            }
            Opcode::GatewayError => match frame.d.map(serde_json::from_value::<GatewayError>) {
                Some(Ok(error)) => {
                    tracing::debug!(code = %error.code, "the gateway refused a request");
                    out.push(Output::Error(error));
                }
                _ => tracing::warn!("dropping a gateway error frame without a usable code"),
            },
            other => {
                tracing::debug!(op = ?other, "ignoring gateway frame with an unexpected opcode");
            }
        }
    }

    fn on_hello(&mut self, frame: Envelope, out: &mut Vec<Output>) {
        if self.state != GatewayState::Connecting {
            tracing::debug!("ignoring HELLO outside the handshake");
            return;
        }
        let Some(hello) = frame
            .d
            .and_then(|d| serde_json::from_value::<Hello>(d).ok())
        else {
            tracing::warn!("HELLO without a usable heartbeat_interval; reconnecting");
            let after = self.backoff();
            self.reconnect(after, out);
            return;
        };
        let interval_ms = hello
            .heartbeat_interval
            .clamp(MIN_HEARTBEAT_INTERVAL_MS, MAX_HEARTBEAT_INTERVAL_MS);

        match (&self.session_id, self.last_seq) {
            (Some(session_id), Some(seq)) => {
                let resume = Resume {
                    token: self.token.expose_secret().to_owned(),
                    session_id: session_id.clone(),
                    seq,
                };
                out.push(Output::Send(Envelope::resume(&resume)));
                self.set_state(GatewayState::Resuming, out);
            }
            _ => {
                self.clear_session();
                let identify = Identify {
                    token: self.token.expose_secret().to_owned(),
                    properties: self.properties.clone(),
                    presence: None,
                    flags: IDENTIFY_FLAGS,
                };
                let mut frame = Envelope::identify(&identify);
                if let (Some(presence), Some(Value::Object(d))) = (&self.presence, &mut frame.d) {
                    d.insert("presence".to_owned(), without_app_ids(presence));
                }
                out.push(Output::Send(frame));
                self.set_state(GatewayState::Identifying, out);
            }
        }

        let base = interval_ms * FIRST_HEARTBEAT_NUMERATOR / FIRST_HEARTBEAT_DENOMINATOR;
        let max_jitter = FIRST_HEARTBEAT_MAX_JITTER_MS.min(interval_ms / 20);
        let first = Duration::from_millis(base + self.rng.uniform(0, max_jitter));
        // A resume has a second deadline to keep, so it needs the clock now.
        let (due, tick) = if self.state == GatewayState::Resuming {
            (HeartbeatDue::AfterNextTick(first), Duration::ZERO)
        } else {
            (HeartbeatDue::NextTick, first)
        };
        self.heartbeat = Some(Heartbeat {
            interval: Duration::from_millis(interval_ms),
            due,
            ack_deadline: None,
        });
        out.push(Output::ScheduleTick(tick));
    }

    fn on_dispatch(&mut self, frame: Envelope, out: &mut Vec<Output>) {
        if self.state == GatewayState::Connecting {
            tracing::debug!("ignoring dispatch before HELLO");
            return;
        }
        // The replay is under way (or RESUMED ends it).
        self.resume_deadline = None;
        // The sequence number advances even if the payload turns out to be unusable: a later
        // RESUME must not ask for the same bad frame again.
        if let Some(seq) = frame.s {
            self.last_seq = Some(seq);
        }
        let Some(name) = frame.t else {
            tracing::debug!("ignoring dispatch without a name");
            return;
        };
        let event = match GatewayEvent::from_dispatch(&name, frame.d.unwrap_or_default()) {
            Ok(event) => event,
            Err(error) => {
                tracing::warn!(%error, "skipping malformed dispatch");
                return;
            }
        };
        match &event {
            GatewayEvent::Ready(ready) => {
                self.session_id = Some(ready.session_id.clone());
                self.reconnect_attempts = 0;
                self.set_state(
                    GatewayState::Ready {
                        session_id: ready.session_id.clone(),
                    },
                    out,
                );
            }
            GatewayEvent::Resumed => {
                if let Some(session_id) = self.session_id.clone() {
                    self.reconnect_attempts = 0;
                    self.set_state(GatewayState::Ready { session_id }, out);
                    // `resendPresence`: the resumed session may not have kept it.
                    if let Some(presence) = &self.presence {
                        out.push(Output::Send(Envelope::new(
                            Opcode::PresenceUpdate,
                            Some(presence.clone()),
                        )));
                    }
                }
            }
            _ => {}
        }
        out.push(Output::Dispatch {
            seq: self.last_seq.unwrap_or(0),
            event,
        });
    }

    fn on_close(&mut self, code: Option<u16>, out: &mut Vec<Output>) {
        match code.map(CloseCode::from) {
            Some(CloseCode::AuthenticationFailed) => {
                self.heartbeat = None;
                self.clear_session();
                self.set_state(GatewayState::AuthFailed, out);
                out.push(Output::AuthFailed);
            }
            Some(CloseCode::InvalidSeq | CloseCode::SessionTimeout) => {
                self.clear_session();
                let after = self.backoff();
                self.reconnect(after, out);
            }
            _ => {
                let after = self.backoff();
                self.reconnect(after, out);
            }
        }
    }

    fn on_tick(&mut self, now: Instant, out: &mut Vec<Output>) {
        if self.state == GatewayState::Connecting {
            // The only tick scheduled before HELLO is its deadline (HELLO replaces it).
            tracing::warn!("no HELLO from the gateway in time; reconnecting");
            let after = self.backoff();
            self.reconnect(after, out);
            return;
        }
        if !self.socket_is_live() {
            return;
        }
        let Some(mut heartbeat) = self.heartbeat else {
            return;
        };
        if heartbeat
            .ack_deadline
            .is_some_and(|deadline| now >= deadline)
        {
            tracing::warn!("heartbeat not acknowledged in time; reconnecting");
            let after = self.backoff();
            self.reconnect(after, out);
            return;
        }
        if self.state == GatewayState::Resuming {
            let deadline = *self.resume_deadline.get_or_insert(now + RESUME_TIMEOUT);
            if now >= deadline {
                tracing::warn!("RESUME not answered in time; starting a new session");
                self.clear_session();
                let after = self.backoff();
                self.reconnect(after, out);
                return;
            }
        }
        let mut next = match heartbeat.due {
            HeartbeatDue::NextTick => now,
            HeartbeatDue::AfterNextTick(delay) => now + delay,
            HeartbeatDue::At(at) => at,
        };
        if now >= next {
            out.push(Output::Send(Envelope::heartbeat(self.last_seq)));
            next = now + heartbeat.interval;
            // An older unanswered heartbeat keeps its (earlier) deadline.
            heartbeat
                .ack_deadline
                .get_or_insert(now + HEARTBEAT_ACK_TIMEOUT);
        }
        heartbeat.due = HeartbeatDue::At(next);
        let wake = [heartbeat.ack_deadline, self.resume_deadline]
            .into_iter()
            .flatten()
            .fold(next, Instant::min);
        self.heartbeat = Some(heartbeat);
        out.push(Output::ScheduleTick(wake.saturating_duration_since(now)));
    }

    /// Gives up on the current socket and asks for a new one.
    fn reconnect(&mut self, after: Duration, out: &mut Vec<Output>) {
        self.heartbeat = None;
        self.resume_deadline = None;
        self.set_state(GatewayState::Reconnecting, out);
        out.push(Output::Reconnect {
            resume: self.session_id.is_some() && self.last_seq.is_some(),
            after,
            compression: self.compression,
        });
    }

    /// The next reconnect delay: `1 s * 2^n` capped at 60 s, jittered down to no less than half.
    fn backoff(&mut self) -> Duration {
        let exponent = self.reconnect_attempts.min(BACKOFF_MAX_EXPONENT);
        let base = (BACKOFF_BASE_MS << exponent).min(BACKOFF_CAP_MS);
        self.reconnect_attempts = self.reconnect_attempts.saturating_add(1);
        Duration::from_millis(self.rng.uniform(base / 2, base))
    }

    fn clear_session(&mut self) {
        self.session_id = None;
        self.last_seq = None;
    }

    fn set_state(&mut self, state: GatewayState, out: &mut Vec<Output>) {
        if self.state != state {
            self.state = state.clone();
            out.push(Output::StateChanged(state));
        }
    }
}

/// SplitMix64: a tiny deterministic generator, enough for timing jitter.
#[derive(Debug)]
struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A value in `low..=high` (`low` if the range is empty).
    fn uniform(&mut self, low: u64, high: u64) -> u64 {
        if high <= low {
            return low;
        }
        low + self.next() % (high - low + 1)
    }
}

/// `presence` without the `steam_app_id` of any of its activities: what a connection whose
/// capability is not known yet may receive.
fn without_app_ids(presence: &Value) -> Value {
    let mut presence = presence.clone();
    if let Some(entries) = presence.get_mut("activities").and_then(Value::as_array_mut) {
        for entry in entries {
            if let Some(entry) = entry.as_object_mut() {
                entry.remove("steam_app_id");
            }
        }
    }
    presence
}

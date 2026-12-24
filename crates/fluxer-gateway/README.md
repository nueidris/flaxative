# fluxer-gateway

## What it does

The WebSocket side of the protocol, and only the connection lifecycle (Foundation spec §3.4). It yields decoded `fluxer_proto::GatewayEvent`s and state changes; it never interprets them.

- `machine`: `GatewayMachine`, a pure state machine holding every protocol rule. HELLO → IDENTIFY or RESUME; first heartbeat at 0.8 × interval plus jitter, then every interval, carrying the last sequence number; reconnect when HELLO does not arrive within 20 s or a heartbeat is not acknowledged within 15 s; a RESUME that gets neither RESUMED nor a replayed dispatch for 20 s is given up and the next socket IDENTIFYs; op 7 and op 9; close codes (4004 → `AuthFailed`, terminal; 4007/4009 → fresh IDENTIFY; anything else → resume); exponential backoff 1 s · 2ⁿ capped at 60 s with jitter, reset by READY/RESUMED; a decode failure switches to `compress=none` for the rest of the machine's life; op 12 is parsed into `fluxer_proto::gateway::GatewayError` (unknown codes kept, a malformed `d` logged and dropped). Application frames go through the machine too: sent only while the session is ready, dropped otherwise. Presence follows the original (`GatewaySocket.ts`): the last op 3 is remembered as it was sent (its raw `d`, not read back through the lenient model), never queued while disconnected, carried by IDENTIFY without any `steam_app_id` (the connection's game icons capability is not known before its READY; the store sends one op 3 of its current frame after every READY, which carries the id when that READY has the capability and whatever was handed over between IDENTIFY and READY, which the machine dropped: #1154) and re-sent once after RESUMED as it was sent (game icons whole-branch review). No I/O and no clock: inputs in, outputs out.
- `connection`: `Connection`, the tokio task that gives the machine a socket and a timer and carries out its outputs.
- `compression`: `StreamEncoder` / `StreamDecoder`, the `compress=zstd-stream` framing (one zstd stream per direction, one flushed piece per WebSocket message, level 3, window log ≤ 21). Public so test servers and `fluxer-devserver` can speak it.
- `transport` (private): URL query (`v=1&encoding=json&compress=zstd-stream&stream=1`, or `compress=none`), TLS, JSON framing.

## How to use it

```rust
use fluxer_gateway::{Connection, ConnectionEvent, GatewayMachine, GatewayState};

let machine = GatewayMachine::new(token, properties);
let mut connection = Connection::connect(gateway_url, machine).await?;
while let Some(event) = connection.next().await {
    match event {
        ConnectionEvent::Dispatch(seq, event) => { /* hand to flaxative-core */ }
        ConnectionEvent::State(GatewayState::AuthFailed) => { /* log in again */ }
        ConnectionEvent::State(state) => { /* show connectivity */ }
        ConnectionEvent::Error(error) => { /* a request was refused (op 12) */ }
    }
}
```

`Connection::connect_with_tap(url, machine, Some(tap))` additionally shows every frame received and sent (`FrameDirection`) to a hook: the application's `--record` mode. Sent `IDENTIFY`/`RESUME` frames hold the token; the hook is responsible for not leaking it.

`gateway_url` is the `gateway` endpoint from instance discovery; the query is added by the connection. `connect` fails only if the first socket cannot be opened; afterwards the connection reconnects and resumes by itself and `next()` returns `None` only after `State(AuthFailed)`. `connection.send(envelope)` queues an application frame (dropped unless the session is ready; a presence is also remembered for the next IDENTIFY and re-sent after RESUMED); `connection.close().await` ends the session with close code 1000; dropping the connection aborts the task.

The machine is testable without sockets: feed `Input`s to `GatewayMachine::handle` and assert on the `Output`s (`tests/machine.rs`; the driver contract is in the `machine` module docs). `tests/connection.rs` runs `Connection` against an in-process WebSocket server. `fuzz/` holds a cargo-fuzz target on envelope parsing plus the machine; it is not part of CI (`cargo +nightly fuzz run envelope` from this directory).

IDENTIFY and RESUME frames hold the token. The crate never logs frame contents; keep it that way.

## What it depends on

`fluxer-proto` (frame and event types), `tokio` (task, timers, TCP), `tokio-tungstenite` with `rustls` and the platform root certificates via `rustls-native-certs` (`ring` crypto provider, as `reqwest` uses in `fluxer-api`), `zstd` (streaming codec; builds the bundled C library, so a C compiler is needed), `futures-util`, `serde_json`, `secrecy`, `thiserror`, `tracing`, `url`.

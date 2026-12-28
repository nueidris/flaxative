//! Voice acceptance (Voice plan, Task 26): one session of the whole client, end to end, on the
//! in-process `DevServer` playing `fixtures/scenarios/voice.toml`, with the scripted
//! `FakeRoom` in place of LiveKit and the virtual `NullHost` in place of the sound card.
//!
//! login → join → a remote user speaks (ring shown) → self mute and deafen → per-user volume
//! → soundboard receive and send → cooldown on 429 → move channel → room and gateway drop
//! and resume → leave. Every step is asserted on the published snapshots (the selectors the
//! views render) and on the local status API, read over a real loopback socket.
//!
//! What this cannot cover (a real LiveKit server, a second client, the live instance) is in
//! `docs/acceptance/voice.md`.

#![cfg(feature = "devserver")]

use std::time::Duration;

use flaxative::{AppSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::{Direction, NullControl, NullHost};
use flaxative_core::selectors::{
    is_speaking, self_speaking, soundboard_picker, voice_channel_participants,
};
use flaxative_core::voice::{AudioEvent, TrackSource, VoiceConnection};
use flaxative_core::{ApiResult, App, Auth, CoreEvent, GatewayState, UserAction};
use flaxative_platform::Paths;
use flaxative_voice::{FakeCall, FakeRoom, FakeRoomControl};
use fluxer_proto::status::{VoiceStatusConnectionState, VoiceStatusPayload};
use fluxer_proto::{GatewayEvent, Snowflake};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

/// The "Forked" guild of `fixtures/gateway/voice_ready.json`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Its voice channel "Hangout", where ada, grace and hedy are.
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// Its voice channel "Gaming", where linus is.
const GAMING: Snowflake = Snowflake(1_554_245_927_860_961_282);
/// ada, talking in Hangout on the connection `amber-kestrel`.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const ADA_IDENTITY: &str = "user_1554240000000000002_amber-kestrel";
const ADA_MIC: &str = "TR_ada_mic";
/// The airhorn of the scenario, a sound of the Forked guild.
const AIRHORN: Snowflake = Snowflake(1_554_260_000_000_000_101);
/// Sends of `send-soundboard-sound` the devserver allows per 10 s, as the real server.
const SENDS_PER_WINDOW: usize = 10;
/// Peak of `FakeRoomControl::play_tone`.
const TONE_PEAK: f32 = 8192.0;
const STEP: Duration = Duration::from_secs(30);
/// How long after the window shows a speaking change a companion app may learn of it.
const SPEAKING_PUSH_BOUND: Duration = Duration::from_millis(250);

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    applied: mpsc::Receiver<CoreEvent>,
    handle: Handle,
    room: FakeRoomControl,
    audio: NullControl,
    _dir: tempfile::TempDir,
}

impl Rig {
    fn start() -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let (room, room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let backend = VoiceBackend::paced_null(room, host, audio.clone());
        let config = Config {
            devserver: Some("voice".to_owned()),
            ..Config::default()
        };
        let (events, applied, handle) =
            Runtime::new(config, Paths::under(&dir.path().join("home")))
                .with_voice_backend(backend)
                .start();
        Self {
            events,
            applied,
            handle,
            room: room_control,
            audio,
            _dir: dir,
        }
    }

    async fn send(&self, event: CoreEvent) {
        self.events
            .send(event)
            .await
            .expect("the runtime is running");
    }

    async fn act(&self, action: UserAction) {
        self.send(CoreEvent::User(action)).await;
    }

    async fn wait_for(&self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        AppSnapshot::clone(&snapshot)
    }

    /// Waits for an applied event that `matches`; the ones before it are passed over.
    async fn applied(&mut self, what: &str, matches: impl Fn(&CoreEvent) -> bool) -> CoreEvent {
        tokio::time::timeout(STEP, async {
            loop {
                let event = self.applied.recv().await.expect("the runtime is running");
                if matches(&event) {
                    return event;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
    }

    /// Forgets the events applied so far.
    fn drain_applied(&mut self) -> Vec<CoreEvent> {
        let mut drained = Vec::new();
        while let Ok(event) = self.applied.try_recv() {
            drained.push(event);
        }
        drained
    }

    /// Waits for the chimes of what came before to be over: 2.5 s, then until the
    /// loudspeaker has been quiet for 300 ms (bounded by [`STEP`]), as `voice_runtime.rs`
    /// does (#1457): on a loaded machine a chime can still be playing after any fixed wait
    /// (#1544).
    async fn quiet_output(&self) {
        tokio::time::sleep(Duration::from_millis(2500)).await;
        let deadline = tokio::time::Instant::now() + STEP;
        let mut silent_polls = 0;
        while silent_polls < 3 {
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for: the loudspeaker to go quiet"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
            if peak(&self.audio.take_output()) < 1.0 {
                silent_polls += 1;
            } else {
                silent_polls = 0;
            }
        }
    }

    /// Plays ada's tone for 100 ms and returns the peak of what the loudspeaker played.
    ///
    /// A tone the room delivers is read until it has played and the loudspeaker is quiet
    /// again (bounded by [`STEP`]), as in `voice_runtime.rs` (#1457): on a loaded machine
    /// the frames can take longer than any fixed window to reach the loudspeaker. A dead
    /// playback path still reads 0. A tone the room does not deliver (not subscribed) has
    /// nothing to wait for: 600 ms are read.
    async fn ada_tone_peak(&self) -> f32 {
        let delivered = self.room.play_tone(ADA_IDENTITY, ADA_MIC, 440.0, 10);
        if delivered == 0 {
            tokio::time::sleep(Duration::from_millis(600)).await;
            return peak(&self.audio.take_output());
        }
        let deadline = tokio::time::Instant::now() + STEP;
        let mut loudest: f32 = 0.0;
        let mut last_sound = None;
        while tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let played = peak(&self.audio.take_output());
            if played >= 1.0 {
                loudest = loudest.max(played);
                last_sound = Some(tokio::time::Instant::now());
            } else if last_sound.is_some_and(|at| at.elapsed() >= Duration::from_millis(200)) {
                break;
            }
        }
        loudest
    }

    fn connect_calls(&self) -> usize {
        self.room
            .calls()
            .iter()
            .filter(|call| matches!(call, FakeCall::Connect { .. }))
            .count()
    }
}

/// The local status API, as a companion app reads it.
struct StatusClient {
    addr: std::net::SocketAddr,
    token: String,
}

impl StatusClient {
    /// `GET /status` until its `voice_status` satisfies `condition`; returns that status.
    async fn until(
        &self,
        what: &str,
        condition: impl Fn(&VoiceStatusPayload) -> bool,
    ) -> VoiceStatusPayload {
        let deadline = tokio::time::Instant::now() + STEP;
        let mut last = String::new();
        loop {
            if let Some(status) = self.get(&mut last).await
                && condition(&status)
            {
                return status;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the status API never reported: {what}; last answer: {last}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Opens the WebSocket at `/status` and reads its `voice_status` pushes in the
    /// background, each with the time it arrived.
    async fn listen(&self) -> Pushes {
        let mut stream = tokio::net::TcpStream::connect(self.addr)
            .await
            .expect("connect the WebSocket");
        let request = format!(
            "GET /status?token={} HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n",
            self.token
        );
        stream
            .write_all(request.as_bytes())
            .await
            .expect("write the upgrade");
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let byte = stream.read_u8().await.expect("read the upgrade answer");
            head.push(byte);
        }
        assert!(
            head.starts_with(b"HTTP/1.1 101"),
            "{}",
            String::from_utf8_lossy(&head)
        );
        let (tx, rx) = mpsc::unbounded_channel();
        let reader = tokio::spawn(async move {
            // Server frames are unmasked; only text frames carry JSON.
            loop {
                let Ok(first) = stream.read_u8().await else {
                    return;
                };
                let Ok(second) = stream.read_u8().await else {
                    return;
                };
                let length = match second & 0x7f {
                    126 => u64::from(stream.read_u16().await.unwrap_or(0)),
                    127 => stream.read_u64().await.unwrap_or(0),
                    short => u64::from(short),
                };
                let mut payload = vec![0; usize::try_from(length).unwrap_or(0)];
                if stream.read_exact(&mut payload).await.is_err() {
                    return;
                }
                let arrived = std::time::Instant::now();
                if first & 0x0f != 0x1 {
                    continue;
                }
                let Ok(message) = serde_json::from_slice::<serde_json::Value>(&payload) else {
                    continue;
                };
                if message["type"] != "voice_status" {
                    continue;
                }
                if let Ok(status) = serde_json::from_value(message["data"].clone())
                    && tx.send((arrived, status)).is_err()
                {
                    return;
                }
            }
        });
        Pushes { rx, reader }
    }

    /// One raw `GET /status?token=…`; `None` while there is no voice status to read.
    async fn get(&self, last: &mut String) -> Option<VoiceStatusPayload> {
        let mut stream = tokio::net::TcpStream::connect(self.addr).await.ok()?;
        let request = format!(
            "GET /status?token={} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
            self.token
        );
        stream.write_all(request.as_bytes()).await.ok()?;
        let mut answer = Vec::new();
        let _ = stream.read_to_end(&mut answer).await;
        *last = String::from_utf8_lossy(&answer).into_owned();
        let (head, body) = last.split_once("\r\n\r\n")?;
        if !head.starts_with("HTTP/1.1 200") {
            return None;
        }
        let body: serde_json::Value = serde_json::from_str(body).ok()?;
        serde_json::from_value(body.get("voice_status")?.clone()).ok()
    }
}

/// The `voice_status` pushes of one WebSocket client.
struct Pushes {
    rx: mpsc::UnboundedReceiver<(std::time::Instant, VoiceStatusPayload)>,
    reader: tokio::task::JoinHandle<()>,
}

impl Pushes {
    /// When the first push satisfying `condition` arrived; earlier ones are passed over.
    async fn until(
        &mut self,
        what: &str,
        condition: impl Fn(&VoiceStatusPayload) -> bool,
    ) -> std::time::Instant {
        tokio::time::timeout(STEP, async {
            loop {
                let (arrived, status) = self.rx.recv().await.expect("the WebSocket is open");
                if condition(&status) {
                    return arrived;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the status API never pushed: {what}"))
    }
}

impl Drop for Pushes {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

fn peak(samples: &[i16]) -> f32 {
    samples
        .iter()
        .map(|sample| f32::from(*sample).abs())
        .fold(0.0, f32::max)
}

fn logged_in(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. }) && app.guilds.by_id.contains_key(&GUILD)
}

fn me(app: &App) -> Snowflake {
    app.session.user().expect("logged in").id
}

/// Connected to the room of `channel`.
fn connected_to(app: &App, channel: Snowflake) -> bool {
    matches!(&app.voice.connection, VoiceConnection::Connected { target, .. }
        if target.channel_id == channel)
}

/// This client's own row in the sidebar under `channel`, if it shows there.
fn my_row(app: &App, channel: Snowflake) -> Option<flaxative_core::selectors::VoiceParticipantRow> {
    let me = me(app);
    let connection = app.voice.connection.connection_id()?;
    voice_channel_participants(app, channel)
        .into_iter()
        .find(|row| row.user_id == me && row.connection_id == connection)
}

fn channel_is(status: &VoiceStatusPayload, channel: Snowflake) -> bool {
    status
        .channel
        .as_ref()
        .is_some_and(|shown| shown.channel_id == channel.0.to_string())
}

fn participant_speaking(status: &VoiceStatusPayload, user: Snowflake) -> bool {
    status.channel.as_ref().is_some_and(|channel| {
        channel
            .participants
            .iter()
            .any(|participant| participant.user_id == user.0.to_string() && participant.speaking)
    })
}

fn my_effect_send(event: &CoreEvent, me: Snowflake) -> bool {
    matches!(event, CoreEvent::Gateway(GatewayEvent::VoiceChannelEffectSend(effect))
        if effect.user_id == me && effect.sound_id == AIRHORN)
}

#[tokio::test(flavor = "multi_thread")]
async fn voice_session_end_to_end() {
    let mut rig = Rig::start();

    // ---- login, status API on ----------------------------------------------------------
    let app = rig.wait_for("login and READY", logged_in).await;
    let me = me(&app);
    rig.act(UserAction::SetStatusApiEnabled(true)).await;
    let app = rig
        .wait_for("the status API is enabled", |app| {
            app.machine
                .settings
                .as_ref()
                .is_some_and(|settings| settings.status_api.enabled)
        })
        .await;
    let status = StatusClient {
        addr: rig
            .handle
            .status_api_addr()
            .expect("the status API listens"),
        token: app
            .machine
            .settings
            .as_ref()
            .expect("settings are loaded")
            .status_api
            .token
            .clone(),
    };
    status
        .until("disconnected before joining", |status| {
            status.connection_state == VoiceStatusConnectionState::Disconnected && !status.connected
        })
        .await;

    // ---- join Hangout --------------------------------------------------------------------
    // The microphone hears a loud tone: the client's own ring.
    rig.audio.set_tone(Some((440.0, 0.3)));
    rig.act(UserAction::JoinVoice {
        guild_id: Some(GUILD),
        channel_id: HANGOUT,
    })
    .await;
    let app = rig
        .wait_for("connected to Hangout and shown there", |app| {
            connected_to(app, HANGOUT) && my_row(app, HANGOUT).is_some()
        })
        .await;
    assert_eq!(rig.connect_calls(), 1, "one room connection");
    let row = my_row(&app, HANGOUT).expect("shown in Hangout");
    assert!(!row.self_mute && !row.self_deaf, "joined unmuted: {row:?}");
    let room = rig.room.clone();
    poll("the microphone is unmuted in the room", || {
        room.mic_muted() == Some(false)
    })
    .await;
    let audio = rig.audio.clone();
    poll("capture runs", move || audio.is_open(Direction::Input)).await;
    let room = rig.room.clone();
    poll("microphone frames reach the room", move || {
        !room.mic_frames().is_empty()
    })
    .await;
    status
        .until("connected to Hangout", |status| {
            status.connection_state == VoiceStatusConnectionState::Connected
                && status.connected
                && channel_is(status, HANGOUT)
                && status.self_user_id.as_deref() == Some(&me.0.to_string())
        })
        .await;

    // ---- ada speaks: her ring, and ours ---------------------------------------------------
    rig.room.add_participant(ADA_IDENTITY);
    rig.room
        .publish_track(ADA_IDENTITY, ADA_MIC, TrackSource::Microphone);
    let room = rig.room.clone();
    poll("ada's microphone is subscribed", move || {
        room.is_subscribed(ADA_IDENTITY, ADA_MIC)
    })
    .await;
    // A companion app listening on the WebSocket while ada starts and stops speaking.
    let mut pushes = status.listen().await;
    rig.room.set_active_speakers(&[ADA_IDENTITY]);
    let app = rig
        .wait_for("ada shows speaking", |app| is_speaking(app, ADA))
        .await;
    let shown_at = std::time::Instant::now();
    let ada_row = voice_channel_participants(&app, HANGOUT)
        .into_iter()
        .find(|row| row.user_id == ADA)
        .expect("ada is in Hangout");
    assert!(ada_row.speaking, "the sidebar rings ada: {ada_row:?}");
    // The status API says so too (#732): pushed at once, and on the one-shot GET.
    let pushed_at = pushes
        .until("ada speaking, pushed", |status| {
            participant_speaking(status, ADA)
        })
        .await;
    let start_lag = pushed_at.saturating_duration_since(shown_at);
    status
        .until("ada speaking", |status| participant_speaking(status, ADA))
        .await;
    rig.wait_for("this client shows speaking", |app| {
        self_speaking(app) && my_row(app, HANGOUT).is_some_and(|row| row.speaking)
    })
    .await;
    status
        .until("this client speaking", |status| {
            participant_speaking(status, me)
        })
        .await;
    rig.room.set_active_speakers(&[]);
    rig.wait_for("ada stops speaking", |app| !is_speaking(app, ADA))
        .await;
    let shown_at = std::time::Instant::now();
    let pushed_at = pushes
        .until("ada quiet, pushed", |status| {
            channel_is(status, HANGOUT) && !participant_speaking(status, ADA)
        })
        .await;
    let stop_lag = pushed_at.saturating_duration_since(shown_at);
    status
        .until("ada no longer speaking", |status| {
            channel_is(status, HANGOUT) && !participant_speaking(status, ADA)
        })
        .await;
    // Measured from the moment the published snapshot (what the window draws) shows the
    // change; the push is sent from the same `apply`, before that snapshot goes out.
    println!("status API push after the window shows it: start {start_lag:?}, stop {stop_lag:?}");
    assert!(
        start_lag.max(stop_lag) < SPEAKING_PUSH_BOUND,
        "speaking reached the companion app {start_lag:?} / {stop_lag:?} after the window"
    );
    drop(pushes);

    // ---- self mute --------------------------------------------------------------------------
    rig.act(UserAction::ToggleSelfMute).await;
    rig.wait_for("muted, and the server says so", |app| {
        my_row(app, HANGOUT).is_some_and(|row| row.self_mute && !row.self_deaf)
            && !self_speaking(app)
    })
    .await;
    let room = rig.room.clone();
    poll("the microphone track is muted", move || {
        room.mic_muted() == Some(true)
    })
    .await;
    status
        .until("self mute", |status| status.self_mute && !status.self_deaf)
        .await;
    rig.quiet_output().await;
    assert!(
        rig.ada_tone_peak().await > TONE_PEAK * 0.5,
        "muting does not stop hearing ada"
    );
    rig.act(UserAction::ToggleSelfMute).await;
    rig.wait_for("unmuted", |app| {
        my_row(app, HANGOUT).is_some_and(|row| !row.self_mute)
    })
    .await;
    let room = rig.room.clone();
    poll("the microphone track is live again", move || {
        room.mic_muted() == Some(false)
    })
    .await;

    // ---- self deafen ------------------------------------------------------------------------
    rig.act(UserAction::ToggleSelfDeaf).await;
    rig.wait_for("deafened, and the server says so", |app| {
        my_row(app, HANGOUT).is_some_and(|row| row.self_deaf && row.self_mute)
    })
    .await;
    let room = rig.room.clone();
    poll("ada's microphone is unsubscribed", move || {
        !room.is_subscribed(ADA_IDENTITY, ADA_MIC)
    })
    .await;
    assert_eq!(rig.room.mic_muted(), Some(true), "deafening mutes");
    status
        .until("self deafen", |status| status.self_mute && status.self_deaf)
        .await;
    rig.quiet_output().await;
    assert!(
        rig.ada_tone_peak().await < 1.0,
        "nothing of ada is played while deafened"
    );
    rig.act(UserAction::ToggleSelfDeaf).await;
    rig.wait_for("undeafened", |app| {
        my_row(app, HANGOUT).is_some_and(|row| !row.self_deaf && !row.self_mute)
    })
    .await;
    let room = rig.room.clone();
    poll("ada's microphone is subscribed again", move || {
        room.is_subscribed(ADA_IDENTITY, ADA_MIC) && room.mic_muted() == Some(false)
    })
    .await;
    status
        .until("undeafened", |status| {
            !status.self_mute && !status.self_deaf
        })
        .await;

    // ---- per-user volume --------------------------------------------------------------------
    rig.act(UserAction::SetUserVolume {
        user_id: ADA,
        percent: 50,
    })
    .await;
    rig.quiet_output().await;
    let played = rig.ada_tone_peak().await;
    // 50 % is one eighth of the original amplitude.
    let expected = TONE_PEAK * 0.125;
    assert!(
        (played - expected).abs() < expected * 0.15,
        "ada at 50 %: peak {played}, expected about {expected}"
    );
    rig.act(UserAction::SetUserVolume {
        user_id: ADA,
        percent: 100,
    })
    .await;
    rig.quiet_output().await;
    let played = rig.ada_tone_peak().await;
    assert!(
        (played - TONE_PEAK).abs() < TONE_PEAK * 0.15,
        "ada at 100 %: peak {played}, expected about {TONE_PEAK}"
    );

    // ---- soundboard: receive ------------------------------------------------------------------
    // The scenario's own timeline (ada's airhorn 4.2 s after READY) is long over by now.
    rig.quiet_output().await;
    rig.drain_applied();
    rig.handle
        .voice_script()
        .expect("the devserver runs")
        .trigger("airhorn")
        .expect("the scenario has the airhorn");
    rig.applied("ada's airhorn", |event| {
        matches!(event, CoreEvent::Gateway(GatewayEvent::VoiceChannelEffectSend(effect))
            if effect.user_id == ADA)
    })
    .await;
    rig.applied("the sound file", |event| {
        matches!(event, CoreEvent::Api(ApiResult::Media { .. }))
    })
    .await;
    rig.applied("the end of ada's clip", |event| {
        matches!(event, CoreEvent::Audio(AudioEvent::ClipFinished { .. }))
    })
    .await;
    assert!(
        peak(&rig.audio.take_output()) > 100.0,
        "ada's sound was played"
    );

    // ---- soundboard: send -----------------------------------------------------------------------
    rig.act(UserAction::OpenSoundboard).await;
    rig.wait_for("the picker lists the airhorn", |app| {
        soundboard_picker(app).sections.iter().any(|section| {
            section
                .sounds
                .iter()
                .any(|sound| sound.sound.sound_id == AIRHORN)
        })
    })
    .await;
    rig.quiet_output().await;
    rig.drain_applied();
    rig.act(UserAction::PlaySound {
        sound_id: AIRHORN,
        source_guild_id: Some(GUILD),
    })
    .await;
    rig.applied("the server echoes our airhorn to the channel", |event| {
        my_effect_send(event, me)
    })
    .await;
    rig.applied("the end of our clip", |event| {
        matches!(event, CoreEvent::Audio(AudioEvent::ClipFinished { .. }))
    })
    .await;
    assert!(
        peak(&rig.audio.take_output()) > 100.0,
        "our own sound was played"
    );

    // ---- soundboard: cooldown on 429 ------------------------------------------------------------
    // One send of the window is used; the rest go through, the next one is refused. They
    // are paced to this client's own limit of 5 in 2 s (#869), so that the refusal is the
    // server's.
    let client_window = flaxative_core::voice::SOUND_RATE_WINDOW + Duration::from_millis(100);
    rig.drain_applied();
    for sent in 1..SENDS_PER_WINDOW {
        if sent % flaxative_core::voice::SOUND_RATE_LIMIT == 0 {
            tokio::time::sleep(client_window).await;
        }
        rig.act(UserAction::PlaySound {
            sound_id: AIRHORN,
            source_guild_id: Some(GUILD),
        })
        .await;
        rig.applied("a send within the limit", |event| my_effect_send(event, me))
            .await;
    }
    tokio::time::sleep(client_window).await;
    rig.act(UserAction::PlaySound {
        sound_id: AIRHORN,
        source_guild_id: Some(GUILD),
    })
    .await;
    let app = rig
        .wait_for("the 429 starts the cooldown", |app| {
            app.voice.soundboard.cooldown_until.is_some()
        })
        .await;
    let cooldown = soundboard_picker(&app)
        .cooldown
        .expect("the picker shows the cooldown");
    assert!(
        cooldown > Duration::ZERO && cooldown <= Duration::from_secs(10),
        "the cooldown is the server's retry-after: {cooldown:?}"
    );
    // A send during the cooldown is not even made.
    rig.drain_applied();
    rig.act(UserAction::PlaySound {
        sound_id: AIRHORN,
        source_guild_id: Some(GUILD),
    })
    .await;
    rig.wait_for("the cooldown ends", |app| {
        app.voice.soundboard.cooldown_until.is_none()
    })
    .await;
    let during: Vec<CoreEvent> = rig.drain_applied();
    assert!(
        !during.iter().any(|event| my_effect_send(event, me)),
        "nothing was sent during the cooldown"
    );
    rig.act(UserAction::PlaySound {
        sound_id: AIRHORN,
        source_guild_id: Some(GUILD),
    })
    .await;
    rig.applied("a send after the cooldown", |event| {
        my_effect_send(event, me)
    })
    .await;

    // ---- move to Gaming ----------------------------------------------------------------------------
    let before_move = rig.connect_calls();
    let connection_id = app
        .voice
        .connection
        .connection_id()
        .expect("connected")
        .to_owned();
    rig.act(UserAction::JoinVoice {
        guild_id: Some(GUILD),
        channel_id: GAMING,
    })
    .await;
    let app = rig
        .wait_for("moved to Gaming", |app| {
            connected_to(app, GAMING) && my_row(app, GAMING).is_some()
        })
        .await;
    assert!(my_row(&app, HANGOUT).is_none(), "no longer in Hangout");
    assert_eq!(
        app.voice.connection.connection_id(),
        Some(connection_id.as_str()),
        "a move keeps the connection"
    );
    assert_eq!(
        rig.connect_calls(),
        before_move + 1,
        "the room of Gaming replaced Hangout's"
    );
    status
        .until("connected to Gaming", |status| {
            status.connected && channel_is(status, GAMING)
        })
        .await;
    let audio = rig.audio.clone();
    poll("capture still runs", move || {
        audio.is_open(Direction::Input)
    })
    .await;

    // ---- the room's connection drops and comes back ----------------------------------------------
    rig.room.start_reconnect();
    rig.wait_for("the room reconnects", |app| {
        matches!(app.voice.connection, VoiceConnection::Reconnecting { .. })
    })
    .await;
    status
        .until("reconnecting", |status| {
            status.connection_state == VoiceStatusConnectionState::Reconnecting
        })
        .await;
    rig.room.finish_reconnect();
    rig.wait_for("the room is back", |app| connected_to(app, GAMING))
        .await;
    status
        .until("connected again", |status| {
            status.connection_state == VoiceStatusConnectionState::Connected
        })
        .await;
    assert_eq!(
        rig.connect_calls(),
        before_move + 1,
        "the SDK's own reconnect is not a new connection"
    );

    // ---- the gateway drops and resumes -------------------------------------------------------------
    // The devserver cuts the socket as a network drop does and keeps the session (#146): the
    // client resumes it, the store sends its op 4 again over the new socket, and the
    // devserver confirms the same connection.
    let session = app.session.gateway.clone();
    assert!(
        matches!(session, GatewayState::Ready { .. }),
        "the gateway is up: {session:?}"
    );
    let gateway = rig.handle.devserver_gateway().expect("the devserver runs");
    let resumes = gateway.resumes();
    rig.drain_applied();
    gateway.drop_connections(true);
    rig.applied("the session is resumed", |event| {
        matches!(event, CoreEvent::Gateway(GatewayEvent::Resumed))
    })
    .await;
    assert!(
        gateway.resumes() > resumes,
        "the client resumed its session"
    );
    let resent = connection_id.clone();
    rig.applied("the server confirms our voice state again", move |event| {
        matches!(event, CoreEvent::Gateway(GatewayEvent::VoiceStateUpdate(state))
            if state.connection_id == resent && state.channel_id == Some(GAMING))
    })
    .await;
    let app = rig
        .wait_for("still in Gaming after the resume", |app| {
            connected_to(app, GAMING) && my_row(app, GAMING).is_some()
        })
        .await;
    assert_eq!(
        app.voice.connection.connection_id(),
        Some(connection_id.as_str())
    );
    assert_eq!(
        rig.connect_calls(),
        before_move + 1,
        "the room stayed up through the gateway's resume"
    );
    assert!(rig.room.is_connected());

    // ---- leave -----------------------------------------------------------------------------------------
    rig.act(UserAction::LeaveVoice).await;
    let app = rig
        .wait_for("out of voice", |app| {
            matches!(app.voice.connection, VoiceConnection::Idle)
                && voice_channel_participants(app, GAMING)
                    .iter()
                    .all(|row| row.user_id != me)
        })
        .await;
    assert!(my_row(&app, HANGOUT).is_none());
    let audio = rig.audio.clone();
    poll("the microphone is released", move || {
        !audio.is_open(Direction::Input)
    })
    .await;
    let room = rig.room.clone();
    poll("the room is left", move || !room.is_connected()).await;
    status
        .until("disconnected after leaving", |status| {
            status.connection_state == VoiceStatusConnectionState::Disconnected
                && !status.connected
                && status.channel.is_none()
        })
        .await;

    rig.handle.shutdown().await;
}

/// Polls `condition` (something outside the store) until it holds.
async fn poll(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + STEP;
    while !condition() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for: {what}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

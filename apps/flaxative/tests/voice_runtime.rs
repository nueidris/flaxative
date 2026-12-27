//! The voice and audio runtime against an in-process `DevServer` playing
//! `fixtures/scenarios/voice.toml`, with the scripted `FakeRoom` and the virtual `NullHost`
//! (the runtime advances its clock in real time). No sound card, no LiveKit server, nothing
//! beyond the loopback interface.

#![cfg(feature = "devserver")]

use std::path::{Path, PathBuf};
use std::time::Duration;

use flaxative::{AppSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::{Direction, NullControl, NullHost};
use flaxative_core::selectors::voice_channel_participants;
use flaxative_core::shell::notif_prefs::sound_volume;
use flaxative_core::shell::{NotificationPrefsAction, NotificationSound, ShellAction};
use flaxative_core::voice::{
    AudioEvent, EditState, LibraryStatus, PREVIEW_CLIP_TAG, SoundBytes, SoundsStatus,
    VoiceConnection, favourite_key,
};
use flaxative_core::{ApiResult, App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;
use flaxative_voice::{FakeCall, FakeRoom, FakeRoomControl};
use fluxer_proto::{EntranceSoundScope, GatewayEvent, Snowflake};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

/// The "Forked" guild of `fixtures/gateway/voice_ready.json`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Its voice channel "Hangout", where ada, grace and hedy are.
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// ada, talking in Hangout on the connection `amber-kestrel`.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const ADA_IDENTITY: &str = "user_1554240000000000002_amber-kestrel";
const ADA_MIC: &str = "TR_ada_mic";
/// The signed-in user, charlie, who owns "Forked".
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// relay, who joins Hangout and plays an entrance sound only when a test asks.
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);
/// Sounds of "Forked": ada's airhorn and charlie's fanfare.
const AIRHORN: Snowflake = Snowflake(1_554_260_000_000_000_101);
const FANFARE: Snowflake = Snowflake(1_554_260_000_000_000_102);
/// Peak of `FakeRoomControl::play_tone`.
const TONE_PEAK: f32 = 8192.0;
const STEP: Duration = Duration::from_secs(30);

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    applied: mpsc::Receiver<CoreEvent>,
    handle: Handle,
    room: FakeRoomControl,
    audio: NullControl,
    _dir: tempfile::TempDir,
}

fn start(record: Option<PathBuf>) -> Rig {
    start_scenario("voice", record)
}

fn start_scenario(scenario: &str, record: Option<PathBuf>) -> Rig {
    let dir = tempfile::tempdir().expect("temp dir");
    let (room, room_control) = FakeRoom::new();
    let (host, audio) = NullHost::new();
    let backend = VoiceBackend::paced_null(room, host, audio.clone());
    let config = Config {
        devserver: Some(scenario.to_owned()),
        record,
        ..Config::default()
    };
    let (events, applied, handle) = Runtime::new(config, Paths::under(&dir.path().join("home")))
        .with_voice_backend(backend)
        .start();
    Rig {
        events,
        applied,
        handle,
        room: room_control,
        audio,
        _dir: dir,
    }
}

async fn wait_for(handle: &Handle, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
    let mut snapshots = handle.snapshots();
    let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
        .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
    AppSnapshot::clone(&snapshot)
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

/// Waits for an applied event that `matches`.
async fn applied(rig: &mut Rig, what: &str, matches: impl Fn(&CoreEvent) -> bool) -> CoreEvent {
    tokio::time::timeout(STEP, async {
        loop {
            let event = rig.applied.recv().await.expect("the runtime is running");
            if matches(&event) {
                return event;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
}

async fn send(rig: &Rig, action: UserAction) {
    rig.events
        .send(CoreEvent::User(action))
        .await
        .expect("the runtime is running");
}

fn logged_in(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. }) && app.guilds.by_id.contains_key(&GUILD)
}

fn connected(app: &App) -> bool {
    matches!(app.voice.connection, VoiceConnection::Connected { .. })
}

/// Logs in and joins Hangout; returns once the room is joined.
async fn join_hangout(rig: &mut Rig) {
    wait_for(&rig.handle, "login and READY", logged_in).await;
    send(
        rig,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    )
    .await;
    wait_for(&rig.handle, "connected to Hangout", connected).await;
}

/// Logs in, switches the bundled sounds off ("Disable all notification sounds") and joins
/// Hangout: no chime of joining, deafening or leaving plays, so the loudspeaker plays only
/// ada. For the tests that measure her tone: under load the mixer can fall behind while a
/// chime plays, and a stall long enough to pass for silence let [`quiet_output`] return in
/// the middle of a chime, which was then mixed into the tone or heard instead (#1547).
async fn join_hangout_without_chimes(rig: &mut Rig) {
    wait_for(&rig.handle, "login and READY", logged_in).await;
    send(
        rig,
        UserAction::Shell(ShellAction::NotificationPrefs(
            NotificationPrefsAction::SetAllSoundsDisabled(true),
        )),
    )
    .await;
    wait_for(&rig.handle, "the bundled sounds are off", |app| {
        sound_volume(&app.machine, NotificationSound::UserJoin).is_none()
    })
    .await;
    join_hangout(rig).await;
}

/// ada is in the room with a microphone track, and this client receives it.
async fn ada_publishes(rig: &Rig) {
    rig.room.add_participant(ADA_IDENTITY);
    rig.room.publish_track(
        ADA_IDENTITY,
        ADA_MIC,
        flaxative_core::voice::TrackSource::Microphone,
    );
    let room = rig.room.clone();
    poll("ada's microphone is subscribed", move || {
        room.is_subscribed(ADA_IDENTITY, ADA_MIC)
    })
    .await;
}

/// Lets the chimes of joining (and whatever else plays) end, then forgets what was played:
/// gives them time to start, then waits until the loudspeaker has played silence for a
/// while (or plays nothing). On a loaded machine a chime can still play past a fixed wait
/// (#1457).
async fn quiet_output(audio: &NullControl) {
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let deadline = tokio::time::Instant::now() + STEP;
    let mut silent_polls = 0;
    while silent_polls < 3 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for: the loudspeaker to go quiet"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
        if peak(&audio.take_output()) < 1.0 {
            silent_polls += 1;
        } else {
            silent_polls = 0;
        }
    }
}

fn peak(samples: &[i16]) -> f32 {
    samples
        .iter()
        .map(|sample| f32::from(*sample).abs())
        .fold(0.0, f32::max)
}

/// Plays ada's tone for 100 ms and returns the peak of what the loudspeaker played.
///
/// A tone the room delivers is read until it has played and the loudspeaker is quiet again
/// (bounded by [`STEP`]): on a loaded machine the frames can take longer than any fixed
/// window to go from the room through the session and the mixer to the loudspeaker (#1457:
/// heard 60–530 ms after a 600 ms window). A dead playback path still reads 0. A tone the
/// room does not deliver (not subscribed) has nothing to wait for: 600 ms are read.
async fn ada_tone_peak(rig: &Rig) -> f32 {
    let delivered = rig.room.play_tone(ADA_IDENTITY, ADA_MIC, 440.0, 10);
    if delivered == 0 {
        tokio::time::sleep(Duration::from_millis(600)).await;
        return peak(&rig.audio.take_output());
    }
    let deadline = tokio::time::Instant::now() + STEP;
    let mut loudest: f32 = 0.0;
    let mut last_sound = None;
    while tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let played = peak(&rig.audio.take_output());
        if played >= 1.0 {
            loudest = loudest.max(played);
            last_sound = Some(tokio::time::Instant::now());
        } else if last_sound.is_some_and(|at| at.elapsed() >= Duration::from_millis(200)) {
            break;
        }
    }
    loudest
}

#[tokio::test(flavor = "multi_thread")]
async fn join_reaches_connected_and_mic_frames_reach_room() {
    let mut rig = start(None);
    rig.audio.set_tone(Some((440.0, 0.3)));
    join_hangout(&mut rig).await;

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
    let frames = rig.room.mic_frames();
    assert!(
        frames
            .iter()
            .all(|frame| frame.channels == 1 && frame.samples.len() == 480),
        "10 ms mono frames"
    );
    rig.handle.shutdown().await;
}

/// Shutting down in a call leaves the room before the runtime ends: the session is not left
/// to leave on a task of its own, which the tokio runtime ending next would cancel halfway,
/// dropping the room's peer connections unclosed (libwebrtc then called into their freed
/// observers: SIGSEGV in `voice_livekit`, CI run 628).
#[tokio::test(flavor = "multi_thread")]
async fn shutdown_in_a_call_leaves_the_room_first() {
    let mut rig = start(None);
    join_hangout_without_chimes(&mut rig).await;
    assert!(rig.room.is_connected());
    // A leave that takes a while, as a real one can (the server is told, the peer
    // connections closed).
    rig.room
        .set_disconnect_delay(Some(Duration::from_millis(500)));

    rig.handle.shutdown().await;

    assert!(
        !rig.room.is_connected(),
        "the room was left before the shutdown returned"
    );
    assert_eq!(
        rig.room
            .calls()
            .iter()
            .filter(|call| **call == FakeCall::Disconnect)
            .count(),
        1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn remote_tone_reaches_mixer_with_user_gain() {
    let mut rig = start(None);
    join_hangout_without_chimes(&mut rig).await;
    ada_publishes(&rig).await;
    send(
        &rig,
        UserAction::SetUserVolume {
            user_id: ADA,
            percent: 50,
        },
    )
    .await;
    quiet_output(&rig.audio).await;

    let played = ada_tone_peak(&rig).await;
    // 50 % is 10^-0.6 on the original's curve.
    let expected = TONE_PEAK * 10f32.powf(-0.6);
    assert!(
        (played - expected).abs() < expected * 0.15,
        "peak {played}, expected about {expected}"
    );
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn deafen_stops_remote_audio() {
    let mut rig = start(None);
    join_hangout_without_chimes(&mut rig).await;
    ada_publishes(&rig).await;
    quiet_output(&rig.audio).await;
    assert!(ada_tone_peak(&rig).await > TONE_PEAK * 0.5, "ada is heard");

    send(&rig, UserAction::ToggleSelfDeaf).await;
    let room = rig.room.clone();
    poll("ada's microphone is unsubscribed", move || {
        !room.is_subscribed(ADA_IDENTITY, ADA_MIC)
    })
    .await;
    assert_eq!(rig.room.mic_muted(), Some(true), "deafening mutes");
    quiet_output(&rig.audio).await;
    assert!(ada_tone_peak(&rig).await < 1.0, "nothing of ada is played");
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn soundboard_event_plays_clip() {
    let mut rig = start(None);
    join_hangout(&mut rig).await;
    // The scenario's own timeline (ada plays the airhorn 4.2 s after READY) is over, and
    // what it played is forgotten.
    tokio::time::sleep(Duration::from_secs(5)).await;
    quiet_output(&rig.audio).await;
    while rig.applied.try_recv().is_ok() {}

    rig.handle
        .voice_script()
        .expect("the devserver runs")
        .trigger("airhorn")
        .expect("the scenario has the airhorn");
    applied(&mut rig, "the sound file", |event| {
        matches!(event, CoreEvent::Api(ApiResult::Media { .. }))
    })
    .await;
    applied(&mut rig, "the end of the clip", |event| {
        matches!(event, CoreEvent::Audio(AudioEvent::ClipFinished { .. }))
    })
    .await;
    assert!(
        peak(&rig.audio.take_output()) > 100.0,
        "the clip was played"
    );
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn status_api_reports_connected_channel() {
    let mut rig = start(None);
    wait_for(&rig.handle, "login and READY", logged_in).await;
    send(&rig, UserAction::SetStatusApiEnabled(true)).await;
    join_hangout(&mut rig).await;
    let app = rig.handle.snapshot();
    let token = app
        .machine
        .settings
        .as_ref()
        .expect("settings are loaded")
        .status_api
        .token
        .clone();
    let addr = rig
        .handle
        .status_api_addr()
        .expect("the status API listens");

    let mut body = String::new();
    let deadline = tokio::time::Instant::now() + STEP;
    while !body.contains("\"connectionState\":\"connected\"") {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the status API never reported the connection: {body}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
        body = get_status(addr, &token).await;
    }
    assert!(body.contains(&HANGOUT.0.to_string()), "{body}");

    // Users with the default avatar get its URL on the status API, which serves it (#889).
    let marker = format!("http://{addr}/avatars/default/");
    let at = body
        .find(&marker)
        .unwrap_or_else(|| panic!("a default-avatar URL: {body}"));
    let url = &body[at..];
    let url = &url[..url.find('"').expect("the URL ends")];
    let path = &url[format!("http://{addr}").len()..];
    let answer = get(addr, path).await;
    assert!(
        answer.starts_with(b"HTTP/1.1 200"),
        "{}",
        String::from_utf8_lossy(&answer[..answer.len().min(200)])
    );
    let png = b"\x89PNG\r\n\x1a\n";
    assert!(
        answer.windows(png.len()).any(|window| window == png),
        "a PNG is served"
    );
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn record_mode_never_contains_token_or_e2ee_key() {
    let dir = tempfile::tempdir().expect("temp dir");
    let record_dir = dir.path().join("record");
    let mut rig = start(Some(record_dir.clone()));
    join_hangout(&mut rig).await;
    rig.handle.shutdown().await;

    let all: String = files_under(&record_dir)
        .into_iter()
        .map(|(_, text)| text)
        .collect();
    assert!(
        all.contains("VOICE_SERVER_UPDATE"),
        "the voice server update"
    );
    assert!(!all.contains("\"token\":\"dev\""), "the voice token");
    assert!(!all.contains("\"e2ee_key\":\""), "an end-to-end key");
    assert!(
        all.contains("\"token\":\"<redacted>\""),
        "the voice token, redacted"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn leaving_stops_capture() {
    let mut rig = start(None);
    join_hangout(&mut rig).await;
    let audio = rig.audio.clone();
    poll("capture runs", move || audio.is_open(Direction::Input)).await;

    send(&rig, UserAction::LeaveVoice).await;
    wait_for(&rig.handle, "out of voice", |app| {
        matches!(app.voice.connection, VoiceConnection::Idle)
    })
    .await;
    let audio = rig.audio.clone();
    poll("the microphone is released", move || {
        !audio.is_open(Direction::Input)
    })
    .await;
    let room = rig.room.clone();
    poll("the room is left", move || !room.is_connected()).await;
    let sent = rig.room.mic_frames().len();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(rig.room.mic_frames().len(), sent, "no frames after leaving");
    rig.handle.shutdown().await;
}

/// `GET /status?token=…` on the status API, raw: the body of the answer.
async fn get_status(addr: std::net::SocketAddr, token: &str) -> String {
    String::from_utf8_lossy(&get(addr, &format!("/status?token={token}")).await).into_owned()
}

/// `GET <path>` on the status API, raw: the whole answer (empty when it cannot connect).
async fn get(addr: std::net::SocketAddr, path: &str) -> Vec<u8> {
    let Ok(mut stream) = tokio::net::TcpStream::connect(addr).await else {
        return Vec::new();
    };
    let request = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    if stream.write_all(request.as_bytes()).await.is_err() {
        return Vec::new();
    }
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer).await;
    answer
}

fn files_under(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(&next).expect("read the record directory") {
            let path = entry.expect("directory entry").path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let bytes = std::fs::read(&path).expect("read a recorded file");
                found.push((path, String::from_utf8_lossy(&bytes).into_owned()));
            }
        }
    }
    found
}

// ---- Soundboard and entrance sounds (Text chat 61) ----------------------------------------

fn media_clip(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/media")
            .join(name),
    )
    .expect("a clip of fixtures/media")
}

/// Joins Hangout, opens the soundboard and waits for the sounds of "Forked"; then lets the
/// scenario's timeline and the joining chimes end, and forgets what was played and applied.
async fn join_with_sounds(rig: &mut Rig) {
    join_hangout(rig).await;
    send(rig, UserAction::OpenSoundboard).await;
    wait_for(&rig.handle, "the sounds of Forked", |app| {
        app.voice
            .soundboard
            .by_guild
            .get(&GUILD)
            .is_some_and(|sounds| sounds.status == SoundsStatus::Loaded)
    })
    .await;
    // The timeline's airhorn plays 4.2 s after READY, and charlie's own entrance sound on
    // joining: both over before the test starts.
    tokio::time::sleep(Duration::from_secs(5)).await;
    quiet_output(&rig.audio).await;
    while rig.applied.try_recv().is_ok() {}
}

/// Whether no applied event matching `matches` arrives within `window`.
async fn none_within(
    rig: &mut Rig,
    window: Duration,
    matches: impl Fn(&CoreEvent) -> bool,
) -> bool {
    tokio::time::timeout(window, async {
        loop {
            let event = rig.applied.recv().await.expect("the runtime is running");
            if matches(&event) {
                return;
            }
        }
    })
    .await
    .is_err()
}

fn is_media(event: &CoreEvent) -> bool {
    matches!(event, CoreEvent::Api(ApiResult::Media { .. }))
}

fn preview_finished(event: &CoreEvent) -> bool {
    matches!(event, CoreEvent::Audio(AudioEvent::ClipFinished { tag }) if *tag == PREVIEW_CLIP_TAG)
}

#[tokio::test(flavor = "multi_thread")]
async fn preview_sound_reaches_the_mixer() {
    let mut rig = start(None);
    join_with_sounds(&mut rig).await;

    send(
        &rig,
        UserAction::PreviewSound {
            guild_id: Some(GUILD),
            sound_id: AIRHORN,
            volume: None,
        },
    )
    .await;
    applied(&mut rig, "the sound file", is_media).await;
    applied(&mut rig, "the end of the preview", preview_finished).await;
    assert!(
        peak(&rig.audio.take_output()) > 100.0,
        "the preview was played"
    );
    // The snapshot that follows the end is published just after it is applied.
    wait_for(&rig.handle, "the preview is over", |app| {
        !app.voice.soundboard.previewing
    })
    .await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn local_preview_plays_bytes_and_stops() {
    let mut rig = start(None);
    wait_for(&rig.handle, "login and READY", logged_in).await;
    quiet_output(&rig.audio).await;

    // A file not uploaded anywhere: nothing is fetched, the bytes play.
    let tada = media_clip("tada.wav");
    send(
        &rig,
        UserAction::PreviewLocalSound {
            bytes: SoundBytes::from(tada),
            content_type: "audio/wav".to_owned(),
            volume: 1.0,
        },
    )
    .await;
    wait_for(&rig.handle, "the preview plays", |app| {
        app.voice.soundboard.previewing
    })
    .await;
    let audio = rig.audio.clone();
    let mut heard = Vec::new();
    poll("the bytes reach the mixer", move || {
        heard.extend(audio.take_output());
        peak(&heard) > 100.0
    })
    .await;

    // Stopped long before its 300 ms are over: the engine ends it and says so.
    send(&rig, UserAction::StopPreview).await;
    applied(&mut rig, "the end of the stopped preview", preview_finished).await;
    wait_for(&rig.handle, "no preview", |app| {
        !app.voice.soundboard.previewing
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    rig.audio.take_output();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        peak(&rig.audio.take_output()) < 1.0,
        "nothing plays after the stop"
    );
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn outline_and_trim_answer_through_the_reader() {
    use flaxative::sound_edit_rt::{AppSoundFiles, OUTLINE_BUCKETS};
    use flaxative_ui::files::{FileError, SoundFileReader};

    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("tada.wav");
    std::fs::write(&path, media_clip("tada.wav")).expect("write the clip");
    let reader = AppSoundFiles::with_paths(Paths::under(&dir.path().join("app")));

    // Reads as `SoundFiles` does, limit included.
    let bytes = reader
        .read(path.clone(), 20 * 1024 * 1024)
        .await
        .expect("read");
    assert_eq!(bytes.as_slice(), media_clip("tada.wav").as_slice());
    assert_eq!(reader.read(path, 10).await, Err(FileError::TooLarge));

    let outline = reader
        .outline(bytes.clone(), Some("audio/wav".to_owned()))
        .await
        .expect("an outline");
    assert_eq!(outline.peaks.len(), OUTLINE_BUCKETS);
    assert!(
        outline.duration.abs_diff(Duration::from_millis(300)) < Duration::from_millis(10),
        "{:?}",
        outline.duration
    );
    assert!(outline.peaks.iter().any(|peak| *peak > 0.0));

    let trimmed = reader
        .trim(
            bytes.clone(),
            Some("audio/wav".to_owned()),
            Duration::from_millis(100)..Duration::from_millis(200),
            true,
        )
        .await
        .expect("a trimmed WAV");
    assert!(trimmed.as_slice().starts_with(b"RIFF"));
    let again = reader.outline(trimmed, None).await.expect("it decodes");
    assert_eq!(again.channels, 1, "mono");
    assert!(
        again.duration.abs_diff(Duration::from_millis(100)) < Duration::from_millis(2),
        "{:?}",
        again.duration
    );

    // Errors are the reader's, nothing of the file in them.
    let garbage = SoundBytes::from(b"not a sound".to_vec());
    assert_eq!(
        reader.outline(garbage.clone(), None).await,
        Err(FileError::Unsupported)
    );
    assert_eq!(
        reader
            .trim(
                bytes,
                None,
                Duration::from_secs(5)..Duration::from_secs(6),
                false
            )
            .await,
        Err(FileError::Unsupported),
        "an empty range"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn custom_notification_sound_import_decodes_before_replace_and_delete_persists() {
    use flaxative::sound_edit_rt::AppSoundFiles;
    use flaxative_platform::CustomNotificationSounds;
    use flaxative_ui::files::{FileError, SoundFileReader};

    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(&dir.path().join("app"));
    let reader = AppSoundFiles::with_paths(paths.clone());
    let sound = NotificationSound::IncomingCall;
    let original = SoundBytes::from(media_clip("tada.wav"));
    reader
        .save_custom_notification_sound(
            sound,
            "ring.wav".to_owned(),
            "audio/wav".to_owned(),
            original.clone(),
        )
        .await
        .expect("decoded custom cue is saved");

    assert_eq!(
        reader
            .save_custom_notification_sound(
                sound,
                "broken.wav".to_owned(),
                "audio/wav".to_owned(),
                SoundBytes::from(b"not audio".to_vec()),
            )
            .await,
        Err(FileError::Unsupported),
        "a bad replacement is rejected before the database write"
    );
    let reloaded = CustomNotificationSounds::open(&paths)
        .expect("durable store reopens")
        .get(sound)
        .expect("cue reads")
        .expect("cue survived failed replacement");
    assert_eq!(reloaded.file_name, "ring.wav");
    assert_eq!(reloaded.bytes, original.as_slice());

    reader
        .delete_custom_notification_sound(sound)
        .await
        .expect("remove cue");
    assert!(
        CustomNotificationSounds::open(&paths)
            .expect("store reopens")
            .get(sound)
            .expect("cue reads")
            .is_none()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn entrance_upload_select_and_join_announces_it() {
    let mut rig = start(None);
    wait_for(&rig.handle, "login and READY", logged_in).await;
    send(&rig, UserAction::LoadEntranceSounds).await;
    wait_for(&rig.handle, "the entrance library", |app| {
        app.voice.entrance_library.status == LibraryStatus::Loaded
    })
    .await;
    let before = rig.handle.snapshot().voice.entrance_library.sounds.len();

    send(
        &rig,
        UserAction::UploadEntranceSound {
            name: "boop".to_owned(),
            bytes: SoundBytes::from(media_clip("blip.wav")),
            select_for: EntranceSoundScope::Guild(GUILD),
        },
    )
    .await;
    let app = wait_for(&rig.handle, "uploaded and selected for Forked", |app| {
        let library = &app.voice.entrance_library;
        library.pending.is_none()
            && library.sounds.len() == before + 1
            && library
                .selections
                .get(&EntranceSoundScope::Guild(GUILD).id())
                .is_some_and(|id| library.sound(*id).is_some_and(|sound| sound.name == "boop"))
    })
    .await;
    let library = &app.voice.entrance_library;
    assert_eq!(library.error, None);
    let boop = library
        .sounds
        .iter()
        .find(|sound| sound.name == "boop")
        .cloned()
        .expect("the new sound");

    // Joining a channel of Forked plays it for everyone there, this client included.
    while rig.applied.try_recv().is_ok() {}
    join_hangout(&mut rig).await;
    let play = applied(&mut rig, "the entrance sound is announced", |event| {
        matches!(event, CoreEvent::Gateway(GatewayEvent::EntranceSoundPlay(play)) if play.user_id == ME)
    })
    .await;
    let CoreEvent::Gateway(GatewayEvent::EntranceSoundPlay(play)) = play else {
        unreachable!();
    };
    assert_eq!(play.channel_id, HANGOUT);
    assert_eq!(play.url, boop.url, "the sound selected for Forked");
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn muted_entrance_user_plays_nothing() {
    let mut rig = start(None);
    join_with_sounds(&mut rig).await;
    let script = rig.handle.voice_script().expect("the devserver runs");
    script.trigger("relay-joins").expect("relay joins");
    wait_for(&rig.handle, "relay in Hangout", |app| {
        app.voice
            .states
            .in_channel(HANGOUT)
            .any(|state| state.user_id == RELAY)
    })
    .await;
    send(
        &rig,
        UserAction::SetEntranceListenerMute {
            user_id: RELAY,
            muted: true,
        },
    )
    .await;
    wait_for(&rig.handle, "relay's entrance muted", |app| {
        app.voice.entrance_listeners.is_muted(RELAY)
    })
    .await;
    // Let relay's join chime end.
    quiet_output(&rig.audio).await;
    while rig.applied.try_recv().is_ok() {}

    script.trigger("relay-entrance").expect("relay's entrance");
    applied(&mut rig, "relay's entrance sound", |event| {
        matches!(event, CoreEvent::Gateway(GatewayEvent::EntranceSoundPlay(play)) if play.user_id == RELAY)
    })
    .await;
    assert!(
        none_within(&mut rig, Duration::from_millis(1500), is_media).await,
        "a muted user's entrance sound is not even fetched"
    );
    assert!(
        peak(&rig.audio.take_output()) < 1.0,
        "nothing of it was played"
    );

    // The control: unmuted, the same step plays.
    send(
        &rig,
        UserAction::SetEntranceListenerMute {
            user_id: RELAY,
            muted: false,
        },
    )
    .await;
    wait_for(&rig.handle, "relay's entrance unmuted", |app| {
        !app.voice.entrance_listeners.is_muted(RELAY)
    })
    .await;
    script.trigger("relay-entrance").expect("relay's entrance");
    applied(&mut rig, "the unmuted entrance sound is fetched", is_media).await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn edit_sound_round_trip_through_gateway_update() {
    let mut rig = start(None);
    join_with_sounds(&mut rig).await;

    // ada's airhorn (📯, 80 %), edited by charlie, who owns the guild.
    send(
        &rig,
        UserAction::EditSound {
            guild_id: GUILD,
            sound_id: AIRHORN,
            name: "horn".to_owned(),
            volume: 0.5,
            emoji: None,
        },
    )
    .await;
    applied(&mut rig, "the server's GUILD_SOUNDBOARD_SOUND_UPDATE", |event| {
        matches!(event, CoreEvent::Gateway(GatewayEvent::GuildSoundboardSoundUpdate(sound)) if sound.sound_id == AIRHORN)
    })
    .await;
    let app = wait_for(&rig.handle, "the edited sound", |app| {
        matches!(app.voice.soundboard.edit, EditState::Idle)
            && app.voice.soundboard.by_guild[&GUILD]
                .sounds
                .iter()
                .any(|sound| sound.sound_id == AIRHORN && sound.name == "horn")
    })
    .await;
    let sound = app.voice.soundboard.by_guild[&GUILD]
        .sounds
        .iter()
        .find(|sound| sound.sound_id == AIRHORN)
        .cloned()
        .expect("the airhorn");
    assert!((sound.volume - 0.5).abs() < 1e-9, "{}", sound.volume);
    assert_eq!(sound.emoji_name, None, "the emoji was removed");
    assert_eq!(sound.emoji_id, None);
    assert_eq!(sound.user_id, Some(ADA), "still ada's sound");
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn soundboard_favourite_star_syncs_through_user_settings() {
    use fluxer_api::ApiClient;
    use fluxer_proto::models::settings::UserSettingsPatch;

    let mut rig = start(None);
    let app = wait_for(&rig.handle, "login and READY", logged_in).await;
    while rig.applied.try_recv().is_ok() {}

    // Two stars in a row: one debounced PATCH carrying both.
    let airhorn = favourite_key(Some(GUILD), AIRHORN);
    let fanfare = favourite_key(Some(GUILD), FANFARE);
    send(&rig, UserAction::ToggleFavouriteSound(airhorn.clone())).await;
    send(&rig, UserAction::ToggleFavouriteSound(fanfare.clone())).await;
    let synced_favourites = |event: &CoreEvent| match event {
        CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(settings)) => settings
            .synced_prefs()
            .ok()
            .map(|prefs| prefs.soundboard_favorites),
        _ => None,
    };
    let echo = applied(&mut rig, "the settings write", |event| {
        synced_favourites(event).is_some()
    })
    .await;
    assert_eq!(
        synced_favourites(&echo),
        Some(vec![airhorn.clone(), fanfare.clone()]),
        "one write with both stars, in order"
    );
    assert!(
        none_within(&mut rig, Duration::from_secs(2), |event| {
            matches!(
                event,
                CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(_))
            )
        })
        .await,
        "no second write"
    );

    // Another session of the account changes the list: it replaces this one's.
    let token = app.session.token().cloned().expect("a token");
    let other = ApiClient::new(app.session.instance.clone(), uuid::Uuid::nil()).with_token(token);
    let mut prefs = rig
        .handle
        .snapshot()
        .session
        .user_settings
        .as_ref()
        .expect("settings")
        .synced_prefs()
        .expect("readable");
    prefs.soundboard_favorites = vec![fanfare.clone()];
    other
        .patch_user_settings(&UserSettingsPatch {
            synced_preferences: Some(Some(prefs.encode())),
            ..UserSettingsPatch::default()
        })
        .await
        .expect("the other session's write");
    wait_for(&rig.handle, "the other session's favourites", |app| {
        app.voice.soundboard.favourites == [fanfare.clone()]
    })
    .await;
    rig.handle.shutdown().await;
}

/// #931: after a LiveKit full reconnect (the SDK drops every remote participant, announces
/// them again with their tracks, then says `Reconnected`) the store subscribes again and
/// the participant is heard.
#[tokio::test(flavor = "multi_thread")]
async fn voices_are_heard_after_a_full_reconnect() {
    let mut rig = start(None);
    join_hangout_without_chimes(&mut rig).await;
    ada_publishes(&rig).await;
    quiet_output(&rig.audio).await;
    assert!(ada_tone_peak(&rig).await > TONE_PEAK * 0.5, "ada is heard");
    // A LiveKit full reconnect: the SDK drops every remote participant, then announces
    // them again, then says Reconnected.
    rig.room.start_reconnect();
    rig.room.remove_participant(ADA_IDENTITY);
    tokio::time::sleep(Duration::from_millis(100)).await;
    rig.room.add_participant(ADA_IDENTITY);
    rig.room.publish_track(
        ADA_IDENTITY,
        ADA_MIC,
        flaxative_core::voice::TrackSource::Microphone,
    );
    rig.room.finish_reconnect();
    let room = rig.room.clone();
    poll("ada's microphone is subscribed again", move || {
        room.is_subscribed(ADA_IDENTITY, ADA_MIC)
    })
    .await;
    quiet_output(&rig.audio).await;
    let peak = ada_tone_peak(&rig).await;
    assert!(
        peak > TONE_PEAK * 0.5,
        "ada is heard after a full reconnect: {peak}"
    );
    rig.handle.shutdown().await;
}

/// #931: a resumed connection keeps every subscription; the participant is heard after each.
#[tokio::test(flavor = "multi_thread")]
async fn voices_are_heard_after_resumed_connections() {
    let mut rig = start(None);
    join_hangout_without_chimes(&mut rig).await;
    ada_publishes(&rig).await;
    quiet_output(&rig.audio).await;
    assert!(ada_tone_peak(&rig).await > TONE_PEAK * 0.5, "ada is heard");
    for _ in 0..3 {
        rig.room.start_reconnect();
        tokio::time::sleep(Duration::from_millis(50)).await;
        rig.room.finish_reconnect();
        tokio::time::sleep(Duration::from_millis(200)).await;
        let peak = ada_tone_peak(&rig).await;
        assert!(
            peak > TONE_PEAK * 0.5,
            "ada is heard after a resume: {peak}"
        );
    }
    rig.handle.shutdown().await;
}

/// #931: voices are heard in every call of a run, through deafening and undeafening in
/// each and leaving and joining again.
#[tokio::test(flavor = "multi_thread")]
async fn voices_are_heard_across_calls_and_deafens() {
    let mut rig = start(None);
    join_hangout_without_chimes(&mut rig).await;
    ada_publishes(&rig).await;
    for cycle in 0..4 {
        quiet_output(&rig.audio).await;
        let peak = ada_tone_peak(&rig).await;
        assert!(peak > TONE_PEAK * 0.5, "call {cycle}: {peak}");
        send(&rig, UserAction::ToggleSelfDeaf).await;
        let room = rig.room.clone();
        poll("deafened", move || {
            !room.is_subscribed(ADA_IDENTITY, ADA_MIC)
        })
        .await;
        send(&rig, UserAction::ToggleSelfDeaf).await;
        let room = rig.room.clone();
        poll("undeafened", move || {
            room.is_subscribed(ADA_IDENTITY, ADA_MIC)
        })
        .await;
        quiet_output(&rig.audio).await;
        let peak = ada_tone_peak(&rig).await;
        assert!(peak > TONE_PEAK * 0.5, "call {cycle}, undeafened: {peak}");
        send(&rig, UserAction::LeaveVoice).await;
        wait_for(&rig.handle, "out of voice", |app| {
            matches!(app.voice.connection, VoiceConnection::Idle)
        })
        .await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        join_hangout(&mut rig).await;
        let room = rig.room.clone();
        poll(
            "ada's microphone is subscribed in the new call",
            move || room.is_subscribed(ADA_IDENTITY, ADA_MIC),
        )
        .await;
    }
    rig.handle.shutdown().await;
}

/// #931: a participant's sound stayed in the mixer for the rest of the run once they had
/// been heard (nothing took it out), so the loudspeaker stayed open after leaving and every
/// identity ever heard stayed in the mix. Leaving takes the room's voices out of the mix,
/// and the loudspeaker closes once nothing else plays.
#[tokio::test(flavor = "multi_thread")]
async fn leaving_takes_the_voices_out_of_the_mix() {
    let mut rig = start(None);
    join_hangout(&mut rig).await;
    ada_publishes(&rig).await;
    quiet_output(&rig.audio).await;
    assert!(ada_tone_peak(&rig).await > TONE_PEAK * 0.5, "ada is heard");

    send(&rig, UserAction::LeaveVoice).await;
    wait_for(&rig.handle, "out of voice", |app| {
        matches!(app.voice.connection, VoiceConnection::Idle)
    })
    .await;
    // The leave chime plays, then the loudspeaker lingers for 2 s.
    let audio = rig.audio.clone();
    poll("the loudspeaker is released", move || {
        !audio.is_open(Direction::Output)
    })
    .await;
    rig.handle.shutdown().await;
}

// ---- Leaving the call stops its clips (#1161) ---------------------------------------------

/// Gaming, the other voice channel of "Forked".
const GAMING: Snowflake = Snowflake(1_554_245_927_860_961_282);

/// How the call is left in [`leaving_cuts_the_calls_clips_short`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leave {
    /// The user hangs up.
    HangUp,
    /// The user moves to another channel of the guild.
    Move,
    /// The media server ends the room.
    RoomEnded,
}

/// When the call is left in [`leaving_cuts_the_calls_clips_short`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum When {
    /// Once both clips are heard.
    Playing,
    /// As soon as the second file is there: the clips may still be being decoded, which
    /// takes long for a 10 s sound in a debug build (and longer on a loaded runner, CI run
    /// 458). A stop then must still stop them.
    FilesThere,
}

/// Polls the loudspeaker until something is heard there; what was heard is taken.
async fn heard(rig: &Rig, what: &str) {
    let audio = rig.audio.clone();
    poll(what, move || peak(&audio.take_output()) > 100.0).await;
}

/// Charlie in Hangout of `soundboard_long`, two 10 s clips on their way: ada's airhorn and
/// relay's entrance sound. Then the call is left `how`, `when`: both clips end at once (the
/// engine reports them finished), and once the chime of leaving has played, nothing more is
/// heard, well before the clips would have ended.
async fn leaving_cuts_the_calls_clips_short(how: Leave, when: When) {
    let mut rig = start_scenario("soundboard_long", None);
    join_hangout(&mut rig).await;
    let script = rig.handle.voice_script().expect("the devserver runs");
    script.trigger("relay-joins").expect("relay joins");
    wait_for(&rig.handle, "relay in Hangout", |app| {
        app.voice
            .states
            .in_channel(HANGOUT)
            .any(|state| state.user_id == RELAY)
    })
    .await;
    quiet_output(&rig.audio).await;
    while rig.applied.try_recv().is_ok() {}

    script.trigger("airhorn").expect("the airhorn");
    applied(&mut rig, "the airhorn's file", is_media).await;
    script.trigger("relay-entrance").expect("relay's entrance");
    applied(&mut rig, "the entrance sound's file", is_media).await;
    if when == When::Playing {
        heard(&rig, "the clips play").await;
    }

    let left = tokio::time::Instant::now();
    match how {
        Leave::HangUp => send(&rig, UserAction::LeaveVoice).await,
        Leave::Move => {
            send(
                &rig,
                UserAction::JoinVoice {
                    guild_id: Some(GUILD),
                    channel_id: GAMING,
                },
            )
            .await;
        }
        Leave::RoomEnded => rig
            .room
            .drop_connection(flaxative_core::voice::DisconnectReason::RoomDeleted),
    }
    let mut finished = 0;
    while finished < 2 {
        applied(&mut rig, "a clip ends", |event| {
            matches!(event, CoreEvent::Audio(AudioEvent::ClipFinished { tag }) if *tag != PREVIEW_CLIP_TAG)
        })
        .await;
        finished += 1;
    }
    assert!(
        left.elapsed() < Duration::from_secs(2),
        "{how:?}, {when:?}: the clips ended {:?} after leaving, not at once",
        left.elapsed()
    );
    if how == Leave::Move {
        wait_for(&rig.handle, "in Gaming", |app| {
            matches!(&app.voice.connection, VoiceConnection::Connected { target, .. } if target.channel_id == GAMING)
        })
        .await;
    }
    // The chime of leaving (or of moving) plays; then nothing, also not a clip that was
    // still being decoded at the stop. The clips would play on for 10 s; the chime is over
    // in about 1 s. Judged on what the loudspeaker played, not on the wall clock: on a
    // loaded machine the engine's worker can fall behind, and the device then plays
    // silence for a while and the rest of the chime after it (#1544: the move chime heard
    // again after 300 ms of silence, or only 1 s after it was asked for). What is heard over
    // the next 4 s of playing is the chime at most, and a little of the ring.
    let chime = match how {
        Leave::Move => flaxative_audio::chime::Chime::UserMove,
        Leave::HangUp | Leave::RoomEnded => flaxative_audio::chime::Chime::VoiceDisconnect,
    };
    let chime = chime.clip().expect("the chime decodes").duration();
    let heard = heard_while_playing(&rig.audio, Duration::from_secs(4)).await;
    assert!(
        heard <= chime + Duration::from_millis(250),
        "{how:?}, {when:?}: {heard:?} heard after leaving, longer than the {chime:?} chime"
    );
    rig.handle.shutdown().await;
}

/// Reads the loudspeaker from now until it has played `span` of audio, or has closed (nothing is
/// left to play), bounded by [`STEP`]: how much of what it played was heard, in 10 ms
/// blocks with a peak of 1 or more. Counted in the device's own time, so that a stretch
/// of silence where the engine fell behind neither ends nor shortens the reading.
async fn heard_while_playing(audio: &NullControl, span: Duration) -> Duration {
    // The virtual loudspeakers are 48 kHz stereo (`NullConfig::default`).
    const SAMPLES_PER_MS: usize = 96;
    const BLOCK: usize = 10 * SAMPLES_PER_MS;
    let wanted = usize::try_from(span.as_millis()).unwrap_or(usize::MAX) * SAMPLES_PER_MS;
    let deadline = tokio::time::Instant::now() + STEP;
    // From now: what was played before is not this reading's.
    audio.take_output();
    let mut played = Vec::new();
    while played.len() < wanted && audio.is_open(Direction::Output) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the loudspeaker did not play {span:?} in time"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
        played.extend(audio.take_output());
    }
    let loud = played
        .chunks(BLOCK)
        .filter(|block| peak(block) >= 1.0)
        .count();
    Duration::from_millis(10 * u64::try_from(loud).unwrap_or(u64::MAX))
}

#[tokio::test(flavor = "multi_thread")]
async fn hanging_up_stops_the_calls_clips() {
    leaving_cuts_the_calls_clips_short(Leave::HangUp, When::Playing).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn moving_stops_the_old_channels_clips() {
    leaving_cuts_the_calls_clips_short(Leave::Move, When::Playing).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn room_ending_stops_the_calls_clips() {
    leaving_cuts_the_calls_clips_short(Leave::RoomEnded, When::Playing).await;
}

/// #1161 on a slow machine: the call is left while the clips are still being decoded.
#[tokio::test(flavor = "multi_thread")]
async fn hanging_up_while_the_clips_are_decoded_stops_them() {
    leaving_cuts_the_calls_clips_short(Leave::HangUp, When::FilesThere).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn moving_while_the_clips_are_decoded_stops_them() {
    leaving_cuts_the_calls_clips_short(Leave::Move, When::FilesThere).await;
}

/// An upstream server (`soundboard_missing`, #1407): the one probe answers 404, the session
/// knows the instance has no soundboard, and nothing the user does afterwards sends a
/// soundboard request (the store starts none, and none fails).
#[tokio::test(flavor = "multi_thread")]
async fn a_server_without_the_soundboard_gets_one_probe_and_nothing_else() {
    let mut rig = start_scenario("soundboard_missing", None);
    applied(&mut rig, "the probe's 404", |event| {
        matches!(
            event,
            CoreEvent::EffectFailed {
                error: flaxative_core::CoreError::Http { status: 404, .. },
                ..
            }
        )
    })
    .await;
    wait_for(&rig.handle, "the soundboard ruled out", |app| {
        app.session.soundboard == flaxative_core::SoundboardSupport::Unsupported
    })
    .await;
    join_hangout(&mut rig).await;
    while rig.applied.try_recv().is_ok() {}
    send(&rig, UserAction::OpenSoundboard).await;
    send(
        &rig,
        UserAction::PlaySound {
            sound_id: AIRHORN,
            source_guild_id: Some(GUILD),
        },
    )
    .await;
    assert!(
        none_within(&mut rig, Duration::from_secs(2), |event| matches!(
            event,
            CoreEvent::EffectFailed { .. }
                | CoreEvent::Api(ApiResult::GuildSounds { .. } | ApiResult::DefaultSounds(_))
        ))
        .await,
        "a soundboard request went out"
    );
    let snapshot = wait_for(&rig.handle, "still in Hangout", connected).await;
    assert!(snapshot.voice.soundboard.by_guild.is_empty());
    assert!(!flaxative_core::selectors::can_use_soundboard(&snapshot));
}

/// The fork server before it advertises the soundboard (`soundboard_unadvertised`): the probe
/// answers 200 and its list is the picker's default sounds.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_does_not_say_is_probed_and_found() {
    let rig = start_scenario("soundboard_unadvertised", None);
    let snapshot = wait_for(&rig.handle, "the soundboard found", |app| {
        app.session.soundboard == flaxative_core::SoundboardSupport::Supported
    })
    .await;
    assert!(logged_in(&snapshot));
}

/// A server that advertises the soundboard: supported from `READY` on, nothing asked.
#[tokio::test(flavor = "multi_thread")]
async fn an_advertising_server_is_supported_at_ready() {
    let mut rig = start_scenario("soundboard_advertised", None);
    let snapshot = wait_for(&rig.handle, "login and READY", logged_in).await;
    assert_eq!(
        snapshot.session.soundboard,
        flaxative_core::SoundboardSupport::Supported
    );
    assert!(
        none_within(&mut rig, Duration::from_millis(500), |event| matches!(
            event,
            CoreEvent::Api(ApiResult::SoundboardProbe { .. })
        ))
        .await,
        "no probe"
    );
}

/// Counts the probe answers and the picker's own default-sound fetches among `event`.
#[derive(Default, Debug)]
struct SoundboardTraffic {
    probes: usize,
    defaults: usize,
    failures: usize,
}

impl SoundboardTraffic {
    fn count(&mut self, event: &CoreEvent) {
        match event {
            CoreEvent::Api(ApiResult::SoundboardProbe { .. }) => self.probes += 1,
            CoreEvent::Api(ApiResult::DefaultSounds(_)) => self.defaults += 1,
            CoreEvent::EffectFailed { .. } => self.failures += 1,
            _ => {}
        }
    }
}

/// Waits for an applied event matching `matches`, counting the soundboard traffic on the way.
async fn applied_counting(
    rig: &mut Rig,
    traffic: &mut SoundboardTraffic,
    what: &str,
    matches: impl Fn(&CoreEvent) -> bool,
) {
    tokio::time::timeout(STEP, async {
        loop {
            let event = rig.applied.recv().await.expect("the runtime is running");
            traffic.count(&event);
            if matches(&event) {
                return;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for: {what}"));
}

fn own_effect(event: &CoreEvent) -> bool {
    matches!(
        event,
        CoreEvent::Gateway(GatewayEvent::VoiceChannelEffectSend(effect))
            if effect.user_id == ME && effect.sound_id == AIRHORN
    )
}

/// The fork server today (`soundboard_unadvertised`, the path real users take): the probe at
/// `READY` finds the soundboard; joining, opening the soundboard and playing a sound work,
/// and the picker does not fetch the default sounds again (the probe's answer is its list).
#[tokio::test(flavor = "multi_thread")]
async fn the_probe_path_plays_a_sound_without_fetching_the_defaults_twice() {
    let mut rig = start_scenario("soundboard_unadvertised", None);
    let mut traffic = SoundboardTraffic::default();
    applied_counting(&mut rig, &mut traffic, "the probe's answer", |event| {
        matches!(event, CoreEvent::Api(ApiResult::SoundboardProbe { .. }))
    })
    .await;
    join_hangout(&mut rig).await;
    send(&rig, UserAction::OpenSoundboard).await;
    applied_counting(&mut rig, &mut traffic, "the sounds of Forked", |event| {
        matches!(event, CoreEvent::Api(ApiResult::GuildSounds { guild_id, .. }) if *guild_id == GUILD)
    })
    .await;
    send(
        &rig,
        UserAction::PlaySound {
            sound_id: AIRHORN,
            source_guild_id: Some(GUILD),
        },
    )
    .await;
    applied_counting(&mut rig, &mut traffic, "the own sound played", own_effect).await;
    assert_eq!(traffic.probes, 1, "{traffic:?}");
    assert_eq!(
        traffic.defaults, 0,
        "no second default-sounds fetch: {traffic:?}"
    );
    let snapshot = rig.handle.snapshot();
    assert!(flaxative_core::selectors::can_use_soundboard(&snapshot));
}

/// A gateway drop mid-call that ends in a new `READY`: the soundboard stays supported in
/// every snapshot on the way (so the button never goes and the popout is not closed), and
/// nothing is asked: a soundboard known to exist is not probed again.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_ready_mid_call_keeps_the_soundboard() {
    let mut rig = start_scenario("soundboard_unadvertised", None);
    wait_for(&rig.handle, "the soundboard found", |app| {
        app.session.soundboard == flaxative_core::SoundboardSupport::Supported
    })
    .await;
    join_hangout(&mut rig).await;
    while rig.applied.try_recv().is_ok() {}

    let mut snapshots = rig.handle.snapshots();
    let watcher = tokio::spawn(async move {
        let mut hidden = 0usize;
        while snapshots.changed().await.is_ok() {
            if !snapshots.borrow().session.soundboard.is_supported() {
                hidden += 1;
            }
        }
        hidden
    });
    let gateway = rig.handle.devserver_gateway().expect("the devserver runs");
    let identified = gateway.identifies();
    gateway.drop_connections(false);
    let mut traffic = SoundboardTraffic::default();
    applied_counting(&mut rig, &mut traffic, "a new READY", |event| {
        matches!(event, CoreEvent::Gateway(GatewayEvent::Ready(_)))
    })
    .await;
    assert!(gateway.identifies() > identified, "a new session");
    // Whatever the READY led to has had time to go out and come back.
    assert!(
        none_within(&mut rig, Duration::from_secs(2), |event| matches!(
            event,
            CoreEvent::Api(ApiResult::SoundboardProbe { .. } | ApiResult::DefaultSounds(_))
        ))
        .await,
        "nothing asked after the new READY"
    );
    assert_eq!(traffic.probes, 0, "{traffic:?}");
    // Whether the voice connection survives a new gateway session is the connection's
    // business; the soundboard's fact does.
    assert!(rig.handle.snapshot().session.soundboard.is_supported());
    watcher.abort();
    let hidden = watcher.await.unwrap_or(0);
    assert_eq!(hidden, 0, "a snapshot without the soundboard");
}

/// A gateway drop mid-call that cannot be resumed (a new session and a new `READY`, as a
/// server rollout or a long network drop gives): the server ends the old session's voice
/// connection, and the client joins Hangout again by itself, on a new connection, the store
/// staying in the call meanwhile (#1410).
#[tokio::test(flavor = "multi_thread")]
async fn a_new_ready_mid_call_keeps_the_call() {
    let mut rig = start(None);
    join_hangout(&mut rig).await;
    let in_hangout = |app: &App| {
        connected(app)
            && matches!(
                &app.voice.connection,
                VoiceConnection::Connected { target, .. } if target.channel_id == HANGOUT
            )
            && app
                .voice
                .states
                .in_channel(HANGOUT)
                .any(|state| state.user_id == ME)
    };
    wait_for(&rig.handle, "in Hangout before the drop", in_hangout).await;
    let gateway = rig.handle.devserver_gateway().expect("the devserver runs");
    let identified = gateway.identifies();
    let calls_before = rig.room.calls().len();
    let old_connection = rig
        .handle
        .snapshot()
        .voice
        .connection
        .connection_id()
        .expect("a connection")
        .to_owned();
    while rig.applied.try_recv().is_ok() {}

    gateway.drop_connections(false);
    applied(&mut rig, "a new READY", |event| {
        matches!(event, CoreEvent::Gateway(GatewayEvent::Ready(_)))
    })
    .await;
    assert!(gateway.identifies() > identified, "a new session");
    wait_for(&rig.handle, "in Hangout after the new READY", in_hangout).await;
    // And it stays there: nothing the new session brings takes the call down later.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let app = rig.handle.snapshot();
    assert!(
        in_hangout(&app),
        "left Hangout after the new READY: {:?}",
        app.voice.connection
    );
    // The server ended the old connection with its session: the client joined again, on a
    // new connection, and the session swapped the room for the new one.
    assert_ne!(
        app.voice.connection.connection_id(),
        Some(old_connection.as_str())
    );
    assert_eq!(
        app.voice
            .states
            .in_channel(HANGOUT)
            .filter(|state| state.user_id == ME)
            .count(),
        1,
        "no stale own connection is listed"
    );
    assert!(rig.room.is_connected());
    let calls = rig.room.calls();
    let after = &calls[calls_before..];
    assert!(
        after
            .iter()
            .any(|call| matches!(call, FakeCall::Connect { .. })),
        "{after:?}"
    );
    rig.handle.shutdown().await;
}

/// The edge proxy answers 502 to every try of the probe at `READY`: unknown, no soundboard.
/// Joining voice asks again and finds it.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_probe_is_asked_again_on_joining_voice() {
    let mut rig = start_scenario("soundboard_flaky", None);
    applied(&mut rig, "the probe's 502", |event| {
        matches!(
            event,
            CoreEvent::EffectFailed {
                error: flaxative_core::CoreError::Http { status: 502, .. },
                ..
            }
        )
    })
    .await;
    let snapshot = rig.handle.snapshot();
    assert_eq!(
        snapshot.session.soundboard,
        flaxative_core::SoundboardSupport::Unknown
    );
    assert!(!flaxative_core::selectors::can_use_soundboard(&snapshot));
    join_hangout(&mut rig).await;
    let snapshot = wait_for(&rig.handle, "the soundboard found on joining", |app| {
        app.session.soundboard == flaxative_core::SoundboardSupport::Supported
    })
    .await;
    assert!(connected(&snapshot) || snapshot.voice.connection.target().is_some());
}

// ---- moves between channels (issue #1540) ---------------------------------------------------

/// charlie's DM with ada in `voice_ready.json`.
const ADA_DM: Snowflake = Snowflake(1_554_246_065_299_914_752);

/// In the room of `channel`, and listed there in the sidebar (own row) and nowhere else.
fn settled_in(app: &App, channel: Snowflake) -> bool {
    let in_room = matches!(
        &app.voice.connection,
        VoiceConnection::Connected { target, .. } if target.channel_id == channel
    );
    let listed = |channel| {
        voice_channel_participants(app, channel)
            .iter()
            .any(|row| row.user_id == ME)
    };
    in_room
        && listed(channel)
        && [HANGOUT, GAMING, ADA_DM]
            .iter()
            .all(|other| *other == channel || !listed(*other))
}

async fn join_channel(rig: &Rig, guild_id: Option<Snowflake>, channel_id: Snowflake) {
    send(
        rig,
        UserAction::JoinVoice {
            guild_id,
            channel_id,
        },
    )
    .await;
}

/// A move to another channel of the same guild ends in that channel's room, with the own row
/// under it, the way the gateway answers it: the connection announced without a channel, then
/// `VOICE_SERVER_UPDATE`, then the state in the new channel. Before the fix the first of those
/// ended the connection and nothing joined the new room.
#[tokio::test(flavor = "multi_thread")]
async fn a_move_within_a_guild_joins_the_new_channel() {
    let mut rig = start(None);
    join_hangout(&mut rig).await;
    wait_for(&rig.handle, "listed in Hangout", |app| {
        settled_in(app, HANGOUT)
    })
    .await;

    join_channel(&rig, Some(GUILD), GAMING).await;
    wait_for(&rig.handle, "in Gaming's room and listed there", |app| {
        settled_in(app, GAMING)
    })
    .await;
    let room = rig.room.clone();
    poll("the room is joined", move || room.is_connected()).await;

    // And back again.
    join_channel(&rig, Some(GUILD), HANGOUT).await;
    wait_for(&rig.handle, "back in Hangout", |app| {
        settled_in(app, HANGOUT)
    })
    .await;
    rig.handle.shutdown().await;
}

/// A move asked for while the first join is still on its way ends in the channel moved to.
/// (The devserver announces a join's state at once, where the gateway waits for the media
/// server: the join given up stays listed in Hangout here, so only Gaming is looked at.)
#[tokio::test(flavor = "multi_thread")]
async fn a_move_while_joining_ends_in_the_channel_moved_to() {
    let rig = start(None);
    wait_for(&rig.handle, "login and READY", logged_in).await;
    join_channel(&rig, Some(GUILD), HANGOUT).await;
    join_channel(&rig, Some(GUILD), GAMING).await;
    wait_for(&rig.handle, "in Gaming's room and listed there", |app| {
        matches!(
            &app.voice.connection,
            VoiceConnection::Connected { target, .. } if target.channel_id == GAMING
        ) && voice_channel_participants(app, GAMING)
            .iter()
            .any(|row| row.user_id == ME)
    })
    .await;
    rig.handle.shutdown().await;
}

/// From a DM call to a guild channel: the call is left, the channel joined.
#[tokio::test(flavor = "multi_thread")]
async fn from_a_dm_call_to_a_guild_channel() {
    let rig = start(None);
    wait_for(&rig.handle, "login and READY", logged_in).await;
    join_channel(&rig, None, ADA_DM).await;
    wait_for(&rig.handle, "in the DM call", |app| settled_in(app, ADA_DM)).await;
    join_channel(&rig, Some(GUILD), GAMING).await;
    wait_for(&rig.handle, "in Gaming's room and listed there", |app| {
        settled_in(app, GAMING)
    })
    .await;
    rig.handle.shutdown().await;
}

/// The move to the server's AFK channel (#1554): with "Gaming" as "Forked"'s AFK channel
/// after 60 s, a client in Hangout that has had no input for longer moves its call there by
/// itself, within one 10 s check, and the devserver lists it in Gaming.
#[tokio::test(flavor = "multi_thread")]
async fn idle_call_moves_to_the_afk_channel() {
    use std::sync::{Arc, Mutex};

    use flaxative::{IdleProbe, InputClock};
    use flaxative_core::admin::{AdminAction, FieldEdit, FormAction, GuildTab};

    let idle = Arc::new(Mutex::new(Duration::ZERO));
    let probe: IdleProbe = {
        let idle = Arc::clone(&idle);
        Arc::new(move || Some(*idle.lock().unwrap()))
    };
    let input: InputClock = Arc::new(|| Duration::ZERO);
    let dir = tempfile::tempdir().expect("temp dir");
    let (room, _room_control) = FakeRoom::new();
    let (host, audio) = NullHost::new();
    let config = Config {
        devserver: Some("voice".to_owned()),
        ..Config::default()
    };
    let (events, _applied, handle) = Runtime::new(config, Paths::under(&dir.path().join("home")))
        .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
        .with_idle(Some(probe), input)
        .with_idle_every(Duration::from_millis(100))
        .start();
    let send = |action: UserAction| {
        let events = events.clone();
        async move {
            events
                .send(CoreEvent::User(action))
                .await
                .expect("the runtime is running");
        }
    };
    wait_for(&handle, "login and READY", logged_in).await;

    // Server settings → Overview: "AFK channel" Gaming, "AFK timeout" 1 minute.
    send(UserAction::Admin(AdminAction::OpenGuildSettings {
        guild_id: GUILD,
        tab: Some(GuildTab::Overview),
    }))
    .await;
    wait_for(&handle, "the overview open", |app| {
        app.admin
            .guild_settings
            .as_ref()
            .is_some_and(|settings| settings.tab == GuildTab::Overview)
    })
    .await;
    for edit in [
        FieldEdit::AfkChannel(Some(GAMING)),
        FieldEdit::AfkTimeout(60),
    ] {
        send(UserAction::Admin(AdminAction::Form(FormAction::Edit(edit)))).await;
    }
    wait_for(&handle, "the overview dirty", |app| {
        app.admin
            .guild_settings
            .as_ref()
            .is_some_and(|settings| settings.overview.dirty())
    })
    .await;
    send(UserAction::Admin(AdminAction::Form(FormAction::Save))).await;
    wait_for(&handle, "the AFK channel saved", |app| {
        let guild = &app.guilds.by_id[&GUILD].guild;
        guild.afk_channel_id == Some(GAMING) && guild.afk_timeout == 60
    })
    .await;

    send(UserAction::JoinVoice {
        guild_id: Some(GUILD),
        channel_id: HANGOUT,
    })
    .await;
    wait_for(&handle, "connected to Hangout", connected).await;
    // Not idle long enough: still in Hangout after more than one check.
    *idle.lock().unwrap() = Duration::from_secs(59);
    tokio::time::sleep(Duration::from_secs(11)).await;
    let app = handle.snapshot();
    assert!(
        matches!(
            &app.voice.connection,
            VoiceConnection::Connected { target, .. } if target.channel_id == HANGOUT
        ),
        "{:?}",
        app.voice.connection
    );

    // Away for longer than the guild's timeout: the next check moves the call.
    *idle.lock().unwrap() = Duration::from_secs(61);
    wait_for(&handle, "in Gaming's room and listed there", |app| {
        matches!(
            &app.voice.connection,
            VoiceConnection::Connected { target, .. } if target.channel_id == GAMING
        ) && voice_channel_participants(app, GAMING)
            .iter()
            .any(|row| row.user_id == ME)
    })
    .await;
    handle.shutdown().await;
}

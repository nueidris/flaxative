//! The live room: subscriptions, per-user volume, speaking and the join and leave sounds
//! (Voice plan, Task 8; spec §5.2 "Subscription policy" through "Chimes"), driven through
//! `App::apply` with the scrubbed fixtures in `fixtures/`.

use std::time::Duration;

use flaxative_core::selectors::{
    is_speaking, self_speaking, voice_channel_participants, voice_ping,
};
use flaxative_core::voice::{
    AudioCommand, AudioEvent, Chime, JOIN_CHIME_WINDOW, ParticipantVolumes, PlaybackSource,
    RTT_HISTORY_LEN, TrackSource, VoiceCommand, VoiceConnection, VoiceEvent, VoiceTarget,
    parse_identity, participant_gain,
};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, PersistOp, PersistResult,
    TimerId, UserAction,
};
use fluxer_proto::{GatewayEvent, Snowflake};
use proptest::prelude::*;
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");

// Ids of `fixtures/gateway/ready.json`.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);

// Not in any fixture.
const BOB: Snowflake = Snowflake(1_554_249_000_000_000_002);
const STAGE: Snowflake = Snowflake(1_554_249_000_000_000_001);

/// The connection id of the `VOICE_SERVER_UPDATE` fixture.
const MINE: &str = "amber-kestrel";
const ADAS: &str = "quiet-otter";
const ADAS_PHONE: &str = "brisk-heron";
const BOBS: &str = "plain-marten";

const HANGOUT_TARGET: VoiceTarget = VoiceTarget {
    guild_id: Some(FORKED),
    channel_id: HANGOUT,
};

/// `d` of a fixture frame.
fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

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

fn audio(app: &mut App, event: AudioEvent) -> Vec<Effect> {
    app.apply(CoreEvent::Audio(event))
}

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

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

/// [`state_json`] with some fields replaced.
fn state_with(
    channel: Option<Snowflake>,
    user: Snowflake,
    connection: &str,
    overrides: Value,
) -> Value {
    let mut state = state_json(channel, user, connection);
    let fields = state.as_object_mut().expect("an object");
    for (key, value) in overrides.as_object().expect("an object") {
        fields.insert(key.clone(), value.clone());
    }
    state
}

fn state_update(app: &mut App, d: Value) -> Vec<Effect> {
    dispatch(app, "VOICE_STATE_UPDATE", d)
}

/// Joins "Hangout" and goes all the way to `Connected` as connection [`MINE`].
fn connect(app: &mut App) {
    user(
        app,
        UserAction::JoinVoice {
            guild_id: HANGOUT_TARGET.guild_id,
            channel_id: HANGOUT_TARGET.channel_id,
        },
    );
    state_update(app, state_json(Some(HANGOUT), CHARLIE, MINE));
    dispatch(app, "VOICE_SERVER_UPDATE", payload(VOICE_SERVER_UPDATE));
    room(app, VoiceEvent::Connected);
    assert!(
        matches!(&app.voice.connection, VoiceConnection::Connected { target, .. } if *target == HANGOUT_TARGET),
        "{:?}",
        app.voice.connection
    );
}

/// A logged-in app, connected to "Hangout", with nobody else in it.
fn connected_app() -> App {
    let mut app = new_app();
    log_in(&mut app);
    connect(&mut app);
    app
}

/// A logged-in app whose settings were loaded (so that changes are saved), connected.
fn connected_app_with_settings(settings: LocalSettings) -> App {
    let mut app = new_app();
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    log_in(&mut app);
    connect(&mut app);
    app
}

fn fresh_settings() -> LocalSettings {
    LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned())
}

/// The LiveKit identity of a connection.
fn identity(user: Snowflake, connection: &str) -> String {
    format!("user_{}_{connection}", user.0)
}

fn joined(app: &mut App, user: Snowflake, connection: &str) -> Vec<Effect> {
    room(
        app,
        VoiceEvent::ParticipantJoined {
            identity: identity(user, connection),
        },
    )
}

fn published(
    app: &mut App,
    user: Snowflake,
    connection: &str,
    sid: &str,
    source: TrackSource,
) -> Vec<Effect> {
    room(
        app,
        VoiceEvent::TrackPublished {
            identity: identity(user, connection),
            sid: sid.to_owned(),
            source,
        },
    )
}

/// A participant joins the room and publishes a microphone; the server announced the
/// connection's voice state first, as it does.
fn enter_with_mic(app: &mut App, user: Snowflake, connection: &str) -> Vec<Effect> {
    state_update(app, state_json(Some(HANGOUT), user, connection));
    joined(app, user, connection);
    published(
        app,
        user,
        connection,
        &format!("TR_mic_{connection}"),
        TrackSource::Microphone,
    )
}

/// `(identity, source, subscribed)` of every `SetSubscribed` among the effects, in order.
fn subscriptions(effects: &[Effect]) -> Vec<(String, TrackSource, bool)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Voice(VoiceCommand::SetSubscribed {
                identity,
                source,
                subscribed,
            }) => Some((identity.clone(), *source, *subscribed)),
            _ => None,
        })
        .collect()
}

/// `(identity, gain)` of every participant `SetGain` among the effects, in order.
fn gains(effects: &[Effect]) -> Vec<(String, f32)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Audio(AudioCommand::SetGain {
                source: PlaybackSource::Participant(identity),
                gain,
            }) => Some((identity.clone(), *gain)),
            _ => None,
        })
        .collect()
}

fn chimes(effects: &[Effect]) -> Vec<Chime> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Audio(AudioCommand::PlayChime(chime)) => Some(*chime),
            _ => None,
        })
        .collect()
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

/// What the microphone track was last told, if anything.
fn mic_muted(effects: &[Effect]) -> Option<bool> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Voice(VoiceCommand::SetMicrophoneMuted(muted)) => Some(*muted),
            _ => None,
        })
        .next_back()
}

fn saved_volumes(effects: &[Effect]) -> Option<ParticipantVolumes> {
    effects.iter().find_map(|effect| match effect {
        Effect::Persist(PersistOp::SaveAccountLocal(settings)) => {
            Some((*settings.participant_volumes).clone())
        }
        _ => None,
    })
}

#[track_caller]
fn assert_close(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() < 1e-4,
        "{actual} is not {expected}"
    );
}

fn mic(identity: String, subscribed: bool) -> (String, TrackSource, bool) {
    (identity, TrackSource::Microphone, subscribed)
}

#[test]
fn mic_track_subscribed_when_not_deaf() {
    let mut app = connected_app();
    state_update(&mut app, state_json(Some(HANGOUT), ADA, ADAS));
    let effects = joined(&mut app, ADA, ADAS);
    assert!(subscriptions(&effects).is_empty(), "{effects:?}");

    let effects = published(&mut app, ADA, ADAS, "TR_mic", TrackSource::Microphone);
    assert_eq!(
        subscriptions(&effects),
        [mic(identity(ADA, ADAS), true)],
        "{effects:?}"
    );
    // The mixer is told how loud the participant is, at the default 100 %.
    let gains = gains(&effects);
    assert_eq!(gains.len(), 1, "{effects:?}");
    assert_eq!(gains[0].0, identity(ADA, ADAS));
    assert_close(gains[0].1, 1.0);

    // The room knows the participant by the user and connection in its identity.
    let participant = app
        .voice
        .live
        .participant(&identity(ADA, ADAS))
        .expect("the participant");
    assert_eq!(participant.user_id, ADA);
    assert_eq!(participant.connection_id, ADAS);
    assert_eq!(participant.tracks.len(), 1);
    assert_eq!(participant.tracks[0].sid, "TR_mic");
    assert_eq!(participant.tracks[0].source, TrackSource::Microphone);
    assert!(!participant.tracks[0].muted);
    assert_eq!(app.voice.live.of_user(ADA).count(), 1);

    // A track published without the participant having been announced is taken as well.
    let effects = published(&mut app, BOB, BOBS, "TR_bob", TrackSource::Microphone);
    assert_eq!(subscriptions(&effects), [mic(identity(BOB, BOBS), true)]);
    assert_eq!(app.voice.live.participants().count(), 2);

    // While deafened, a newly published microphone is not received at all.
    user(&mut app, UserAction::ToggleSelfDeaf);
    let effects = enter_with_mic(&mut app, ADA, ADAS_PHONE);
    assert_eq!(
        subscriptions(&effects),
        [mic(identity(ADA, ADAS_PHONE), false)]
    );

    // This client's own tracks are not something to subscribe to.
    let effects = published(&mut app, CHARLIE, MINE, "TR_own", TrackSource::Microphone);
    assert!(subscriptions(&effects).is_empty(), "{effects:?}");
    assert!(gains_empty(&effects), "{effects:?}");
    assert!(
        app.voice
            .live
            .participant(&identity(CHARLIE, MINE))
            .is_none()
    );
}

fn gains_empty(effects: &[Effect]) -> bool {
    gains(effects).is_empty()
}

#[test]
fn deafen_unsubscribes_all_mics_and_undeafen_resubscribes() {
    let mut app = connected_app();
    enter_with_mic(&mut app, ADA, ADAS);
    enter_with_mic(&mut app, BOB, BOBS);
    published(&mut app, BOB, BOBS, "TR_cam", TrackSource::Camera);

    // Deafening stops receiving every microphone (not merely silences it) and mutes ours.
    let effects = user(&mut app, UserAction::ToggleSelfDeaf);
    assert_eq!(
        subscriptions(&effects),
        [
            mic(identity(ADA, ADAS), false),
            mic(identity(BOB, BOBS), false)
        ],
        "{effects:?}"
    );
    assert_eq!(mic_muted(&effects), Some(true));

    // Nothing changes hands twice.
    let effects = room(&mut app, VoiceEvent::Rtt(Duration::from_millis(20)));
    assert!(subscriptions(&effects).is_empty(), "{effects:?}");

    let effects = user(&mut app, UserAction::ToggleSelfDeaf);
    assert_eq!(
        subscriptions(&effects),
        [
            mic(identity(ADA, ADAS), true),
            mic(identity(BOB, BOBS), true)
        ],
        "{effects:?}"
    );
    assert_eq!(mic_muted(&effects), Some(false));

    // Deafened by a moderator: the same.
    let effects = state_update(
        &mut app,
        state_with(Some(HANGOUT), CHARLIE, MINE, json!({"deaf": true})),
    );
    assert_eq!(
        subscriptions(&effects),
        [
            mic(identity(ADA, ADAS), false),
            mic(identity(BOB, BOBS), false)
        ],
        "{effects:?}"
    );
    let effects = state_update(&mut app, state_json(Some(HANGOUT), CHARLIE, MINE));
    assert_eq!(
        subscriptions(&effects),
        [
            mic(identity(ADA, ADAS), true),
            mic(identity(BOB, BOBS), true)
        ],
        "{effects:?}"
    );

    // After the room connection was restored, the room is told again what to send.
    room(&mut app, VoiceEvent::Reconnecting);
    let effects = room(&mut app, VoiceEvent::Reconnected);
    assert_eq!(
        subscriptions(&effects),
        [
            mic(identity(ADA, ADAS), true),
            mic(identity(BOB, BOBS), true)
        ],
        "{effects:?}"
    );
}

#[test]
fn local_mute_unsubscribes_that_user_only() {
    let mut app = connected_app_with_settings(fresh_settings());
    enter_with_mic(&mut app, ADA, ADAS);
    enter_with_mic(&mut app, ADA, ADAS_PHONE);
    enter_with_mic(&mut app, BOB, BOBS);

    let effects = user(
        &mut app,
        UserAction::SetLocalMute {
            user_id: ADA,
            muted: true,
        },
    );
    // Both of Ada's devices, and nobody else.
    assert_eq!(
        subscriptions(&effects),
        [
            mic(identity(ADA, ADAS_PHONE), false),
            mic(identity(ADA, ADAS), false)
        ],
        "{effects:?}"
    );
    assert!(app.voice.volumes.local_mutes.contains(&ADA));
    let saved = saved_volumes(&effects).expect("the local mute is saved");
    assert!(saved.local_mutes.contains(&ADA));
    assert!(!saved.local_mutes.contains(&BOB));

    // Muting twice changes and writes nothing.
    let effects = user(
        &mut app,
        UserAction::SetLocalMute {
            user_id: ADA,
            muted: true,
        },
    );
    assert!(effects.is_empty(), "{effects:?}");

    // A microphone she publishes while muted stays unreceived.
    room(
        &mut app,
        VoiceEvent::TrackUnpublished {
            identity: identity(ADA, ADAS),
            sid: format!("TR_mic_{ADAS}"),
        },
    );
    let effects = published(&mut app, ADA, ADAS, "TR_mic_2", TrackSource::Microphone);
    assert_eq!(subscriptions(&effects), [mic(identity(ADA, ADAS), false)]);

    // Undeafening does not bring a locally muted user back.
    user(&mut app, UserAction::ToggleSelfDeaf);
    let effects = user(&mut app, UserAction::ToggleSelfDeaf);
    assert_eq!(subscriptions(&effects), [mic(identity(BOB, BOBS), true)]);

    let effects = user(
        &mut app,
        UserAction::SetLocalMute {
            user_id: ADA,
            muted: false,
        },
    );
    assert_eq!(
        subscriptions(&effects),
        [
            mic(identity(ADA, ADAS_PHONE), true),
            mic(identity(ADA, ADAS), true)
        ],
        "{effects:?}"
    );
    assert!(
        saved_volumes(&effects)
            .expect("saved")
            .local_mutes
            .is_empty()
    );
}

#[test]
fn camera_and_screen_tracks_never_subscribed() {
    let mut app = connected_app();
    enter_with_mic(&mut app, ADA, ADAS);
    for (sid, source) in [
        ("TR_cam", TrackSource::Camera),
        ("TR_screen", TrackSource::ScreenShare),
        ("TR_screen_audio", TrackSource::ScreenShareAudio),
        ("TR_other", TrackSource::Unknown),
    ] {
        let effects = published(&mut app, ADA, ADAS, sid, source);
        // The room is told once that the track is not wanted, as the original does.
        assert_eq!(
            subscriptions(&effects),
            [(identity(ADA, ADAS), source, false)],
            "{effects:?}"
        );
        assert!(gains_empty(&effects), "{effects:?}");
    }
    let participant = app
        .voice
        .live
        .participant(&identity(ADA, ADAS))
        .expect("the participant");
    assert_eq!(participant.tracks.len(), 5);

    // Deafening and undeafening, the local mute and a restored connection only ever touch
    // the microphone.
    let mut later = Vec::new();
    later.extend(user(&mut app, UserAction::ToggleSelfDeaf));
    later.extend(user(&mut app, UserAction::ToggleSelfDeaf));
    for muted in [true, false] {
        later.extend(user(
            &mut app,
            UserAction::SetLocalMute {
                user_id: ADA,
                muted,
            },
        ));
    }
    room(&mut app, VoiceEvent::Reconnecting);
    later.extend(room(&mut app, VoiceEvent::Reconnected));
    let later = subscriptions(&later);
    assert_eq!(later.len(), 5, "{later:?}");
    assert!(
        later
            .iter()
            .all(|(_, source, _)| *source == TrackSource::Microphone),
        "{later:?}"
    );
}

#[test]
fn gain_is_curve_times_output_volume() {
    // The original's curve (`boostedVoiceVolumePercentToTrackVolume`) at an output volume
    // of 100 %.
    assert_close(participant_gain(0, 100), 0.0);
    assert_close(participant_gain(50, 100), 0.125);
    assert_close(participant_gain(100, 100), 1.0);
    assert_close(participant_gain(150, 100), 2.0);
    assert_close(participant_gain(200, 100), 4.0);
    // Beyond the slider's range is its end.
    assert_close(participant_gain(255, 100), 4.0);
    // The output volume multiplies in, through the same curve (`composeVoiceVolumeGain`).
    assert_close(participant_gain(150, 50), 2.0 * 0.125);
    assert_close(participant_gain(50, 200), 4.0 * 0.125);
    assert_close(participant_gain(100, 150), 2.0);
    assert_close(participant_gain(200, 0), 0.0);

    let mut app = connected_app_with_settings(fresh_settings());
    enter_with_mic(&mut app, ADA, ADAS);
    enter_with_mic(&mut app, BOB, BOBS);

    let effects = user(
        &mut app,
        UserAction::SetUserVolume {
            user_id: ADA,
            percent: 150,
        },
    );
    let set = gains(&effects);
    assert_eq!(set.len(), 1, "{effects:?}");
    assert_eq!(set[0].0, identity(ADA, ADAS));
    assert_close(set[0].1, 2.0);
    assert_eq!(app.voice.volumes.volume(ADA), 150);
    assert_eq!(app.voice.volumes.volume(BOB), 100);
    assert_eq!(
        saved_volumes(&effects).expect("saved").volumes.get(&ADA),
        Some(&150)
    );

    // The same volume again changes and writes nothing.
    let effects = user(
        &mut app,
        UserAction::SetUserVolume {
            user_id: ADA,
            percent: 150,
        },
    );
    assert!(effects.is_empty(), "{effects:?}");

    // Out of range is the end of the range.
    let effects = user(
        &mut app,
        UserAction::SetUserVolume {
            user_id: BOB,
            percent: 250,
        },
    );
    assert_eq!(app.voice.volumes.volume(BOB), 200);
    assert_close(gains(&effects)[0].1, 4.0);

    let effects = user(
        &mut app,
        UserAction::SetUserVolume {
            user_id: BOB,
            percent: 0,
        },
    );
    assert_close(gains(&effects)[0].1, 0.0);

    // Someone who is not in the room: stored, nothing to tell the mixer.
    let effects = user(
        &mut app,
        UserAction::SetUserVolume {
            user_id: STAGE,
            percent: 50,
        },
    );
    assert!(gains_empty(&effects), "{effects:?}");
    assert!(saved_volumes(&effects).is_some());

    // Another device of Ada's starts at her volume.
    let effects = enter_with_mic(&mut app, ADA, ADAS_PHONE);
    let set = gains(&effects);
    assert_eq!(set.len(), 1, "{effects:?}");
    assert_eq!(set[0].0, identity(ADA, ADAS_PHONE));
    assert_close(set[0].1, 2.0);
}

#[test]
fn volumes_are_loaded_from_the_settings() {
    let mut settings = fresh_settings();
    // A settings file from before voice has neither.
    assert_eq!(*settings.participant_volumes, ParticipantVolumes::default());
    settings.participant_volumes.volumes.insert(ADA, 50);
    // Anything can be written in a file.
    settings.participant_volumes.volumes.insert(BOB, 250);
    settings.participant_volumes.local_mutes.insert(BOB);

    let mut app = connected_app_with_settings(settings);
    assert_eq!(app.voice.volumes.volume(ADA), 50);
    assert_eq!(app.voice.volumes.volume(BOB), 200);
    assert!(app.voice.volumes.is_locally_muted(BOB));

    let effects = enter_with_mic(&mut app, ADA, ADAS);
    assert_eq!(subscriptions(&effects), [mic(identity(ADA, ADAS), true)]);
    assert_close(gains(&effects)[0].1, 0.125);
    let effects = enter_with_mic(&mut app, BOB, BOBS);
    assert_eq!(subscriptions(&effects), [mic(identity(BOB, BOBS), false)]);

    // They belong to the machine: logging out keeps them.
    user(&mut app, UserAction::Logout);
    assert_eq!(app.voice.volumes.volume(ADA), 50);
    assert!(app.voice.volumes.is_locally_muted(BOB));
}

/// A level well above the speaking threshold.
const LOUD: f32 = 0.05;
/// A level below it.
const QUIET: f32 = 0.001;

fn levels(app: &mut App, levels: &[(String, f32)]) {
    let effects = audio(app, AudioEvent::RemoteLevels(levels.to_vec()));
    assert!(effects.is_empty(), "{effects:?}");
}

fn local_level(app: &mut App, rms: f32, gate_open: bool) {
    let effects = audio(
        app,
        AudioEvent::LocalLevel {
            rms,
            gate_open,
            gate: None,
        },
    );
    assert!(effects.is_empty(), "{effects:?}");
}

fn row_speaking(app: &App, connection: &str) -> bool {
    voice_channel_participants(app, HANGOUT)
        .into_iter()
        .find(|row| row.connection_id == connection)
        .expect("a row for the connection")
        .speaking
}

#[test]
fn speaking_is_active_speaker_or_level_and_hidden_when_muted() {
    let mut app = connected_app();
    enter_with_mic(&mut app, ADA, ADAS);
    enter_with_mic(&mut app, BOB, BOBS);
    let ada = identity(ADA, ADAS);
    assert!(!is_speaking(&app, ADA));
    assert!(!row_speaking(&app, ADAS));

    // LiveKit's active speakers.
    room(&mut app, VoiceEvent::ActiveSpeakers(vec![ada.clone()]));
    assert!(is_speaking(&app, ADA));
    assert!(row_speaking(&app, ADAS));
    assert!(!is_speaking(&app, BOB));
    assert!(!row_speaking(&app, BOBS));
    room(&mut app, VoiceEvent::ActiveSpeakers(Vec::new()));
    assert!(!is_speaking(&app, ADA));

    // The local level detector: 30 ms above the threshold to start (the second report at
    // 20 reports a second), 220 ms below it to stop.
    levels(&mut app, &[(ada.clone(), LOUD)]);
    assert!(!is_speaking(&app, ADA));
    levels(&mut app, &[(ada.clone(), LOUD)]);
    assert!(is_speaking(&app, ADA));
    assert!(row_speaking(&app, ADAS));
    for _ in 0..5 {
        levels(&mut app, &[(ada.clone(), QUIET)]);
        assert!(is_speaking(&app, ADA));
    }
    // A report that leaves her out counts as silence.
    levels(&mut app, &[]);
    assert!(!is_speaking(&app, ADA));
    // One loud report between quiet ones is not speech.
    levels(&mut app, &[(ada.clone(), LOUD)]);
    levels(&mut app, &[(ada.clone(), QUIET)]);
    levels(&mut app, &[(ada.clone(), LOUD)]);
    assert!(!is_speaking(&app, ADA));

    // Either is enough, and neither shows while she shows as muted: by herself, by a
    // moderator, or not allowed to speak.
    room(&mut app, VoiceEvent::ActiveSpeakers(vec![ada.clone()]));
    levels(&mut app, &[(ada.clone(), LOUD)]);
    levels(&mut app, &[(ada.clone(), LOUD)]);
    assert!(is_speaking(&app, ADA));
    for flag in ["self_mute", "mute", "suppress"] {
        state_update(
            &mut app,
            state_with(Some(HANGOUT), ADA, ADAS, json!({flag: true})),
        );
        assert!(!is_speaking(&app, ADA), "{flag}");
        assert!(!row_speaking(&app, ADAS), "{flag}");
        state_update(&mut app, state_json(Some(HANGOUT), ADA, ADAS));
        assert!(is_speaking(&app, ADA), "{flag}");
    }

    // One device speaking is the user speaking; the row of the other device stays quiet.
    enter_with_mic(&mut app, ADA, ADAS_PHONE);
    assert!(is_speaking(&app, ADA));
    assert!(row_speaking(&app, ADAS));
    assert!(!row_speaking(&app, ADAS_PHONE));

    // Self: the level of the processed microphone, behind the gate.
    assert!(!self_speaking(&app));
    local_level(&mut app, LOUD, true);
    local_level(&mut app, LOUD, true);
    assert!(self_speaking(&app));
    assert!(is_speaking(&app, CHARLIE));
    assert!(row_speaking(&app, MINE));
    // The room naming this client an active speaker is not what shows it.
    room(
        &mut app,
        VoiceEvent::ActiveSpeakers(vec![identity(CHARLIE, MINE)]),
    );
    // A closed gate is silence, however loud the room is.
    for _ in 0..6 {
        local_level(&mut app, LOUD, false);
    }
    assert!(!self_speaking(&app));
    assert!(!is_speaking(&app, CHARLIE));

    local_level(&mut app, LOUD, true);
    local_level(&mut app, LOUD, true);
    assert!(self_speaking(&app));
    // Muted: not shown, whatever the microphone picks up.
    user(&mut app, UserAction::ToggleSelfMute);
    assert!(!self_speaking(&app));
    assert!(!row_speaking(&app, MINE));
    user(&mut app, UserAction::ToggleSelfMute);
    local_level(&mut app, LOUD, true);
    assert!(self_speaking(&app));
    // Muted by a moderator: the same.
    state_update(
        &mut app,
        state_with(Some(HANGOUT), CHARLIE, MINE, json!({"mute": true})),
    );
    assert!(!self_speaking(&app));
    state_update(&mut app, state_json(Some(HANGOUT), CHARLIE, MINE));

    // Out of the room nobody speaks.
    user(&mut app, UserAction::LeaveVoice);
    assert!(!self_speaking(&app));
    assert!(!is_speaking(&app, ADA));
    assert!(!is_speaking(&app, CHARLIE));
    assert_eq!(app.voice.live.participants().count(), 0);
}

#[test]
fn join_chime_deduplicated_within_2000ms() {
    let mut app = connected_app();
    let session = json!({"session_id": "session-ada"});

    let effects = state_update(
        &mut app,
        state_with(Some(HANGOUT), ADA, ADAS, session.clone()),
    );
    assert_eq!(chimes(&effects), [Chime::UserJoin], "{effects:?}");
    let first = timers(&effects);
    assert_eq!(first.len(), 1, "{effects:?}");
    assert_eq!(first[0].1, Duration::from_millis(2000));
    assert_eq!(first[0].1, JOIN_CHIME_WINDOW);

    // An update that changes the connection in place is not a join.
    let effects = state_update(
        &mut app,
        state_with(
            Some(HANGOUT),
            ADA,
            ADAS,
            json!({"session_id": "session-ada", "self_mute": true}),
        ),
    );
    assert!(chimes(&effects).is_empty(), "{effects:?}");

    // The same gateway session under another connection id: the store drops the first
    // connection (its leave was lost) and the new one chimes.
    let effects = state_update(
        &mut app,
        state_with(Some(HANGOUT), ADA, ADAS_PHONE, session.clone()),
    );
    assert_eq!(chimes(&effects), [Chime::UserJoin], "{effects:?}");
    let second = timers(&effects);
    assert_eq!(second.len(), 1, "{effects:?}");

    // The first connection is announced again within the window: a duplicate.
    let effects = state_update(
        &mut app,
        state_with(Some(HANGOUT), ADA, ADAS, session.clone()),
    );
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    assert!(timers(&effects).is_empty(), "{effects:?}");

    // The window of the first connection passes; that of the second has not.
    let effects = app.apply(CoreEvent::Timer(first[0].0));
    assert!(effects.is_empty(), "{effects:?}");
    let effects = state_update(
        &mut app,
        state_with(Some(HANGOUT), ADA, ADAS_PHONE, session.clone()),
    );
    assert!(chimes(&effects).is_empty(), "{effects:?}");

    // After its window, the first connection chimes again.
    let effects = state_update(&mut app, state_with(Some(HANGOUT), ADA, ADAS, session));
    assert_eq!(chimes(&effects), [Chime::UserJoin], "{effects:?}");

    // Someone joining another channel, and this client's own connection, do not chime.
    let effects = state_update(&mut app, state_json(Some(STAGE), BOB, BOBS));
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    let effects = state_update(
        &mut app,
        state_with(Some(HANGOUT), CHARLIE, MINE, json!({"self_mute": true})),
    );
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    // Coming over from the other channel does.
    let effects = state_update(&mut app, state_json(Some(HANGOUT), BOB, BOBS));
    assert_eq!(chimes(&effects), [Chime::UserJoin], "{effects:?}");

    // Deafened, the sounds still play, as in the original.
    user(&mut app, UserAction::ToggleSelfDeaf);
    let effects = state_update(&mut app, state_json(Some(HANGOUT), BOB, "second-device"));
    assert_eq!(chimes(&effects), [Chime::UserJoin], "{effects:?}");
}

#[test]
fn nobody_chimes_while_this_client_is_not_in_a_room() {
    let mut app = new_app();
    log_in(&mut app);
    let effects = state_update(&mut app, state_json(Some(HANGOUT), ADA, ADAS));
    assert!(effects.is_empty(), "{effects:?}");

    // Joining: those already there are not announced, neither while waiting for the server
    // nor once in the room.
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    );
    let effects = state_update(&mut app, state_json(Some(HANGOUT), BOB, BOBS));
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    state_update(&mut app, state_json(Some(HANGOUT), CHARLIE, MINE));
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    let effects = room(&mut app, VoiceEvent::Connected);
    // This client's own join sound only: those already there are not announced.
    assert_eq!(chimes(&effects), [Chime::UserJoin], "{effects:?}");
    let effects = state_update(
        &mut app,
        state_with(Some(HANGOUT), ADA, ADAS, json!({"self_mute": true})),
    );
    assert!(chimes(&effects).is_empty(), "{effects:?}");

    // After leaving, what happens in the channel is silent again.
    user(&mut app, UserAction::LeaveVoice);
    let effects = state_update(&mut app, state_json(None, ADA, ADAS));
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    let effects = state_update(&mut app, state_json(Some(HANGOUT), ADA, ADAS));
    assert!(chimes(&effects).is_empty(), "{effects:?}");
}

#[test]
fn leave_chime_for_my_channel_only() {
    let mut app = connected_app();
    state_update(&mut app, state_json(Some(HANGOUT), ADA, ADAS));
    state_update(&mut app, state_json(Some(STAGE), BOB, BOBS));

    // Someone leaves another channel.
    let effects = state_update(&mut app, state_json(None, BOB, BOBS));
    assert!(chimes(&effects).is_empty(), "{effects:?}");

    // Someone leaves mine.
    let effects = state_update(&mut app, state_json(None, ADA, ADAS));
    assert_eq!(chimes(&effects), [Chime::UserLeave], "{effects:?}");
    // A leave that is announced twice sounds once.
    let effects = state_update(&mut app, state_json(None, ADA, ADAS));
    assert!(chimes(&effects).is_empty(), "{effects:?}");

    // Coming back right after leaving chimes: the leave ended the duplicate window.
    let effects = state_update(&mut app, state_json(Some(HANGOUT), ADA, ADAS));
    assert_eq!(chimes(&effects), [Chime::UserJoin], "{effects:?}");

    // Moving from my channel to another one is leaving mine.
    let effects = state_update(&mut app, state_json(Some(STAGE), ADA, ADAS));
    assert_eq!(chimes(&effects), [Chime::UserLeave], "{effects:?}");

    // Being moved myself: those I leave behind and those I find make no sound.
    state_update(&mut app, state_json(Some(HANGOUT), BOB, BOBS));
    let effects = state_update(&mut app, state_json(Some(STAGE), CHARLIE, MINE));
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    // From now on "my channel" is the new one.
    let effects = state_update(&mut app, state_json(None, BOB, BOBS));
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    let effects = state_update(&mut app, state_json(None, ADA, ADAS));
    assert_eq!(chimes(&effects), [Chime::UserLeave], "{effects:?}");
}

#[test]
fn malformed_identity_is_ignored() {
    assert_eq!(
        parse_identity("user_1554240000000000002_quiet-otter"),
        Some((ADA, "quiet-otter"))
    );
    // The connection id is everything after the second underscore.
    assert_eq!(parse_identity("user_7_a_b_"), Some((Snowflake(7), "a_b_")));

    let malformed = [
        "",
        "user_",
        "user__x",
        "user_abc_x",
        "user_123",
        "user_123_",
        "user_-5_x",
        "user_+5_x",
        "user_12a_x",
        "bot_123_x",
        "User_123_x",
        " user_123_x",
        "user_99999999999999999999999999_x",
        "user_١٢٣_x",
    ];
    let mut app = connected_app();
    for identity in malformed {
        assert_eq!(parse_identity(identity), None, "{identity:?}");
        let identity = identity.to_owned();
        for event in [
            CoreEvent::Voice(VoiceEvent::ParticipantJoined {
                identity: identity.clone(),
            }),
            CoreEvent::Voice(VoiceEvent::TrackPublished {
                identity: identity.clone(),
                sid: "TR_1".to_owned(),
                source: TrackSource::Microphone,
            }),
            CoreEvent::Voice(VoiceEvent::TrackPublished {
                identity: identity.clone(),
                sid: "TR_2".to_owned(),
                source: TrackSource::Camera,
            }),
            CoreEvent::Voice(VoiceEvent::TrackMuted {
                identity: identity.clone(),
                sid: "TR_1".to_owned(),
                muted: true,
            }),
            CoreEvent::Voice(VoiceEvent::ActiveSpeakers(vec![identity.clone()])),
            CoreEvent::Audio(AudioEvent::RemoteLevels(vec![(identity.clone(), LOUD)])),
            CoreEvent::Audio(AudioEvent::RemoteLevels(vec![(identity.clone(), LOUD)])),
            CoreEvent::Voice(VoiceEvent::TrackUnpublished {
                identity: identity.clone(),
                sid: "TR_1".to_owned(),
            }),
            CoreEvent::Voice(VoiceEvent::ParticipantLeft {
                identity: identity.clone(),
            }),
        ] {
            // Whoever joins is told this client's codecs (`voice_settings.rs`), as the
            // original does for every participant; nothing else comes of it.
            let effects: Vec<Effect> = app
                .apply(event)
                .into_iter()
                .filter(|effect| !matches!(effect, Effect::Voice(VoiceCommand::PublishData { .. })))
                .collect();
            assert!(effects.is_empty(), "{identity:?}: {effects:?}");
            assert_eq!(app.voice.live.participants().count(), 0, "{identity:?}");
        }
    }

    // Events about a well-formed identity the room never announced change nothing either.
    let stranger = identity(BOB, BOBS);
    for event in [
        VoiceEvent::TrackMuted {
            identity: stranger.clone(),
            sid: "TR_1".to_owned(),
            muted: true,
        },
        VoiceEvent::TrackUnpublished {
            identity: stranger.clone(),
            sid: "TR_1".to_owned(),
        },
        VoiceEvent::ActiveSpeakers(vec![stranger.clone()]),
        VoiceEvent::ParticipantLeft {
            identity: stranger.clone(),
        },
    ] {
        let effects = room(&mut app, event);
        assert!(effects.is_empty(), "{effects:?}");
    }
    assert_eq!(app.voice.live.participants().count(), 0);
    assert!(!is_speaking(&app, BOB));
}

#[test]
fn participant_leaving_removes_its_playback_source() {
    let mut app = connected_app();
    enter_with_mic(&mut app, ADA, ADAS);
    let ada = identity(ADA, ADAS);
    room(&mut app, VoiceEvent::ActiveSpeakers(vec![ada.clone()]));
    assert!(is_speaking(&app, ADA));

    let effects = room(
        &mut app,
        VoiceEvent::ParticipantLeft {
            identity: ada.clone(),
        },
    );
    assert!(effects.is_empty(), "{effects:?}");
    assert!(app.voice.live.participant(&ada).is_none());
    assert!(!is_speaking(&app, ADA));

    // Nothing is addressed to the source that is gone.
    let effects = user(
        &mut app,
        UserAction::SetUserVolume {
            user_id: ADA,
            percent: 150,
        },
    );
    assert!(gains_empty(&effects), "{effects:?}");
    let effects = user(&mut app, UserAction::ToggleSelfDeaf);
    assert!(subscriptions(&effects).is_empty(), "{effects:?}");
    user(&mut app, UserAction::ToggleSelfDeaf);

    // Coming back, the participant is set up from scratch.
    let effects = enter_with_mic(&mut app, ADA, ADAS);
    assert_eq!(subscriptions(&effects), [mic(ada.clone(), true)]);
    assert_close(gains(&effects)[0].1, 2.0);

    // A microphone that is unpublished and published again is set up again too.
    let effects = room(
        &mut app,
        VoiceEvent::TrackUnpublished {
            identity: ada.clone(),
            sid: format!("TR_mic_{ADAS}"),
        },
    );
    assert!(effects.is_empty(), "{effects:?}");
    let effects = published(&mut app, ADA, ADAS, "TR_mic_again", TrackSource::Microphone);
    assert_eq!(subscriptions(&effects), [mic(ada.clone(), true)]);
    assert_eq!(gains(&effects).len(), 1);

    // A new room (a fresh `VOICE_SERVER_UPDATE`) starts empty.
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    assert_eq!(app.voice.live.participants().count(), 0);
    room(&mut app, VoiceEvent::Connected);
    let effects = enter_with_mic(&mut app, ADA, ADAS);
    assert_eq!(subscriptions(&effects), [mic(ada, true)]);
}

#[test]
fn track_mute_is_recorded() {
    let mut app = connected_app();
    enter_with_mic(&mut app, ADA, ADAS);
    let ada = identity(ADA, ADAS);
    let effects = room(
        &mut app,
        VoiceEvent::TrackMuted {
            identity: ada.clone(),
            sid: format!("TR_mic_{ADAS}"),
            muted: true,
        },
    );
    assert!(effects.is_empty(), "{effects:?}");
    let participant = app.voice.live.participant(&ada).expect("the participant");
    assert!(participant.tracks[0].muted);
    assert!(!participant.microphone_enabled());

    // Without a voice state to say otherwise, a muted microphone track shows as muted.
    state_update(&mut app, state_json(None, ADA, ADAS));
    room(&mut app, VoiceEvent::ActiveSpeakers(vec![ada.clone()]));
    assert!(!is_speaking(&app, ADA));
    room(
        &mut app,
        VoiceEvent::TrackMuted {
            identity: ada,
            sid: format!("TR_mic_{ADAS}"),
            muted: false,
        },
    );
    assert!(is_speaking(&app, ADA));
}

#[test]
fn ping_is_the_last_rtt_with_a_history_of_60() {
    let mut app = new_app();
    log_in(&mut app);
    assert_eq!(voice_ping(&app), None);
    // A report from a room this client is not in is dropped.
    room(&mut app, VoiceEvent::Rtt(Duration::from_millis(5)));
    assert_eq!(voice_ping(&app), None);

    connect(&mut app);
    assert_eq!(voice_ping(&app), None);
    assert_eq!(RTT_HISTORY_LEN, 60);
    for sample in 1..=70_u64 {
        let effects = room(&mut app, VoiceEvent::Rtt(Duration::from_millis(sample)));
        assert!(effects.is_empty(), "{effects:?}");
    }
    assert_eq!(voice_ping(&app), Some(Duration::from_millis(70)));
    assert_eq!(app.voice.live.rtt(), Some(Duration::from_millis(70)));
    let history: Vec<Duration> = app.voice.live.rtt_history().collect();
    assert_eq!(history.len(), 60);
    assert_eq!(history[0], Duration::from_millis(11));
    assert_eq!(history[59], Duration::from_millis(70));

    user(&mut app, UserAction::LeaveVoice);
    assert_eq!(voice_ping(&app), None);
    assert_eq!(app.voice.live.rtt_history().count(), 0);
}

/// One step of the random walk through the live room.
#[derive(Clone, Debug)]
enum Step {
    Joined(u8),
    Left(u8),
    Published(u8, u8, u8),
    Unpublished(u8, u8),
    Muted(u8, u8, bool),
    Speakers(Vec<u8>),
    Levels(Vec<(u8, bool)>),
    LocalLevel(bool, bool),
    Rtt(u16),
    State(u8, Option<bool>, u8),
    Volume(u8, u8),
    LocalMute(u8, bool),
    Deafen,
    Mute,
    Reconnect,
    Timer(u8),
    Leave,
    Connect,
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        (0_u8..6).prop_map(Step::Joined),
        (0_u8..6).prop_map(Step::Left),
        (0_u8..6, 0_u8..3, 0_u8..5)
            .prop_map(|(who, sid, source)| Step::Published(who, sid, source)),
        (0_u8..6, 0_u8..3).prop_map(|(who, sid)| Step::Unpublished(who, sid)),
        (0_u8..6, 0_u8..3, any::<bool>())
            .prop_map(|(who, sid, muted)| Step::Muted(who, sid, muted)),
        proptest::collection::vec(0_u8..6, 0..4).prop_map(Step::Speakers),
        proptest::collection::vec((0_u8..6, any::<bool>()), 0..4).prop_map(Step::Levels),
        (any::<bool>(), any::<bool>()).prop_map(|(loud, gate)| Step::LocalLevel(loud, gate)),
        any::<u16>().prop_map(Step::Rtt),
        (0_u8..5, proptest::option::of(any::<bool>()), 0_u8..8)
            .prop_map(|(who, channel, flags)| Step::State(who, channel, flags)),
        (0_u8..4, any::<u8>()).prop_map(|(who, percent)| Step::Volume(who, percent)),
        (0_u8..4, any::<bool>()).prop_map(|(who, muted)| Step::LocalMute(who, muted)),
        Just(Step::Deafen),
        Just(Step::Mute),
        Just(Step::Reconnect),
        (0_u8..8).prop_map(Step::Timer),
        Just(Step::Leave),
        Just(Step::Connect),
    ]
}

fn walk_user(index: u8) -> Snowflake {
    [ADA, BOB, STAGE, CHARLIE][usize::from(index % 4)]
}

/// Identities of the walk: a few well-formed ones (this client's own among them) and a
/// malformed one.
fn walk_identity(index: u8) -> String {
    match index {
        0 => identity(ADA, ADAS),
        1 => identity(ADA, ADAS_PHONE),
        2 => identity(BOB, BOBS),
        3 => identity(CHARLIE, MINE),
        4 => identity(CHARLIE, "other-device"),
        _ => "user_x_y".to_owned(),
    }
}

fn walk_connection(index: u8) -> (Snowflake, &'static str) {
    match index {
        0 => (ADA, ADAS),
        1 => (ADA, ADAS_PHONE),
        2 => (BOB, BOBS),
        3 => (CHARLIE, MINE),
        _ => (CHARLIE, "other-device"),
    }
}

fn walk_source(index: u8) -> TrackSource {
    match index {
        0 | 1 => TrackSource::Microphone,
        2 => TrackSource::Camera,
        3 => TrackSource::ScreenShare,
        _ => TrackSource::ScreenShareAudio,
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    /// Whatever the room, the gateway and the user do in whatever order: no panic, and what
    /// the room was told to send matches the policy at every step — a microphone is
    /// received exactly when this client is not deafened and its user is not locally muted,
    /// and nothing else is ever received.
    #[test]
    fn any_event_order_keeps_subscriptions_on_policy(
        steps in proptest::collection::vec(step(), 0..80),
    ) {
        use std::collections::HashMap;

        let mut app = connected_app();
        let mut issued: Vec<TimerId> = Vec::new();
        // What the room was last told per identity and source.
        let mut told: HashMap<(String, TrackSource), bool> = HashMap::new();
        for step in steps {
            let event = match step {
                Step::Joined(who) => CoreEvent::Voice(VoiceEvent::ParticipantJoined {
                    identity: walk_identity(who),
                }),
                Step::Left(who) => CoreEvent::Voice(VoiceEvent::ParticipantLeft {
                    identity: walk_identity(who),
                }),
                Step::Published(who, sid, source) => CoreEvent::Voice(VoiceEvent::TrackPublished {
                    identity: walk_identity(who),
                    sid: format!("TR_{sid}"),
                    source: walk_source(source),
                }),
                Step::Unpublished(who, sid) => CoreEvent::Voice(VoiceEvent::TrackUnpublished {
                    identity: walk_identity(who),
                    sid: format!("TR_{sid}"),
                }),
                Step::Muted(who, sid, muted) => CoreEvent::Voice(VoiceEvent::TrackMuted {
                    identity: walk_identity(who),
                    sid: format!("TR_{sid}"),
                    muted,
                }),
                Step::Speakers(who) => CoreEvent::Voice(VoiceEvent::ActiveSpeakers(
                    who.into_iter().map(walk_identity).collect(),
                )),
                Step::Levels(levels) => CoreEvent::Audio(AudioEvent::RemoteLevels(
                    levels
                        .into_iter()
                        .map(|(who, loud)| (walk_identity(who), if loud { LOUD } else { QUIET }))
                        .collect(),
                )),
                Step::LocalLevel(loud, gate_open) => CoreEvent::Audio(AudioEvent::LocalLevel {
                    rms: if loud { f32::NAN } else { QUIET },
                    gate_open,
                    gate: None,
                }),
                Step::Rtt(ms) => CoreEvent::Voice(VoiceEvent::Rtt(Duration::from_millis(ms.into()))),
                Step::State(who, channel, flags) => {
                    let (user, connection) = walk_connection(who);
                    let channel = channel.map(|mine| if mine { HANGOUT } else { STAGE });
                    let d = state_with(channel, user, connection, json!({
                        "self_mute": flags & 1 != 0,
                        "deaf": flags & 2 != 0,
                        "mute": flags & 4 != 0,
                    }));
                    CoreEvent::Gateway(
                        GatewayEvent::from_dispatch("VOICE_STATE_UPDATE", d).expect("dispatch"),
                    )
                }
                Step::Volume(who, percent) => CoreEvent::User(UserAction::SetUserVolume {
                    user_id: walk_user(who),
                    percent,
                }),
                Step::LocalMute(who, muted) => CoreEvent::User(UserAction::SetLocalMute {
                    user_id: walk_user(who),
                    muted,
                }),
                Step::Deafen => CoreEvent::User(UserAction::ToggleSelfDeaf),
                Step::Mute => CoreEvent::User(UserAction::ToggleSelfMute),
                Step::Reconnect => CoreEvent::Voice(VoiceEvent::Reconnected),
                Step::Timer(index) => {
                    if issued.is_empty() {
                        CoreEvent::Timer(TimerId(u64::from(index)))
                    } else {
                        CoreEvent::Timer(issued[usize::from(index) % issued.len()])
                    }
                }
                Step::Leave => CoreEvent::User(UserAction::LeaveVoice),
                Step::Connect => {
                    connect_quietly(&mut app, &mut told);
                    continue;
                }
            };
            let new_room = matches!(event, CoreEvent::User(UserAction::LeaveVoice));
            let effects = app.apply(event);
            if new_room {
                told.clear();
            }
            issued.extend(timers(&effects).into_iter().map(|(id, _)| id));
            for (identity, source, subscribed) in subscriptions(&effects) {
                prop_assert!(
                    source == TrackSource::Microphone || !subscribed,
                    "{source:?} of {identity} subscribed"
                );
                told.insert((identity, source), subscribed);
            }
            for (_, gain) in gains(&effects) {
                prop_assert!(gain.is_finite() && (0.0..=16.0).contains(&gain), "gain {gain}");
            }

            // The selectors hold up whatever the state.
            let _ = (self_speaking(&app), voice_ping(&app));
            for who in 0..4 {
                let _ = is_speaking(&app, walk_user(who));
            }
            let _ = voice_channel_participants(&app, HANGOUT);
            prop_assert!(app.voice.live.rtt_history().count() <= RTT_HISTORY_LEN);

            let deaf = flaxative_core::effective_deaf(&app);
            for participant in app.voice.live.participants() {
                prop_assert!(parse_identity(&participant.identity).is_some());
                prop_assert_ne!(&participant.identity, &identity(CHARLIE, MINE));
                let has_mic = participant
                    .tracks
                    .iter()
                    .any(|track| track.source == TrackSource::Microphone);
                if has_mic {
                    let wanted = !deaf && !app.voice.volumes.is_locally_muted(participant.user_id);
                    prop_assert_eq!(
                        told.get(&(participant.identity.clone(), TrackSource::Microphone)),
                        Some(&wanted),
                        "{} deaf={}", participant.identity, deaf
                    );
                }
            }
        }
    }

    /// Any text as an identity: no panic, and what parses reads back the same.
    #[test]
    fn any_identity_parses_or_is_refused(text in ".{0,40}", id in any::<u64>(), tail in "[a-z_-]{1,12}") {
        let _ = parse_identity(&text);
        let well_formed = format!("user_{id}_{tail}");
        prop_assert_eq!(parse_identity(&well_formed), Some((Snowflake(id), tail.as_str())));
    }
}

/// Joins "Hangout" again if the walk left voice; a new room starts with nothing told.
fn connect_quietly(
    app: &mut App,
    told: &mut std::collections::HashMap<(String, TrackSource), bool>,
) {
    if !matches!(app.voice.connection, VoiceConnection::Idle) {
        return;
    }
    told.clear();
    user(
        app,
        UserAction::JoinVoice {
            guild_id: HANGOUT_TARGET.guild_id,
            channel_id: HANGOUT_TARGET.channel_id,
        },
    );
    state_update(app, state_json(Some(HANGOUT), CHARLIE, MINE));
    dispatch(app, "VOICE_SERVER_UPDATE", payload(VOICE_SERVER_UPDATE));
    room(app, VoiceEvent::Connected);
}

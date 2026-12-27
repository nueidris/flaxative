//! The voice settings, the capture configuration, push-to-talk, the devices and the codec
//! advertisement (Voice plan, Task 9; spec §5.2 "Codec advertisement" and "Push-to-talk",
//! facts §3, §6 and §8), driven through `App::apply` with the scrubbed fixtures in
//! `fixtures/`.

use std::collections::BTreeSet;
use std::time::Duration;

use flaxative_core::voice::{
    AudioCommand, AudioDevice, AudioDevices, AudioEvent, CaptureConfig, Denoise, DenoiseStatus,
    DeviceId, GateLevel, GateThreshold, NoiseSuppressionBackend, PTT_RELEASE_DELAY_DEFAULT_MS,
    PlaybackSource, StoredValue, TrackSource, TransmitMode, VoiceCommand, VoiceConnection,
    VoiceEvent, VoiceProcessingMode, VoiceSettingChange, VoiceSettings, VoiceTarget,
    capture_config, effective_mute, gate_threshold, gate_threshold_rms, participant_gain,
};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, MachineSettings, PersistOp,
    PersistResult, SettingsTab, TimerId, UserAction,
};
use fluxer_proto::gateway::{Envelope, Opcode};
use fluxer_proto::rtc::{
    CODEC_NEGOTIATION_TOPIC, CodecKind, CodecMessage, CodecName, NegotiationReason, SelectProtocol,
    SessionUpdate,
};
use fluxer_proto::{GatewayEvent, Snowflake};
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

/// The connection id of the `VOICE_SERVER_UPDATE` fixture.
const MINE: &str = "amber-kestrel";
const ADAS: &str = "quiet-otter";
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

fn set(app: &mut App, change: VoiceSettingChange) -> Vec<Effect> {
    user(app, UserAction::SetVoiceSetting(change))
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

fn fresh_settings() -> LocalSettings {
    LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned())
}

fn load(app: &mut App, settings: LocalSettings) -> Vec<Effect> {
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }))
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

/// Joins "Hangout" up to the room being asked for; the effects of the last step.
fn join(app: &mut App) -> Vec<Effect> {
    user(
        app,
        UserAction::JoinVoice {
            guild_id: HANGOUT_TARGET.guild_id,
            channel_id: HANGOUT_TARGET.channel_id,
        },
    );
    dispatch(
        app,
        "VOICE_STATE_UPDATE",
        state_json(Some(HANGOUT), CHARLIE, MINE),
    );
    dispatch(app, "VOICE_SERVER_UPDATE", payload(VOICE_SERVER_UPDATE))
}

/// Joins "Hangout" and goes all the way to `Connected` as connection [`MINE`]; the effects
/// of the room reporting that it is joined.
fn connect(app: &mut App) -> Vec<Effect> {
    join(app);
    let effects = room(app, VoiceEvent::Connected);
    assert!(
        matches!(&app.voice.connection, VoiceConnection::Connected { target, .. } if *target == HANGOUT_TARGET),
        "{:?}",
        app.voice.connection
    );
    effects
}

/// A logged-in app whose settings were loaded (so that changes are saved), not in voice.
fn logged_in_app() -> App {
    let mut app = new_app();
    load(&mut app, fresh_settings());
    log_in(&mut app);
    app
}

/// [`logged_in_app`], connected to "Hangout".
fn connected_app() -> App {
    let mut app = logged_in_app();
    connect(&mut app);
    app
}

/// The LiveKit identity of a connection.
fn identity(user: Snowflake, connection: &str) -> String {
    format!("user_{}_{connection}", user.0)
}

fn saved_settings(effects: &[Effect]) -> Option<&MachineSettings> {
    effects.iter().rev().find_map(|effect| match effect {
        Effect::Persist(PersistOp::SaveMachineSettings(settings)) => Some(settings.as_ref()),
        _ => None,
    })
}

fn audio_commands(effects: &[Effect]) -> Vec<&AudioCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Audio(command) => Some(command),
            _ => None,
        })
        .collect()
}

/// What the microphone track was told, in order.
fn mic_mutes(effects: &[Effect]) -> Vec<bool> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Voice(VoiceCommand::SetMicrophoneMuted(muted)) => Some(*muted),
            _ => None,
        })
        .collect()
}

/// `self_mute` of every op 4 among the effects, in order.
fn announced_mutes(effects: &[Effect]) -> Vec<bool> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendGateway(Envelope {
                op: Opcode::VoiceStateUpdate,
                d,
                ..
            }) => d.as_ref().and_then(|d| d["self_mute"].as_bool()),
            _ => None,
        })
        .collect()
}

/// The timers the effects start: id and delay.
fn timers(effects: &[Effect]) -> Vec<(TimerId, Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

/// The capture configurations the engine is given while capturing, in order.
fn capture_updates(effects: &[Effect]) -> Vec<CaptureConfig> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Audio(AudioCommand::SetCaptureConfig(config)) => Some(*config),
            _ => None,
        })
        .collect()
}

/// The codec advertisements among the effects: every data packet must be one, sent
/// reliably on the negotiation topic.
fn adverts(effects: &[Effect]) -> Vec<SelectProtocol> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Voice(VoiceCommand::PublishData {
                topic,
                payload,
                reliable,
            }) => {
                assert_eq!(topic, CODEC_NEGOTIATION_TOPIC);
                assert!(*reliable, "the advertisement is sent reliably");
                match CodecMessage::parse(payload).expect("a valid codec message") {
                    CodecMessage::SelectProtocol(advert) => Some(advert),
                    other => panic!("not an op 1: {other:?}"),
                }
            }
            _ => None,
        })
        .collect()
}

/// A data packet on the negotiation topic from a participant.
fn data(app: &mut App, from: &str, payload: Vec<u8>) -> Vec<Effect> {
    room(
        app,
        VoiceEvent::Data {
            identity: from.to_owned(),
            topic: CODEC_NEGOTIATION_TOPIC.to_owned(),
            payload,
        },
    )
}

/// The op 1 of another client.
fn their_advert(rtc_connection_id: &str) -> Vec<u8> {
    SelectProtocol::voice_only(rtc_connection_id.to_owned()).encode()
}

/// Gives "Hangout" another bitrate, as a `CHANNEL_UPDATE` does.
fn set_bitrate(app: &mut App, bitrate: Value) -> Vec<Effect> {
    let ready = payload(READY);
    let hangout = HANGOUT.0.to_string();
    let mut channel = ready["guilds"]
        .as_array()
        .expect("guilds")
        .iter()
        .flat_map(|guild| guild["channels"].as_array().expect("channels").iter())
        .find(|channel| channel["id"].as_str() == Some(hangout.as_str()))
        .expect("the Hangout channel")
        .clone();
    channel["guild_id"] = json!(FORKED.0.to_string());
    channel["bitrate"] = bitrate;
    dispatch(app, "CHANNEL_UPDATE", channel)
}

fn device(id: &str, name: &str, is_default: bool) -> AudioDevice {
    AudioDevice {
        id: DeviceId(id.to_owned()),
        name: name.to_owned(),
        is_default,
    }
}

fn devices(inputs: &[&str], outputs: &[&str]) -> AudioDevices {
    let list = |ids: &[&str]| {
        ids.iter()
            .enumerate()
            .map(|(index, id)| device(id, &format!("Device {id}"), index == 0))
            .collect()
    };
    AudioDevices {
        inputs: list(inputs),
        outputs: list(outputs),
    }
}

#[test]
fn defaults_match_the_original() {
    // Facts §8, from the fork's `VoiceSettings.ts` and `InputKeybind.ts`.
    let settings = VoiceSettings::default();
    assert!(settings.input_device.is_system_default());
    assert!(settings.output_device.is_system_default());
    assert!(settings.video_device.is_system_default());
    assert_eq!(settings.input_volume, 100);
    assert_eq!(settings.output_volume, 100);
    assert!(settings.echo_cancellation);
    assert!(settings.auto_gain_control);
    assert_eq!(settings.noise_suppression, None);
    assert_eq!(settings.stereo_microphone, None);
    assert_eq!(settings.processing_mode, VoiceProcessingMode::Voice);
    assert_eq!(settings.vad_threshold, 50);
    assert!(settings.vad_auto_sensitivity);
    assert!(settings.show_connection_avatar_stack);
    assert!(settings.show_connection_id);
    assert!(!settings.show_connection_volume_controls);
    assert!(settings.soundboard_sounds_enabled);
    assert_eq!(settings.soundboard_volume, 100);
    assert!(!settings.prioritize_speaking_participants);
    assert_eq!(settings.transmit_mode, TransmitMode::VoiceActivity);
    assert_eq!(settings.ptt_release_delay_ms, 20);
    assert_eq!(PTT_RELEASE_DELAY_DEFAULT_MS, 20);
    assert_eq!(settings.ptt_key, None);

    // Stored, not used yet.
    let video = &settings.video;
    assert_eq!(video.camera_resolution.as_str(), "medium");
    assert!(video.mirror_camera);
    assert_eq!(video.screenshare_resolution.as_str(), "medium");
    assert_eq!(video.frame_rate, 30);
    assert_eq!(video.streaming_mode.as_str(), "screenshare");
    assert!(!video.hide_stream_preview);
    assert!(!video.mute_stream_audio);
    assert!(video.share_app_audio && video.share_desktop_audio && video.share_device_audio);
    assert_eq!(video.preferred_video_codec.as_str(), "auto");
    assert_eq!(video.preferred_screen_share_codec.as_str(), "auto");
    // #1535: AV1 is allowed by default (the original keeps it an opt-in); H.265 is not.
    assert!(video.screen_share_av1 && !video.screen_share_hevc_opt_in);
    assert_eq!(video.screen_share_bitrate, None);

    // A new installation and a new store start with them.
    assert_eq!(*fresh_settings().voice_settings, settings);
    assert_eq!(new_app().machine.voice.settings, settings);

    // Which is the original's "voice" profile: RNNoise, automatic gate, echo cancellation
    // and automatic gain, one channel, the microphone as it is.
    let app = connected_app();
    assert_eq!(
        capture_config(&app),
        CaptureConfig {
            denoise: Denoise::Rnnoise,
            gate: Some(GateThreshold::Auto),
            auto_gain: true,
            echo_cancellation: true,
            stereo: false,
            input_volume_percent: 100.0,
        }
    );
    assert_eq!(capture_config(&app), CaptureConfig::default());
}

#[test]
fn settings_persist_and_old_files_load() {
    let mut app = new_app();
    load(&mut app, fresh_settings());

    // Every change is written, with the rest of the settings, and only when it changes
    // something.
    let effects = set(&mut app, VoiceSettingChange::OutputVolume(150));
    let saved = saved_settings(&effects).expect("the change is saved");
    assert_eq!(saved.voice_settings.output_volume, 150);
    assert_eq!(app.machine.voice.settings.output_volume, 150);
    let effects = set(&mut app, VoiceSettingChange::OutputVolume(150));
    assert!(saved_settings(&effects).is_none(), "{effects:?}");

    // What the UI sends is brought into range.
    set(&mut app, VoiceSettingChange::InputVolume(250));
    set(&mut app, VoiceSettingChange::VadThreshold(101));
    set(&mut app, VoiceSettingChange::SoundboardVolume(180));
    set(&mut app, VoiceSettingChange::PttReleaseDelayMs(5));
    assert_eq!(app.machine.voice.settings.input_volume, 200);
    assert_eq!(app.machine.voice.settings.vad_threshold, 100);
    assert_eq!(app.machine.voice.settings.soundboard_volume, 100);
    assert_eq!(app.machine.voice.settings.ptt_release_delay_ms, 20);
    set(&mut app, VoiceSettingChange::PttReleaseDelayMs(60_000));
    assert_eq!(app.machine.voice.settings.ptt_release_delay_ms, 2000);

    set(
        &mut app,
        VoiceSettingChange::ProcessingMode(VoiceProcessingMode::Custom),
    );
    set(
        &mut app,
        VoiceSettingChange::NoiseSuppression(Some(NoiseSuppressionBackend::Speex)),
    );
    set(&mut app, VoiceSettingChange::StereoMicrophone(Some(true)));
    set(
        &mut app,
        VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk),
    );
    set(&mut app, VoiceSettingChange::PttKey(Some("F8".to_owned())));
    user(
        &mut app,
        UserAction::SetStreamOutputDevice(Some(DeviceId("hdmi".to_owned()))),
    );
    let effects = user(
        &mut app,
        UserAction::SetInputDevice(DeviceId("usb-mic".to_owned())),
    );
    let saved = saved_settings(&effects)
        .expect("the device is saved")
        .clone();
    assert_eq!(saved.voice_settings.input_device.0, "usb-mic");
    assert_eq!(*saved.voice_settings, app.machine.voice.settings);

    // The next start takes them over.
    let mut next = new_app();
    load(
        &mut next,
        LocalSettings::join(saved.clone(), app.local.clone().expect("loaded")),
    );
    assert_eq!(next.machine.voice.settings, app.machine.voice.settings);
    assert_eq!(next.machine.voice.settings.ptt_key.as_deref(), Some("F8"));
    assert_eq!(
        next.machine.voice.settings.stream_output_device,
        Some(DeviceId("hdmi".to_owned()))
    );

    // The file's side of it: every value under a name, and back.
    let stored = saved.voice_settings.stored();
    let names: BTreeSet<&str> = stored.iter().map(|(name, _)| *name).collect();
    assert_eq!(names.len(), stored.len(), "no name twice");
    assert_eq!(
        VoiceSettings::from_stored(stored.iter().map(|(name, value)| (*name, value.clone()))),
        *saved.voice_settings
    );
    // A choice the user never made is not written, so that the default can still change.
    let defaults = VoiceSettings::default().stored();
    assert!(
        defaults.iter().all(|(name, _)| ![
            "noise_suppression",
            "stereo_microphone",
            "ptt_key",
            "stream_output_device"
        ]
        .contains(name)),
        "{defaults:?}"
    );

    // A file from before the voice settings has none of them: the defaults.
    assert_eq!(VoiceSettings::from_stored([]), VoiceSettings::default());

    // A file edited by hand: unknown names and unusable values are skipped one by one,
    // numbers are brought into range, and the rest is kept.
    let by_hand = VoiceSettings::from_stored([
        ("output_volume", StoredValue::Int(999)),
        ("input_volume", StoredValue::Int(-3)),
        ("vad_threshold", StoredValue::Text("loud".to_owned())),
        ("processing_mode", StoredValue::Text("studio".to_owned())),
        ("noise_suppression", StoredValue::Text("magic".to_owned())),
        ("transmit_mode", StoredValue::Bool(true)),
        ("ptt_release_delay_ms", StoredValue::Int(i64::MAX)),
        ("echo_cancellation", StoredValue::Bool(false)),
        ("video_frame_rate", StoredValue::Int(1000)),
        ("camera_resolution", StoredValue::Text("high".to_owned())),
        ("from_a_newer_version", StoredValue::Bool(true)),
        ("stream_output_device", StoredValue::Int(3)),
    ]);
    assert_eq!(by_hand.stream_output_device, None);
    let empty =
        VoiceSettings::from_stored([("stream_output_device", StoredValue::Text(String::new()))]);
    assert_eq!(empty.stream_output_device, None);
    assert_eq!(by_hand.output_volume, 200);
    assert_eq!(by_hand.input_volume, 0);
    assert_eq!(by_hand.vad_threshold, 50);
    assert_eq!(by_hand.processing_mode, VoiceProcessingMode::Studio);
    assert_eq!(by_hand.noise_suppression, None);
    assert_eq!(by_hand.transmit_mode, TransmitMode::VoiceActivity);
    assert_eq!(by_hand.ptt_release_delay_ms, 2000);
    assert!(!by_hand.echo_cancellation);
    assert_eq!(by_hand.video.frame_rate, 120);
    assert_eq!(by_hand.video.camera_resolution.as_str(), "high");

    // Settings that reach the store out of range (whoever built them) are brought into it.
    let mut odd = fresh_settings();
    odd.voice_settings.output_volume = 255;
    odd.voice_settings.ptt_release_delay_ms = 1;
    let mut app = new_app();
    load(&mut app, odd);
    assert_eq!(app.machine.voice.settings.output_volume, 200);
    assert_eq!(app.machine.voice.settings.ptt_release_delay_ms, 20);
}

/// #1535: AV1 for screen sharing went from an opt-in (off) to on by default. Every profile
/// written before has `screen_share_av1_opt_in = false` only because that was the default, so
/// the setting lives under a new name and the old one is no longer read.
#[test]
fn av1_is_on_by_default_also_for_profiles_with_the_old_opt_in() {
    // Stored under its new name only.
    let stored = VoiceSettings::default().stored();
    assert!(
        stored.contains(&("screen_share_av1", StoredValue::Bool(true))),
        "{stored:?}"
    );
    assert!(
        stored
            .iter()
            .all(|(name, _)| *name != "screen_share_av1_opt_in"),
        "{stored:?}"
    );

    // A profile from before, with the old opt-in off (the old default): AV1 is on.
    let old = VoiceSettings::from_stored([("screen_share_av1_opt_in", StoredValue::Bool(false))]);
    assert!(old.video.screen_share_av1);
    assert_eq!(old, VoiceSettings::default());
    // The old opt-in on says nothing either: on is the default.
    let old_on = VoiceSettings::from_stored([("screen_share_av1_opt_in", StoredValue::Bool(true))]);
    assert!(old_on.video.screen_share_av1);

    // Turned off under the new name: it stays off, whatever the old name says.
    let off = VoiceSettings::from_stored([
        ("screen_share_av1_opt_in", StoredValue::Bool(true)),
        ("screen_share_av1", StoredValue::Bool(false)),
    ]);
    assert!(!off.video.screen_share_av1);
    let off_alone = VoiceSettings::from_stored([("screen_share_av1", StoredValue::Bool(false))]);
    assert!(!off_alone.video.screen_share_av1);

    // The switch turns it off and on, and the choice is saved under the new name.
    let mut app = new_app();
    load(&mut app, fresh_settings());
    let effects = set(&mut app, VoiceSettingChange::ScreenShareAv1(false));
    let saved = saved_settings(&effects).expect("the change is saved");
    assert!(!saved.voice_settings.video.screen_share_av1);
    assert!(
        saved
            .voice_settings
            .stored()
            .contains(&("screen_share_av1", StoredValue::Bool(false)))
    );
    set(&mut app, VoiceSettingChange::ScreenShareAv1(true));
    assert!(app.machine.voice.settings.video.screen_share_av1);
}

#[test]
fn output_volume_scales_every_participant() {
    let mut app = connected_app();
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        state_json(Some(HANGOUT), ADA, ADAS),
    );
    let ada = identity(ADA, ADAS);
    room(
        &mut app,
        VoiceEvent::ParticipantJoined {
            identity: ada.clone(),
        },
    );
    room(
        &mut app,
        VoiceEvent::TrackPublished {
            identity: ada.clone(),
            sid: "TR_mic".to_owned(),
            source: TrackSource::Microphone,
        },
    );

    let effects = set(&mut app, VoiceSettingChange::OutputVolume(50));
    let gains: Vec<&AudioCommand> = audio_commands(&effects);
    assert_eq!(
        gains,
        vec![&AudioCommand::SetGain {
            source: PlaybackSource::Participant(ada),
            gain: participant_gain(100, 50),
        }],
        "{effects:?}"
    );
}

#[test]
fn studio_mode_disables_gate_and_processing() {
    let mut app = connected_app();

    let effects = set(
        &mut app,
        VoiceSettingChange::ProcessingMode(VoiceProcessingMode::Studio),
    );
    let studio = CaptureConfig {
        denoise: Denoise::None,
        gate: None,
        auto_gain: false,
        echo_cancellation: false,
        stereo: false,
        input_volume_percent: 100.0,
    };
    assert_eq!(capture_config(&app), studio);
    // The running capture is told, once.
    assert_eq!(capture_updates(&effects), vec![studio], "{effects:?}");

    // Whatever the single switches say: they belong to the custom mode.
    for change in [
        VoiceSettingChange::EchoCancellation(true),
        VoiceSettingChange::AutoGainControl(true),
        VoiceSettingChange::NoiseSuppression(Some(NoiseSuppressionBackend::Rnnoise)),
        VoiceSettingChange::VadAutoSensitivity(false),
    ] {
        let effects = set(&mut app, change);
        assert!(capture_updates(&effects).is_empty(), "{effects:?}");
    }
    assert_eq!(capture_config(&app), studio);

    // The input volume is not processing: it applies in every mode.
    let effects = set(&mut app, VoiceSettingChange::InputVolume(150));
    assert_eq!(
        capture_updates(&effects),
        vec![CaptureConfig {
            input_volume_percent: 150.0,
            ..studio
        }]
    );
    set(&mut app, VoiceSettingChange::InputVolume(100));

    // "Voice" keeps echo cancellation and RNNoise on whatever the switches say, and takes
    // only the automatic gain from them.
    set(
        &mut app,
        VoiceSettingChange::ProcessingMode(VoiceProcessingMode::Voice),
    );
    set(&mut app, VoiceSettingChange::EchoCancellation(false));
    set(
        &mut app,
        VoiceSettingChange::NoiseSuppression(Some(NoiseSuppressionBackend::None)),
    );
    set(&mut app, VoiceSettingChange::AutoGainControl(false));
    set(&mut app, VoiceSettingChange::VadThreshold(80));
    assert_eq!(
        capture_config(&app),
        CaptureConfig {
            auto_gain: false,
            ..CaptureConfig::default()
        }
    );

    // "Custom" takes every switch.
    set(
        &mut app,
        VoiceSettingChange::ProcessingMode(VoiceProcessingMode::Custom),
    );
    let custom = capture_config(&app);
    assert_eq!(custom.denoise, Denoise::None);
    assert!(!custom.echo_cancellation && !custom.auto_gain);
    match custom.gate {
        Some(GateThreshold::Manual { threshold_rms }) => {
            assert!((threshold_rms - gate_threshold_rms(80)).abs() < 1e-9);
        }
        other => panic!("a manual gate, not {other:?}"),
    }
    set(&mut app, VoiceSettingChange::VadAutoSensitivity(true));
    assert_eq!(capture_config(&app).gate, Some(GateThreshold::Auto));

    // The original's slider: 0.0003 at 0, 0.008 at 50 (logarithmic below), 0.04 at 100.
    assert!((gate_threshold_rms(0) - 0.0003).abs() < 1e-7);
    assert!((gate_threshold_rms(25) - (0.0003_f32 * 0.008).sqrt()).abs() < 1e-7);
    assert!((gate_threshold_rms(50) - 0.008).abs() < 1e-7);
    assert!((gate_threshold_rms(75) - 0.024).abs() < 1e-7);
    assert!((gate_threshold_rms(100) - 0.04).abs() < 1e-7);
    assert!((gate_threshold_rms(255) - 0.04).abs() < 1e-7);

    // A suppression backend the native client does not have is RNNoise.
    for backend in [
        NoiseSuppressionBackend::Standard,
        NoiseSuppressionBackend::Gate,
        NoiseSuppressionBackend::Speex,
        NoiseSuppressionBackend::Gtcrn,
        NoiseSuppressionBackend::Rnnoise,
    ] {
        set(
            &mut app,
            VoiceSettingChange::NoiseSuppression(Some(backend)),
        );
        assert_eq!(
            capture_config(&app).denoise,
            Denoise::Rnnoise,
            "{backend:?}"
        );
        // The choice itself is kept, for the day the backend exists.
        assert_eq!(app.machine.voice.settings.noise_suppression, Some(backend));
    }
    // DeepFilterNet is the client's own (#868): the engine is asked for it.
    set(
        &mut app,
        VoiceSettingChange::NoiseSuppression(Some(NoiseSuppressionBackend::DeepFilter)),
    );
    assert_eq!(capture_config(&app).denoise, Denoise::DeepFilter);
    set(&mut app, VoiceSettingChange::NoiseSuppression(None));
    assert_eq!(capture_config(&app).denoise, Denoise::Rnnoise);
}

#[test]
fn stereo_needs_64kbit_and_non_voice_profile() {
    let mut app = connected_app();
    set(&mut app, VoiceSettingChange::StereoMicrophone(Some(true)));

    // The "voice" profile is mono whatever the user prefers.
    assert!(!capture_config(&app).stereo);

    // Studio at the fixture's 64 kbit/s: two channels, and no gate on them.
    set(
        &mut app,
        VoiceSettingChange::ProcessingMode(VoiceProcessingMode::Studio),
    );
    assert!(capture_config(&app).stereo);
    assert_eq!(capture_config(&app).gate, None);

    // Below 64 kbit/s the channel cannot carry it. The bitrate is read as the original
    // reads it, resolved first (`sendsStereoMicrophone(resolveMicrophoneChannelBitrate)`,
    // #1561): bits per second from 8 kbit/s up, the default 64 kbit/s without one.
    for (bitrate, stereo) in [
        (json!(63_999), false),
        (json!(64_000), true),
        (json!(32), false),
        (json!(64), false),
        (json!(96_000), true),
        (json!(0), true),
        (json!(-5), true),
        (Value::Null, true),
    ] {
        set_bitrate(&mut app, bitrate.clone());
        assert_eq!(capture_config(&app).stereo, stereo, "bitrate {bitrate}");
    }
    set_bitrate(&mut app, json!(64_000));

    // The running capture follows the channel, told once per change.
    let effects = set_bitrate(&mut app, json!(32_000));
    assert_eq!(capture_updates(&effects), vec![capture_config(&app)]);
    assert!(!capture_config(&app).stereo);
    let effects = set_bitrate(&mut app, json!(48_000));
    assert!(capture_updates(&effects).is_empty(), "{effects:?}");
    let effects = set_bitrate(&mut app, json!(64_000));
    assert!(capture_updates(&effects).iter().all(|config| config.stereo));
    assert_eq!(capture_updates(&effects).len(), 1, "{effects:?}");

    // Custom: only with nothing that works on one channel in the way.
    set(
        &mut app,
        VoiceSettingChange::ProcessingMode(VoiceProcessingMode::Custom),
    );
    set(
        &mut app,
        VoiceSettingChange::NoiseSuppression(Some(NoiseSuppressionBackend::None)),
    );
    assert!(!capture_config(&app).stereo, "automatic gain is mono");
    set(&mut app, VoiceSettingChange::AutoGainControl(false));
    set(&mut app, VoiceSettingChange::NoiseSuppression(None));
    assert!(!capture_config(&app).stereo, "RNNoise is mono");
    set(
        &mut app,
        VoiceSettingChange::NoiseSuppression(Some(NoiseSuppressionBackend::None)),
    );
    let config = capture_config(&app);
    // Nothing cancels echo yet (#90), so asking for it takes no channel away.
    assert!(config.echo_cancellation);
    assert!(config.stereo);
    assert_eq!(config.gate, None, "the gate works on one channel");

    // And only if the user asked for it.
    set(&mut app, VoiceSettingChange::StereoMicrophone(Some(false)));
    let config = capture_config(&app);
    assert!(!config.stereo);
    assert!(config.gate.is_some());
    set(&mut app, VoiceSettingChange::StereoMicrophone(None));
    assert!(!capture_config(&app).stereo);

    // Outside a call there is no channel to carry two.
    set(&mut app, VoiceSettingChange::StereoMicrophone(Some(true)));
    assert!(capture_config(&app).stereo);
    user(&mut app, UserAction::LeaveVoice);
    assert!(!capture_config(&app).stereo);
}

#[test]
fn capture_starts_with_the_settings_and_follows_them() {
    let mut app = logged_in_app();
    set(&mut app, VoiceSettingChange::InputVolume(150));
    set(&mut app, VoiceSettingChange::AutoGainControl(false));
    // Nothing captures: nothing to tell.
    let expected = CaptureConfig {
        auto_gain: false,
        input_volume_percent: 150.0,
        ..CaptureConfig::default()
    };

    let effects = connect(&mut app);
    assert!(
        audio_commands(&effects).contains(&&AudioCommand::StartCapture(expected)),
        "{effects:?}"
    );
    assert!(capture_updates(&effects).is_empty(), "{effects:?}");

    // A setting that does not touch the microphone tells the engine nothing.
    let effects = set(&mut app, VoiceSettingChange::SoundboardVolume(40));
    assert!(audio_commands(&effects).is_empty(), "{effects:?}");

    let effects = set(&mut app, VoiceSettingChange::AutoGainControl(true));
    assert_eq!(
        capture_updates(&effects),
        vec![CaptureConfig {
            auto_gain: true,
            ..expected
        }]
    );
}

/// Push-to-talk on `F8` with this release delay.
fn enable_ptt(app: &mut App, release_delay_ms: u16) -> Vec<Effect> {
    set(app, VoiceSettingChange::PttKey(Some("F8".to_owned())));
    set(app, VoiceSettingChange::PttReleaseDelayMs(release_delay_ms));
    set(
        app,
        VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk),
    )
}

fn key(app: &mut App, down: bool) -> Vec<Effect> {
    user(app, UserAction::PttKey { down })
}

#[test]
fn ptt_mutes_until_key_down_and_releases_after_delay() {
    let mut app = connected_app();
    assert!(!effective_mute(&app));

    // Switching to push-to-talk mutes: the track, and what the others are shown. The gate
    // is for voice activity.
    let effects = enable_ptt(&mut app, 250);
    assert_eq!(mic_mutes(&effects), vec![true], "{effects:?}");
    assert_eq!(announced_mutes(&effects), vec![true], "{effects:?}");
    assert!(effective_mute(&app));
    assert_eq!(capture_config(&app).gate, None);
    assert_eq!(capture_updates(&effects).len(), 1, "{effects:?}");
    // The user's own switch is not touched: it is what voice activity goes back to.
    assert!(!app.machine.voice.local.self_mute);
    assert!(saved_settings(&effects).is_some_and(|saved| !saved.voice.self_mute));

    // Key down: live at once.
    let effects = key(&mut app, true);
    assert_eq!(mic_mutes(&effects), vec![false], "{effects:?}");
    assert_eq!(announced_mutes(&effects), vec![false], "{effects:?}");
    assert!(!effective_mute(&app));
    assert!(app.machine.voice.transmit.held());
    // The key repeats while held: nothing new.
    let effects = key(&mut app, true);
    assert!(effects.is_empty(), "{effects:?}");

    // Key up: still live for the release delay.
    let effects = key(&mut app, false);
    let started = timers(&effects);
    assert_eq!(started.len(), 1, "{effects:?}");
    let (release, delay) = started[0];
    assert_eq!(delay, Duration::from_millis(250));
    assert!(mic_mutes(&effects).is_empty(), "{effects:?}");
    assert!(!effective_mute(&app));

    // Pressed again within the delay: the release is called off.
    key(&mut app, true);
    let effects = app.apply(CoreEvent::Timer(release));
    assert!(effects.is_empty(), "{effects:?}");
    assert!(!effective_mute(&app));

    // Released for good: muted when the delay has passed.
    let effects = key(&mut app, false);
    let (release, _) = timers(&effects)[0];
    let effects = app.apply(CoreEvent::Timer(release));
    assert_eq!(mic_mutes(&effects), vec![true], "{effects:?}");
    assert_eq!(announced_mutes(&effects), vec![true], "{effects:?}");
    assert!(effective_mute(&app));
    assert!(!app.machine.voice.transmit.held());

    // A key held while the window loses focus is never seen going up: it counts as
    // released.
    key(&mut app, true);
    let effects = user(&mut app, UserAction::WindowFocus(false));
    let (release, _) = timers(&effects)[0];
    app.apply(CoreEvent::Timer(release));
    assert!(effective_mute(&app));

    // The user's own mute wins over the key.
    user(&mut app, UserAction::ToggleSelfMute);
    let effects = key(&mut app, true);
    assert!(mic_mutes(&effects).is_empty(), "{effects:?}");
    assert!(announced_mutes(&effects).is_empty(), "{effects:?}");
    assert!(effective_mute(&app));
    user(&mut app, UserAction::ToggleSelfMute);
    assert!(!effective_mute(&app), "the key is still down");
    let effects = key(&mut app, false);
    let (release, _) = timers(&effects)[0];
    app.apply(CoreEvent::Timer(release));
    assert!(effective_mute(&app));

    // Joining in push-to-talk mode starts muted and says so.
    user(&mut app, UserAction::LeaveVoice);
    let mut joining = Vec::new();
    joining.extend(user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: HANGOUT_TARGET.guild_id,
            channel_id: HANGOUT_TARGET.channel_id,
        },
    ));
    assert_eq!(announced_mutes(&joining), vec![true], "{joining:?}");
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        state_json(Some(HANGOUT), CHARLIE, MINE),
    );
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    let effects = room(&mut app, VoiceEvent::Connected);
    assert_eq!(mic_mutes(&effects), vec![true], "{effects:?}");

    // The delay stays within 20–2000 ms.
    set(&mut app, VoiceSettingChange::PttReleaseDelayMs(0));
    key(&mut app, true);
    let effects = key(&mut app, false);
    assert_eq!(timers(&effects)[0].1, Duration::from_millis(20));
}

#[test]
fn ptt_ignored_in_voice_activity_mode() {
    let mut app = connected_app();
    set(&mut app, VoiceSettingChange::PttKey(Some("F8".to_owned())));

    // Voice activity: the key means nothing.
    for down in [true, false, true] {
        let effects = key(&mut app, down);
        assert!(mic_mutes(&effects).is_empty(), "{effects:?}");
        assert!(announced_mutes(&effects).is_empty(), "{effects:?}");
        assert!(!effective_mute(&app));
    }
    key(&mut app, false);
    assert_eq!(capture_config(&app).gate, Some(GateThreshold::Auto));

    // Push-to-talk without a key would mute for good: it stays voice activity, as in the
    // original.
    set(&mut app, VoiceSettingChange::PttKey(None));
    let effects = set(
        &mut app,
        VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk),
    );
    assert!(mic_mutes(&effects).is_empty(), "{effects:?}");
    assert!(!effective_mute(&app));

    // With a key it applies.
    let effects = set(&mut app, VoiceSettingChange::PttKey(Some("F8".to_owned())));
    assert_eq!(mic_mutes(&effects), vec![true], "{effects:?}");

    // Studio mode transmits everything: no push-to-talk either.
    let effects = set(
        &mut app,
        VoiceSettingChange::ProcessingMode(VoiceProcessingMode::Studio),
    );
    assert_eq!(mic_mutes(&effects), vec![false], "{effects:?}");
    assert!(!effective_mute(&app));
    set(
        &mut app,
        VoiceSettingChange::ProcessingMode(VoiceProcessingMode::Voice),
    );

    // Back to voice activity while the key is down: unmuted, and the key forgotten, so
    // that the next switch to push-to-talk starts muted.
    key(&mut app, true);
    let effects = set(
        &mut app,
        VoiceSettingChange::TransmitMode(TransmitMode::VoiceActivity),
    );
    assert!(mic_mutes(&effects).is_empty(), "{effects:?}");
    assert!(!effective_mute(&app));
    assert_eq!(capture_config(&app).gate, Some(GateThreshold::Auto));
    let effects = set(
        &mut app,
        VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk),
    );
    assert_eq!(mic_mutes(&effects), vec![true], "{effects:?}");
}

#[test]
fn advert_on_connect_participant_join_and_reconnect() {
    let mut app = logged_in_app();

    // Nothing before the room is there.
    let effects = join(&mut app);
    assert!(adverts(&effects).is_empty(), "{effects:?}");
    assert_eq!(app.voice.advert.rtc_connection_id(), None);

    // On connect, in the same step: the others wait 3000 ms at most before they take this
    // client for one that cannot decode anything.
    let effects = room(&mut app, VoiceEvent::Connected);
    let sent = adverts(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    let advert = &sent[0];
    let rtc_id = advert.rtc_connection_id.clone().expect("a connection id");
    assert_eq!(*advert, SelectProtocol::voice_only(rtc_id.clone()));
    assert_eq!(app.voice.advert.rtc_connection_id(), Some(rtc_id.as_str()));
    // `rtc_<uuid>`.
    let uuid = rtc_id.strip_prefix("rtc_").expect("the rtc_ prefix");
    assert_eq!(uuid.len(), 36);
    assert_eq!(Uuid::parse_str(uuid).expect("a UUID").get_version_num(), 4);
    // Opus both ways, no video codec either way.
    for codec in &advert.codecs {
        match codec.kind {
            CodecKind::Audio => {
                assert_eq!(codec.name, CodecName::Opus);
                assert!(codec.encode && codec.decode);
            }
            CodecKind::Video => assert!(!codec.encode && !codec.decode, "{codec:?}"),
        }
    }
    assert_eq!(advert.codecs.len(), 6);

    // For each participant that joins, with the same id.
    for (who, connection) in [(ADA, ADAS), (BOB, BOBS)] {
        let effects = room(
            &mut app,
            VoiceEvent::ParticipantJoined {
                identity: identity(who, connection),
            },
        );
        assert_eq!(
            adverts(&effects),
            vec![SelectProtocol::voice_only(rtc_id.clone())],
            "{effects:?}"
        );
    }
    // A participant that is no user's connection (a recorder, say) decides about codecs
    // like any other.
    let effects = room(
        &mut app,
        VoiceEvent::ParticipantJoined {
            identity: "egress-1".to_owned(),
        },
    );
    assert_eq!(adverts(&effects).len(), 1, "{effects:?}");
    // The room reporting this client itself is not a join.
    let effects = room(
        &mut app,
        VoiceEvent::ParticipantJoined {
            identity: identity(CHARLIE, MINE),
        },
    );
    assert!(adverts(&effects).is_empty(), "{effects:?}");

    // Nothing for what is not a join.
    for event in [
        VoiceEvent::ParticipantLeft {
            identity: identity(BOB, BOBS),
        },
        VoiceEvent::ActiveSpeakers(vec![identity(ADA, ADAS)]),
        VoiceEvent::Rtt(Duration::from_millis(20)),
    ] {
        let effects = room(&mut app, event);
        assert!(adverts(&effects).is_empty(), "{effects:?}");
    }

    // Not while the connection is down; again when it is back, still the same connection.
    let effects = room(&mut app, VoiceEvent::Reconnecting);
    assert!(adverts(&effects).is_empty(), "{effects:?}");
    let effects = room(&mut app, VoiceEvent::Reconnected);
    assert_eq!(
        adverts(&effects),
        vec![SelectProtocol::voice_only(rtc_id.clone())],
        "{effects:?}"
    );

    // A replaced room (a new token) is a new room connection: a new id, announced when it
    // is joined.
    let effects = dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    assert!(adverts(&effects).is_empty(), "{effects:?}");
    let effects = room(&mut app, VoiceEvent::Connected);
    let sent = adverts(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    let second_id = sent[0].rtc_connection_id.clone().expect("a connection id");
    assert_ne!(second_id, rtc_id);

    // Leaving ends it; the next call has its own.
    user(&mut app, UserAction::LeaveVoice);
    assert_eq!(app.voice.advert.rtc_connection_id(), None);
    let effects = room(
        &mut app,
        VoiceEvent::ParticipantJoined {
            identity: identity(ADA, ADAS),
        },
    );
    assert!(adverts(&effects).is_empty(), "{effects:?}");
    let effects = connect(&mut app);
    let third_id = adverts(&effects)[0]
        .rtc_connection_id
        .clone()
        .expect("a connection id");
    assert!(third_id != rtc_id && third_id != second_id);
}

#[test]
fn advert_reply_once_per_identity() {
    let mut app = connected_app();
    let own_id = app
        .voice
        .advert
        .rtc_connection_id()
        .expect("advertised")
        .to_owned();
    let ada = identity(ADA, ADAS);
    let bob = identity(BOB, BOBS);
    room(
        &mut app,
        VoiceEvent::ParticipantJoined {
            identity: ada.clone(),
        },
    );

    // Ada's first advertisement is answered with this client's own.
    let effects = data(&mut app, &ada, their_advert("rtc_ada"));
    assert_eq!(
        adverts(&effects),
        vec![SelectProtocol::voice_only(own_id.clone())],
        "{effects:?}"
    );
    // Her next ones are not: two clients answering each other would never stop.
    for _ in 0..3 {
        let effects = data(&mut app, &ada, their_advert("rtc_ada"));
        assert!(effects.is_empty(), "{effects:?}");
    }

    // Each identity gets its own answer, announced by the room or not.
    let effects = data(&mut app, &bob, their_advert("rtc_bob"));
    assert_eq!(adverts(&effects).len(), 1, "{effects:?}");
    let effects = data(&mut app, &bob, their_advert("rtc_bob"));
    assert!(effects.is_empty(), "{effects:?}");

    // A sharer's codec announcement (op 14) is not an advertisement to answer.
    let update = SessionUpdate {
        video_codec: CodecName::Vp8,
        media_session_id: "media-1".to_owned(),
        reason: NegotiationReason::Connected,
        codecs: SelectProtocol::voice_only("x".to_owned()).codecs,
    };
    let carol = identity(Snowflake(77), "carol");
    let effects = data(&mut app, &carol, update.encode());
    assert!(effects.is_empty(), "{effects:?}");
    // And does not use up the answer.
    let effects = data(&mut app, &carol, their_advert("rtc_carol"));
    assert_eq!(adverts(&effects).len(), 1, "{effects:?}");

    // Another topic is somebody else's protocol, whatever it carries.
    let effects = room(
        &mut app,
        VoiceEvent::Data {
            identity: identity(Snowflake(78), "dave"),
            topic: "fluxer.rtc.screen-share-migration.v1".to_owned(),
            payload: their_advert("rtc_dave"),
        },
    );
    assert!(effects.is_empty(), "{effects:?}");

    // Someone who left and came back is a new client: answered again.
    room(
        &mut app,
        VoiceEvent::ParticipantLeft {
            identity: ada.clone(),
        },
    );
    let effects = room(
        &mut app,
        VoiceEvent::ParticipantJoined {
            identity: ada.clone(),
        },
    );
    assert_eq!(adverts(&effects).len(), 1, "{effects:?}");
    let effects = data(&mut app, &ada, their_advert("rtc_ada_2"));
    assert_eq!(adverts(&effects).len(), 1, "{effects:?}");

    // A new room starts over.
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    room(&mut app, VoiceEvent::Connected);
    let effects = data(&mut app, &bob, their_advert("rtc_bob"));
    assert_eq!(adverts(&effects).len(), 1, "{effects:?}");

    // What a room that was left still delivers is not answered.
    user(&mut app, UserAction::LeaveVoice);
    let effects = data(&mut app, &bob, their_advert("rtc_bob_2"));
    assert!(effects.is_empty(), "{effects:?}");
}

#[test]
fn invalid_codec_message_is_dropped() {
    let mut app = connected_app();
    let ada = identity(ADA, ADAS);
    let connection = app.voice.connection.clone();

    let oversized = {
        let mut bytes = their_advert("rtc_ada");
        bytes.extend(std::iter::repeat_n(b' ', 16 * 1024));
        bytes
    };
    let invalid: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"not json".to_vec(),
        vec![0xff, 0xfe, 0x00],
        b"{}".to_vec(),
        br#"{"op":1}"#.to_vec(),
        br#"{"op":2,"d":{}}"#.to_vec(),
        // No codecs.
        br#"{"op":1,"d":{"protocol":"livekit","data":{"mode":"livekit-sfu"},"codecs":[],"rtc_connection_id":"rtc_x","experiments":[]}}"#.to_vec(),
        // A codec whose type does not match its name.
        br#"{"op":1,"d":{"protocol":"livekit","data":{"mode":"livekit-sfu"},"codecs":[{"name":"opus","type":"video","payload_type":120,"priority":1000}],"rtc_connection_id":"rtc_x","experiments":[]}}"#.to_vec(),
        // Another protocol.
        br#"{"op":1,"d":{"protocol":"webrtc","data":{"mode":"livekit-sfu"},"codecs":[{"name":"opus","type":"audio","payload_type":120,"priority":1000}],"rtc_connection_id":"rtc_x","experiments":[]}}"#.to_vec(),
        oversized,
    ];
    for bytes in invalid {
        let effects = data(&mut app, &ada, bytes.clone());
        assert!(
            effects.is_empty(),
            "{:?} -> {effects:?}",
            String::from_utf8_lossy(&bytes[..bytes.len().min(80)])
        );
        assert_eq!(app.voice.connection, connection, "the call goes on");
    }

    // None of them counted as Ada's first advertisement: the real one is still answered.
    let effects = data(&mut app, &ada, their_advert("rtc_ada"));
    assert_eq!(adverts(&effects).len(), 1, "{effects:?}");
}

#[test]
fn lost_device_falls_back_but_keeps_choice() {
    let mut app = logged_in_app();

    // The engine's list is kept for the settings screen.
    let listed = devices(&["built-in", "usb-mic"], &["speakers", "headset"]);
    let effects = audio(&mut app, AudioEvent::Devices(listed.clone()));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(app.machine.voice.devices, listed);

    // Choosing devices: the engine is told and the choice is saved.
    let usb = DeviceId("usb-mic".to_owned());
    let headset = DeviceId("headset".to_owned());
    let effects = user(&mut app, UserAction::SetInputDevice(usb.clone()));
    assert_eq!(
        audio_commands(&effects),
        vec![&AudioCommand::SetInputDevice(usb.clone())]
    );
    assert_eq!(
        saved_settings(&effects).map(|saved| saved.voice_settings.input_device.clone()),
        Some(usb.clone())
    );
    let effects = user(&mut app, UserAction::SetOutputDevice(headset.clone()));
    assert_eq!(
        audio_commands(&effects),
        vec![&AudioCommand::SetOutputDevice(headset.clone())]
    );
    // Choosing it again changes nothing.
    let effects = user(&mut app, UserAction::SetOutputDevice(headset.clone()));
    assert!(effects.is_empty(), "{effects:?}");

    // The headset is unplugged in a call: the engine is put on the default output, the
    // microphone is left alone, the call goes on and the choice stays.
    connect(&mut app);
    let effects = audio(
        &mut app,
        AudioEvent::Devices(devices(&["built-in", "usb-mic"], &["speakers"])),
    );
    assert_eq!(
        audio_commands(&effects),
        vec![&AudioCommand::SetOutputDevice(DeviceId::system_default())],
        "{effects:?}"
    );
    assert!(saved_settings(&effects).is_none(), "{effects:?}");
    assert_eq!(app.machine.voice.settings.output_device, headset);
    assert_eq!(
        app.voice.output_device(&app.machine.voice),
        DeviceId::system_default()
    );
    assert_eq!(app.voice.input_device(&app.machine.voice), usb);
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));

    // Plugged in again: back to the choice.
    let effects = audio(&mut app, AudioEvent::Devices(listed.clone()));
    assert_eq!(
        audio_commands(&effects),
        vec![&AudioCommand::SetOutputDevice(headset.clone())],
        "{effects:?}"
    );

    // The engine noticing first: it is on the default already, so there is nothing to tell
    // it, now or when the list follows.
    let effects = audio(&mut app, AudioEvent::DeviceLost { input: true });
    assert!(effects.is_empty(), "{effects:?}");
    let effects = audio(
        &mut app,
        AudioEvent::Devices(devices(&["built-in"], &["speakers", "headset"])),
    );
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(app.machine.voice.settings.input_device, usb);
    assert_eq!(
        app.voice.input_device(&app.machine.voice),
        DeviceId::system_default()
    );
    // Back again.
    let effects = audio(&mut app, AudioEvent::Devices(listed.clone()));
    assert_eq!(
        audio_commands(&effects),
        vec![&AudioCommand::SetInputDevice(usb.clone())],
        "{effects:?}"
    );

    // The next start: the engine opens the default devices, and is put on the stored
    // choices once it has listed them. A choice that is not there waits.
    let saved = app.local_settings().expect("settings");
    let mut next = new_app();
    let effects = load(&mut next, saved);
    assert!(audio_commands(&effects).is_empty(), "{effects:?}");
    let effects = audio(
        &mut next,
        AudioEvent::Devices(devices(&["built-in", "usb-mic"], &["speakers"])),
    );
    assert_eq!(
        audio_commands(&effects),
        vec![&AudioCommand::SetInputDevice(usb)],
        "{effects:?}"
    );
    assert_eq!(next.machine.voice.settings.output_device, headset);
}

/// #933: the sound of watched streams on an output device of its own.
#[test]
fn stream_output_device_routes_falls_back_and_returns() {
    let mut app = logged_in_app();
    let listed = devices(&["built-in"], &["speakers", "headset", "hdmi"]);
    audio(&mut app, AudioEvent::Devices(listed.clone()));
    let headset = DeviceId("headset".to_owned());
    let hdmi = DeviceId("hdmi".to_owned());

    // Never set: one output, nothing to tell the engine.
    assert_eq!(app.machine.voice.settings.stream_output_device, None);
    assert_eq!(app.voice.stream_output_device(&app.machine.voice), None);

    // Chosen: the engine is told, the choice saved.
    let effects = user(
        &mut app,
        UserAction::SetStreamOutputDevice(Some(headset.clone())),
    );
    assert_eq!(
        audio_commands(&effects),
        vec![&AudioCommand::SetStreamOutputDevice(Some(headset.clone()))]
    );
    assert_eq!(
        saved_settings(&effects).map(|saved| saved.voice_settings.stream_output_device.clone()),
        Some(Some(headset.clone()))
    );
    let effects = user(
        &mut app,
        UserAction::SetStreamOutputDevice(Some(headset.clone())),
    );
    assert!(effects.is_empty(), "{effects:?}");

    // The output device becomes the same device: one output again, and back.
    connect(&mut app);
    let effects = user(&mut app, UserAction::SetOutputDevice(headset.clone()));
    assert_eq!(
        audio_commands(&effects),
        vec![
            &AudioCommand::SetOutputDevice(headset.clone()),
            &AudioCommand::SetStreamOutputDevice(None),
        ]
    );
    assert_eq!(
        app.machine.voice.settings.stream_output_device,
        Some(headset.clone())
    );
    let effects = user(
        &mut app,
        UserAction::SetOutputDevice(DeviceId::system_default()),
    );
    assert_eq!(
        audio_commands(&effects),
        vec![
            &AudioCommand::SetOutputDevice(DeviceId::system_default()),
            &AudioCommand::SetStreamOutputDevice(Some(headset.clone())),
        ]
    );

    // Changed in the call: the engine is moved, nothing else.
    let effects = user(
        &mut app,
        UserAction::SetStreamOutputDevice(Some(hdmi.clone())),
    );
    assert_eq!(
        audio_commands(&effects),
        vec![&AudioCommand::SetStreamOutputDevice(Some(hdmi.clone()))]
    );

    // Unplugged: the stream sound plays on the output device (not on the system default),
    // the choice stays, the call goes on; plugged in again, it returns.
    let effects = audio(
        &mut app,
        AudioEvent::Devices(devices(&["built-in"], &["speakers", "headset"])),
    );
    assert_eq!(
        audio_commands(&effects),
        vec![&AudioCommand::SetStreamOutputDevice(None)]
    );
    assert_eq!(
        app.machine.voice.settings.stream_output_device,
        Some(hdmi.clone())
    );
    assert_eq!(app.voice.stream_output_choice(&app.machine.voice), None);
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
    let effects = audio(&mut app, AudioEvent::Devices(listed.clone()));
    assert_eq!(
        audio_commands(&effects),
        vec![&AudioCommand::SetStreamOutputDevice(Some(hdmi.clone()))]
    );

    // The output device lost (the engine went to the default on its own) leaves the
    // stream sound where it is.
    let effects = audio(&mut app, AudioEvent::DeviceLost { input: false });
    assert!(effects.is_empty(), "{effects:?}");

    // "Same as output device" again.
    let effects = user(&mut app, UserAction::SetStreamOutputDevice(None));
    assert_eq!(
        audio_commands(&effects),
        vec![&AudioCommand::SetStreamOutputDevice(None)]
    );
    assert_eq!(
        saved_settings(&effects).map(|saved| saved.voice_settings.stream_output_device.clone()),
        Some(None)
    );

    // The next start: the stored choice waits for the engine's list, as the others do.
    user(
        &mut app,
        UserAction::SetStreamOutputDevice(Some(hdmi.clone())),
    );
    let saved = app.local_settings().expect("settings");
    let mut next = new_app();
    let effects = load(&mut next, saved);
    assert!(audio_commands(&effects).is_empty(), "{effects:?}");
    let effects = audio(&mut next, AudioEvent::Devices(listed));
    assert_eq!(
        audio_commands(&effects),
        vec![&AudioCommand::SetStreamOutputDevice(Some(hdmi))]
    );
}

/// The gate's level and threshold the engine reports reach the meter with the level; the
/// gate the settings capture with is `gate_threshold` of them, the test's as the call's.
#[test]
fn mic_test_keeps_the_gate_level_and_knows_the_gate() {
    let mut app = logged_in_app();
    assert_eq!(
        gate_threshold(&app.machine.voice.settings),
        Some(GateThreshold::Auto)
    );
    set(
        &mut app,
        VoiceSettingChange::ProcessingMode(VoiceProcessingMode::Custom),
    );
    set(&mut app, VoiceSettingChange::VadAutoSensitivity(false));
    set(&mut app, VoiceSettingChange::VadThreshold(30));
    let manual = Some(GateThreshold::Manual {
        threshold_rms: gate_threshold_rms(30),
    });
    assert_eq!(gate_threshold(&app.machine.voice.settings), manual);
    assert_eq!(capture_config(&app).gate, manual);
    set(
        &mut app,
        VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk),
    );
    assert_eq!(gate_threshold(&app.machine.voice.settings), None);
    set(
        &mut app,
        VoiceSettingChange::TransmitMode(TransmitMode::VoiceActivity),
    );

    user(&mut app, UserAction::StartMicTest);
    let gate = GateLevel {
        level_rms: 0.002,
        threshold_rms: gate_threshold_rms(30),
    };
    audio(
        &mut app,
        AudioEvent::LocalLevel {
            rms: 0.0,
            gate_open: false,
            gate: Some(gate),
        },
    );
    let level = app.machine.voice.input_level.expect("a level");
    assert_eq!(level.gate, Some(gate));
}

#[test]
fn mic_test_runs_with_the_current_settings() {
    let mut app = logged_in_app();
    set(&mut app, VoiceSettingChange::InputVolume(120));
    let config = CaptureConfig {
        input_volume_percent: 120.0,
        ..CaptureConfig::default()
    };

    let effects = user(&mut app, UserAction::StartMicTest);
    assert_eq!(
        audio_commands(&effects),
        vec![
            &AudioCommand::SetCaptureConfig(config),
            &AudioCommand::StartMicTest
        ],
        "{effects:?}"
    );
    assert!(app.machine.voice.mic_test);
    // Already running.
    let effects = user(&mut app, UserAction::StartMicTest);
    assert!(effects.is_empty(), "{effects:?}");

    // The level the engine reports is what the meter shows.
    assert_eq!(app.machine.voice.input_level, None);
    audio(
        &mut app,
        AudioEvent::LocalLevel {
            rms: 0.25,
            gate_open: true,
            gate: None,
        },
    );
    let level = app.machine.voice.input_level.expect("a level");
    assert!((level.rms - 0.25).abs() < f32::EPSILON && level.gate_open);

    // A change while testing reaches the engine.
    let effects = set(&mut app, VoiceSettingChange::InputVolume(80));
    assert_eq!(
        capture_updates(&effects),
        vec![CaptureConfig {
            input_volume_percent: 80.0,
            ..config
        }]
    );

    let effects = user(&mut app, UserAction::StopMicTest);
    assert_eq!(audio_commands(&effects), vec![&AudioCommand::StopMicTest]);
    assert!(!app.machine.voice.mic_test);
    assert_eq!(app.machine.voice.input_level, None);
    let effects = user(&mut app, UserAction::StopMicTest);
    assert!(effects.is_empty(), "{effects:?}");

    // Closing the settings ends a test that is still running, and so does logging out.
    user(&mut app, UserAction::StartMicTest);
    let effects = user(&mut app, UserAction::CloseSettings);
    assert_eq!(audio_commands(&effects), vec![&AudioCommand::StopMicTest]);
    user(&mut app, UserAction::StartMicTest);
    let effects = user(&mut app, UserAction::Logout);
    assert!(
        audio_commands(&effects).contains(&&AudioCommand::StopMicTest),
        "{effects:?}"
    );
    assert!(!app.machine.voice.mic_test);
}

/// #1353: during a call the microphone test keeps the microphone from the call. The track
/// is muted as push-to-talk mutes it, without telling the others (`self_mute` stays), and
/// nothing else changes: the soundboard is not blocked, the meter goes on. When the test
/// ends the track gets back exactly the mute the call had.
#[test]
fn mic_test_mutes_the_call_s_track_until_it_ends() {
    let mut app = connected_app();
    assert!(!effective_mute(&app));

    let effects = user(&mut app, UserAction::StartMicTest);
    assert_eq!(mic_mutes(&effects), vec![true], "{effects:?}");
    assert!(announced_mutes(&effects).is_empty(), "{effects:?}");
    assert!(
        !effective_mute(&app),
        "not a mute: the soundboard stays usable"
    );
    assert!(!app.machine.voice.local.self_mute);
    // The meter shows the test; the own ring does not light, nothing is sent.
    for _ in 0..3 {
        audio(
            &mut app,
            AudioEvent::LocalLevel {
                rms: 0.3,
                gate_open: true,
                gate: None,
            },
        );
    }
    assert!(
        app.machine
            .voice
            .input_level
            .is_some_and(|level| level.gate_open)
    );
    assert!(!app.voice.self_speaking(&app.machine.voice));
    assert!(!app.voice.transmitting_voice(&app.machine.voice));
    // Muting and unmuting during the test leaves the track muted.
    for _ in 0..2 {
        let effects = user(&mut app, UserAction::ToggleSelfMute);
        assert!(mic_mutes(&effects).is_empty(), "{effects:?}");
    }

    let effects = user(&mut app, UserAction::StopMicTest);
    assert_eq!(mic_mutes(&effects), vec![false], "{effects:?}");
    assert!(announced_mutes(&effects).is_empty(), "{effects:?}");
    audio(
        &mut app,
        AudioEvent::LocalLevel {
            rms: 0.3,
            gate_open: true,
            gate: None,
        },
    );
    assert!(app.voice.self_speaking(&app.machine.voice));

    // Muted or deafened before the test, or during it: still so after it.
    user(&mut app, UserAction::ToggleSelfMute);
    let effects = user(&mut app, UserAction::StartMicTest);
    assert!(mic_mutes(&effects).is_empty(), "{effects:?}");
    let effects = user(&mut app, UserAction::StopMicTest);
    assert!(mic_mutes(&effects).is_empty(), "{effects:?}");
    assert!(app.machine.voice.local.self_mute);
    user(&mut app, UserAction::ToggleSelfMute);
    user(&mut app, UserAction::StartMicTest);
    user(&mut app, UserAction::ToggleSelfDeaf);
    let effects = user(&mut app, UserAction::StopMicTest);
    assert!(mic_mutes(&effects).is_empty(), "{effects:?}");
    let effects = user(&mut app, UserAction::ToggleSelfDeaf);
    assert_eq!(mic_mutes(&effects), vec![false], "{effects:?}");

    // Push-to-talk: the key held through the test is live after it; not held, muted.
    enable_ptt(&mut app, 0);
    key(&mut app, true);
    assert!(!effective_mute(&app));
    let effects = user(&mut app, UserAction::StartMicTest);
    assert_eq!(mic_mutes(&effects), vec![true], "{effects:?}");
    let effects = user(&mut app, UserAction::StopMicTest);
    assert_eq!(mic_mutes(&effects), vec![false], "{effects:?}");
    let effects = key(&mut app, false);
    for (release, _) in timers(&effects) {
        app.apply(CoreEvent::Timer(release));
    }
    assert!(effective_mute(&app));
    user(&mut app, UserAction::StartMicTest);
    let effects = key(&mut app, true);
    assert!(
        mic_mutes(&effects).is_empty(),
        "the test holds: {effects:?}"
    );
    let effects = user(&mut app, UserAction::StopMicTest);
    assert_eq!(mic_mutes(&effects), vec![false], "{effects:?}");
    set(
        &mut app,
        VoiceSettingChange::TransmitMode(TransmitMode::VoiceActivity),
    );
    assert!(!effective_mute(&app));

    // Closing the settings and leaving the page end the test; another look at the page
    // does not.
    user(&mut app, UserAction::StartMicTest);
    let effects = user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::VoiceVideo)),
    );
    assert!(audio_commands(&effects).is_empty(), "{effects:?}");
    assert!(app.machine.voice.mic_test);
    let effects = user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Appearance)),
    );
    assert_eq!(audio_commands(&effects), vec![&AudioCommand::StopMicTest]);
    assert_eq!(mic_mutes(&effects), vec![false], "{effects:?}");
    assert!(!app.machine.voice.mic_test);
    user(&mut app, UserAction::StartMicTest);
    let effects = user(&mut app, UserAction::CloseSettings);
    assert_eq!(mic_mutes(&effects), vec![false], "{effects:?}");

    // A call left and joined while the test runs: the new room starts muted and gets the
    // microphone when the test ends.
    user(&mut app, UserAction::StartMicTest);
    let effects = user(&mut app, UserAction::LeaveVoice);
    assert!(mic_mutes(&effects).is_empty(), "{effects:?}");
    assert!(app.machine.voice.mic_test, "the test outlives the call");
    let effects = connect(&mut app);
    assert_eq!(mic_mutes(&effects), vec![true], "{effects:?}");
    let effects = user(&mut app, UserAction::StopMicTest);
    assert_eq!(mic_mutes(&effects), vec![false], "{effects:?}");
}

/// #868: what the engine says about the noise suppression is kept for the settings page,
/// logged in or not, and replaced by each new report.
#[test]
fn the_engine_s_noise_suppression_status_is_kept() {
    let mut app = new_app();
    assert_eq!(app.machine.voice.denoise_status, None);
    let failed = DenoiseStatus::Failed {
        requested: Denoise::DeepFilter,
        standing_in: Denoise::Rnnoise,
        reason: "its model could not be read (truncated)".to_owned(),
    };
    let effects = audio(&mut app, AudioEvent::Denoise(failed.clone()));
    assert!(
        effects.is_empty(),
        "nothing to do but remember: {effects:?}"
    );
    assert_eq!(app.machine.voice.denoise_status, Some(failed));
    audio(
        &mut app,
        AudioEvent::Denoise(DenoiseStatus::Running(Denoise::DeepFilter)),
    );
    assert_eq!(
        app.machine.voice.denoise_status,
        Some(DenoiseStatus::Running(Denoise::DeepFilter))
    );
}

/// Desktop shell spec §12 (#919): the push-to-talk key is never printed by `Debug`: not by
/// the settings, the change, the action carrying it, nor the store holding it.
#[test]
fn debug_prints_no_push_to_talk_key() {
    let secret = "KeyQuux";
    let change = VoiceSettingChange::PttKey(Some(secret.to_owned()));
    let mut app = logged_in_app();
    set(
        &mut app,
        VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk),
    );
    set(&mut app, change.clone());
    assert_eq!(app.machine.voice.settings.ptt_key.as_deref(), Some(secret));
    let printed = [
        format!("{change:?}"),
        format!("{:?}", UserAction::SetVoiceSetting(change.clone())),
        format!("{:?}", CoreEvent::User(UserAction::SetVoiceSetting(change))),
        format!("{:?}", app.machine.voice.settings),
        format!("{app:?}"),
    ];
    for text in printed {
        assert!(!text.contains(secret), "{text}");
    }
    // The other changes print as before.
    assert_eq!(
        format!("{:?}", VoiceSettingChange::InputVolume(80)),
        "InputVolume(80)"
    );
    assert!(format!("{:?}", VoiceSettingChange::PttKey(None)).contains("PttKey(None)"));
}

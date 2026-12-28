//! A capture device as a stream source (Capture card plan, Task 1; spec §3, §5, §6): the
//! Devices list, the preview, the sound of a device share (the line input: which input,
//! when it is open, what a failure does), the summary strings, the "no picture" notice, the
//! rules that keep one device from being the camera and the stream at once, the settings
//! file, and a property test that no reachable state has a device or the line input open
//! with nothing using it. Driven through `App::apply` with the scrubbed fixtures in
//! `fixtures/`; no device is opened anywhere.

use flaxative_core::voice::camera::own::preview_error_text;
use flaxative_core::voice::camera::{
    CameraAction, CameraCommand, CameraDeviceInfo, CameraEvent, CameraFailure, CameraNotice,
    LocalPublication, NoticeView, OwnCamera,
};
use flaxative_core::voice::stream::audio_sources::{device_audio, toggle_device_include};
use flaxative_core::voice::stream::device::{
    AUDIO_DISCONNECTED, AUDIO_FAILED, DEVICE_STREAMED, IN_USE_AS_CAMERA, NO_PICTURE,
    ROUTED_AUDIO_FAILED,
};
use flaxative_core::voice::stream::{
    AudioChoice, DeviceAudioSummary, DeviceNotice, GoLive, LineInput, audio_choice, audio_summary,
    devices, no_picture,
};
use flaxative_core::voice::{
    AppMatch, AudioCommand, AudioDevice, AudioDevices, AudioEvent, AudioMode, AudioRule,
    AudioSourceMatch, CaptureCommand, CaptureEvent, DeviceId, DeviceShareAudioMode,
    DisconnectReason, EndReason, SourceChoice, StoredValue, StreamingMode, TrackSource,
    VoiceCommand, VoiceConnection, VoiceEvent, VoiceSettingChange, VoiceSettings,
};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, TimerId, UserAction};
use fluxer_proto::{GatewayEvent, Snowflake};
use proptest::prelude::*;
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");

// Ids of `fixtures/gateway/ready.json`: Charlie owns "Forked", so he may stream there.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const MINE: &str = "amber-kestrel";

const CARD_ID: &str = "/dev/v4l/by-id/usb-Acme_Game_Capture_SN42-video-index0";
const WEBCAM_ID: &str = "/dev/v4l/by-id/usb-Acme_Webcam_SN0123456789-video-index0";
const CARD_INPUT: &str = "pipewire:alsa_input.usb-Acme_Game_Capture_SN42-02.analog-stereo";
const MIC_INPUT: &str = "pipewire:alsa_input.usb-Acme_Microphone-00.mono-fallback";

const MY_VIDEO: &str = "TR_my_video";

// ---------------------------------------------------------------------------------------
// Helpers

fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn dispatch(app: &mut App, t: &str, d: Value) -> Vec<Effect> {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    app.apply(CoreEvent::Gateway(event))
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn set(app: &mut App, change: VoiceSettingChange) -> Vec<Effect> {
    user(app, UserAction::SetVoiceSetting(change))
}

fn capture(app: &mut App, event: CaptureEvent) -> Vec<Effect> {
    app.apply(CoreEvent::Capture(event))
}

fn audio(app: &mut App, event: AudioEvent) -> Vec<Effect> {
    app.apply(CoreEvent::Audio(event))
}

fn camera(app: &mut App, action: CameraAction) -> Vec<Effect> {
    user(app, UserAction::Camera(action))
}

fn card() -> DeviceId {
    DeviceId(CARD_ID.to_owned())
}

fn webcam() -> DeviceId {
    DeviceId(WEBCAM_ID.to_owned())
}

fn card_input() -> DeviceId {
    DeviceId(CARD_INPUT.to_owned())
}

fn mic_input() -> DeviceId {
    DeviceId(MIC_INPUT.to_owned())
}

fn logged_in_app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "charlie@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    dispatch(&mut app, "READY", payload(READY));
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
    app
}

fn join(app: &mut App) -> Vec<Effect> {
    let mut effects = user(
        app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    );
    effects.extend(dispatch(
        app,
        "VOICE_STATE_UPDATE",
        json!({
            "guild_id": FORKED.0.to_string(),
            "channel_id": HANGOUT.0.to_string(),
            "user_id": CHARLIE.0.to_string(),
            "connection_id": MINE,
            "mute": false, "deaf": false, "self_mute": false, "self_deaf": false,
            "self_video": false, "self_stream": false,
        }),
    ));
    effects.extend(dispatch(
        app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    ));
    effects.extend(app.apply(CoreEvent::Voice(VoiceEvent::Connected)));
    effects
}

/// Connected to "Hangout", with the card and the webcam listed, the card's input and a
/// microphone listed, and the card paired with its input.
fn connected_app() -> App {
    let mut app = logged_in_app();
    join(&mut app);
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
    app.apply(CoreEvent::Camera(CameraEvent::Devices(vec![
        CameraDeviceInfo {
            id: card(),
            name: "Game Capture".to_owned(),
        },
        CameraDeviceInfo {
            id: webcam(),
            name: "Webcam".to_owned(),
        },
    ])));
    audio(&mut app, AudioEvent::Devices(inputs(true)));
    capture(&mut app, CaptureEvent::DevicePairs(pairs()));
    app
}

fn inputs(with_card: bool) -> AudioDevices {
    let mut inputs = vec![AudioDevice {
        id: mic_input(),
        name: "Microphone".to_owned(),
        is_default: true,
    }];
    if with_card {
        inputs.push(AudioDevice {
            id: card_input(),
            name: "Game Capture Audio".to_owned(),
            is_default: false,
        });
    }
    AudioDevices {
        inputs,
        outputs: Vec::new(),
    }
}

fn pairs() -> Vec<(DeviceId, String)> {
    vec![(card(), CARD_INPUT.to_owned())]
}

fn captures(effects: &[Effect]) -> Vec<CaptureCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Capture(command) => Some(command.clone()),
            _ => None,
        })
        .collect()
}

fn line_commands(effects: &[Effect]) -> Vec<AudioCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Audio(
                command @ (AudioCommand::OpenLineInput { .. }
                | AudioCommand::CloseLineInput
                | AudioCommand::SetLineMonitor(_)),
            ) => Some(command.clone()),
            _ => None,
        })
        .collect()
}

fn camera_starts(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| matches!(effect, Effect::Camera(CameraCommand::Start { .. })))
        .count()
}

fn position(effects: &[Effect], pred: impl Fn(&Effect) -> bool) -> usize {
    effects
        .iter()
        .position(pred)
        .unwrap_or_else(|| panic!("no such effect in {effects:#?}"))
}

/// Opens the picker, selects the card (preview) and streams it; the capture starts.
/// Returns the effects of the capture's first frame.
fn start_card(app: &mut App) -> Vec<Effect> {
    user(app, UserAction::OpenScreenSharePicker { switch: false });
    user(app, UserAction::PreviewShareDevice(Some(card())));
    user(
        app,
        UserAction::StartScreenShare(SourceChoice::Device(card())),
    );
    capture(
        app,
        CaptureEvent::Started {
            width: 1920,
            height: 1080,
        },
    )
}

/// Streams the card until the room confirmed its video.
fn live_card(app: &mut App) -> Vec<Effect> {
    let mut effects = start_card(app);
    let share = app.voice.streams.own_share().expect("publishing");
    effects.extend(app.apply(CoreEvent::Voice(VoiceEvent::LocalTrackPublished {
        sid: MY_VIDEO.to_owned(),
        source: TrackSource::ScreenShare,
        publication: LocalPublication::Share(share),
    })));
    assert!(app.voice.streams.outgoing.is_published());
    effects
}

fn open_line(device: DeviceId) -> AudioCommand {
    AudioCommand::OpenLineInput {
        device,
        monitor: false,
    }
}

// ---------------------------------------------------------------------------------------
// The Devices list

#[test]
fn devices_are_the_cameras_without_default_and_mark_the_camera() {
    let mut app = connected_app();
    app.apply(CoreEvent::Camera(CameraEvent::Devices(vec![
        CameraDeviceInfo {
            id: DeviceId::system_default(),
            name: "Default".to_owned(),
        },
        CameraDeviceInfo {
            id: card(),
            name: "Game Capture".to_owned(),
        },
        CameraDeviceInfo {
            id: webcam(),
            name: "Webcam".to_owned(),
        },
    ])));
    let listed: Vec<(String, bool)> = devices(&app)
        .into_iter()
        .map(|item| (item.name, item.in_use_as_camera))
        .collect();
    assert_eq!(
        listed,
        [
            ("Game Capture".to_owned(), false),
            ("Webcam".to_owned(), false)
        ]
    );
    // The webcam in the camera's preview is disabled in the list.
    camera(&mut app, CameraAction::SelectDevice(webcam()));
    camera(&mut app, CameraAction::OpenPreview);
    let listed: Vec<bool> = devices(&app)
        .into_iter()
        .map(|item| item.in_use_as_camera)
        .collect();
    assert_eq!(listed, [false, true]);
    assert_eq!(IN_USE_AS_CAMERA, "In use as your camera");
    // `Debug` hashes the ids.
    let printed = format!("{:?}", devices(&app));
    assert!(!printed.contains("Acme"), "{printed}");
}

// ---------------------------------------------------------------------------------------
// The sound

#[test]
fn line_input_opens_only_while_live_with_sound_on() {
    let mut app = connected_app();
    // Picking and previewing open no input.
    let mut effects = user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    effects.extend(user(&mut app, UserAction::PreviewShareDevice(Some(card()))));
    effects.extend(user(
        &mut app,
        UserAction::StartScreenShare(SourceChoice::Device(card())),
    ));
    assert!(line_commands(&effects).is_empty(), "{effects:#?}");
    // The start asks for no stream audio: the sound is the line input.
    assert!(
        captures(&effects).iter().any(|command| matches!(
            command,
            CaptureCommand::Start {
                source: SourceChoice::Device(device),
                audio: None,
                ..
            } if *device == card()
        )),
        "{effects:#?}"
    );
    // Live: the paired input opens, and the publication has an audio track.
    let effects = capture(
        &mut app,
        CaptureEvent::Started {
            width: 1920,
            height: 1080,
        },
    );
    assert_eq!(line_commands(&effects), [open_line(card_input())]);
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Voice(VoiceCommand::PublishScreenShare {
            with_audio: true,
            ..
        })
    )));
    audio(
        &mut app,
        AudioEvent::LineInputStarted {
            name: "Game Capture Audio".to_owned(),
        },
    );
    assert!(matches!(
        app.voice.streams.device.line_input,
        LineInput::Open { .. }
    ));
    // "Listen to this device" reaches the open input.
    let effects = set(&mut app, VoiceSettingChange::DeviceAudioMonitor(true));
    assert_eq!(
        line_commands(&effects),
        [AudioCommand::SetLineMonitor(true)]
    );
    // "Capture device audio" off closes it; on opens it again, monitored.
    let effects = set(&mut app, VoiceSettingChange::ShareDeviceAudio(false));
    assert_eq!(line_commands(&effects), [AudioCommand::CloseLineInput]);
    let effects = set(&mut app, VoiceSettingChange::ShareDeviceAudio(true));
    assert_eq!(
        line_commands(&effects),
        [AudioCommand::OpenLineInput {
            device: card_input(),
            monitor: true,
        }]
    );
    // Stopping closes it before the unpublish.
    let share = app.voice.streams.own_share().expect("publishing");
    app.apply(CoreEvent::Voice(VoiceEvent::LocalTrackPublished {
        sid: MY_VIDEO.to_owned(),
        source: TrackSource::ScreenShare,
        publication: LocalPublication::Share(share),
    }));
    let effects = user(&mut app, UserAction::StopScreenShare);
    let close = position(&effects, |effect| {
        matches!(effect, Effect::Audio(AudioCommand::CloseLineInput))
    });
    let unpublish = position(&effects, |effect| {
        matches!(effect, Effect::Voice(VoiceCommand::UnpublishScreenShare))
    });
    assert!(close < unpublish, "{effects:#?}");
    assert_eq!(app.voice.streams.device.line_input, LineInput::Closed);

    // With the sound off from the start, nothing opens and no audio track is published.
    set(&mut app, VoiceSettingChange::ShareDeviceAudio(false));
    app.apply(CoreEvent::Voice(VoiceEvent::LocalTrackUnpublished {
        sid: MY_VIDEO.to_owned(),
    }));
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);
    let effects = start_card(&mut app);
    assert!(line_commands(&effects).is_empty(), "{effects:#?}");
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Voice(VoiceCommand::PublishScreenShare {
            with_audio: false,
            ..
        })
    )));
}

#[test]
fn a_screen_share_never_opens_the_line_input() {
    let mut app = connected_app();
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    let mut effects = user(
        &mut app,
        UserAction::StartScreenShare(SourceChoice::Source("screen-1".to_owned())),
    );
    effects.extend(capture(
        &mut app,
        CaptureEvent::Started {
            width: 1920,
            height: 1080,
        },
    ));
    assert!(line_commands(&effects).is_empty(), "{effects:#?}");
}

#[test]
fn audio_choice_prefers_chosen_then_paired_then_none() {
    let mut app = connected_app();
    assert_eq!(
        audio_choice(&app, &card()),
        AudioChoice::Paired(card_input())
    );
    assert_eq!(
        audio_summary(&app, &card()),
        DeviceAudioSummary::DeviceAudio("Game Capture Audio".to_owned())
    );
    // The webcam has no input of its own: no sound, never the microphone.
    assert_eq!(audio_choice(&app, &webcam()), AudioChoice::None);
    assert_eq!(audio_summary(&app, &webcam()), DeviceAudioSummary::NoAudio);
    // A chosen input wins.
    set(
        &mut app,
        VoiceSettingChange::DeviceAudioInput(Some(MIC_INPUT.to_owned())),
    );
    assert_eq!(
        audio_choice(&app, &card()),
        AudioChoice::Chosen(mic_input())
    );
    assert_eq!(
        audio_choice(&app, &webcam()),
        AudioChoice::Chosen(mic_input())
    );
    assert_eq!(
        audio_summary(&app, &webcam()),
        DeviceAudioSummary::Microphone("Microphone".to_owned())
    );
    // "Capture device audio" off.
    set(&mut app, VoiceSettingChange::ShareDeviceAudio(false));
    assert_eq!(audio_summary(&app, &card()), DeviceAudioSummary::Muted);

    // The strings of row 8.
    assert_eq!(DeviceAudioSummary::Muted.text(), "Audio muted");
    assert_eq!(
        DeviceAudioSummary::Microphone("Yeti".to_owned()).text(),
        "Microphone (Yeti)"
    );
    assert_eq!(
        DeviceAudioSummary::DeviceAudio("USB".to_owned()).text(),
        "Device audio (USB)"
    );
    assert_eq!(
        DeviceAudioSummary::DeviceAudioOnly.text(),
        "Device audio only"
    );
    assert_eq!(
        DeviceAudioSummary::NoAudio.text(),
        "No audio from this device"
    );

    // Before the runtime paired anything, the pairing is unknown: "Device audio only".
    let mut fresh = logged_in_app();
    fresh.apply(CoreEvent::Camera(CameraEvent::Devices(vec![
        CameraDeviceInfo {
            id: card(),
            name: "Game Capture".to_owned(),
        },
    ])));
    assert_eq!(
        audio_summary(&fresh, &card()),
        DeviceAudioSummary::DeviceAudioOnly
    );
}

#[test]
fn legacy_microphone_without_an_input_never_opens_the_pair_or_default() {
    let mut app = connected_app();
    set(
        &mut app,
        VoiceSettingChange::DeviceAudioMode(DeviceShareAudioMode::Microphone),
    );
    assert_eq!(audio_choice(&app, &card()), AudioChoice::None);
    assert_eq!(
        audio_summary(&app, &card()),
        DeviceAudioSummary::ChooseMicrophone
    );
    let effects = live_card(&mut app);
    assert!(line_commands(&effects).is_empty());
    assert!(updates(&effects).is_empty());
    let effects = set(&mut app, VoiceSettingChange::DeviceAudioInput(None));
    assert_eq!(line_commands(&effects), [open_line(card_input())]);
}

#[test]
fn stored_input_that_is_gone_falls_back_to_pairing() {
    let mut app = connected_app();
    set(
        &mut app,
        VoiceSettingChange::DeviceAudioInput(Some("pipewire:alsa_input.gone".to_owned())),
    );
    assert_eq!(
        audio_choice(&app, &card()),
        AudioChoice::Paired(card_input())
    );
    // The choice is kept, as the camera's stored device is.
    assert_eq!(
        app.machine
            .voice
            .settings
            .video
            .device_audio_input
            .as_deref(),
        Some("pipewire:alsa_input.gone")
    );
    // Live: the chosen input disappears while used → the paired one opens.
    set(
        &mut app,
        VoiceSettingChange::DeviceAudioInput(Some(MIC_INPUT.to_owned())),
    );
    let effects = live_card(&mut app);
    assert_eq!(line_commands(&effects), [open_line(mic_input())]);
    let effects = audio(
        &mut app,
        AudioEvent::Devices(AudioDevices {
            inputs: inputs(true)
                .inputs
                .into_iter()
                .filter(|input| input.id != mic_input())
                .collect(),
            outputs: Vec::new(),
        }),
    );
    assert_eq!(
        line_commands(&effects),
        [AudioCommand::CloseLineInput, open_line(card_input())]
    );
}

#[test]
fn settings_are_stored_value_by_value() {
    let mut app = logged_in_app();
    let defaults = &app.machine.voice.settings.video;
    assert_eq!(defaults.device_audio_input, None);
    assert!(!defaults.device_audio_monitor);
    assert!(defaults.share_device_audio);
    set(
        &mut app,
        VoiceSettingChange::DeviceAudioInput(Some(CARD_INPUT.to_owned())),
    );
    set(&mut app, VoiceSettingChange::DeviceAudioMonitor(true));
    set(&mut app, VoiceSettingChange::ShareDeviceAudio(false));
    let settings = app.machine.voice.settings.clone();
    let stored = settings.stored();
    let find = |name: &str| {
        stored
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.clone())
    };
    assert_eq!(
        find("screen_share_audio_device_id"),
        Some(StoredValue::Text(CARD_INPUT.to_owned()))
    );
    assert_eq!(find("device_audio_monitor"), Some(StoredValue::Bool(true)));
    assert_eq!(find("share_device_audio"), Some(StoredValue::Bool(false)));
    let loaded = VoiceSettings::from_stored(stored.iter().map(|(k, v)| (*k, v.clone())));
    assert_eq!(loaded.video, settings.video);
    // "default" and an empty id are no choice; an old file has none.
    for value in ["default", ""] {
        let loaded = VoiceSettings::from_stored([(
            "screen_share_audio_device_id",
            StoredValue::Text(value.to_owned()),
        )]);
        assert_eq!(loaded.video.device_audio_input, None, "{value:?}");
    }
    assert_eq!(
        VoiceSettings::from_stored(Vec::new())
            .video
            .device_audio_input,
        None
    );
}

#[test]
fn audio_failure_keeps_the_share() {
    let mut app = connected_app();
    live_card(&mut app);
    // The input cannot be opened: the share stays, silent, with the toast.
    let effects = audio(&mut app, AudioEvent::LineInputFailed("busy".to_owned()));
    assert!(app.voice.streams.outgoing.is_published());
    assert!(
        !effects.iter().any(|effect| matches!(
            effect,
            Effect::Voice(VoiceCommand::UnpublishScreenShare)
                | Effect::Capture(CaptureCommand::Stop)
        )),
        "{effects:#?}"
    );
    assert!(
        line_commands(&effects).is_empty(),
        "nothing reopens by itself"
    );
    assert_eq!(app.voice.streams.device.line_input, LineInput::Closed);
    assert_eq!(
        app.voice.streams.device.notice,
        Some(DeviceNotice::AudioFailed)
    );
    assert_eq!(DeviceNotice::AudioFailed.text(), AUDIO_FAILED);
    // Unrelated events do not retry it.
    let effects = audio(&mut app, AudioEvent::Devices(inputs(true)));
    assert!(line_commands(&effects).is_empty(), "{effects:#?}");
    user(&mut app, UserAction::DismissVoiceError);
    assert_eq!(app.voice.streams.device.notice, None);

    // Choosing another input tries it.
    let effects = set(
        &mut app,
        VoiceSettingChange::DeviceAudioInput(Some(MIC_INPUT.to_owned())),
    );
    assert_eq!(line_commands(&effects), [open_line(mic_input())]);
    audio(
        &mut app,
        AudioEvent::LineInputStarted {
            name: "Microphone".to_owned(),
        },
    );
    // Lost while live: the share goes on, with the other toast.
    audio(&mut app, AudioEvent::LineInputLost);
    assert!(app.voice.streams.outgoing.is_published());
    assert_eq!(
        app.voice.streams.device.notice,
        Some(DeviceNotice::AudioDisconnected)
    );
    assert_eq!(DeviceNotice::AudioDisconnected.text(), AUDIO_DISCONNECTED);
    // Another choice clears the failure; the lost input is tried again when chosen again.
    set(&mut app, VoiceSettingChange::DeviceAudioInput(None));
    let effects = set(
        &mut app,
        VoiceSettingChange::DeviceAudioInput(Some(MIC_INPUT.to_owned())),
    );
    assert_eq!(line_commands(&effects).len(), 2, "{effects:#?}");
    // The microphone's own capture is never touched by any of this.
    assert!(!effects.iter().any(|effect| matches!(
        effect,
        Effect::Audio(
            AudioCommand::StartCapture(_)
                | AudioCommand::StopCapture
                | AudioCommand::SetInputDevice(_)
                | AudioCommand::SetCaptureConfig(_)
        )
    )));
}

#[test]
fn a_device_share_leaves_the_microphone_alone() {
    let mut app = connected_app();
    let mut effects = live_card(&mut app);
    effects.extend(audio(
        &mut app,
        AudioEvent::LineInputStarted {
            name: "Game Capture Audio".to_owned(),
        },
    ));
    effects.extend(user(&mut app, UserAction::StopScreenShare));
    assert!(
        !effects.iter().any(|effect| matches!(
            effect,
            Effect::Audio(
                AudioCommand::StartCapture(_)
                    | AudioCommand::StopCapture
                    | AudioCommand::SetInputDevice(_)
                    | AudioCommand::SetCaptureConfig(_)
            ) | Effect::Voice(VoiceCommand::SetMicrophoneMuted(_))
        )),
        "{effects:#?}"
    );
}

// ---------------------------------------------------------------------------------------
// Routed sound (Linux): applications or the system mix instead of an input

fn app_source(name: &str) -> AudioSourceMatch {
    AudioSourceMatch::from_props([("application.name", name)])
}

fn picked(name: &str) -> AudioMode {
    AudioMode::Applications(vec![AppMatch::Props(app_source(name).0)])
}

fn pick_app(app: &mut App, name: &str) -> Vec<Effect> {
    let changes = toggle_device_include(&app.machine.voice.settings.video, &app_source(name));
    changes
        .into_iter()
        .flat_map(|change| set(app, change))
        .collect()
}

/// The stream audio of every `Update` the capture was sent.
fn updates(effects: &[Effect]) -> Vec<Option<AudioMode>> {
    captures(effects)
        .into_iter()
        .filter_map(|command| match command {
            CaptureCommand::Update { audio, .. } => Some(audio.map(|rule| rule.mode)),
            _ => None,
        })
        .collect()
}

/// [`connected_app`], on a backend that routes applications.
fn routing_app() -> App {
    let mut app = connected_app();
    capture(&mut app, CaptureEvent::AudioTargets(Some(Vec::new())));
    app
}

#[test]
fn routed_sound_is_a_rule_of_a_live_share_and_no_line_input() {
    let mut app = routing_app();
    pick_app(&mut app, "mpv");
    assert_eq!(audio_choice(&app, &card()), AudioChoice::None);
    assert_eq!(audio_summary(&app, &card()).text(), "mpv");
    // The start carries no rule; the share gets it once it is live.
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    let effects = user(
        &mut app,
        UserAction::StartScreenShare(SourceChoice::Device(card())),
    );
    assert!(
        matches!(
            captures(&effects).as_slice(),
            [CaptureCommand::Start { audio: None, .. }]
        ),
        "{effects:#?}"
    );
    let effects = capture(
        &mut app,
        CaptureEvent::Started {
            width: 1920,
            height: 1080,
        },
    );
    assert_eq!(updates(&effects), [Some(picked("mpv"))]);
    assert!(line_commands(&effects).is_empty(), "{effects:#?}");

    // The sound switch stops it and brings it back.
    let effects = set(&mut app, VoiceSettingChange::ShareDeviceAudio(false));
    assert_eq!(updates(&effects), [None]);
    let effects = set(&mut app, VoiceSettingChange::ShareDeviceAudio(true));
    assert_eq!(updates(&effects), [Some(picked("mpv"))]);
    // A change of the picture keeps it.
    let effects = set(
        &mut app,
        VoiceSettingChange::StreamingMode(StreamingMode::Custom),
    );
    assert!(
        updates(&effects)
            .iter()
            .all(|audio| *audio == Some(picked("mpv"))),
        "{effects:#?}"
    );
    // Without a picked application the share is silent, not the system's or an input's.
    let effects = pick_app(&mut app, "mpv");
    assert_eq!(updates(&effects), [None]);
    assert!(line_commands(&effects).is_empty(), "{effects:#?}");
    assert_eq!(audio_summary(&app, &card()), DeviceAudioSummary::NoApps);
}

/// Both feed the share's one sound track: each is let go of before the other starts.
#[test]
fn routed_sound_and_the_line_input_take_turns() {
    let mut app = routing_app();
    let effects = live_card(&mut app);
    assert_eq!(line_commands(&effects), [open_line(card_input())]);

    let effects = set(
        &mut app,
        VoiceSettingChange::DeviceAudioMode(DeviceShareAudioMode::System),
    );
    let close = position(&effects, |effect| {
        matches!(effect, Effect::Audio(AudioCommand::CloseLineInput))
    });
    let update = position(&effects, |effect| {
        matches!(
            effect,
            Effect::Capture(CaptureCommand::Update { audio: Some(_), .. })
        )
    });
    assert!(close < update, "{effects:#?}");
    assert_eq!(updates(&effects), [Some(AudioMode::System)]);
    assert_eq!(audio_summary(&app, &card()).text(), "Entire system");

    let effects = set(
        &mut app,
        VoiceSettingChange::DeviceAudioInput(Some(MIC_INPUT.to_owned())),
    );
    let update = position(&effects, |effect| {
        matches!(
            effect,
            Effect::Capture(CaptureCommand::Update { audio: None, .. })
        )
    });
    let open = position(&effects, |effect| {
        matches!(effect, Effect::Audio(AudioCommand::OpenLineInput { .. }))
    });
    assert!(update < open, "{effects:#?}");
    assert_eq!(line_commands(&effects), [open_line(mic_input())]);
}

/// A backend that is not known to route applications gets no rule (Windows would send the
/// whole system for it): it is asked once, and the share is silent until it answers, and
/// for good when it cannot.
#[test]
fn a_backend_that_does_not_route_gets_no_rule() {
    for answer in [None, Some(Vec::new())] {
        let mut app = connected_app();
        pick_app(&mut app, "mpv");
        let effects = live_card(&mut app);
        assert!(updates(&effects).is_empty(), "{effects:#?}");
        assert!(line_commands(&effects).is_empty(), "{effects:#?}");
        let asked = captures(&effects)
            .into_iter()
            .filter(|command| *command == CaptureCommand::ListAudioTargets)
            .count();
        assert_eq!(asked, 1);
        let effects = set(&mut app, VoiceSettingChange::HideStreamPreview(true));
        assert!(captures(&effects).is_empty(), "{effects:#?}");

        let routes = answer.is_some();
        let effects = capture(&mut app, CaptureEvent::AudioTargets(answer));
        assert!(line_commands(&effects).is_empty(), "{effects:#?}");
        if routes {
            assert_eq!(updates(&effects), [Some(picked("mpv"))]);
            // A listing that fails later takes nothing away.
            let effects = capture(&mut app, CaptureEvent::AudioTargets(None));
            assert!(updates(&effects).is_empty(), "{effects:#?}");
        } else {
            assert!(captures(&effects).is_empty(), "{effects:#?}");
            assert_eq!(
                audio_summary(&app, &card()),
                DeviceAudioSummary::RoutingUnavailable
            );
            // "Device audio only" is the way back.
            let effects = set(&mut app, VoiceSettingChange::DeviceAudioInput(None));
            assert_eq!(line_commands(&effects), [open_line(card_input())]);
        }
    }
}

#[test]
fn a_switch_gives_the_new_source_its_own_rule() {
    let mut app = routing_app();
    set(
        &mut app,
        VoiceSettingChange::DeviceAudioMode(DeviceShareAudioMode::System),
    );
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    user(
        &mut app,
        UserAction::StartScreenShare(SourceChoice::Source("screen-1".to_owned())),
    );
    capture(
        &mut app,
        CaptureEvent::Started {
            width: 1920,
            height: 1080,
        },
    );
    // The capture drops its sound when it changes to or from a device: the rule is given
    // again after the switch, although both kinds send the system's sound here.
    for source in [
        SourceChoice::Device(card()),
        SourceChoice::Device(webcam()),
        SourceChoice::Source("screen-1".to_owned()),
    ] {
        let effects = user(
            &mut app,
            UserAction::ChangeScreenShareSource(source.clone()),
        );
        let commands = captures(&effects);
        assert_eq!(commands.first(), Some(&CaptureCommand::Switch { source }));
        assert_eq!(updates(&effects), [Some(AudioMode::System)], "{effects:#?}");
        assert!(line_commands(&effects).is_empty(), "{effects:#?}");
    }
    // The device's applications are not the screen's.
    pick_app(&mut app, "mpv");
    let effects = user(
        &mut app,
        UserAction::ChangeScreenShareSource(SourceChoice::Device(card())),
    );
    assert_eq!(updates(&effects), [Some(picked("mpv"))]);
    let effects = user(
        &mut app,
        UserAction::ChangeScreenShareSource(SourceChoice::Source("screen-1".to_owned())),
    );
    assert_eq!(updates(&effects), [Some(AudioMode::System)]);
}

#[test]
fn routed_sound_failure_keeps_the_share_silent() {
    let mut app = routing_app();
    pick_app(&mut app, "mpv");
    live_card(&mut app);
    let effects = capture(&mut app, CaptureEvent::AudioFailed("no sink".to_owned()));
    assert!(app.voice.streams.outgoing.is_published());
    assert_eq!(updates(&effects), [None]);
    assert!(
        !captures(&effects).contains(&CaptureCommand::Stop),
        "{effects:#?}"
    );
    assert!(line_commands(&effects).is_empty(), "{effects:#?}");
    assert_eq!(
        app.voice.streams.device.notice,
        Some(DeviceNotice::RoutedAudioFailed)
    );
    assert_eq!(DeviceNotice::RoutedAudioFailed.text(), ROUTED_AUDIO_FAILED);
    // Not tried again by itself, only for another choice.
    let effects = capture(&mut app, CaptureEvent::AudioTargets(Some(Vec::new())));
    assert!(captures(&effects).is_empty(), "{effects:#?}");
    let effects = set(
        &mut app,
        VoiceSettingChange::DeviceAudioMode(DeviceShareAudioMode::System),
    );
    assert_eq!(updates(&effects), [Some(AudioMode::System)]);
}

#[test]
fn a_share_started_without_sound_gets_no_rule() {
    let mut app = routing_app();
    pick_app(&mut app, "mpv");
    set(&mut app, VoiceSettingChange::ShareDeviceAudio(false));
    let mut effects = live_card(&mut app);
    effects.extend(set(&mut app, VoiceSettingChange::ShareDeviceAudio(true)));
    assert!(
        updates(&effects).iter().all(Option::is_none),
        "{effects:#?}"
    );
    assert!(line_commands(&effects).is_empty(), "{effects:#?}");
}

// ---------------------------------------------------------------------------------------
// The picture

#[test]
fn stall_sets_and_resume_clears_the_notice() {
    let mut app = connected_app();
    assert_eq!(
        NO_PICTURE,
        "No picture from this device. Check that the source is on and that HDCP is off."
    );
    // In the preview.
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    user(&mut app, UserAction::PreviewShareDevice(Some(card())));
    capture(&mut app, CaptureEvent::Stalled);
    assert!(no_picture(&app));
    capture(&mut app, CaptureEvent::Resumed);
    assert!(!no_picture(&app));
    // Live: the share stays up while there is no picture.
    user(
        &mut app,
        UserAction::StartScreenShare(SourceChoice::Device(card())),
    );
    capture(
        &mut app,
        CaptureEvent::Started {
            width: 1920,
            height: 1080,
        },
    );
    let effects = capture(&mut app, CaptureEvent::Stalled);
    assert!(no_picture(&app));
    assert!(matches!(app.voice.streams.outgoing, GoLive::Live { .. }));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Capture(CaptureCommand::Stop))),
        "{effects:#?}"
    );
    capture(&mut app, CaptureEvent::Resumed);
    assert!(!no_picture(&app));
    // A stall ends with the share.
    capture(&mut app, CaptureEvent::Stalled);
    user(&mut app, UserAction::StopScreenShare);
    assert!(!no_picture(&app));
    // A screen share's stall says nothing about a device.
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    user(
        &mut app,
        UserAction::StartScreenShare(SourceChoice::Source("screen-1".to_owned())),
    );
    capture(
        &mut app,
        CaptureEvent::Started {
            width: 1920,
            height: 1080,
        },
    );
    capture(&mut app, CaptureEvent::Stalled);
    assert!(!no_picture(&app));
}

#[test]
fn device_loss_ends_the_share_and_closes_the_sound() {
    let mut app = connected_app();
    live_card(&mut app);
    let effects = capture(
        &mut app,
        CaptureEvent::Ended {
            reason: EndReason::SourceClosed,
        },
    );
    assert!(line_commands(&effects).contains(&AudioCommand::CloseLineInput));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Capture(CaptureCommand::Stop)))
    );
    assert!(!matches!(app.voice.streams.outgoing, GoLive::Live { .. }));
}

// ---------------------------------------------------------------------------------------
// One device, one use

#[test]
fn device_in_use_as_camera_is_refused_both_ways() {
    let mut app = connected_app();
    // The webcam is the camera: it cannot be previewed or streamed.
    camera(&mut app, CameraAction::SelectDevice(webcam()));
    camera(&mut app, CameraAction::Toggle);
    assert!(app.voice.camera.is_on());
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    let mut effects = user(&mut app, UserAction::PreviewShareDevice(Some(webcam())));
    effects.extend(user(
        &mut app,
        UserAction::StartScreenShare(SourceChoice::Device(webcam())),
    ));
    assert!(captures(&effects).is_empty(), "{effects:#?}");
    assert_eq!(
        app.voice.streams.outgoing,
        GoLive::Picking { switch: false }
    );
    // Another device may be streamed beside the camera.
    let effects = user(
        &mut app,
        UserAction::StartScreenShare(SourceChoice::Device(card())),
    );
    assert!(matches!(
        captures(&effects).as_slice(),
        [CaptureCommand::Start { .. }]
    ));
    camera(&mut app, CameraAction::TurnOff);
    user(&mut app, UserAction::StopScreenShare);

    // The card is streamed: the camera may not open it, from the preview…
    camera(&mut app, CameraAction::SelectDevice(card()));
    live_card(&mut app);
    let effects = camera(&mut app, CameraAction::OpenPreview);
    assert_eq!(camera_starts(&effects), 0, "{effects:#?}");
    assert_eq!(
        app.voice.camera.own,
        OwnCamera::Previewing {
            error: Some(CameraFailure::StreamedDevice)
        }
    );
    assert_eq!(
        preview_error_text(&CameraFailure::StreamedDevice),
        DEVICE_STREAMED
    );
    let effects = camera(&mut app, CameraAction::TurnOn);
    assert_eq!(camera_starts(&effects), 0, "{effects:#?}");
    assert!(!app.voice.camera.is_on());
    camera(&mut app, CameraAction::ClosePreview);
    // …or from the shortcut, which says so in a toast.
    let effects = camera(&mut app, CameraAction::Toggle);
    assert_eq!(camera_starts(&effects), 0, "{effects:#?}");
    assert!(!app.voice.camera.is_on());
    assert_eq!(app.voice.camera.notice, Some(CameraNotice::DeviceStreamed));
    assert_eq!(
        CameraNotice::DeviceStreamed.view(),
        NoticeView::Toast(DEVICE_STREAMED.to_owned())
    );
    assert!(!app.voice.camera.capture_open());
    // Choosing the streamed device while the camera is on ends the camera.
    camera(&mut app, CameraAction::SelectDevice(webcam()));
    camera(&mut app, CameraAction::Toggle);
    assert!(app.voice.camera.is_on());
    let effects = camera(&mut app, CameraAction::SelectDevice(card()));
    assert_eq!(camera_starts(&effects), 0, "{effects:#?}");
    assert!(!app.voice.camera.is_on());
    assert!(!app.voice.camera.capture_open());
    // The stream ended: the camera may have the card again.
    user(&mut app, UserAction::StopScreenShare);
    let effects = camera(&mut app, CameraAction::Toggle);
    assert_eq!(camera_starts(&effects), 1, "{effects:#?}");
}

#[test]
fn the_default_camera_counts_as_the_first_device() {
    let mut app = connected_app();
    camera(
        &mut app,
        CameraAction::SelectDevice(DeviceId::system_default()),
    );
    camera(&mut app, CameraAction::Toggle);
    let marked: Vec<bool> = devices(&app)
        .into_iter()
        .map(|item| item.in_use_as_camera)
        .collect();
    assert_eq!(marked, [true, false]);
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    let effects = user(
        &mut app,
        UserAction::StartScreenShare(SourceChoice::Device(card())),
    );
    assert!(captures(&effects).is_empty(), "{effects:#?}");
}

// ---------------------------------------------------------------------------------------
// Debug output never shows a device id

#[test]
fn ports_print_device_ids_hashed() {
    let printed = format!(
        "{:?} {:?} {:?} {:?}",
        CaptureCommand::PreviewDevice(Some(card())),
        CaptureCommand::Start {
            source: SourceChoice::Device(card()),
            target: flaxative_core::voice::CaptureTarget {
                max_width: 1920,
                max_height: 1080,
                fps: 60,
            },
            audio: None,
        },
        CaptureEvent::DevicePairs(pairs()),
        connected_app().voice.streams.device,
    );
    assert!(!printed.contains("Acme"), "{printed}");
    assert!(printed.contains("PreviewDevice"), "{printed}");
}

// ---------------------------------------------------------------------------------------
// The property: no reachable state has a device or the line input open with no use, and a
// device share's sound is the line input or the chosen rule, never both.

#[derive(Clone, Debug)]
enum Step {
    OpenPicker,
    OpenDevicePicker(bool),
    ClosePicker,
    Preview(Option<bool>),
    StartDevice(bool),
    StartScreen,
    ChangeToDevice(bool),
    ChangeToScreen,
    Stop,
    Started,
    DeviceMode,
    Stalled,
    Resumed,
    Ended,
    Published,
    Unpublished,
    LineStarted,
    LineLost,
    LineFailed,
    ShareDeviceAudio(bool),
    ChooseInput(Option<bool>),
    SoundFrom(DeviceShareAudioMode),
    PickApp(bool),
    AudioTargets(bool),
    RuleFailed,
    InputsListed(bool),
    Pairs(bool),
    CameraSelect(bool),
    CameraPreview(bool),
    CameraToggle,
    CameraStarted,
    RoomLost,
    Leave,
    Join,
    FireTimer(usize),
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        Just(Step::OpenPicker),
        any::<bool>().prop_map(Step::OpenDevicePicker),
        Just(Step::ClosePicker),
        proptest::option::of(any::<bool>()).prop_map(Step::Preview),
        any::<bool>().prop_map(Step::StartDevice),
        Just(Step::StartScreen),
        any::<bool>().prop_map(Step::ChangeToDevice),
        Just(Step::ChangeToScreen),
        Just(Step::Stop),
        Just(Step::Started),
        Just(Step::DeviceMode),
        Just(Step::Stalled),
        Just(Step::Resumed),
        Just(Step::Ended),
        Just(Step::Published),
        Just(Step::Unpublished),
        Just(Step::LineStarted),
        Just(Step::LineLost),
        Just(Step::LineFailed),
        any::<bool>().prop_map(Step::ShareDeviceAudio),
        proptest::option::of(any::<bool>()).prop_map(Step::ChooseInput),
        prop::sample::select(DeviceShareAudioMode::ALL).prop_map(Step::SoundFrom),
        any::<bool>().prop_map(Step::PickApp),
        any::<bool>().prop_map(Step::AudioTargets),
        Just(Step::RuleFailed),
        any::<bool>().prop_map(Step::InputsListed),
        any::<bool>().prop_map(Step::Pairs),
        any::<bool>().prop_map(Step::CameraSelect),
        any::<bool>().prop_map(Step::CameraPreview),
        Just(Step::CameraToggle),
        Just(Step::CameraStarted),
        Just(Step::RoomLost),
        Just(Step::Leave),
        Just(Step::Join),
        (0_usize..8).prop_map(Step::FireTimer),
    ]
}

/// What the backends would hold, from the commands they were sent.
#[derive(Default, Debug)]
struct Backends {
    /// The share's capture: its source.
    share: Option<SourceChoice>,
    /// The share's stream audio. A device starts without, and a switch from or to a device
    /// drops it.
    rule: Option<AudioRule>,
    /// The picker's preview.
    preview: Option<DeviceId>,
    /// The camera's device.
    camera: Option<DeviceId>,
    /// The line input.
    line: Option<DeviceId>,
    timers: Vec<TimerId>,
    publication: Option<flaxative_core::voice::ShareId>,
    video_sid: Option<String>,
    sids: u32,
}

impl Backends {
    fn take(&mut self, effects: &[Effect]) -> Result<(), String> {
        for effect in effects {
            match effect {
                Effect::Capture(CaptureCommand::Start { source, audio, .. }) => {
                    if self.share.is_some() {
                        return Err("a second share capture".to_owned());
                    }
                    // The previewed device becomes the share's; any other preview had to
                    // close first.
                    match (&self.preview, source) {
                        (Some(preview), SourceChoice::Device(device)) if preview == device => {
                            self.preview = None;
                        }
                        (Some(_), _) => return Err("the preview stayed open".to_owned()),
                        (None, _) => {}
                    }
                    self.rule = match source {
                        SourceChoice::Device(_) => None,
                        _ => audio.clone(),
                    };
                    self.share = Some(source.clone());
                }
                Effect::Capture(CaptureCommand::Switch { source }) => {
                    if self.preview.is_some()
                        && !matches!(source, SourceChoice::Device(device) if Some(device) == self.preview.as_ref())
                    {
                        return Err("the preview stayed open over a switch".to_owned());
                    }
                    if matches!(source, SourceChoice::Device(_)) {
                        self.preview = None;
                    }
                    if let Some(current) = &self.share {
                        if [current, source]
                            .iter()
                            .any(|source| matches!(source, SourceChoice::Device(_)))
                        {
                            self.rule = None;
                        }
                        self.share = Some(source.clone());
                    }
                }
                Effect::Capture(CaptureCommand::Update { audio, .. }) => {
                    if audio.is_some() && self.line.is_some() {
                        return Err("a rule while the line input is open".to_owned());
                    }
                    if self.share.is_some() {
                        self.rule.clone_from(audio);
                    }
                }
                Effect::Capture(CaptureCommand::Stop) => {
                    self.share = None;
                    self.rule = None;
                }
                Effect::Capture(CaptureCommand::PreviewDevice(device)) => {
                    self.preview.clone_from(device);
                }
                Effect::Camera(CameraCommand::Start { device, .. }) => {
                    self.camera = Some(device.clone());
                }
                Effect::Camera(CameraCommand::Stop) => self.camera = None,
                Effect::Audio(AudioCommand::OpenLineInput { device, .. }) => {
                    if self.rule.is_some() {
                        return Err("the line input opens beside a rule".to_owned());
                    }
                    self.line = Some(device.clone());
                }
                Effect::Audio(AudioCommand::CloseLineInput) => self.line = None,
                Effect::Schedule { id, .. } => self.timers.push(*id),
                Effect::Voice(VoiceCommand::PublishScreenShare { share, .. }) => {
                    self.publication = Some(*share);
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The camera's physical device: the default is the first listed, the card.
    fn camera_device(&self) -> Option<DeviceId> {
        self.camera.as_ref().map(|device| {
            if device.is_system_default() {
                card()
            } else {
                device.clone()
            }
        })
    }
}

fn pick(is_card: bool) -> DeviceId {
    if is_card { card() } else { webcam() }
}

fn run(app: &mut App, backends: &mut Backends, step: &Step) -> Vec<Effect> {
    let share_device = matches!(backends.share, Some(SourceChoice::Device(_)));
    match step {
        Step::OpenPicker => user(app, UserAction::OpenScreenSharePicker { switch: false }),
        Step::OpenDevicePicker(switch) => {
            user(app, UserAction::OpenDevicePicker { switch: *switch })
        }
        Step::ClosePicker => user(app, UserAction::CloseScreenSharePicker),
        Step::Preview(device) => user(app, UserAction::PreviewShareDevice(device.map(pick))),
        Step::StartDevice(is_card) => user(
            app,
            UserAction::StartScreenShare(SourceChoice::Device(pick(*is_card))),
        ),
        Step::StartScreen => user(
            app,
            UserAction::StartScreenShare(SourceChoice::Source("screen-1".to_owned())),
        ),
        Step::ChangeToDevice(is_card) => user(
            app,
            UserAction::ChangeScreenShareSource(SourceChoice::Device(pick(*is_card))),
        ),
        Step::ChangeToScreen => user(
            app,
            UserAction::ChangeScreenShareSource(SourceChoice::Source("screen-1".to_owned())),
        ),
        Step::Stop => user(app, UserAction::StopScreenShare),
        // The capture reports only for what it holds.
        Step::Started if backends.share.is_some() => capture(
            app,
            CaptureEvent::Started {
                width: 1920,
                height: 1080,
            },
        ),
        Step::DeviceMode if share_device || backends.preview.is_some() => capture(
            app,
            CaptureEvent::DeviceMode {
                width: 1920,
                height: 1080,
                fps: 30,
            },
        ),
        Step::Stalled if backends.share.is_some() || backends.preview.is_some() => {
            capture(app, CaptureEvent::Stalled)
        }
        Step::Resumed if backends.share.is_some() || backends.preview.is_some() => {
            capture(app, CaptureEvent::Resumed)
        }
        Step::Ended if backends.share.is_some() => {
            backends.share = None;
            backends.rule = None;
            capture(
                app,
                CaptureEvent::Ended {
                    reason: EndReason::SourceClosed,
                },
            )
        }
        Step::Published => match backends.publication {
            Some(share) => {
                backends.sids += 1;
                let sid = format!("TR_{}", backends.sids);
                backends.video_sid = Some(sid.clone());
                app.apply(CoreEvent::Voice(VoiceEvent::LocalTrackPublished {
                    sid,
                    source: TrackSource::ScreenShare,
                    publication: LocalPublication::Share(share),
                }))
            }
            None => Vec::new(),
        },
        Step::Unpublished => match backends.video_sid.take() {
            Some(sid) => app.apply(CoreEvent::Voice(VoiceEvent::LocalTrackUnpublished { sid })),
            None => Vec::new(),
        },
        Step::LineStarted if backends.line.is_some() => audio(
            app,
            AudioEvent::LineInputStarted {
                name: "Input".to_owned(),
            },
        ),
        Step::LineLost if backends.line.is_some() => {
            backends.line = None;
            audio(app, AudioEvent::LineInputLost)
        }
        Step::LineFailed if backends.line.is_some() => {
            backends.line = None;
            audio(app, AudioEvent::LineInputFailed("x".to_owned()))
        }
        Step::ShareDeviceAudio(on) => set(app, VoiceSettingChange::ShareDeviceAudio(*on)),
        Step::ChooseInput(input) => set(
            app,
            VoiceSettingChange::DeviceAudioInput(input.map(|card| {
                if card {
                    CARD_INPUT.to_owned()
                } else {
                    MIC_INPUT.to_owned()
                }
            })),
        ),
        Step::SoundFrom(mode) => set(app, VoiceSettingChange::DeviceAudioMode(*mode)),
        Step::PickApp(first) => pick_app(app, if *first { "mpv" } else { "Firefox" }),
        Step::AudioTargets(routes) => {
            capture(app, CaptureEvent::AudioTargets(routes.then(Vec::new)))
        }
        Step::RuleFailed if backends.rule.is_some() => {
            backends.rule = None;
            capture(app, CaptureEvent::AudioFailed("x".to_owned()))
        }
        Step::InputsListed(with_card) => audio(app, AudioEvent::Devices(inputs(*with_card))),
        Step::Pairs(paired) => capture(
            app,
            CaptureEvent::DevicePairs(if *paired { pairs() } else { Vec::new() }),
        ),
        Step::CameraSelect(is_card) => camera(app, CameraAction::SelectDevice(pick(*is_card))),
        Step::CameraPreview(open) => camera(
            app,
            if *open {
                CameraAction::OpenPreview
            } else {
                CameraAction::ClosePreview
            },
        ),
        Step::CameraToggle => camera(app, CameraAction::Toggle),
        Step::CameraStarted if backends.camera.is_some() => {
            app.apply(CoreEvent::Camera(CameraEvent::Started {
                width: 1280,
                height: 720,
                fps: 30,
            }))
        }
        Step::RoomLost => app.apply(CoreEvent::Voice(VoiceEvent::Disconnected {
            reason: DisconnectReason::ServerShutdown,
        })),
        Step::Leave => user(app, UserAction::LeaveVoice),
        Step::Join => join(app),
        Step::FireTimer(n) => {
            if backends.timers.is_empty() {
                Vec::new()
            } else {
                let at = backends.timers.len() - 1 - (n % backends.timers.len());
                let timer = backends.timers.remove(at);
                app.apply(CoreEvent::Timer(timer))
            }
        }
        _ => Vec::new(),
    }
}

/// The share's source as the store has it: starting, live, or live under the switch picker.
fn store_share_source(app: &App) -> Option<SourceChoice> {
    match &app.voice.streams.outgoing {
        GoLive::Starting { source, .. } | GoLive::Live { source, .. } => Some(source.clone()),
        GoLive::Picking { switch: true } => Some(SourceChoice::Source("suspended".to_owned())),
        _ => None,
    }
}

fn check(app: &App, backends: &Backends) -> Result<(), String> {
    let device = &app.voice.streams.device;
    // The preview is open exactly while the picker is, and as the store says.
    if backends.preview != device.preview {
        return Err(format!(
            "preview: backend {:?}, store {:?}",
            backends.preview.as_ref().map(|d| d.0.len()),
            device.preview.as_ref().map(|d| d.0.len())
        ));
    }
    if backends.preview.is_some() && !matches!(app.voice.streams.outgoing, GoLive::Picking { .. }) {
        return Err("a preview without the picker".to_owned());
    }
    // A share capture is open only while a share starts or runs.
    if backends.share.is_some() && store_share_source(app).is_none() {
        return Err(format!(
            "a share capture with no share ({:?})",
            app.voice.streams.outgoing
        ));
    }
    // The line input is open only for a live device share with sound on.
    if backends.line != device.line_input.device().cloned() {
        return Err("the line input differs from the store's".to_owned());
    }
    if backends.line.is_some() {
        let live_device =
            matches!(
                app.voice.streams.outgoing,
                GoLive::Live {
                    source: SourceChoice::Device(_),
                    ..
                }
            ) || matches!(app.voice.streams.outgoing, GoLive::Picking { switch: true });
        if !live_device || !app.machine.voice.settings.video.share_device_audio {
            return Err("the line input is open with no live device share".to_owned());
        }
        if !matches!(backends.share, Some(SourceChoice::Device(_))) {
            return Err("the line input is open with no device captured".to_owned());
        }
    }
    // A device share's rule is the one chosen for device shares, on a backend that routes.
    if matches!(backends.share, Some(SourceChoice::Device(_))) && backends.rule.is_some() {
        let wanted = device_audio(&app.machine.voice.settings.video).and_then(|audio| audio.rule);
        if backends.rule != wanted {
            return Err("a device share sends sound that was not chosen for it".to_owned());
        }
        if app.voice.streams.routes_audio() != Some(true) {
            return Err("a rule for a backend that does not route".to_owned());
        }
    }
    // No device is the camera's and the stream's at once.
    if let Some(camera) = backends.camera_device() {
        let streamed = match &backends.share {
            Some(SourceChoice::Device(device)) => Some(device),
            _ => None,
        };
        if streamed == Some(&camera) || backends.preview.as_ref() == Some(&camera) {
            return Err("one device opened as the camera and the stream".to_owned());
        }
    }
    if let (Some(SourceChoice::Device(streamed)), Some(preview)) =
        (&backends.share, &backends.preview)
        && streamed == preview
    {
        return Err("one device opened twice by the share and its preview".to_owned());
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn no_device_or_line_input_is_open_with_no_use(steps in prop::collection::vec(step(), 1..48)) {
        let mut app = connected_app();
        let mut backends = Backends::default();
        for step in &steps {
            let effects = run(&mut app, &mut backends, step);
            backends.take(&effects).map_err(|error| TestCaseError::fail(format!("{step:?}: {error}")))?;
            check(&app, &backends).map_err(|error| TestCaseError::fail(format!("{step:?}: {error}")))?;
        }
        // Logging out closes everything.
        let effects = user(&mut app, UserAction::Logout);
        backends.take(&effects).map_err(TestCaseError::fail)?;
        prop_assert!(backends.share.is_none(), "share open after logout");
        prop_assert!(backends.preview.is_none(), "preview open after logout");
        prop_assert!(backends.line.is_none(), "line input open after logout");
        prop_assert!(backends.camera.is_none(), "camera open after logout");
    }
}

#[test]
fn picker_close_releases_preview_before_anything_else() {
    let mut app = connected_app();
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    let effects = user(&mut app, UserAction::PreviewShareDevice(Some(card())));
    assert_eq!(
        captures(&effects),
        [CaptureCommand::PreviewDevice(Some(card()))]
    );
    // Selecting another device replaces it (the runtime closes the first).
    let effects = user(&mut app, UserAction::PreviewShareDevice(Some(webcam())));
    assert_eq!(
        captures(&effects),
        [CaptureCommand::PreviewDevice(Some(webcam()))]
    );
    // Selecting it again does nothing.
    assert!(
        captures(&user(
            &mut app,
            UserAction::PreviewShareDevice(Some(webcam()))
        ))
        .is_empty()
    );
    // Another tab.
    let effects = user(&mut app, UserAction::PreviewShareDevice(None));
    assert_eq!(captures(&effects), [CaptureCommand::PreviewDevice(None)]);
    // Closing the picker.
    user(&mut app, UserAction::PreviewShareDevice(Some(card())));
    let effects = user(&mut app, UserAction::CloseScreenSharePicker);
    assert_eq!(captures(&effects), [CaptureCommand::PreviewDevice(None)]);
    assert_eq!(app.voice.streams.device.preview, None);
    // Starting a screen closes the preview before the capture starts.
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    user(&mut app, UserAction::PreviewShareDevice(Some(card())));
    let effects = user(
        &mut app,
        UserAction::StartScreenShare(SourceChoice::Source("screen-1".to_owned())),
    );
    let commands = captures(&effects);
    assert_eq!(commands.first(), Some(&CaptureCommand::PreviewDevice(None)));
    assert!(matches!(
        commands.get(1),
        Some(CaptureCommand::Start { .. })
    ));
    user(&mut app, UserAction::StopScreenShare);
    // Streaming the previewed device keeps its capture: no close in between.
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    user(&mut app, UserAction::PreviewShareDevice(Some(card())));
    let effects = user(
        &mut app,
        UserAction::StartScreenShare(SourceChoice::Device(card())),
    );
    assert!(
        matches!(
            captures(&effects).as_slice(),
            [CaptureCommand::Start { .. }]
        ),
        "{effects:#?}"
    );
    // A preview outside the picker is refused.
    let effects = user(&mut app, UserAction::PreviewShareDevice(Some(webcam())));
    assert!(captures(&effects).is_empty());
    // Leaving the call with the picker open closes the preview.
    user(&mut app, UserAction::StopScreenShare);
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    user(&mut app, UserAction::PreviewShareDevice(Some(card())));
    let effects = user(&mut app, UserAction::LeaveVoice);
    assert!(captures(&effects).contains(&CaptureCommand::PreviewDevice(None)));
    assert_eq!(app.voice.streams.device.preview, None);
}

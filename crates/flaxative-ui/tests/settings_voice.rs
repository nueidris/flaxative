//! Settings → Voice & video (Voice plan, Task 21): the sections of the original's
//! `UserVoiceTab.tsx` in order, each control bound to a voice setting or device action, the
//! microphone test and the push-to-talk shortcut recorder. The store is driven through
//! `App::apply` with the fixtures; the widgets run through iced's widget protocol with the
//! software renderer.

use flaxative_core::voice::{
    AudioDevice, AudioDevices, AudioEvent, Denoise, DenoiseStatus, DeviceId, GateLevel,
    NoiseSuppressionBackend, TransmitMode, VoiceProcessingMode, VoiceSettingChange,
    gate_threshold_rms,
};
use flaxative_core::{App, CoreEvent, SettingsTab, UserAction};
use flaxative_ui::screens::settings::voice_video::devices::{
    DefaultPlatform, SAME_AS_OUTPUT, SOUNDS_OUTPUT_HELP, SOUNDS_OUTPUT_LABEL, default_label,
};
use flaxative_ui::screens::settings::voice_video::{
    self, Message as VoiceMessage, mic_test, processing,
};
use flaxative_ui::screens::settings::{self, Message, Outcome, Panel};
use flaxative_ui::theme::Theme;
use iced::keyboard::{self, key};
use iced::{Color, Event, Point, mouse};

mod common;
mod headless;
use common::{app_with_history, user};
use headless::Harness;

const PARITY_LIST: &str = include_str!("../../../docs/parity/settings.toml");

/// Logged in, the settings open on Voice & video.
fn app() -> App {
    let mut app = app_with_history(Vec::new());
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::VoiceVideo)),
    );
    app
}

/// Runs a voice settings message through the settings' `update` and the store.
fn act(app: &mut App, message: VoiceMessage) {
    match settings::update(Message::Voice(message), app) {
        Outcome::Action(action) => {
            app.apply(CoreEvent::User(action));
        }
        other => panic!("expected an action, got {other:?}"),
    }
}

fn page(app: &App) -> voice_video::VoiceVideoModel {
    let model = settings::model(app);
    match model.panels.first() {
        Some(Panel::VoiceVideo(page)) => (**page).clone(),
        other => panic!("expected the voice panel first, got {other:?}"),
    }
}

fn device(id: &str, name: &str, is_default: bool) -> AudioDevice {
    AudioDevice {
        id: DeviceId(id.to_owned()),
        name: name.to_owned(),
        is_default,
    }
}

#[test]
fn sections_in_original_order() {
    let app = app();
    let model = settings::model(&app);
    assert_eq!(model.tab, SettingsTab::VoiceVideo);
    assert!(matches!(model.panels[0], Panel::VoiceVideo(_)));
    // The video section is screen share's (Screen share plan, Task 28).
    assert!(
        matches!(model.panels[1], Panel::ScreenShare(_)),
        "{:?}",
        model.panels
    );
    assert_eq!(
        voice_video::SECTIONS,
        [
            "Input and output",
            "Volume",
            "Voice processing",
            "Mic test",
            "Entrance sound",
            "Soundboard",
            "Voice channels",
        ]
    );
    // The page draws.
    let mut harness = Harness::new();
    let frame = harness.frame(settings::view(&app));
    harness.draw(&frame, Point::ORIGIN, "settings_voice");
}

#[test]
fn custom_mode_reveals_extra_controls() {
    let mut app = app();
    let voice = page(&app).processing;
    assert_eq!(voice.mode, VoiceProcessingMode::Voice);
    assert_eq!(voice.auto_gain, Some(true));
    assert_eq!(
        voice.custom, None,
        "focused voice hides the custom controls"
    );
    assert!(
        voice.ptt.is_some(),
        "push-to-talk is offered in focused voice"
    );

    act(
        &mut app,
        VoiceMessage::Set(VoiceSettingChange::ProcessingMode(
            VoiceProcessingMode::Studio,
        )),
    );
    let studio = page(&app).processing;
    assert_eq!(studio.ptt, None, "no push-to-talk in direct input");
    assert_eq!(studio.auto_gain, None);
    assert_eq!(studio.custom, None);

    act(
        &mut app,
        VoiceMessage::Set(VoiceSettingChange::ProcessingMode(
            VoiceProcessingMode::Custom,
        )),
    );
    let custom = page(&app).processing;
    let extra = custom.custom.expect("the custom controls");
    assert!(extra.vad_auto_sensitivity);
    assert_eq!(
        extra.vad_threshold, None,
        "the slider hides while automatic"
    );
    assert_eq!(extra.noise_suppression, NoiseSuppressionBackend::Rnnoise);
    assert!(!extra.stereo_microphone);
    assert_eq!(custom.auto_gain, Some(true));

    act(
        &mut app,
        VoiceMessage::Set(VoiceSettingChange::VadAutoSensitivity(false)),
    );
    let manual = page(&app).processing.custom.expect("the custom controls");
    assert_eq!(manual.vad_threshold, Some(50));

    // A backend the client lacks says what runs instead.
    act(
        &mut app,
        VoiceMessage::Set(VoiceSettingChange::NoiseSuppression(Some(
            NoiseSuppressionBackend::Speex,
        ))),
    );
    let fallback = page(&app).processing.custom.expect("the custom controls");
    assert_eq!(
        fallback.fallback.as_deref(),
        Some("Speex could not start. Using RNNoise instead.")
    );

    let mut harness = Harness::new();
    let frame = harness.frame(settings::view(&app));
    harness.draw(&frame, Point::ORIGIN, "settings_voice_custom");
}

/// Nothing cancels echo yet (#90): the row says so and its switch does nothing, while the
/// switch of the row above it works.
#[test]
fn echo_cancellation_is_shown_as_unavailable() {
    let mut app = app();
    act(
        &mut app,
        VoiceMessage::Set(VoiceSettingChange::ProcessingMode(
            VoiceProcessingMode::Custom,
        )),
    );
    let model = page(&app).processing;
    let mut harness = Harness::new();
    let mut frame = harness.frame(processing::view(&model));
    let placed = harness.placed(&mut frame);
    let row = |label: &str| {
        placed
            .iter()
            .find(|(text, _)| text == label)
            .map(|(_, bounds)| *bounds)
            .unwrap_or_else(|| panic!("no {label:?} in {placed:?}"))
    };
    let (stereo, stereo_help) = (
        row(processing::STEREO_MICROPHONE),
        row(processing::STEREO_MICROPHONE_DESCRIPTION),
    );
    let (echo, echo_help) = (
        row(processing::ECHO_CANCELLATION),
        row(processing::ECHO_CANCELLATION_UNAVAILABLE),
    );
    // Inside the card's 16 px padding, level with the middle of the row.
    let x = harness.size().width - 16.0 - 20.0;
    let middle = |top: iced::Rectangle, bottom: iced::Rectangle| {
        Point::new(x, f32::midpoint(top.y, bottom.y + bottom.height))
    };

    let published = harness.click(&mut frame, middle(stereo, stereo_help), mouse::Button::Left);
    assert_eq!(
        published,
        [VoiceMessage::Set(VoiceSettingChange::StereoMicrophone(
            Some(true)
        ))]
    );
    let published = harness.click(&mut frame, middle(echo, echo_help), mouse::Button::Left);
    assert!(published.is_empty(), "{published:?}");
}

/// #868: DeepFilterNet is the client's own. The notice under the choice follows what the
/// audio engine says: nothing while it runs, "until it is ready" while it loads, and why it
/// could not start when it cannot.
#[test]
fn deep_filter_notice_says_why_it_could_not_start() {
    let mut app = app();
    act(
        &mut app,
        VoiceMessage::Set(VoiceSettingChange::ProcessingMode(
            VoiceProcessingMode::Custom,
        )),
    );
    act(
        &mut app,
        VoiceMessage::Set(VoiceSettingChange::NoiseSuppression(Some(
            NoiseSuppressionBackend::DeepFilter,
        ))),
    );
    let fallback = |app: &App| {
        page(app)
            .processing
            .custom
            .expect("the custom controls")
            .fallback
    };
    // Before any capture the engine has said nothing: no notice (not "could not start").
    assert_eq!(fallback(&app), None);

    app.apply(CoreEvent::Audio(AudioEvent::Denoise(
        DenoiseStatus::Starting {
            requested: Denoise::DeepFilter,
            standing_in: Denoise::Rnnoise,
        },
    )));
    assert_eq!(
        fallback(&app).as_deref(),
        Some("Using RNNoise until DeepFilterNet is ready.")
    );

    app.apply(CoreEvent::Audio(AudioEvent::Denoise(
        DenoiseStatus::Running(Denoise::DeepFilter),
    )));
    assert_eq!(fallback(&app), None, "DeepFilterNet runs");

    app.apply(CoreEvent::Audio(AudioEvent::Denoise(
        DenoiseStatus::Failed {
            requested: Denoise::DeepFilter,
            standing_in: Denoise::Rnnoise,
            reason: "its model could not be read (unexpected end of file)".to_owned(),
        },
    )));
    assert_eq!(
        fallback(&app).as_deref(),
        Some(
            "DeepFilterNet could not start: its model could not be read (unexpected end of \
             file). Using RNNoise instead."
        )
    );

    // A failure of DeepFilterNet is not shown under another choice.
    act(
        &mut app,
        VoiceMessage::Set(VoiceSettingChange::NoiseSuppression(Some(
            NoiseSuppressionBackend::Rnnoise,
        ))),
    );
    assert_eq!(fallback(&app), None);
}

#[test]
fn device_dropdown_lists_devices_and_marks_default() {
    let mut app = app();
    // Before the engine lists anything: the system default only.
    let none = page(&app).devices;
    assert_eq!(none.input.options.len(), 1);
    assert_eq!(
        none.input.options[0].label,
        default_label(DefaultPlatform::current(), None)
    );

    app.apply(CoreEvent::Audio(AudioEvent::Devices(AudioDevices {
        inputs: vec![
            device("hw:0", "Built-in Microphone", true),
            device("usb:1", "Yeti Stereo Microphone", false),
        ],
        outputs: vec![device("hw:0,out", "Speakers", true)],
    })));
    let devices = page(&app).devices;
    let labels: Vec<&str> = devices
        .input
        .options
        .iter()
        .map(|option| option.label.as_str())
        .collect();
    assert_eq!(
        labels,
        [
            default_label(DefaultPlatform::current(), Some("Built-in Microphone")).as_str(),
            "Built-in Microphone",
            "Yeti Stereo Microphone"
        ]
    );
    assert_eq!(devices.input.selected, DeviceId::system_default());
    assert_eq!(
        devices.output.options[0].label,
        default_label(DefaultPlatform::current(), Some("Speakers"))
    );

    // Choosing one goes to the store as a device action.
    let usb = DeviceId("usb:1".to_owned());
    match settings::update(Message::Voice(VoiceMessage::InputDevice(usb.clone())), &app) {
        Outcome::Action(UserAction::SetInputDevice(id)) => assert_eq!(id, usb),
        other => panic!("expected SetInputDevice, got {other:?}"),
    }
    act(&mut app, VoiceMessage::InputDevice(usb.clone()));
    assert_eq!(page(&app).devices.input.selected, usb);

    // Unplugged: the default is used, the choice is kept and still listed.
    app.apply(CoreEvent::Audio(AudioEvent::Devices(AudioDevices {
        inputs: vec![device("hw:0", "Built-in Microphone", true)],
        outputs: Vec::new(),
    })));
    let unplugged = page(&app).devices.input;
    assert_eq!(unplugged.selected, DeviceId::system_default());
}

#[test]
fn missing_microphone_notice_follows_the_effective_selector() {
    let mut app = app();
    let usb = DeviceId("private-test-usb-id".to_owned());
    let notice = |label: &str| {
        format!(
            "The selected microphone is unavailable. The input selection is {label}; your saved choice is kept."
        )
    };

    // Before enumeration the store cannot know whether the saved choice is missing.
    assert_eq!(page(&app).devices.input_fallback_notice, None);
    act(&mut app, VoiceMessage::InputDevice(usb.clone()));
    let unresolved = page(&app).devices;
    assert_eq!(unresolved.input.selected, usb);
    assert_eq!(unresolved.input_fallback_notice, None);

    // A reported empty list is different from an unresolved one.
    app.apply(CoreEvent::Audio(AudioEvent::Devices(
        AudioDevices::default(),
    )));
    let missing = page(&app).devices;
    assert_eq!(missing.input.selected, DeviceId::system_default());
    let generic = notice(&default_label(DefaultPlatform::current(), None));
    assert_eq!(missing.input_fallback_notice.as_deref(), Some(generic.as_str()));
    assert_eq!(app.machine.voice.settings.input_device, usb);

    // The notice uses the same friendly default label as the dropdown, never the
    // saved raw device ID. It describes selection, not a successful hardware open.
    let built_in = device("private-test-default-id", "Built-in Microphone", true);
    let alternate = device(&usb.0, "USB microphone", false);
    app.apply(CoreEvent::Audio(AudioEvent::Devices(AudioDevices {
        inputs: vec![built_in.clone()],
        outputs: Vec::new(),
    })));
    let missing = page(&app).devices;
    let expected = notice(&default_label(
        DefaultPlatform::current(),
        Some("Built-in Microphone"),
    ));
    let shown = missing.input_fallback_notice.as_deref().expect("missing selection notice");
    assert_eq!(shown, expected.as_str());
    assert!(!shown.contains(usb.0.as_str()));
    assert!(!shown.contains(built_in.id.0.as_str()));
    assert_eq!(app.machine.voice.settings.input_device, usb);
    let mut harness = Harness::new();
    let mut frame = harness.frame(voice_video::devices::view(&missing));
    let placed = harness.placed(&mut frame);
    assert!(placed.iter().any(|(text, _)| text == &expected));

    // Reappearing exact saved input hides the notice without rewriting preferences.
    app.apply(CoreEvent::Audio(AudioEvent::Devices(AudioDevices {
        inputs: vec![built_in.clone(), alternate],
        outputs: Vec::new(),
    })));
    let returned = page(&app).devices;
    assert_eq!(returned.input.selected, usb);
    assert_eq!(returned.input_fallback_notice, None);
    assert_eq!(app.machine.voice.settings.input_device, usb);

    // Intentionally selecting the system default has no missing-choice notice.
    act(
        &mut app,
        VoiceMessage::InputDevice(DeviceId::system_default()),
    );
    app.apply(CoreEvent::Audio(AudioEvent::Devices(AudioDevices {
        inputs: vec![built_in],
        outputs: Vec::new(),
    })));
    let chosen_default = page(&app).devices;
    assert_eq!(chosen_default.input.selected, DeviceId::system_default());
    assert_eq!(chosen_default.input_fallback_notice, None);
    assert_eq!(
        app.machine.voice.settings.input_device,
        DeviceId::system_default()
    );
}

/// #933, #1000: "Sounds and streams output device", under the output device, "Same as
/// output device" by default and then the output dropdown's options.
#[test]
fn stream_output_device_dropdown() {
    let mut app = app();
    // Before the engine lists anything: "Same as output device" and the system default.
    let none = page(&app).devices.stream_output;
    assert_eq!(none.selected, None);
    assert_eq!(
        none.selected_option().map(|option| option.label.as_str()),
        Some(SAME_AS_OUTPUT)
    );

    app.apply(CoreEvent::Audio(AudioEvent::Devices(AudioDevices {
        inputs: vec![device("hw:0", "Built-in Microphone", true)],
        outputs: vec![
            device("hw:0,out", "Speakers", true),
            device("usb:dac", "USB DAC", false),
        ],
    })));
    let devices = page(&app).devices;
    let labels: Vec<&str> = devices
        .stream_output
        .options
        .iter()
        .map(|option| option.label.as_str())
        .collect();
    let output_labels: Vec<&str> = devices
        .output
        .options
        .iter()
        .map(|option| option.label.as_str())
        .collect();
    assert_eq!(labels[0], SAME_AS_OUTPUT);
    assert_eq!(labels[1..], output_labels[..], "the same device list");
    assert_eq!(devices.stream_output.options[0].id, None);
    assert_eq!(devices.stream_output.selected, None);

    // Choosing one goes to the store as its own device action and is shown.
    let dac = DeviceId("usb:dac".to_owned());
    match settings::update(
        Message::Voice(VoiceMessage::StreamOutputDevice(Some(dac.clone()))),
        &app,
    ) {
        Outcome::Action(UserAction::SetStreamOutputDevice(id)) => {
            assert_eq!(id, Some(dac.clone()));
        }
        other => panic!("expected SetStreamOutputDevice, got {other:?}"),
    }
    act(
        &mut app,
        VoiceMessage::StreamOutputDevice(Some(dac.clone())),
    );
    let picker = page(&app).devices.stream_output;
    assert_eq!(picker.selected, Some(dac.clone()));
    assert_eq!(
        picker.selected_option().map(|option| option.label.as_str()),
        Some("USB DAC")
    );
    // The output device is left alone.
    assert_eq!(
        page(&app).devices.output.selected,
        DeviceId::system_default()
    );

    // Unplugged: the sounds play on the output device, which the dropdown says;
    // the choice is kept.
    app.apply(CoreEvent::Audio(AudioEvent::Devices(AudioDevices {
        inputs: vec![device("hw:0", "Built-in Microphone", true)],
        outputs: vec![device("hw:0,out", "Speakers", true)],
    })));
    assert_eq!(page(&app).devices.stream_output.selected, None);
    assert_eq!(app.machine.voice.settings.stream_output_device, Some(dac));

    // Back to "Same as output device".
    act(&mut app, VoiceMessage::StreamOutputDevice(None));
    assert_eq!(app.machine.voice.settings.stream_output_device, None);
}

/// #933, #1000: the sounds and streams output dropdown is drawn under the output device's,
/// with what it covers under its label, and opens on a click.
#[test]
fn stream_output_device_row_sits_under_the_output_device() {
    let mut app = app();
    app.apply(CoreEvent::Audio(AudioEvent::Devices(AudioDevices {
        inputs: vec![device("hw:0", "Built-in Microphone", true)],
        outputs: vec![
            device("hw:0,out", "Speakers", true),
            device("usb:dac", "USB DAC", false),
        ],
    })));
    let model = page(&app).devices;
    let mut harness = Harness::new();
    let mut frame = harness.frame(voice_video::devices::view(&model));
    let placed = harness.placed(&mut frame);
    let row = |label: &str| {
        placed
            .iter()
            .find(|(text, _)| text == label)
            .map(|(_, bounds)| *bounds)
            .unwrap_or_else(|| panic!("no {label:?} in {placed:?}"))
    };
    let (input, output, stream) = (
        row("Input device"),
        row("Output device"),
        row(SOUNDS_OUTPUT_LABEL),
    );
    let help = row(SOUNDS_OUTPUT_HELP);
    assert!(
        input.y < output.y && output.y < stream.y && stream.y < help.y,
        "{placed:?}"
    );
    // Same left edge as the rows above, the label and its help text clear of the output
    // device's row.
    assert!((stream.x - output.x).abs() < 0.5);
    assert!((help.x - output.x).abs() < 0.5);
    assert!(stream.y > output.y + output.height, "{placed:?}");
    assert!(help.y >= stream.y + stream.height - 0.5, "{placed:?}");
    // The label fits beside the dropdown on one line.
    assert!(stream.height < 25.0, "{placed:?}");

    // A click on the row's dropdown opens it (iced's list draws its options itself; what
    // they are and what choosing one sends is checked on the model above).
    assert!(harness.overlay(&mut frame).is_none(), "closed at first");
    let at = Point::new(harness.size().width - 20.0, stream.center_y());
    harness.click(&mut frame, at, mouse::Button::Left);
    assert!(harness.overlay(&mut frame).is_some(), "the dropdown opened");
}

#[test]
fn default_option_names_the_platform_and_endpoint() {
    // `formatVoiceAudioDeviceLabel`: "<platform> default (<endpoint>)", bare without one.
    assert_eq!(
        default_label(DefaultPlatform::Linux, Some("Speakers")),
        "Linux default (Speakers)"
    );
    assert_eq!(default_label(DefaultPlatform::Linux, None), "Linux default");
    assert_eq!(
        default_label(DefaultPlatform::Windows, Some("Headset")),
        "Windows default (Headset)"
    );
    assert_eq!(
        default_label(DefaultPlatform::MacOs, Some("MacBook Pro Microphone")),
        "macOS default (MacBook Pro Microphone)"
    );
    let expected = if cfg!(windows) {
        DefaultPlatform::Windows
    } else if cfg!(target_os = "macos") {
        DefaultPlatform::MacOs
    } else {
        DefaultPlatform::Linux
    };
    assert_eq!(DefaultPlatform::current(), expected);

    // The dropdowns' first option names the listed default device.
    let mut app = app();
    app.apply(CoreEvent::Audio(AudioEvent::Devices(AudioDevices {
        inputs: vec![
            device("pipewire:usb-mic", "Yeti Stereo Microphone", false),
            device("pipewire:builtin-mic", "Built-in Microphone", true),
        ],
        outputs: vec![device("pipewire:usb-dac", "USB DAC", false)],
    })));
    let devices = page(&app).devices;
    assert_eq!(devices.input.options[0].id, DeviceId::system_default());
    assert_eq!(
        devices.input.options[0].label,
        default_label(expected, Some("Built-in Microphone"))
    );
    // No output is the system default: the bare label.
    assert_eq!(
        devices.output.options[0].label,
        default_label(expected, None)
    );
}

#[test]
fn devices_sorted_default_first_then_by_name() {
    let mut app = app();
    app.apply(CoreEvent::Audio(AudioEvent::Devices(AudioDevices {
        inputs: Vec::new(),
        outputs: vec![
            device("pipewire:hdmi", "HDMI Output", false),
            device("pipewire:dac", "audioengine D1", false),
            device("pipewire:speakers", "Speakers", true),
            device("pipewire:bt", "bluetooth headset", false),
        ],
    })));
    let labels: Vec<String> = page(&app)
        .devices
        .output
        .options
        .into_iter()
        .map(|option| option.label)
        .collect();
    assert_eq!(
        labels,
        [
            default_label(DefaultPlatform::current(), Some("Speakers")).as_str(),
            "Speakers",
            "audioengine D1",
            "bluetooth headset",
            "HDMI Output",
        ]
    );
}

#[test]
fn ptt_recorder_captures_key() {
    let mut app = app();
    act(
        &mut app,
        VoiceMessage::Set(VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk)),
    );
    let ptt = page(&app).processing.ptt.expect("push-to-talk controls");
    assert!(ptt.enabled);
    let details = ptt.details.expect("shortcut and release delay");
    assert_eq!(details.key, None);
    assert_eq!(details.release_delay_ms, 20);

    // The recorder alone: click it, then press F.
    let mut harness = Harness::new();
    let mut frame = harness.frame(processing::ptt_recorder(None));
    let inside = Point::new(10.0, 10.0);
    let press = |code: key::Code| {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Unidentified,
            modified_key: keyboard::Key::Unidentified,
            physical_key: key::Physical::Code(code),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::empty(),
            text: None,
            repeat: false,
        })
    };
    assert!(
        harness
            .event(&mut frame, inside, &press(key::Code::KeyF))
            .is_empty(),
        "keys mean nothing until the recorder is clicked"
    );
    let clicked = harness.click(&mut frame, inside, mouse::Button::Left);
    assert!(clicked.is_empty(), "{clicked:?}");
    let recorded = harness.event(&mut frame, inside, &press(key::Code::KeyF));
    assert_eq!(
        recorded,
        [VoiceMessage::Set(VoiceSettingChange::PttKey(Some(
            "KeyF".to_owned()
        )))]
    );
    // Recorded once: the next key is not taken.
    assert!(
        harness
            .event(&mut frame, inside, &press(key::Code::KeyG))
            .is_empty()
    );
    // Escape gives up recording.
    harness.click(&mut frame, inside, mouse::Button::Left);
    assert!(
        harness
            .event(&mut frame, inside, &press(key::Code::Escape))
            .is_empty()
    );
    assert!(
        harness
            .event(&mut frame, inside, &press(key::Code::KeyG))
            .is_empty()
    );

    act(
        &mut app,
        VoiceMessage::Set(VoiceSettingChange::PttKey(Some("KeyF".to_owned()))),
    );
    let details = page(&app)
        .processing
        .ptt
        .and_then(|ptt| ptt.details)
        .expect("details");
    assert_eq!(details.key.as_deref(), Some("KeyF"));
    assert_eq!(processing::key_label("KeyF"), "F");
    assert_eq!(processing::key_label("Digit4"), "4");
    assert_eq!(processing::key_label("ControlLeft"), "ControlLeft");
    assert_eq!(
        processing::key_name(key::Physical::Code(key::Code::KeyF)).as_deref(),
        Some("KeyF")
    );
}

#[test]
fn mic_test_button_and_level_meter() {
    let mut app = app();
    assert!(!page(&app).mic_test.testing);
    act(&mut app, VoiceMessage::StartMicTest);
    assert!(page(&app).mic_test.testing);
    app.apply(CoreEvent::Audio(AudioEvent::LocalLevel {
        rms: 0.1,
        gate_open: true,
        gate: None,
    }));
    let meter = page(&app).mic_test;
    assert!(meter.gate_open);
    assert!(meter.level > 50, "{}", meter.level);
    act(&mut app, VoiceMessage::StopMicTest);
    assert!(!page(&app).mic_test.testing);
}

/// [`app`] on the custom profile, voice activity, the threshold set by hand at `value`.
fn manual_threshold(value: u8) -> App {
    let mut app = app();
    for change in [
        VoiceSettingChange::ProcessingMode(VoiceProcessingMode::Custom),
        VoiceSettingChange::TransmitMode(TransmitMode::VoiceActivity),
        VoiceSettingChange::VadAutoSensitivity(false),
        VoiceSettingChange::VadThreshold(value),
    ] {
        act(&mut app, VoiceMessage::Set(change));
    }
    app
}

/// The engine's report: the gate saw `level_rms` against `threshold_rms`.
fn gate_report(app: &mut App, level_rms: f32, threshold_rms: f32) {
    app.apply(CoreEvent::Audio(AudioEvent::LocalLevel {
        rms: if level_rms >= threshold_rms {
            level_rms
        } else {
            0.0
        },
        gate_open: level_rms >= threshold_rms,
        gate: Some(GateLevel {
            level_rms,
            threshold_rms,
        }),
    }));
}

/// Charles, 2026-11-27: "the threshold should be shown in the mic test bar as a notch". A
/// manual threshold is marked where the meter puts that level, whether the test runs or
/// not, and moves with the slider.
#[test]
fn mic_test_marks_the_manual_threshold_on_the_meters_scale() {
    for value in [0, 20, 50, 75, 100] {
        let app = manual_threshold(value);
        let meter = page(&app).mic_test;
        assert!(!meter.testing);
        assert_eq!(
            meter.threshold,
            Some(mic_test::meter_position(gate_threshold_rms(value))),
            "slider at {value}"
        );
        assert!(!meter.automatic && meter.adjustable);
    }
    // -40 dBFS is a third of the meter; the default 0.008 just under it.
    assert_eq!(mic_test::meter_position(0.01), 333);
    assert_eq!(
        page(&manual_threshold(50)).mic_test.threshold,
        Some(mic_test::meter_position(0.008))
    );

    // Dragging the slider moves the mark at once, the test running or not.
    let mut app = manual_threshold(50);
    act(&mut app, VoiceMessage::StartMicTest);
    let before = page(&app).mic_test.threshold.expect("a mark");
    act(
        &mut app,
        VoiceMessage::Set(VoiceSettingChange::VadThreshold(80)),
    );
    let after = page(&app).mic_test.threshold.expect("a mark");
    assert!(after > before);
    assert_eq!(after, mic_test::meter_position(gate_threshold_rms(80)));
}

/// The fill shows what the gate compares; just below the mark it is short of it and muted,
/// just above it reaches past the mark in the brand colour.
#[test]
fn mic_test_fill_meets_the_mark_where_the_gate_opens() {
    let mut app = manual_threshold(60);
    act(&mut app, VoiceMessage::StartMicTest);
    let threshold = gate_threshold_rms(60);

    gate_report(&mut app, threshold * 0.95, threshold);
    let below = page(&app).mic_test;
    assert!(below.level < below.threshold.expect("a mark"));
    assert!(below.level > 0, "the level below the threshold shows");
    assert!(!below.gate_open);

    gate_report(&mut app, threshold * 1.05, threshold);
    let above = page(&app).mic_test;
    assert!(above.level > above.threshold.expect("a mark"));
    assert!(above.gate_open);
}

/// The automatic threshold is marked where the engine has it, moving as it adapts; before
/// the engine said, nothing is marked. "Automatic" is noted either way.
#[test]
fn mic_test_marks_the_automatic_threshold_the_engine_reports() {
    let mut app = app();
    let meter = page(&app).mic_test;
    assert_eq!(
        meter.threshold, None,
        "the default profile follows the room"
    );
    assert!(meter.automatic && !meter.adjustable);
    act(&mut app, VoiceMessage::StartMicTest);
    gate_report(&mut app, 0.0005, 0.002);
    let meter = page(&app).mic_test;
    assert_eq!(meter.threshold, Some(mic_test::meter_position(0.002)));
    assert_eq!(meter.level, mic_test::meter_position(0.0005));
    gate_report(&mut app, 0.0005, 0.004);
    assert_eq!(
        page(&app).mic_test.threshold,
        Some(mic_test::meter_position(0.004))
    );
    let mut harness = Harness::new();
    let mut frame = harness.frame(mic_test::view(&page(&app).mic_test));
    assert!(
        harness
            .texts(&mut frame)
            .contains(&mic_test::AUTOMATIC.to_owned())
    );
    // The custom profile with "Auto-set activity threshold" is the same.
    act(
        &mut app,
        VoiceMessage::Set(VoiceSettingChange::ProcessingMode(
            VoiceProcessingMode::Custom,
        )),
    );
    let meter = page(&app).mic_test;
    assert!(meter.automatic);
    assert_eq!(meter.threshold, Some(mic_test::meter_position(0.004)));
}

/// Push-to-talk has no gate: no mark, no note, the meter as before.
#[test]
fn mic_test_has_no_mark_without_a_gate() {
    let mut app = manual_threshold(50);
    act(
        &mut app,
        VoiceMessage::Set(VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk)),
    );
    act(&mut app, VoiceMessage::StartMicTest);
    app.apply(CoreEvent::Audio(AudioEvent::LocalLevel {
        rms: 0.1,
        gate_open: true,
        gate: None,
    }));
    let meter = page(&app).mic_test;
    assert_eq!(meter.threshold, None);
    assert!(!meter.automatic && !meter.adjustable);
    assert_eq!(meter.level, mic_test::meter_position(0.1));
    let mut harness = Harness::new();
    let mut frame = harness.frame(mic_test::view(&meter));
    assert!(
        !harness
            .texts(&mut frame)
            .contains(&mic_test::AUTOMATIC.to_owned())
    );
}

/// The colour at a pixel, without its alpha.
fn rgb(color: Color) -> [u8; 3] {
    let [r, g, b, _] = color.into_rgba8();
    [r, g, b]
}

fn near(pixel: [u8; 4], color: [u8; 3]) -> bool {
    pixel[..3]
        .iter()
        .zip(color)
        .all(|(&a, b)| a.abs_diff(b) <= 3)
}

/// Where the meter is drawn in `pixels`: its middle row and its first and last columns.
fn meter_in(pixels: &[u8]) -> (usize, usize, usize) {
    let colors = Theme::DARK.colors();
    let rail = rgb(colors.background_tertiary);
    let width = headless::SIZE.width as usize;
    let height = headless::SIZE.height as usize;
    let count = |y: usize| {
        (0..width)
            .filter(|&x| near(headless::pixel(pixels, x, y), rail))
            .count()
    };
    // The rail is the thickest band of rows mostly in its colour (the bar's 1 px border
    // can be close to it); its middle row.
    let rows: Vec<bool> = (0..height).map(|y| count(y) > width / 4).collect();
    let mut band = (0, 0);
    let mut y = 0;
    while y < height {
        if rows[y] {
            let start = y;
            while y < height && rows[y] {
                y += 1;
            }
            if y - start > band.1 - band.0 {
                band = (start, y);
            }
        }
        y += 1;
    }
    assert!(band.1 - band.0 >= 4, "a rail is drawn");
    let y = (band.0 + band.1) / 2;
    // The rounded ends are full in the middle row; the meter is its longest run of the
    // rail's, the fill's or the muted colour.
    let meter_colors = [rail, rgb(colors.brand_primary), rgb(colors.text_tertiary)];
    let on = |x: usize| {
        meter_colors
            .iter()
            .any(|&color| near(headless::pixel(pixels, x, y), color))
    };
    // The mark's line (and its blended edges) crosses the middle row: a run goes on over a
    // gap of a few pixels.
    let mut best = (0, 0);
    let mut x = 0;
    while x < width {
        if on(x) {
            let start = x;
            while x < width && (on(x) || (x + 1..(x + 5).min(width)).any(on)) {
                x += 1;
            }
            if x - start > best.1 - best.0 {
                best = (start, x - 1);
            }
        }
        x += 1;
    }
    (y, best.0, best.1)
}

/// The mark on the meter and the fill's colour, as drawn: the mark's line is where the
/// model puts it on the fill's scale, the fill muted below it and brand above.
#[test]
fn mic_test_draws_the_mark_and_colours_the_fill() {
    let colors = Theme::DARK.colors();
    let threshold = gate_threshold_rms(60);
    for (level, open) in [(threshold * 0.8, false), (threshold * 1.25, true)] {
        let mut app = manual_threshold(60);
        act(&mut app, VoiceMessage::StartMicTest);
        gate_report(&mut app, level, threshold);
        let meter = page(&app).mic_test;
        let mut harness = Harness::new();
        let frame = harness.frame(mic_test::view(&meter));
        let pixels = harness.draw(&frame, Point::ORIGIN, "mic_test_mark");
        let (y, first, last) = meter_in(&pixels);
        let width = (last - first + 1) as f32;
        let at = |position: u16| first as f32 + width * f32::from(position) / 1000.0;

        // The fill: from the start to its level, in the colour of the gate.
        let fill_end = at(meter.level);
        let fill = if open {
            colors.brand_primary
        } else {
            colors.text_tertiary
        };
        let probe = (first as f32 + (fill_end - first as f32) / 2.0) as usize;
        assert!(
            near(headless::pixel(&pixels, probe, y), rgb(fill)),
            "the fill at {probe} is {:?} (gate open: {open})",
            headless::pixel(&pixels, probe, y)
        );
        // The mark's line, above the rail (which is 8 px high in a 16 px layer).
        let mark: Vec<usize> = (first..=last)
            .filter(|&x| near(headless::pixel(&pixels, x, y - 6), rgb(colors.text_primary)))
            .collect();
        assert!(!mark.is_empty(), "a mark is drawn");
        let middle = (mark[0] + mark[mark.len() - 1]) as f32 / 2.0 + 0.5;
        let expected = at(meter.threshold.expect("a mark"));
        assert!(
            (middle - expected).abs() <= 1.5,
            "the mark is at {middle}, the threshold at {expected}"
        );
        // Below the threshold the fill ends before the mark, above it past it.
        assert_eq!(
            fill_end > middle,
            open,
            "fill to {fill_end}, mark at {middle}"
        );
    }
}

/// With the threshold set by hand, a click on the meter sets it to the value marked
/// there; on the automatic threshold the meter takes no clicks.
#[test]
fn mic_test_click_on_the_meter_sets_the_threshold() {
    let manual = manual_threshold(50);
    let meter = page(&manual).mic_test;
    let mut harness = Harness::new();
    let mut frame = harness.frame(mic_test::view(&meter));
    let pixels = harness.draw(&frame, Point::ORIGIN, "mic_test_click");
    let (y, first, last) = meter_in(&pixels);
    let width = (last - first + 1) as f32;
    let target = mic_test::meter_position(gate_threshold_rms(80));
    let x = first as f32 + width * f32::from(target) / 1000.0;
    let published = harness.click(&mut frame, Point::new(x, y as f32), mouse::Button::Left);
    let Some(VoiceMessage::Set(VoiceSettingChange::VadThreshold(value))) = published.first() else {
        panic!("expected the threshold to be set, got {published:?}");
    };
    assert!(value.abs_diff(80) <= 1, "set to {value}");

    let mut auto = app();
    act(
        &mut auto,
        VoiceMessage::Set(VoiceSettingChange::ProcessingMode(
            VoiceProcessingMode::Custom,
        )),
    );
    let meter = page(&auto).mic_test;
    let mut frame = harness.frame(mic_test::view(&meter));
    let published = harness.click(&mut frame, Point::new(x, y as f32), mouse::Button::Left);
    assert!(published.is_empty(), "{published:?}");
}

/// The value of `key = "value"` in one `[[setting]]` block of the parity list.
fn field<'a>(block: &'a str, key: &str) -> Option<&'a str> {
    block.lines().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name.trim() == key).then(|| value.trim().trim_matches('"'))
    })
}

#[test]
fn parity_check_passes() {
    let blocks: Vec<&str> = PARITY_LIST.split("[[setting]]").skip(1).collect();
    let audio: Vec<&str> = blocks
        .iter()
        .copied()
        .filter(|block| {
            field(block, "tab") == Some("voice_video") && field(block, "section") == Some("audio")
        })
        .collect();
    assert!(audio.len() >= 10, "{} audio settings", audio.len());
    for block in &audio {
        let id = field(block, "id").expect("an id");
        let status = field(block, "status").expect("a status");
        let note = field(block, "note");
        match status {
            "done" => {}
            // Partial or later: the note says what is missing or who brings it.
            "planned" | "dropped" => {
                assert!(note.is_some(), "`{id}` is {status} without a note");
            }
            other => panic!("`{id}` has status `{other}`"),
        }
        if note.is_some_and(|note| note.starts_with("Partial")) {
            assert_eq!(status, "done", "`{id}`: a partial setting is built");
        }
    }
    // What the page builds is marked done.
    for id in [
        "voice-video-automatic-gain-control",
        "section-voice_video-input-output",
        "section-voice_video-volume",
        "section-voice_video-voice-processing",
        "section-voice_video-mic-test",
        "section-voice_video-soundboard",
        "section-voice_video-voice-channels",
    ] {
        let block = audio
            .iter()
            .find(|block| field(block, "id") == Some(id))
            .unwrap_or_else(|| panic!("`{id}` is not in the parity list"));
        assert_eq!(field(block, "status"), Some("done"), "`{id}`");
    }
}

// Entrance sound (Text chat plan, Task 60; `EntranceSoundSection.tsx`, `useEntranceSound.ts`).

mod entrance_section {
    use std::time::Duration;

    use flaxative_core::voice::SoundBytes;
    use flaxative_core::{ApiResult, App, CoreError, CoreEvent, Effect, SettingsTab, UserAction};
    use flaxative_ui::files::{PickedFile, SoundOutline};
    use flaxative_ui::screens::main::soundboard::trimmer;
    use flaxative_ui::screens::settings::voice_video::entrance::{
        self, EntranceSectionModel, TileIcon,
    };
    use flaxative_ui::screens::settings::{self, Message, Outcome};
    use fluxer_proto::{EntranceSoundScope, Snowflake};
    use serde_json::json;

    use super::common::{
        GUILD, app_with_history, dispatch, enable_entrance_sounds, entrance_library,
        load_entrance_library, user,
    };

    const GUILD_CREATE: &str = include_str!("../../../fixtures/gateway/guild_create.json");
    const TA_DA: Snowflake = Snowflake(1_554_261_000_000_000_201);
    const DOOR: Snowflake = Snowflake(1_554_261_000_000_000_202);

    /// Logged in with Forked selected and the second guild known, entrance sounds on (or
    /// off), the settings open on Voice & video.
    fn bare(enabled: bool) -> App {
        let mut app = app_with_history(Vec::new());
        app.apply(CoreEvent::Gateway(dispatch(GUILD_CREATE)));
        if enabled {
            enable_entrance_sounds(&mut app);
        }
        user(
            &mut app,
            UserAction::OpenSettings(Some(SettingsTab::VoiceVideo)),
        );
        app
    }

    /// [`bare`] with the library loaded: Door and ta-da, ta-da selected globally and for
    /// Forked.
    fn loaded() -> App {
        let mut app = bare(true);
        load_entrance_library(&mut app, entrance_library(true));
        app
    }

    fn section(app: &App, state: &settings::State) -> EntranceSectionModel {
        entrance::model(app, &state.entrance)
    }

    fn send(state: &mut settings::State, app: &App, message: entrance::Message) -> Outcome {
        settings::update_with(state, Message::Entrance(message), app)
    }

    /// `UserAction` has no `PartialEq`: actions are compared by their `Debug` text.
    fn same(actual: &UserAction, expected: &UserAction) {
        assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
    }

    fn action(outcome: Outcome) -> UserAction {
        match outcome {
            Outcome::Action(action) => action,
            other => panic!("expected an action, got {other:?}"),
        }
    }

    /// Applies `action` and returns the id of the request it sent.
    fn apply(app: &mut App, action: UserAction) -> Option<flaxative_core::EffectId> {
        app.apply(CoreEvent::User(action))
            .into_iter()
            .find_map(|effect| match effect {
                Effect::Api { id, .. } => Some(id),
                _ => None,
            })
    }

    #[test]
    fn opening_the_page_loads_the_library() {
        let app = bare(true);
        let mut state = settings::State::default();
        // With the camera list, which the page also asks for once per opening (Camera 15).
        assert_eq!(
            format!("{:?}", settings::sync(&mut state, &app)),
            "[LoadEntranceSounds, Camera(ListDevices)]"
        );
        // Once per opening.
        assert!(settings::sync(&mut state, &app).is_empty());

        // Closed, then opened again (from anywhere: the participant menu opens the store's
        // settings directly): asked again; the store does not fetch a loaded library twice.
        let mut closed = app.clone();
        user(&mut closed, UserAction::CloseSettings);
        assert!(settings::sync(&mut state, &closed).is_empty());
        assert_eq!(
            format!("{:?}", settings::sync(&mut state, &app)),
            "[LoadEntranceSounds, Camera(ListDevices)]"
        );

        // Another tab does not load it.
        let mut other = app.clone();
        user(
            &mut other,
            UserAction::OpenSettings(Some(SettingsTab::Appearance)),
        );
        let mut state = settings::State::default();
        assert!(settings::sync(&mut state, &other).is_empty());
    }

    #[test]
    fn scope_tiles_and_community_overrides() {
        let app = loaded();
        let state = settings::State::default();
        let model = section(&app, &state);
        let labels: Vec<&str> = model.tiles.iter().map(|tile| tile.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "All communities and DMs",
                "All communities",
                "Direct messages",
                "Forked"
            ]
        );
        let descriptions: Vec<&str> = model
            .tiles
            .iter()
            .map(|tile| tile.description.as_str())
            .collect();
        assert_eq!(
            descriptions,
            [
                "Used by default unless a community or DM sound overrides it.",
                "Used in communities that do not have their own sound.",
                "Used for all direct-message calls.",
                "Used only in this community.",
            ]
        );
        assert_eq!(model.tiles[0].icon, TileIcon::Global);
        assert_eq!(model.tiles[1].icon, TileIcon::Guilds);
        assert_eq!(model.tiles[2].icon, TileIcon::Dms);
        assert!(
            matches!(&model.tiles[3].icon, TileIcon::Guild { image: Some(_), acronym } if acronym == "F"),
            "{:?}",
            model.tiles[3].icon
        );
        let overrides: Vec<&str> = model
            .community_overrides
            .iter()
            .map(|tile| tile.label.as_str())
            .collect();
        assert_eq!(overrides, ["Second Guild"]);
        assert_eq!(entrance::COMMUNITY_OVERRIDES, "Community overrides");
        assert_eq!(entrance::APPLIES_TO, "Applies to");
        assert_eq!(
            model.scope_hint,
            "Used in this community. If you do not set one, Fluxer falls back to your \
             community default, then your global default."
        );
    }

    #[test]
    fn scope_starts_at_the_current_guild() {
        let mut app = loaded();
        let mut state = settings::State::default();
        let model = section(&app, &state);
        assert_eq!(model.scope, EntranceSoundScope::Guild(GUILD));
        assert!(model.tiles[3].selected);
        assert!(!model.tiles[0].selected);

        // Choosing a tile changes the scope.
        assert!(matches!(
            send(
                &mut state,
                &app,
                entrance::Message::SelectScope(EntranceSoundScope::Dms)
            ),
            Outcome::None
        ));
        let model = section(&app, &state);
        assert_eq!(model.scope, EntranceSoundScope::Dms);
        assert!(model.tiles[2].selected);
        assert_eq!(
            model.scope_hint,
            "Used in direct-message calls. If you do not set one, your global sound is used \
             instead."
        );

        // Opened from the DM list: the global scope.
        user(&mut app, UserAction::SelectGuild(None));
        let model = section(&app, &settings::State::default());
        assert_eq!(model.scope, EntranceSoundScope::Global);
        let labels: Vec<&str> = model.tiles.iter().map(|tile| tile.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "All communities and DMs",
                "All communities",
                "Direct messages"
            ]
        );
    }

    #[test]
    fn dropdown_lists_none_and_library_with_durations() {
        let app = loaded();
        let model = section(&app, &settings::State::default());
        assert_eq!(entrance::SOUND_FOR_THIS_SCOPE, "Sound for this scope");
        let labels: Vec<&str> = model
            .choices
            .iter()
            .map(|choice| choice.label.as_str())
            .collect();
        // Newest first, as the library lists them.
        assert_eq!(labels, ["None", "Door (1.3s)", "ta-da (2.4s)"]);
        let values: Vec<Option<Snowflake>> =
            model.choices.iter().map(|choice| choice.value).collect();
        assert_eq!(values, [None, Some(DOOR), Some(TA_DA)]);
        assert_eq!(model.selected, Some(TA_DA));
    }

    #[test]
    fn choosing_a_sound_sends_set_entrance_sound() {
        let mut app = loaded();
        let mut state = settings::State::default();
        let chosen = action(send(
            &mut state,
            &app,
            entrance::Message::SetSound(Some(DOOR)),
        ));
        same(
            &chosen,
            &UserAction::SetEntranceSound {
                scope: EntranceSoundScope::Guild(GUILD),
                sound_id: Some(DOOR),
            },
        );
        apply(&mut app, chosen);
        settings::sync(&mut state, &app);
        // While the server is asked, nothing is said yet.
        assert_eq!(section(&app, &state).message, None);
        app.apply(CoreEvent::Api(ApiResult::EntranceSelectionSet {
            scope_id: format!("guild:{}", GUILD.0),
            sound_id: Some(DOOR),
        }));
        settings::sync(&mut state, &app);
        let model = section(&app, &state);
        let message = model.message.expect("a message");
        assert_eq!(message.text, "Entrance sound saved");
        assert!(!message.error);
        assert_eq!(model.selected, Some(DOOR));
    }

    #[test]
    fn choosing_none_clears_the_scope() {
        let mut app = loaded();
        let mut state = settings::State::default();
        let cleared = action(send(&mut state, &app, entrance::Message::SetSound(None)));
        same(
            &cleared,
            &UserAction::SetEntranceSound {
                scope: EntranceSoundScope::Guild(GUILD),
                sound_id: None,
            },
        );
        let id = apply(&mut app, cleared).expect("a request");
        settings::sync(&mut state, &app);
        app.apply(CoreEvent::EffectFailed {
            id,
            error: CoreError::Network("offline".to_owned()),
        });
        settings::sync(&mut state, &app);
        let message = section(&app, &state).message.expect("a message");
        assert_eq!(message.text, "Couldn't remove entrance sound");
        assert_eq!(message.detail.as_deref(), Some("Try again in a moment."));
        assert!(message.error);

        // Again, and the server agrees.
        let cleared = action(send(&mut state, &app, entrance::Message::SetSound(None)));
        apply(&mut app, cleared);
        settings::sync(&mut state, &app);
        app.apply(CoreEvent::Api(ApiResult::EntranceSelectionSet {
            scope_id: format!("guild:{}", GUILD.0),
            sound_id: None,
        }));
        settings::sync(&mut state, &app);
        let model = section(&app, &state);
        assert_eq!(
            model.message.map(|message| message.text).as_deref(),
            Some("Entrance sound removed")
        );
        assert_eq!(model.selected, None);
    }

    #[test]
    fn resolved_card_shows_set_here_or_inherited_from() {
        let app = loaded();
        let mut state = settings::State::default();
        let card = section(&app, &state).card.expect("a card");
        assert_eq!(card.sound_id, TA_DA);
        assert_eq!(card.name, "ta-da");
        assert_eq!(card.duration, "2.4s");
        assert_eq!(card.badge, "Set here");
        assert_eq!(card.inherited_from, None);

        send(
            &mut state,
            &app,
            entrance::Message::SelectScope(EntranceSoundScope::Dms),
        );
        let card = section(&app, &state).card.expect("a card");
        assert_eq!(card.badge, "Inherited");
        assert_eq!(
            card.inherited_from.as_deref(),
            Some("Inherited from All communities and DMs")
        );
        assert_eq!(entrance::PREVIEW_SOUND, "Preview sound");
    }

    #[test]
    fn empty_scope_says_no_entrance_sound_set_here() {
        let mut app = bare(true);
        let mut library = entrance_library(true);
        library["selections"] = json!([]);
        load_entrance_library(&mut app, library);
        let model = section(&app, &settings::State::default());
        assert_eq!(model.card, None);
        assert_eq!(model.selected, None);
        assert_eq!(entrance::NO_SOUND_SET_HERE, "No entrance sound set here");
    }

    #[test]
    fn upload_new_goes_through_the_entrance_trimmer() {
        let app = loaded();
        let mut state = settings::State::default();
        let model = section(&app, &state);
        assert!(model.can_upload);
        assert_eq!(model.library_count, "Library: 2 of 8");
        assert_eq!(entrance::UPLOAD_NEW, "Upload new");

        let Outcome::PickSoundFile(pick) = send(&mut state, &app, entrance::Message::Upload) else {
            panic!("expected the open dialog");
        };
        let picked = PickedFile {
            path: "/home/charlie/door knock.mp3".into(),
            name: "door knock.mp3".to_owned(),
            size: 40_000,
            content_type: "audio/mpeg".to_owned(),
        };
        let Outcome::ReadSoundFile(read) = send(&mut state, &app, pick.answer(Some(picked))) else {
            panic!("expected a read");
        };
        // A source of up to 20 MiB is read; the trimmer cuts it down.
        assert_eq!(read.max_bytes, 20 * 1024 * 1024);
        let source: SoundBytes = b"ID3 door knock".to_vec().into();
        let Outcome::OutlineSound(outline) =
            send(&mut state, &app, read.answer(Ok(source.clone())))
        else {
            panic!("expected an outline");
        };
        let trim = state.entrance.trimmer.as_ref().expect("the trimmer");
        assert_eq!(trim.config(), trimmer::ENTRANCE);
        assert_eq!(
            section(&app, &state).trimmer.expect("drawn").title,
            "Trim entrance sound"
        );
        let answered = outline.answer(Ok(SoundOutline {
            duration: Duration::from_secs(3),
            channels: 2,
            peaks: vec![0.5; 300],
            truncated: false,
        }));
        assert!(matches!(
            send(&mut state, &app, entrance::Message::Trimmer(answered)),
            Outcome::None
        ));
        let Outcome::TrimSound(trim) = send(
            &mut state,
            &app,
            entrance::Message::Trimmer(trimmer::Message::Use),
        ) else {
            panic!("expected a trim");
        };
        assert!(trim.mono);
        assert_eq!(trim.range, Duration::ZERO..Duration::from_secs(3));
        let wav: SoundBytes = b"RIFF....WAVE".to_vec().into();
        let uploaded = action(send(
            &mut state,
            &app,
            entrance::Message::Trimmer(trim.answer(Ok(wav.clone()))),
        ));
        same(
            &uploaded,
            &UserAction::UploadEntranceSound {
                name: "door knock".to_owned(),
                bytes: wav,
                select_for: EntranceSoundScope::Guild(GUILD),
            },
        );
        assert!(state.entrance.trimmer.is_none());
    }

    #[test]
    fn library_full_disables_upload_with_the_message() {
        let mut app = bare(true);
        let mut library = entrance_library(false);
        let first = library["sounds"][0].clone();
        for n in 0..7u64 {
            let mut sound = first.clone();
            sound["id"] = json!((1_554_261_000_000_000_300 + n).to_string());
            library["sounds"]
                .as_array_mut()
                .expect("sounds")
                .push(sound);
        }
        load_entrance_library(&mut app, library);
        let mut state = settings::State::default();
        let model = section(&app, &state);
        assert_eq!(model.library_count, "Library: 8 of 8");
        assert!(!model.can_upload);
        assert_eq!(
            model.upload_blocked.as_deref(),
            Some("Library full (8 sounds max). Delete one before adding another.")
        );
        assert!(matches!(
            send(&mut state, &app, entrance::Message::Upload),
            Outcome::None
        ));
    }

    #[test]
    fn library_rows_preview_and_delete_with_confirmation() {
        let app = loaded();
        let mut state = settings::State::default();
        let model = section(&app, &state);
        let rows: Vec<(&str, &str)> = model
            .library
            .iter()
            .map(|row| (row.name.as_str(), row.detail.as_str()))
            .collect();
        assert_eq!(rows, [("Door", "1.3s"), ("ta-da", "2.4s · Active here")]);
        same(
            &action(send(&mut state, &app, entrance::Message::Preview(DOOR))),
            &UserAction::PreviewEntranceSound(DOOR),
        );

        // Deleting asks first; "Cancel" sends nothing.
        assert!(matches!(
            send(&mut state, &app, entrance::Message::Delete(TA_DA)),
            Outcome::None
        ));
        let confirm = section(&app, &state).confirm.expect("a confirmation");
        assert_eq!(confirm.title, "Delete from library");
        assert!(confirm.body.contains("ta-da"), "{}", confirm.body);
        assert!(confirm.danger);
        assert!(matches!(
            send(&mut state, &app, entrance::Message::CancelDelete),
            Outcome::None
        ));
        assert_eq!(section(&app, &state).confirm, None);

        send(&mut state, &app, entrance::Message::Delete(TA_DA));
        same(
            &action(send(&mut state, &app, entrance::Message::ConfirmDelete)),
            &UserAction::DeleteEntranceSound(TA_DA),
        );
        assert_eq!(section(&app, &state).confirm, None);
    }

    #[test]
    fn not_enabled_instance_shows_only_the_notice() {
        let mut app = bare(false);
        load_entrance_library(&mut app, entrance_library(true));
        let mut state = settings::State::default();
        let model = section(&app, &state);
        assert!(!model.enabled);
        assert_eq!(
            model.notice,
            Some("Custom entrance sounds are not enabled on this instance.")
        );
        assert!(model.tiles.is_empty());
        assert!(model.community_overrides.is_empty());
        assert!(model.library.is_empty());
        assert!(model.card.is_none());
        assert!(!model.can_upload);
        assert!(matches!(
            send(&mut state, &app, entrance::Message::Upload),
            Outcome::None
        ));
    }
}

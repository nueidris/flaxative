//! "Input and output": the microphone and speakers dropdowns
//! (`UserVoiceTab.tsx:574-601`, options from `fork:fluxer_app/src/features/voice/utils/
//! SettingsDeviceOptions.ts`).
//!
//! The first option is the system default, named as the desktop app names it: the
//! platform and the device the system uses by default, "Linux default (Built-in
//! Microphone)" (`formatVoiceAudioDeviceLabel`, `app/utils/VoiceMessageDescriptors.ts:24-35,
//! 300-312`; audio spec §3.2). Then every device the audio engine found, the system's
//! default device first, the others by name (`sortDevices`, `VoiceDeviceManager.ts:65-79`).
//! While the chosen device is missing the dropdown shows what is used instead, the system
//! default, and the store keeps the choice.
//!
//! Under them, the native client's own "Sounds and streams output device" (#933, #1000):
//! where every sound except people's voices plays (watched streams, call and notification
//! sounds, the soundboard, videos in chat), "Same as output device" first and by default,
//! then the output dropdown's options. While the chosen device is missing it shows "Same as
//! output device", where those sounds play meanwhile.

use std::fmt;

use flaxative_core::machine::MachineVoice;
use flaxative_core::voice::{AudioDevice, DeviceId, Voice};
use iced::widget::{column, pick_list};

use super::{Message, control_row, section};
use crate::Element;
use crate::theme::DARK;

/// The section's title (`INPUT_AND_OUTPUT_DESCRIPTOR`).
pub const TITLE: &str = "Input and output";
/// The two device dropdowns (`VoiceVideoTab.tsx`).
pub const INPUT_DEVICE: &str = "Input device";
pub const OUTPUT_DEVICE: &str = "Output device";

/// The platform the system default option is named after
/// (`VoiceAudioDefaultDevicePlatform`, without the browser's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefaultPlatform {
    Linux,
    Windows,
    MacOs,
}

impl DefaultPlatform {
    /// The platform this client was built for.
    #[must_use]
    pub const fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Linux
        }
    }

    /// `{LINUX,WINDOWS,MACOS}_DEFAULT_AUDIO_DEVICE_DESCRIPTOR`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Linux => "Linux default",
            Self::Windows => "Windows default",
            Self::MacOs => "macOS default",
        }
    }
}

/// The system default's option: "Linux default (Speakers)" with the default device
/// `endpoint` (`DEFAULT_AUDIO_DEVICE_WITH_ENDPOINT_DESCRIPTOR`), "Linux default" without
/// one.
#[must_use]
pub fn default_label(platform: DefaultPlatform, endpoint: Option<&str>) -> String {
    match endpoint {
        Some(endpoint) => format!("{} ({endpoint})", platform.label()),
        None => platform.label().to_owned(),
    }
}

/// One entry of a device dropdown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceOption {
    pub id: DeviceId,
    pub label: String,
}

impl fmt::Display for DeviceOption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

/// A device dropdown: its options and the one in use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevicePicker {
    /// The system default first, then every listed device. Never empty.
    pub options: Vec<DeviceOption>,
    /// The device in use: the chosen one, or the system default while it is missing.
    pub selected: DeviceId,
}

impl DevicePicker {
    /// The option of the device in use.
    #[must_use]
    pub fn selected_option(&self) -> Option<&DeviceOption> {
        self.options
            .iter()
            .find(|option| option.id == self.selected)
    }
}

/// The sounds and streams output dropdown's first option, its default (#933).
pub const SAME_AS_OUTPUT: &str = "Same as output device";

/// The sounds and streams output row's label (#933, #1000; "Stream output device" before
/// it covered every sound). The stored setting is still `stream_output_device`.
pub const SOUNDS_OUTPUT_LABEL: &str = "Sounds and streams output device";

/// What the row covers, under its label (#1000).
pub const SOUNDS_OUTPUT_HELP: &str =
    "Every sound except voices: streams, call and notification sounds, soundboard, videos.";

/// One entry of the stream output dropdown: `None` is "Same as output device".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamDeviceOption {
    pub id: Option<DeviceId>,
    pub label: String,
}

impl fmt::Display for StreamDeviceOption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

/// The stream output dropdown (#933): its options and the one shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamDevicePicker {
    /// "Same as output device", then the output dropdown's options.
    pub options: Vec<StreamDeviceOption>,
    /// The chosen device, `None` for "Same as output device" (also while the chosen one is
    /// missing).
    pub selected: Option<DeviceId>,
}

impl StreamDevicePicker {
    /// The option shown.
    #[must_use]
    pub fn selected_option(&self) -> Option<&StreamDeviceOption> {
        self.options
            .iter()
            .find(|option| option.id == self.selected)
    }
}

/// The three dropdowns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevicesModel {
    pub input: DevicePicker,
    /// Explains the effective default selection while the saved microphone is missing.
    pub input_fallback_notice: Option<String>,
    pub output: DevicePicker,
    /// "Sounds and streams output device", under the output device (#933, #1000).
    pub stream_output: StreamDevicePicker,
}

/// Computes the dropdowns from the voice store.
#[must_use]
pub fn model(voice: &Voice, machine: &MachineVoice) -> DevicesModel {
    let input = picker(&machine.devices.inputs, voice.input_device(machine));
    let input_fallback_notice = (!machine.settings.input_device.is_system_default()
        && input.selected.is_system_default())
    .then(|| {
        let default = input
            .selected_option()
            .map_or("system default", |option| option.label.as_str());
        format!(
            "The selected microphone is unavailable. The input selection is {default}; your saved choice is kept."
        )
    });
    let output = picker(&machine.devices.outputs, voice.output_device(machine));
    let mut options = vec![StreamDeviceOption {
        id: None,
        label: SAME_AS_OUTPUT.to_owned(),
    }];
    options.extend(output.options.iter().map(|option| StreamDeviceOption {
        id: Some(option.id.clone()),
        label: option.label.clone(),
    }));
    DevicesModel {
        input,
        input_fallback_notice,
        output,
        stream_output: StreamDevicePicker {
            options,
            selected: voice.stream_output_choice(machine),
        },
    }
}

fn picker(devices: &[AudioDevice], selected: DeviceId) -> DevicePicker {
    let endpoint = devices
        .iter()
        .find(|device| device.is_default)
        .map(|device| device.name.as_str());
    let mut options = vec![DeviceOption {
        id: DeviceId::system_default(),
        label: default_label(DefaultPlatform::current(), endpoint),
    }];
    let mut listed: Vec<&AudioDevice> = devices
        .iter()
        .filter(|device| !device.id.is_system_default())
        .collect();
    // The system's default device first, then by name, ignoring case.
    listed.sort_by(|a, b| {
        b.is_default
            .cmp(&a.is_default)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    options.extend(listed.into_iter().map(|device| DeviceOption {
        id: device.id.clone(),
        label: device.name.clone(),
    }));
    DevicePicker { options, selected }
}

/// Draws the section.
pub fn view<'a>(model: &DevicesModel) -> Element<'a, Message> {
    let content = column![
        control_row(
            INPUT_DEVICE,
            model.input_fallback_notice.as_deref(),
            dropdown(&model.input, Message::InputDevice)
        ),
        control_row(
            OUTPUT_DEVICE,
            None,
            dropdown(&model.output, Message::OutputDevice)
        ),
        control_row(
            SOUNDS_OUTPUT_LABEL,
            Some(SOUNDS_OUTPUT_HELP),
            stream_dropdown(&model.stream_output)
        ),
    ]
    .spacing(DARK.spacing.s4);
    section(TITLE, None, Some(content.into()))
}

/// `controlWidth="wide"`.
const DROPDOWN_WIDTH: f32 = 280.0;

fn dropdown<'a>(picker: &DevicePicker, on_select: fn(DeviceId) -> Message) -> Element<'a, Message> {
    pick_list(
        picker.options.clone(),
        picker.selected_option().cloned(),
        move |option: DeviceOption| on_select(option.id),
    )
    .text_size(14)
    .width(DROPDOWN_WIDTH)
    .into()
}

fn stream_dropdown<'a>(picker: &StreamDevicePicker) -> Element<'a, Message> {
    pick_list(
        picker.options.clone(),
        picker.selected_option().cloned(),
        |option: StreamDeviceOption| Message::StreamOutputDevice(option.id),
    )
    .text_size(14)
    .width(DROPDOWN_WIDTH)
    .into()
}

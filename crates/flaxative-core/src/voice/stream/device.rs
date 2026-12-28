//! A video capture device as a stream source (Capture card spec §3, §5, §6): the Devices
//! list of the picker, the device's preview, the sound of a device share (the "line
//! input"), and the rules that keep one device from being the camera and the stream at
//! once.
//!
//! - **The Devices list** is the camera's device list ([`CameraState::devices`]), without
//!   the system default, each device marked when it is the camera's ([`devices`]).
//! - **The preview**: "Select" in the Devices tab
//!   ([`UserAction::PreviewShareDevice`](crate::UserAction::PreviewShareDevice)) opens the
//!   device for the card's picture ([`CaptureCommand::PreviewDevice`]); selecting another,
//!   leaving the tab, closing the picker or starting a share of anything else closes it
//!   first. Going live with the previewed device keeps its capture (the runtime reuses it).
//!   The preview is open only while the picker is.
//! - **The sound** of a device share is an audio input of the audio engine, opened as the
//!   line input ([`AudioCommand::OpenLineInput`]) while the share is live with "Capture
//!   device audio" on and an input to open: the one chosen in "Audio device", else the one
//!   paired with the video device ([`CaptureEvent::DevicePairs`]), else none — never the
//!   microphone by default ([`audio_choice`]). It is closed before the share is
//!   unpublished. An input that fails or is lost leaves the share live and silent, with a
//!   toast; it is opened again only when the choice changes or the input comes back.
//! - **Routed sound** (Linux, [`DeviceShareAudioMode`]): instead of an input, the share can
//!   carry picked applications or the system mix. The capture then gets an
//!   [`AudioRule`](crate::voice::port::AudioRule) as a screen share's does, from lists of
//!   the device share's own, and no line input is open. A rule that fails, or a backend
//!   that does not route, leaves the share live and silent.
//! - **No picture**: a device share (or the preview) whose frames stop for 3 s
//!   ([`CaptureEvent::Stalled`]) shows the notice until they come back.
//!
//! Device ids can carry serial numbers: `Debug` prints them as short hashes.
//!
//! [`CameraState::devices`]: crate::voice::CameraState::devices

use std::fmt;

use crate::app::App;
use crate::effect::{Effect, Effects};
use crate::event::{CoreEvent, UserAction};
use crate::machine::MachineVoice;
use crate::voice::Voice;
use crate::voice::camera::device_hash;
use crate::voice::camera::ports::HashedId;
use crate::voice::port::{
    AudioCommand, AudioEvent, CaptureCommand, CaptureEvent, DeviceId, SourceChoice,
};
use crate::voice::settings::{DeviceShareAudioMode, VoiceSettingChange};
use crate::voice::stream::audio_sources::{AudioSummary, sources_summary};
use crate::voice::stream::golive::GoLive;

/// **New string** (Capture card spec §3): the subtitle of a device that is the camera.
pub const IN_USE_AS_CAMERA: &str = "In use as your camera";
/// **New string** (§3): the camera's error when its device is being streamed.
pub const DEVICE_STREAMED: &str =
    "This device is being streamed. Stop the stream to use it as your camera.";
/// **New string** (§6): no frame for 3 s from a device share or its preview.
pub const NO_PICTURE: &str =
    "No picture from this device. Check that the source is on and that HDCP is off.";
/// **New string** (§6): the Devices tab's standing hint.
pub const HDCP_HINT: &str =
    "Game consoles: turn off HDCP in the console's settings, or the picture stays black.";
/// **New string** (§5.2): the line input was lost while live.
pub const AUDIO_DISCONNECTED: &str = "The stream's audio device was disconnected.";
/// **New string** (§5.2): the line input could not be opened.
pub const AUDIO_FAILED: &str = "Could not open the stream's audio device.";
/// **New string**: the picked applications' or the system's sound could not be captured.
pub const ROUTED_AUDIO_FAILED: &str =
    "Could not capture the chosen audio sources. The stream goes on without sound.";
/// **New string** (§4.2): the device offers no mode the capture can read.
pub const NO_READABLE_FORMAT: &str =
    crate::product_text!("This device has no video format ", " can read.");
/// **New string** (§5.4): the monitoring switch of the "Audio device" submenu.
pub const LISTEN_TO_DEVICE: &str = "Listen to this device";
/// **New string** (§5.4): its subtext.
pub const LISTEN_TO_DEVICE_HINT: &str = "Use headphones, or your microphone will pick it up.";
/// The audio switch of the stream settings menu for a device (row 7,
/// `StreamSettingsMenuContent.tsx:139`).
pub const CAPTURE_DEVICE_AUDIO: &str = "Capture device audio";
/// The submenu (row 7).
pub const AUDIO_DEVICE: &str = "Audio device";
/// The submenu's first item (row 7).
pub const DEVICE_AUDIO_ONLY: &str = "Device audio only";
/// Its subtext (row 7).
pub const DEVICE_AUDIO_ONLY_HINT: &str =
    "Silent when the capture device has no audio input of its own";

/// What the store knows about capture devices as stream sources.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct DeviceShare {
    /// The picker was opened for the Devices only (the menu row on a desktop without the
    /// in-app picker, spec §3).
    pub only_devices: bool,
    /// The device the picker previews ("Select"); its capture is open.
    pub preview: Option<DeviceId>,
    /// The audio input paired with each video device, as the runtime last reported it;
    /// `None` until it has.
    pub pairs: Option<Vec<(DeviceId, String)>>,
    /// The mode the device of the share (or the preview) delivers in, once it reported it.
    pub mode: Option<DeviceMode>,
    /// No frame from the device for 3 s.
    pub no_picture: bool,
    /// The share's sound.
    pub line_input: LineInput,
    /// What the user is told about a device share, until
    /// [`UserAction::DismissVoiceError`].
    pub notice: Option<DeviceNotice>,
    /// The input that failed or was lost: not opened again until the choice changes or
    /// the input comes back.
    pub(crate) failed: Option<DeviceId>,
}

impl fmt::Debug for DeviceShare {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceShare")
            .field("only_devices", &self.only_devices)
            .field("preview", &self.preview.as_ref().map(HashedId))
            .field(
                "pairs",
                &self.pairs.as_ref().map(|pairs| {
                    pairs
                        .iter()
                        .map(|(video, input)| (HashedId(video), device_hash(input)))
                        .collect::<Vec<_>>()
                }),
            )
            .field("mode", &self.mode)
            .field("no_picture", &self.no_picture)
            .field("line_input", &self.line_input)
            .field("notice", &self.notice)
            .finish_non_exhaustive()
    }
}

/// The mode a capture device delivers in ([`CaptureEvent::DeviceMode`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DeviceMode {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

/// The line input as the store asked for it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineInput {
    #[default]
    Closed,
    /// Asked to open this input; no answer yet.
    Opening { device: DeviceId },
    /// Delivering, from the input of this name.
    Open { device: DeviceId, name: String },
}

impl LineInput {
    /// The input asked for, open or opening.
    #[must_use]
    pub const fn device(&self) -> Option<&DeviceId> {
        match self {
            Self::Closed => None,
            Self::Opening { device } | Self::Open { device, .. } => Some(device),
        }
    }
}

/// A toast about a device share (spec §5.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeviceNotice {
    /// The line input's device went away while live.
    AudioDisconnected,
    /// The line input could not be opened.
    AudioFailed,
    /// The picked applications' or the system's sound could not be captured.
    RoutedAudioFailed,
}

impl DeviceNotice {
    /// The toast's words.
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::AudioDisconnected => AUDIO_DISCONNECTED,
            Self::AudioFailed => AUDIO_FAILED,
            Self::RoutedAudioFailed => ROUTED_AUDIO_FAILED,
        }
    }
}

/// One device of the Devices tab.
#[derive(Clone, PartialEq, Eq)]
pub struct DeviceItem {
    pub id: DeviceId,
    /// The name to show.
    pub name: String,
    /// The device is the camera's (on, or in its preview): the card is disabled, with
    /// [`IN_USE_AS_CAMERA`].
    pub in_use_as_camera: bool,
}

impl fmt::Debug for DeviceItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceItem")
            .field("id", &HashedId(&self.id))
            .field("name", &self.name)
            .field("in_use_as_camera", &self.in_use_as_camera)
            .finish()
    }
}

/// The Devices tab: the camera's device list, without the system default (spec §3).
#[must_use]
pub fn devices(app: &App) -> Vec<DeviceItem> {
    let camera = app.voice.camera_capture_device(&app.machine.voice);
    app.machine
        .voice
        .camera_devices
        .iter()
        .filter(|device| !device.id.is_system_default() && !device.id.0.is_empty())
        .map(|device| DeviceItem {
            id: device.id.clone(),
            name: device.name.clone(),
            in_use_as_camera: camera.as_ref() == Some(&device.id),
        })
        .collect()
}

/// Which input a device share's sound comes from (spec §5.1).
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum AudioChoice {
    /// The input chosen in "Audio device", which is there.
    Chosen(DeviceId),
    /// The input paired with the video device.
    Paired(DeviceId),
    /// None: no sound, or applications or the system mix instead of an input.
    None,
}

impl fmt::Debug for AudioChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Chosen(id) => f.debug_tuple("Chosen").field(&device_hash(&id.0)).finish(),
            Self::Paired(id) => f.debug_tuple("Paired").field(&device_hash(&id.0)).finish(),
            Self::None => f.write_str("None"),
        }
    }
}

impl AudioChoice {
    /// The input to open.
    #[must_use]
    pub const fn device(&self) -> Option<&DeviceId> {
        match self {
            Self::Chosen(device) | Self::Paired(device) => Some(device),
            Self::None => None,
        }
    }
}

/// The input a share of `video` takes its sound from: the chosen one while it is listed,
/// else the one paired with `video`, else none (spec §5.1, §12 Q2); none when the sound is
/// applications or the system mix. The switch "Capture device audio" is not read here.
#[must_use]
pub fn audio_choice(app: &App, video: &DeviceId) -> AudioChoice {
    let machine = &app.machine.voice;
    app.voice.device_audio_choice(machine, video)
}

/// The footer's and the menu's summary of a device share's sound (row 8), worded by the
/// UI with [`DeviceAudioSummary::text`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum DeviceAudioSummary {
    /// "Capture device audio" is off: "Audio muted".
    Muted,
    /// An input chosen in "Audio device": "Microphone ({name})".
    Microphone(String),
    /// The paired input: "Device audio ({name})".
    DeviceAudio(String),
    /// The pairing is not known yet: "Device audio only".
    DeviceAudioOnly,
    /// The device has no input of its own: "No audio from this device".
    NoAudio,
    /// A migrated microphone has no explicit input yet.
    ChooseMicrophone,
    /// Picked applications or the system mix: "Entire system", an application's name, …
    Routed(AudioSummary),
    /// Applications, with none picked: "No apps selected".
    NoApps,
    /// Applications or the system mix, which this system cannot route: "Audio sources
    /// unavailable".
    RoutingUnavailable,
}

impl DeviceAudioSummary {
    /// The original's words (`ScreenShareAudioSummary.ts:43-60`,
    /// `ScreenSharePickerModal.tsx:251`).
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Self::Muted => "Audio muted".to_owned(),
            Self::Microphone(name) if !name.is_empty() => format!("Microphone ({name})"),
            Self::Microphone(_) => "Microphone".to_owned(),
            Self::DeviceAudio(name) => format!("Device audio ({name})"),
            Self::DeviceAudioOnly => DEVICE_AUDIO_ONLY.to_owned(),
            Self::NoAudio => "No audio from this device".to_owned(),
            Self::ChooseMicrophone => "Select a microphone".to_owned(),
            Self::Routed(sources) => sources.label(),
            Self::NoApps => "No apps selected".to_owned(),
            Self::RoutingUnavailable => "Audio sources unavailable".to_owned(),
        }
    }
}

/// The summary of the sound a share of `video` would carry (or carries).
#[must_use]
pub fn audio_summary(app: &App, video: &DeviceId) -> DeviceAudioSummary {
    let machine = &app.machine.voice;
    let voice = &app.voice;
    if !machine.settings.video.share_device_audio {
        return DeviceAudioSummary::Muted;
    }
    if machine.settings.video.needs_device_microphone() {
        return DeviceAudioSummary::ChooseMicrophone;
    }
    if let Some(routed) = routed_summary(app) {
        return routed;
    }
    let name_of = |id: &DeviceId| {
        machine
            .devices
            .inputs
            .iter()
            .find(|input| input.id == *id)
            .map(|input| input.name.clone())
            .unwrap_or_default()
    };
    match voice.device_audio_choice(machine, video) {
        AudioChoice::Chosen(id) => DeviceAudioSummary::Microphone(name_of(&id)),
        AudioChoice::Paired(id) => {
            let name = name_of(&id);
            if name.is_empty() {
                DeviceAudioSummary::DeviceAudioOnly
            } else {
                DeviceAudioSummary::DeviceAudio(name)
            }
        }
        AudioChoice::None if voice.streams.device.pairs.is_none() => {
            DeviceAudioSummary::DeviceAudioOnly
        }
        AudioChoice::None => DeviceAudioSummary::NoAudio,
    }
}

/// The summary of applications or the system mix as a device share's sound; `None` while it
/// comes from an input.
#[must_use]
pub fn routed_summary(app: &App) -> Option<DeviceAudioSummary> {
    let video = &app.machine.voice.settings.video;
    if !video.device_audio_mode.is_routed() {
        return None;
    }
    Some(if app.voice.streams.routes_audio == Some(false) {
        DeviceAudioSummary::RoutingUnavailable
    } else if video.device_audio_mode == DeviceShareAudioMode::System {
        DeviceAudioSummary::Routed(AudioSummary::EntireSystem)
    } else {
        sources_summary(&video.device_audio_include_sources)
            .map_or(DeviceAudioSummary::NoApps, DeviceAudioSummary::Routed)
    })
}

/// Whether the "no picture" notice shows: a device share or the preview gets no frame.
#[must_use]
pub fn no_picture(app: &App) -> bool {
    app.voice.streams.device.no_picture
}

impl Voice {
    /// What the running or starting share captures.
    pub(crate) fn share_source(&self) -> Option<&SourceChoice> {
        match &self.streams.outgoing {
            GoLive::Starting { source, .. } => Some(source),
            _ => match self.running_share() {
                Some(GoLive::Live { source, .. }) => Some(source),
                _ => None,
            },
        }
    }

    /// Whether a share streams `device` (starting or live) or the picker previews it.
    pub(crate) fn device_in_share_use(&self, device: &DeviceId) -> bool {
        matches!(self.share_source(), Some(SourceChoice::Device(streamed)) if streamed == device)
            || self.streams.device.preview.as_ref() == Some(device)
    }

    /// See [`audio_choice`].
    pub(crate) fn device_audio_choice(
        &self,
        machine: &MachineVoice,
        video: &DeviceId,
    ) -> AudioChoice {
        let settings = &machine.settings.video;
        if settings.device_audio_mode.is_routed() || settings.needs_device_microphone() {
            return AudioChoice::None;
        }
        let inputs = &machine.devices.inputs;
        if let Some(chosen) = &machine.settings.video.device_audio_input
            && let Some(input) = inputs.iter().find(|input| input.id.0 == *chosen)
        {
            return AudioChoice::Chosen(input.id.clone());
        }
        // A paired input the engine no longer lists is gone (the pairs follow later).
        let listed = |input: &str| {
            !self.engine.devices_reported || inputs.iter().any(|listed| listed.id.0 == input)
        };
        self.streams
            .device
            .pairs
            .as_ref()
            .and_then(|pairs| pairs.iter().find(|(device, _)| device == video))
            .filter(|(_, input)| listed(input))
            .map_or(AudioChoice::None, |(_, input)| {
                AudioChoice::Paired(DeviceId(input.clone()))
            })
    }

    /// The input the line input should have open now: a live device share with sound on.
    fn wanted_line_input(&self, machine: &MachineVoice) -> Option<DeviceId> {
        let Some(GoLive::Live {
            source: SourceChoice::Device(video),
            ..
        }) = self.running_share()
        else {
            return None;
        };
        if !self.streams.golive_with_audio() || !machine.settings.video.share_device_audio {
            return None;
        }
        self.device_audio_choice(machine, video).device().cloned()
    }

    /// Closes the line input, if it is open or opening. Before the share's unpublish.
    pub(crate) fn close_line_input(&mut self, effects: &mut Effects<'_>) {
        if self.streams.device.line_input != LineInput::Closed {
            effects.push(Effect::Audio(AudioCommand::CloseLineInput));
            self.streams.device.line_input = LineInput::Closed;
        }
    }

    /// Brings the line input in line with the share: open on the wanted input, closed
    /// without one. An input that failed is not opened again by itself.
    fn sync_line_input(&mut self, machine: &MachineVoice, effects: &mut Effects<'_>) {
        let wanted = self.wanted_line_input(machine);
        let device = &mut self.streams.device;
        if device.failed.is_some() && device.failed != wanted {
            device.failed = None;
        }
        if device.line_input.device() == wanted.as_ref() {
            return;
        }
        self.close_line_input(effects);
        let Some(wanted) = wanted else {
            return;
        };
        if self.streams.device.failed.as_ref() == Some(&wanted) {
            return;
        }
        tracing::info!(
            input = %device_hash(&wanted.0),
            monitor = machine.settings.video.device_audio_monitor,
            "voice: device share sound opens"
        );
        effects.push(Effect::Audio(AudioCommand::OpenLineInput {
            device: wanted.clone(),
            monitor: machine.settings.video.device_audio_monitor,
        }));
        self.streams.device.line_input = LineInput::Opening { device: wanted };
    }

    /// Closes the picker's preview when the picker is not open.
    fn sync_device_preview(&mut self, effects: &mut Effects<'_>) {
        if matches!(self.streams.outgoing, GoLive::Picking { .. }) {
            return;
        }
        self.streams.device.only_devices = false;
        if self.streams.device.preview.take().is_some() {
            effects.push(Effect::Capture(CaptureCommand::PreviewDevice(None)));
        }
        if self.share_source().is_none() {
            self.streams.device.mode = None;
            self.streams.device.no_picture = false;
        }
    }

    /// Closes the preview before anything else uses the capture, unless `keep` is the
    /// previewed device (a share of it reuses the capture).
    pub(crate) fn release_device_preview(
        &mut self,
        keep: Option<&DeviceId>,
        effects: &mut Effects<'_>,
    ) {
        if let Some(preview) = self.streams.device.preview.take()
            && keep != Some(&preview)
        {
            effects.push(Effect::Capture(CaptureCommand::PreviewDevice(None)));
            self.streams.device.mode = None;
            self.streams.device.no_picture = false;
        }
    }

    /// Whether `device` is the camera's: it may not be streamed.
    pub(crate) fn device_is_camera(&self, machine: &MachineVoice, device: &DeviceId) -> bool {
        self.camera_capture_device(machine).as_ref() == Some(device)
    }

    /// Runs the device-share part of the screen share for one event, after the go-live
    /// machine.
    pub(crate) fn reduce_device_share(
        &mut self,
        machine: &MachineVoice,
        event: &CoreEvent,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(UserAction::PreviewShareDevice(device)) => {
                self.on_preview_device(machine, device.as_ref(), effects);
            }
            CoreEvent::User(UserAction::SetVoiceSetting(
                VoiceSettingChange::DeviceAudioMonitor(on),
            )) => {
                if self.streams.device.line_input != LineInput::Closed {
                    effects.push(Effect::Audio(AudioCommand::SetLineMonitor(*on)));
                }
            }
            CoreEvent::User(UserAction::DismissVoiceError) => self.streams.device.notice = None,
            CoreEvent::Audio(event) => self.on_line_input(event),
            _ => {}
        }
        self.sync_device_preview(effects);
        // Rebuild rules only when the share, source, settings or backend changes.
        if matches!(
            event,
            CoreEvent::User(
                UserAction::SetVoiceSetting(_)
                    | UserAction::ChangeScreenShareSource(_)
                    | UserAction::StartScreenShare(_)
            ) | CoreEvent::Capture(
                CaptureEvent::Started { .. }
                    | CaptureEvent::AudioTargets(_)
                    | CaptureEvent::AudioFailed(_)
            )
        ) {
            self.sync_device_audio(machine, effects);
        }
        self.sync_line_input(machine, effects);
    }

    /// "Select" in the Devices tab, or leaving it (`None`).
    fn on_preview_device(
        &mut self,
        machine: &MachineVoice,
        device: Option<&DeviceId>,
        effects: &mut Effects<'_>,
    ) {
        if !matches!(self.streams.outgoing, GoLive::Picking { .. }) {
            return;
        }
        match device {
            None => self.release_device_preview(None, effects),
            Some(device) if self.streams.device.preview.as_ref() == Some(device) => {}
            Some(device) if self.device_is_camera(machine, device) => {
                tracing::info!(
                    device = ?HashedId(device),
                    "voice: the device is the camera's; not previewed"
                );
            }
            // The running share holds it already ("Change stream" to the same device).
            Some(device) if self.device_in_share_use(device) => {}
            Some(device) => {
                // The runtime closes the device previewed before.
                effects.push(Effect::Capture(CaptureCommand::PreviewDevice(Some(
                    device.clone(),
                ))));
                self.streams.device.preview = Some(device.clone());
                self.streams.device.mode = None;
                self.streams.device.no_picture = false;
            }
        }
    }

    /// The capture's reports about a device, from the go-live machine (which then updates
    /// the encoding).
    pub(crate) fn on_device_capture(&mut self, event: &CaptureEvent) {
        let device_open = matches!(self.share_source(), Some(SourceChoice::Device(_)))
            || self.streams.device.preview.is_some();
        match event {
            CaptureEvent::DevicePairs(pairs) => self.streams.device.pairs = Some(pairs.clone()),
            CaptureEvent::DeviceMode { width, height, fps } if device_open => {
                tracing::info!(width, height, fps, "voice: capture device mode");
                self.streams.device.mode = Some(DeviceMode {
                    width: *width,
                    height: *height,
                    fps: *fps,
                });
            }
            CaptureEvent::Stalled if device_open => self.streams.device.no_picture = true,
            CaptureEvent::Resumed => self.streams.device.no_picture = false,
            _ => {}
        }
    }

    fn on_line_input(&mut self, event: &AudioEvent) {
        let device = &mut self.streams.device;
        match event {
            AudioEvent::LineInputStarted { name } => {
                if let LineInput::Opening { device: input } = &device.line_input {
                    tracing::info!(name, "voice: device share sound delivers");
                    device.line_input = LineInput::Open {
                        device: input.clone(),
                        name: name.clone(),
                    };
                }
            }
            AudioEvent::LineInputLost | AudioEvent::LineInputFailed(_) => {
                let Some(input) = device.line_input.device().cloned() else {
                    return;
                };
                let lost = *event == AudioEvent::LineInputLost;
                if let AudioEvent::LineInputFailed(error) = event {
                    tracing::warn!(%error, "voice: the device share's sound could not open");
                } else {
                    tracing::warn!("voice: the device share's sound was lost");
                }
                // The share goes on without sound (spec §5.2, §10 D5).
                device.line_input = LineInput::Closed;
                device.failed = Some(input);
                device.notice = Some(if lost {
                    DeviceNotice::AudioDisconnected
                } else {
                    DeviceNotice::AudioFailed
                });
            }
            // An input that failed is tried again once it went away and came back.
            AudioEvent::Devices(devices) => {
                if let Some(failed) = &device.failed
                    && !devices.inputs.iter().any(|input| input.id == *failed)
                {
                    device.failed = None;
                }
            }
            _ => {}
        }
    }
}

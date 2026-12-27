//! "Voice processing" (`UserVoiceTab.tsx:330-516,661-712`): the profile radio (focused
//! voice, direct input, custom) and what each profile shows under it.
//!
//! - Focused voice: push-to-talk, automatic gain control.
//! - Direct input: the stereo microphone switch; push-to-talk does not apply (a warning says
//!   so when it is on with a key).
//! - Custom: push-to-talk, auto-set activity threshold (the threshold slider when off),
//!   noise suppression, stereo microphone, echo cancellation (disabled: nothing cancels echo
//!   yet, #90), automatic gain control.
//!
//! Push-to-talk shows, when on, its shortcut recorder and release delay. The recorder
//! ([`ptt_recorder`]) takes the next key pressed while the window has the focus after it was
//! clicked; Escape gives up. Keys are named by their physical position, as the web's
//! `KeyboardEvent.code` ([`key_name`]); the shell sends `UserAction::PttKey` for that key.
//! Under the key, on the portal back end, the system-wide hint (`SystemShortcutRowHint`
//! `variant="voice-tab"`); under the controls the system-wide shortcuts notice
//! (`SystemShortcutsPushToTalkAlert`, Desktop shell 37; [`model_for`]).

use std::fmt;

use flaxative_core::App;
use flaxative_core::shell::ShortcutAction;
use flaxative_core::shell::system_shortcuts::{HintPlace, RowHint, row_hint};
use flaxative_core::voice::{
    Denoise, DenoiseStatus, MAX_VAD_THRESHOLD, NoiseSuppressionBackend,
    PTT_RELEASE_DELAY_DEFAULT_MS, TransmitMode, VoiceProcessingMode, VoiceSettingChange,
    VoiceSettings,
};
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, renderer};
use iced::keyboard::{self, key};
use iced::widget::{Column, column, container, pick_list, radio, text, toggler};
use iced::{Border, Event, Fill, Length, Pixels, Rectangle, Size, mouse};

use super::{Message, control_row, percent_slider, section, switch};
use crate::Element;
use crate::screens::settings::system_shortcuts::{self, PttNotice};
use crate::screens::settings::{BODY_LINE_HEIGHT, BODY_SIZE};
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::{DARK, Theme, palette};

/// The section's title.
pub const TITLE: &str = "Voice processing";
/// The release delays offered (`PUSH_TO_TALK_RELEASE_DELAY_OPTIONS`), in milliseconds.
pub const RELEASE_DELAYS: [u16; 7] = [20, 100, 250, 500, 1000, 1500, 2000];
/// The recorder's texts (`KeybindRecorder.tsx`).
pub const RECORDER_IDLE: &str = "Click to record";
pub const RECORDER_RECORDING: &str = "Press a shortcut…";
/// What direct input says about push-to-talk.
pub const PTT_IGNORED: &str =
    "Push-to-talk is ignored in direct input. Switch to focused voice or custom to use it.";
/// What push-to-talk says about the mute button.
pub const PTT_MUTE_NOTE: &str = "While push-to-talk is on, your shortcut controls your microphone, so the mute button is \
     disabled.";

/// The push-to-talk switch, its shortcut and release delay (`VoiceProcessingTab.tsx`); the
/// settings search finds them by these too (#1252).
pub const PUSH_TO_TALK: &str = "Push-to-talk";
pub const SHORTCUT: &str = "Shortcut";
pub const RELEASE_DELAY: &str = "Release delay";
pub const RELEASE_DELAY_DESCRIPTION: &str = "Keep transmitting briefly after release.";
/// The custom profile's controls.
pub const AUTO_THRESHOLD: &str = "Auto-set activity threshold";
pub const ACTIVITY_THRESHOLD: &str = "Activity threshold";
/// What the settings search finds the threshold rows by, besides their labels.
pub const THRESHOLD_KEYWORDS: [&str; 4] = [
    "Sensitivity",
    "Mic sensitivity",
    "Voice detection",
    "Voice activity",
];
pub const NOISE_SUPPRESSION: &str = "Noise suppression";
pub const ECHO_CANCELLATION: &str = "Echo cancellation";
pub const ECHO_CANCELLATION_UNAVAILABLE: &str =
    "Not available yet. Use headphones so others don't hear themselves.";
pub const STEREO_MICROPHONE: &str = "Stereo microphone";
pub const STEREO_MICROPHONE_DESCRIPTION: &str = "Sends both channels of a stereo microphone. \
     Needs all processing off and a channel at 64 kbps or higher.";
pub const AUTO_GAIN: &str = "Automatic gain control";
pub const AUTO_GAIN_DESCRIPTION: &str = "Evens out your mic volume so you are not too quiet.";

/// What the section shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessingModel {
    pub mode: VoiceProcessingMode,
    /// The push-to-talk controls; `None` in direct input.
    pub ptt: Option<PttModel>,
    /// "Automatic gain control"; `None` in direct input.
    pub auto_gain: Option<bool>,
    /// The stereo microphone switch of direct input; `None` in the other profiles.
    pub studio_stereo: Option<bool>,
    /// Direct input with push-to-talk on and a key set: the key does nothing.
    pub ptt_ignored: bool,
    /// The custom profile's controls; `None` in the other profiles.
    pub custom: Option<CustomModel>,
}

/// The push-to-talk controls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PttModel {
    /// The switch.
    pub enabled: bool,
    /// The shortcut and the release delay, shown while push-to-talk is on.
    pub details: Option<PttDetails>,
}

/// The shortcut and the release delay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PttDetails {
    /// The key, as [`key_name`] spells it; `None` while none is recorded.
    pub key: Option<String>,
    /// The release delay offered nearest to the stored one.
    pub release_delay_ms: u16,
    /// The system-wide hint under the key, on the portal back end (Desktop shell 37).
    pub hint: Option<RowHint>,
    /// The system-wide shortcuts notice under the controls (Linux; Desktop shell 37).
    pub notice: Option<PttNotice>,
}

/// The custom profile's controls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomModel {
    /// "Auto-set activity threshold".
    pub vad_auto_sensitivity: bool,
    /// "Activity threshold", 0–100; `None` while it is set automatically.
    pub vad_threshold: Option<u8>,
    pub noise_suppression: NoiseSuppressionBackend,
    /// What runs instead of the chosen backend, and why: one the client does not have,
    /// DeepFilterNet while it loads, or DeepFilterNet that could not start (#868).
    pub fallback: Option<String>,
    pub stereo_microphone: bool,
}

/// Computes the section from the voice settings and what the audio engine last said about
/// the noise suppression (`status`, `Voice::denoise_status`).
#[must_use]
pub fn model(settings: &VoiceSettings, status: Option<&DenoiseStatus>) -> ProcessingModel {
    let mode = settings.processing_mode;
    let push_to_talk = settings.transmit_mode == TransmitMode::PushToTalk;
    let studio = mode == VoiceProcessingMode::Studio;
    let ptt = (!studio).then(|| PttModel {
        enabled: push_to_talk,
        details: push_to_talk.then(|| PttDetails {
            key: settings.ptt_key.clone(),
            release_delay_ms: nearest_release_delay(settings.ptt_release_delay_ms),
            hint: None,
            notice: None,
        }),
    });
    let custom = (mode == VoiceProcessingMode::Custom).then(|| {
        let backend = settings.noise_suppression.unwrap_or_default();
        CustomModel {
            vad_auto_sensitivity: settings.vad_auto_sensitivity,
            vad_threshold: (!settings.vad_auto_sensitivity).then_some(settings.vad_threshold),
            noise_suppression: backend,
            fallback: fallback(backend, status),
            stereo_microphone: settings.stereo_microphone == Some(true),
        }
    });
    ProcessingModel {
        mode,
        ptt,
        auto_gain: (!studio).then_some(settings.auto_gain_control),
        studio_stereo: studio.then_some(settings.stereo_microphone == Some(true)),
        ptt_ignored: studio && push_to_talk && settings.ptt_key.is_some(),
        custom,
    }
}

/// [`model`] for the store, with the system-wide hint under the push-to-talk key and the
/// notice under the push-to-talk controls (Desktop shell 37).
#[must_use]
pub fn model_for(app: &App) -> ProcessingModel {
    let voice = &app.machine.voice;
    let mut model = model(&voice.settings, voice.denoise_status.as_ref());
    if let Some(details) = model.ptt.as_mut().and_then(|ptt| ptt.details.as_mut()) {
        details.hint = row_hint(app, ShortcutAction::PushToTalk, HintPlace::VoiceTab);
        details.notice = system_shortcuts::ptt_notice(app);
    }
    model
}

/// The notice under the noise suppression choice (`getNoiseSuppressionFallbackMessage`):
/// "Using RNNoise until DeepFilterNet is ready." while it loads, "… could not start: <why>.
/// Using RNNoise instead." when it cannot run, nothing while the chosen backend runs. A
/// backend the client does not have keeps the original's words.
#[must_use]
pub fn fallback(
    backend: NoiseSuppressionBackend,
    status: Option<&DenoiseStatus>,
) -> Option<String> {
    if !backend.is_implemented() {
        return Some(format!(
            "{} could not start. Using {} instead.",
            backend_label(backend),
            backend_label(NoiseSuppressionBackend::Rnnoise)
        ));
    }
    let requested = backend.resolve();
    match status? {
        DenoiseStatus::Starting {
            requested: starting,
            standing_in,
        } if *starting == requested => Some(format!(
            "Using {} until {} is ready.",
            denoise_label(*standing_in),
            backend_label(backend)
        )),
        DenoiseStatus::Failed {
            requested: failed,
            standing_in,
            reason,
        } if *failed == requested => Some(format!(
            "{} could not start: {reason}. Using {} instead.",
            backend_label(backend),
            denoise_label(*standing_in)
        )),
        _ => None,
    }
}

/// The settings' name of what the engine runs.
const fn denoise_label(denoise: Denoise) -> &'static str {
    backend_label(match denoise {
        Denoise::Rnnoise => NoiseSuppressionBackend::Rnnoise,
        Denoise::DeepFilter => NoiseSuppressionBackend::DeepFilter,
        Denoise::None => NoiseSuppressionBackend::None,
    })
}

/// The offered release delay nearest to `ms` (`getNearestPushToTalkReleaseDelay`).
#[must_use]
pub fn nearest_release_delay(ms: u16) -> u16 {
    RELEASE_DELAYS
        .iter()
        .copied()
        .min_by_key(|delay| delay.abs_diff(ms))
        .unwrap_or(PTT_RELEASE_DELAY_DEFAULT_MS)
}

/// A profile's name and description (`profileOptions`).
#[must_use]
pub const fn profile_text(mode: VoiceProcessingMode) -> (&'static str, &'static str) {
    match mode {
        VoiceProcessingMode::Voice => (
            "Focused voice",
            "Recommended. Cleans up your mic for clear speech.",
        ),
        VoiceProcessingMode::Studio => (
            "Direct input",
            "Sends your audio untouched. Best if you're using external audio software.",
        ),
        VoiceProcessingMode::Custom => (
            "Custom",
            "Adjust each setting yourself, such as noise suppression and gain.",
        ),
    }
}

/// A noise suppression backend's name (`getNoiseSuppressionChoiceLabel`).
#[must_use]
pub const fn backend_label(backend: NoiseSuppressionBackend) -> &'static str {
    match backend {
        NoiseSuppressionBackend::None => "None",
        NoiseSuppressionBackend::Standard => "WebRTC",
        NoiseSuppressionBackend::Gate => "Noise gate",
        NoiseSuppressionBackend::Speex => "Speex",
        NoiseSuppressionBackend::Rnnoise => "RNNoise",
        NoiseSuppressionBackend::Gtcrn => "GTCRN",
        NoiseSuppressionBackend::DeepFilter => "DeepFilterNet",
    }
}

/// The name a key is stored under: its physical position, spelled as the web's
/// `KeyboardEvent.code` ("KeyF", "Space", "ControlLeft", "MetaLeft") through the window's
/// one table, [`crate::keybinds::dom_code`]. `None` for a key the system cannot place.
#[must_use]
pub fn key_name(physical: key::Physical) -> Option<String> {
    match physical {
        key::Physical::Code(code) => Some(crate::keybinds::dom_code(code)),
        key::Physical::Unidentified(_) => None,
    }
}

/// How a stored key name is shown: "F" for "KeyF", "4" for "Digit4", the name otherwise.
#[must_use]
pub fn key_label(name: &str) -> String {
    name.strip_prefix("Key")
        .or_else(|| name.strip_prefix("Digit"))
        .filter(|rest| !rest.is_empty())
        .unwrap_or(name)
        .to_owned()
}

/// Draws the section.
pub fn view<'a>(model: &ProcessingModel) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let mut card = Column::new().spacing(spacing.s4).width(Fill);
    let mut profiles = Column::new().spacing(spacing.s3);
    for &mode in VoiceProcessingMode::ALL {
        let (name, description) = profile_text(mode);
        profiles = profiles.push(
            column![
                radio(name, mode, Some(model.mode), |mode| {
                    Message::Set(VoiceSettingChange::ProcessingMode(mode))
                })
                .size(18)
                .spacing(spacing.s2)
                .text_size(BODY_SIZE)
                .font(FONT_SANS_MEDIUM),
                container(
                    text(description)
                        .size(BODY_SIZE - 1.0)
                        .style(palette::text::secondary)
                )
                .padding(iced::Padding {
                    left: 26.0,
                    ..iced::Padding::ZERO
                }),
            ]
            .spacing(spacing.s1),
        );
    }
    card = card.push(profiles);

    let mut extra = Column::new().spacing(spacing.s4).width(Fill);
    if let Some(ptt) = &model.ptt {
        extra = extra.push(ptt_view(ptt));
    }
    if let Some(stereo) = model.studio_stereo {
        extra = extra.push(stereo_switch(stereo));
    }
    if model.ptt_ignored {
        extra = extra.push(note(PTT_IGNORED));
    }
    if let Some(custom) = &model.custom {
        extra = extra.push(custom_view(custom));
    }
    if let Some(auto_gain) = model.auto_gain {
        extra = extra.push(switch(
            AUTO_GAIN,
            Some(AUTO_GAIN_DESCRIPTION),
            auto_gain,
            |on| Message::Set(VoiceSettingChange::AutoGainControl(on)),
        ));
    }
    card = card.push(extra);
    section(
        TITLE,
        None,
        Some(
            container(card)
                .padding(16)
                .width(Fill)
                .style(card_style)
                .into(),
        ),
    )
}

/// The push-to-talk switch, then its shortcut and release delay while it is on.
fn ptt_view<'a>(ptt: &PttModel) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let mut content = column![switch(PUSH_TO_TALK, None, ptt.enabled, |on| {
        Message::Set(VoiceSettingChange::TransmitMode(if on {
            TransmitMode::PushToTalk
        } else {
            TransmitMode::VoiceActivity
        }))
    })]
    .spacing(spacing.s3);
    if let Some(details) = &ptt.details {
        content = content
            .push(note(PTT_MUTE_NOTE))
            .push(control_row(
                SHORTCUT,
                None,
                ptt_recorder(details.key.as_deref()),
            ))
            .push(details.hint.as_ref().map(system_shortcuts::hint_view))
            .push(control_row(
                RELEASE_DELAY,
                Some(RELEASE_DELAY_DESCRIPTION),
                pick_list(
                    RELEASE_DELAYS.map(Delay).to_vec(),
                    Some(Delay(details.release_delay_ms)),
                    |delay: Delay| Message::Set(VoiceSettingChange::PttReleaseDelayMs(delay.0)),
                )
                .text_size(BODY_SIZE)
                .width(120)
                .into(),
            ))
            .push(details.notice.as_ref().map(|notice| {
                system_shortcuts::ptt_notice_view(notice).map(Message::SystemShortcuts)
            }));
    }
    content.into()
}

/// The custom profile's controls, after push-to-talk.
fn custom_view<'a>(custom: &CustomModel) -> Element<'a, Message> {
    let mut content = column![switch(
        AUTO_THRESHOLD,
        None,
        custom.vad_auto_sensitivity,
        |on| Message::Set(VoiceSettingChange::VadAutoSensitivity(on)),
    )]
    .spacing(DARK.spacing.s4);
    if let Some(threshold) = custom.vad_threshold {
        content = content.push(percent_slider(
            ACTIVITY_THRESHOLD,
            threshold,
            MAX_VAD_THRESHOLD,
            |value| Message::Set(VoiceSettingChange::VadThreshold(value)),
        ));
    }
    content = content
        .push(control_row(
            NOISE_SUPPRESSION,
            custom.fallback.as_deref(),
            pick_list(
                NoiseSuppressionBackend::ALL
                    .iter()
                    .copied()
                    .map(Backend)
                    .collect::<Vec<_>>(),
                Some(Backend(custom.noise_suppression)),
                |backend: Backend| {
                    Message::Set(VoiceSettingChange::NoiseSuppression(Some(backend.0)))
                },
            )
            .text_size(BODY_SIZE)
            .width(180)
            .into(),
        ))
        .push(stereo_switch(custom.stereo_microphone))
        .push(control_row(
            ECHO_CANCELLATION,
            Some(ECHO_CANCELLATION_UNAVAILABLE),
            toggler(false).size(20).into(),
        ));
    content.into()
}

fn stereo_switch<'a>(on: bool) -> Element<'a, Message> {
    switch(
        STEREO_MICROPHONE,
        Some(STEREO_MICROPHONE_DESCRIPTION),
        on,
        |on| Message::Set(VoiceSettingChange::StereoMicrophone(Some(on))),
    )
}

/// A line of secondary text (`.pttSettingDescription`).
fn note<'a>(content: &str) -> Element<'a, Message> {
    text(content.to_owned())
        .size(BODY_SIZE - 1.0)
        .line_height(Pixels(BODY_LINE_HEIGHT - 1.0))
        .style(palette::text::secondary)
        .into()
}

/// `.audioProcessingCard`: the profile radio and its controls on a bordered card.
fn card_style(theme: &Theme) -> container::Style {
    let colors = theme.colors();
    container::Style {
        border: Border {
            color: colors.background_modifier_accent,
            width: 1.0,
            radius: 8.0.into(),
        },
        ..palette::container::secondary(theme)
    }
}

/// A release delay in the dropdown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Delay(u16);

impl fmt::Display for Delay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}ms", self.0)
    }
}

/// A noise suppression backend in the dropdown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Backend(NoiseSuppressionBackend);

impl fmt::Display for Backend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(backend_label(self.0))
    }
}

/// The shortcut recorder: shows `current` (or "Click to record"); a click starts recording,
/// the next key pressed is published as the push-to-talk key, Escape or a click gives up.
pub fn ptt_recorder<'a>(current: Option<&str>) -> Element<'a, Message> {
    let idle = current.map_or_else(|| RECORDER_IDLE.to_owned(), key_label);
    Element::new(Recorder {
        idle: recorder_face(idle, false),
        recording: recorder_face(RECORDER_RECORDING.to_owned(), true),
    })
}

/// `.recorder { width: 12.5rem }`.
const RECORDER_WIDTH: f32 = 200.0;

fn recorder_face<'a>(label: String, recording: bool) -> Element<'a, Message> {
    container(text(label).size(BODY_SIZE).font(FONT_SANS_MEDIUM))
        .center_x(RECORDER_WIDTH)
        .padding([8, 12])
        .style(move |theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                border: Border {
                    color: if recording {
                        colors.brand_primary
                    } else {
                        colors.border_color
                    },
                    width: 1.0,
                    radius: theme.tokens().radii.lg.into(),
                },
                background: Some(colors.background_textarea.into()),
                ..container::Style::default()
            }
        })
        .into()
}

/// The recorder's state: whether it waits for a key.
#[derive(Debug, Default)]
struct RecorderState {
    recording: bool,
}

/// [`ptt_recorder`]'s widget: two faces, the one of the current state drawn.
struct Recorder<'a> {
    idle: Element<'a, Message>,
    recording: Element<'a, Message>,
}

impl Recorder<'_> {
    fn face(&self, recording: bool) -> &Element<'_, Message> {
        if recording {
            &self.recording
        } else {
            &self.idle
        }
    }
}

impl Widget<Message, Theme, iced::Renderer> for Recorder<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<RecorderState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(RecorderState::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.idle), Tree::new(&self.recording)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&[&self.idle, &self.recording]);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let [idle_tree, recording_tree] = tree.children.as_mut_slice() else {
            return layout::Node::new(Size::ZERO);
        };
        let idle = self
            .idle
            .as_widget_mut()
            .layout(idle_tree, renderer, limits);
        let recording = self
            .recording
            .as_widget_mut()
            .layout(recording_tree, renderer, limits);
        let size = Size::new(
            idle.size().width.max(recording.size().width),
            idle.size().height.max(recording.size().height),
        );
        layout::Node::with_children(size, vec![idle, recording])
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<RecorderState>();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if cursor.is_over(layout.bounds()) {
                    state.recording = !state.recording;
                    shell.capture_event();
                    shell.request_redraw();
                } else if state.recording {
                    state.recording = false;
                    shell.request_redraw();
                }
            }
            Event::Keyboard(keyboard::Event::KeyPressed { physical_key, .. })
                if state.recording =>
            {
                state.recording = false;
                shell.capture_event();
                shell.request_redraw();
                if *physical_key != key::Physical::Code(key::Code::Escape)
                    && let Some(name) = key_name(*physical_key)
                {
                    shell.publish(Message::Set(VoiceSettingChange::PttKey(Some(name))));
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let recording = tree.state.downcast_ref::<RecorderState>().recording;
        let index = usize::from(recording);
        if let (Some(face_tree), Some(face_layout)) =
            (tree.children.get(index), layout.children().nth(index))
        {
            self.face(recording).as_widget().draw(
                face_tree,
                renderer,
                theme,
                style,
                face_layout,
                cursor,
                viewport,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_delay_snaps_to_the_nearest_offered() {
        assert_eq!(nearest_release_delay(20), 20);
        assert_eq!(nearest_release_delay(60), 20);
        assert_eq!(nearest_release_delay(61), 100);
        assert_eq!(nearest_release_delay(1200), 1000);
        assert_eq!(nearest_release_delay(2000), 2000);
    }
}

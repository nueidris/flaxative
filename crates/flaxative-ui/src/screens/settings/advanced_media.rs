//! Advanced → Media: the screen-share settings the original keeps in its Advanced tab
//! (`fork:fluxer_app/src/features/user/components/modals/tabs/advanced_settings_tab/
//! AdvancedVideoControls.tsx`, labels from `search_index/VoiceVideoIndex.ts:177-237`), each a
//! row with its label and description on the left and its control on the right:
//!
//! - "Screen share codec": "Automatic ({codec})", then AV1, H.265, H.264, VP9, VP8; a codec
//!   this build does not encode is disabled, H.265 says "(requires opt-in)" and AV1 "(turned
//!   off in settings)" while its switch is off; on a machine with a hardware encoder, a codec
//!   that would be encoded in software says "(software encoder)" (#1163, not in the
//!   original);
//! - "Allow AV1 for screen sharing", on by default with a note that says when it is used
//!   (#1535; the original's is an opt-in, off, with the compatibility warning), "Allow H.265
//!   (HEVC) for screen sharing";
//! - "Screen share preview behavior": the switch group;
//! - "Screen share encoder controls": "Configure" opens the dialog with "Encoder path",
//!   "SVC mode" and "Content hint" ([`encoder_controls_over`]), and "Encoding GPU" on a
//!   machine with two GPUs or more that can encode (#857, not in the original).
//!
//! The group's third switch, "Hide my stream preview thumbnail", is the privacy switch that
//! stops preview uploads (`PrivacyPreferences.disableStreamPreviews`, the store's
//! `VoiceSettings::disable_stream_previews`; #240).

use flaxative_core::theme_css::Part;
use flaxative_core::voice::stream::{hardware_encodes, rank_codecs};
use flaxative_core::voice::{
    CodecPreference, EncoderGpu, ScreenShareContentHint, ScreenShareEncoderMode,
    ScreenShareScalabilityMode, VideoCodec, VideoSettings, VoiceSettingChange, gpu_choice_offered,
    picked_gpu,
};
use flaxative_core::{App, UserAction};
use iced::widget::{
    button, column, container, mouse_area, opaque, row, space, stack, svg, text, toggler,
};
use iced::{Border, Center, Fill, Padding, Pixels};

use super::voice_video::control_row;
use super::{BODY_LINE_HEIGHT, BODY_SIZE, Choice, dropdown, section};
use crate::Element;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::skin::surface;
use crate::theme::{DARK, Theme, palette};
use crate::widgets::glass::OnGlass as _;
use crate::widgets::modal;

/// The section's heading (the Advanced tab's "Media" category).
pub const TITLE: &str = "Media";
/// `SCREEN_SHARE_CODEC_DESCRIPTOR` and its description.
pub const CODEC_LABEL: &str = "Screen share codec";
pub const CODEC_DESCRIPTION: &str = "Video codec for screen sharing";
/// `ALLOW_AV1_SCREEN_SHARE_DESCRIPTOR`.
pub const AV1_LABEL: &str = "Allow AV1 for screen sharing";
/// Under "Allow AV1 for screen sharing" (#1535, not the original's: there it is an opt-in
/// under [`OPT_IN_DESCRIPTION`]). "Automatic" uses AV1 only in hardware and only when every
/// viewer decodes it; a pinned AV1 runs in software too.
pub const AV1_DESCRIPTION: &str = "Used when your GPU encodes AV1 and every viewer can play it.";
/// The codec picker's AV1 while its switch is off.
pub const AV1_TURNED_OFF: &str = "AV1 (turned off in settings)";
/// `ALLOW_HEVC_SCREEN_SHARE_DESCRIPTOR`.
pub const HEVC_LABEL: &str = "Allow H.265 (HEVC) for screen sharing";
/// `ADVANCED_CODEC_COMPATIBILITY_NOTE_DESCRIPTOR`, under the H.265 opt-in (the original has
/// it under AV1's too).
pub const OPT_IN_DESCRIPTION: &str =
    "May cause compatibility issues for viewers. We\u{2019}re working on improving this.";
/// `SCREEN_SHARE_PREVIEW_BEHAVIOR_DESCRIPTOR` and its description.
pub const PREVIEW_LABEL: &str = "Screen share preview behavior";
pub const PREVIEW_DESCRIPTION: &str = "Preview, popout, and stream thumbnail behavior";
/// `PAUSE_PREVIEW_BACKGROUND_DESCRIPTOR`.
pub const PAUSE_PREVIEW_LABEL: &str = "Pause my screen share preview in the background";
/// `DISABLE_SCREEN_SHARE_POPOUT_DESCRIPTOR`.
pub const DISABLE_POPOUT_LABEL: &str = "Disable picture-in-picture popout for screen shares";
/// `HIDE_STREAM_PREVIEW_THUMBNAIL_DESCRIPTOR`: the privacy switch that stops preview
/// uploads (#240).
pub const HIDE_PREVIEW_LABEL: &str = "Hide my stream preview thumbnail";
/// `SCREEN_SHARE_ENCODER_CONTROLS_DESCRIPTOR` (also the dialog's title) and its
/// description.
pub const ENCODER_LABEL: &str = "Screen share encoder controls";
pub const ENCODER_DESCRIPTION: &str = "Encoder path, SVC mode, and content hint";
/// `CONFIGURE_DESCRIPTOR`.
pub const CONFIGURE: &str = "Configure";
/// The dialog's rows.
pub const ENCODER_PATH_LABEL: &str = "Encoder path";
pub const ENCODER_PATH_DESCRIPTION: &str = "Encoder preference for new screen shares.";
pub const ENCODER_PATH_NO_HARDWARE: &str =
    "No hardware encoder was found on this device, so Prefer hardware works like Automatic.";
/// "Prefer hardware" (#888): on Windows the GPU's MediaFoundation encoder, used only on this
/// choice and after it passed its self-test while it is experimental.
pub const PREFER_HARDWARE: &str = if cfg!(windows) {
    "Prefer hardware (experimental)"
} else {
    "Prefer hardware"
};
/// Under "Encoder path" on Windows (#888): the hardware encoder is found and self-tested when
/// a share first asks for it, so "none found" is never known up front.
pub const ENCODER_PATH_WINDOWS: &str = "Encoder preference for new screen shares. Prefer \
     hardware uses the GPU's encoder once it has passed a self-test (experimental); Automatic \
     uses software for now.";
pub const SVC_LABEL: &str = "SVC mode";
pub const SVC_DESCRIPTION: &str = "Layering for AV1 and VP9 when available.";
/// "Encoding GPU" (#857): an addition of this client, shown with two GPUs or more that can
/// encode.
pub const ENCODING_GPU_LABEL: &str = "Encoding GPU";
pub const ENCODING_GPU_DESCRIPTION: &str = "Automatic uses the GPU your display is on, then \
     another GPU (discrete before integrated), then the software encoder. A GPU picked here \
     is tried alone, then the software encoder.";
pub const CONTENT_HINT_LABEL: &str = "Content hint";
pub const CONTENT_HINT_DESCRIPTION: &str =
    "Used in Custom mode. The Gaming and Screen share presets set their own hint.";
/// `AUTOMATIC_DESCRIPTOR`.
pub const AUTOMATIC: &str = "Automatic";

/// `density="compact"` combobox of the codec row.
const CODEC_WIDTH: f32 = 200.0;
/// `controlWidth="small"` and `"large"` of the dialog's rows.
const SMALL_WIDTH: f32 = 160.0;
const LARGE_WIDTH: f32 = 200.0;
/// "Encoding GPU" (#857): wide enough for "NVIDIA GeForce RTX 5090 (discrete, display)".
const GPU_WIDTH: f32 = 280.0;
/// `.root.medium { width: 37.5rem; min-height: 25rem }`.
const DIALOG_WIDTH: f32 = 600.0;
const DIALOG_MIN_HEIGHT: f32 = 400.0;
/// The dialog's header.
const DIALOG_TITLE_SIZE: f32 = 18.0;
const CLOSE_BUTTON: f32 = 32.0;
const CLOSE_GLYPH: f32 = 20.0;

/// What the user did in the section or its dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// A codec of "Screen share codec".
    Codec(CodecPreference),
    /// "Allow AV1 for screen sharing" (on by default, #1535).
    Av1(bool),
    /// "Allow H.265 (HEVC) for screen sharing".
    HevcOptIn(bool),
    /// "Pause my screen share preview in the background".
    PauseOwnPreview(bool),
    /// "Disable picture-in-picture popout for screen shares".
    DisablePipPopout(bool),
    /// "Hide my stream preview thumbnail".
    HidePreview(bool),
    /// "Configure".
    OpenEncoderControls,
    /// The dialog's close button, or a click beside it.
    CloseEncoderControls,
    /// "Encoder path".
    EncoderMode(ScreenShareEncoderMode),
    /// "SVC mode".
    ScalabilityMode(ScreenShareScalabilityMode),
    /// "Content hint".
    ContentHint(ScreenShareContentHint),
    /// "Encoding GPU": the index of a GPU in the list `flaxative-voice` reported, or `None` for
    /// "Automatic" (#857). Stored by the GPU's id.
    EncoderGpu(Option<u8>),
}

/// What the encoder controls dialog shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncoderControlsModel {
    pub encoder_modes: Vec<Choice<ScreenShareEncoderMode>>,
    pub encoder_mode: ScreenShareEncoderMode,
    /// Under "Encoder path": [`ENCODER_PATH_DESCRIPTION`], or
    /// [`ENCODER_PATH_NO_HARDWARE`] when this build encodes nothing in hardware.
    pub encoder_path_description: &'static str,
    pub scalability_modes: Vec<Choice<ScreenShareScalabilityMode>>,
    pub scalability_mode: ScreenShareScalabilityMode,
    pub content_hints: Vec<Choice<ScreenShareContentHint>>,
    pub content_hint: ScreenShareContentHint,
    /// "Encoding GPU": "Automatic", then each GPU that can encode (`None` when the row is
    /// hidden: fewer than two such GPUs).
    pub encoder_gpus: Option<Vec<Choice<Option<u8>>>>,
    /// The picked GPU's index; `None` ("Automatic") also for a picked GPU that is gone.
    pub encoder_gpu: Option<u8>,
}

/// What the section shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdvancedMediaModel {
    /// "Screen share codec": "Automatic (…)" first, then the codecs in the original's order.
    pub codecs: Vec<Choice<CodecPreference>>,
    pub codec: CodecPreference,
    pub av1: bool,
    pub hevc_opt_in: bool,
    pub pause_own_preview: bool,
    pub disable_pip_popout: bool,
    /// "Hide my stream preview thumbnail": the privacy switch, on when no preview is uploaded.
    pub hide_preview: bool,
    pub encoder: EncoderControlsModel,
}

/// A codec's name in the dropdown (`CODEC_DISPLAY_LABEL`).
#[must_use]
pub const fn codec_label(codec: VideoCodec) -> &'static str {
    match codec {
        VideoCodec::Av1 => "AV1",
        VideoCodec::H265 => "H.265 (HEVC)",
        VideoCodec::H264 => "H.264",
        VideoCodec::Vp9 => "VP9",
        VideoCodec::Vp8 => "VP8",
    }
}

/// The codec of a pinned preference.
const fn pinned(preference: CodecPreference) -> Option<VideoCodec> {
    match preference {
        CodecPreference::Auto => None,
        CodecPreference::Av1 => Some(VideoCodec::Av1),
        CodecPreference::H265 => Some(VideoCodec::H265),
        CodecPreference::H264 => Some(VideoCodec::H264),
        CodecPreference::Vp9 => Some(VideoCodec::Vp9),
        CodecPreference::Vp8 => Some(VideoCodec::Vp8),
    }
}

/// Computes the section from the store. Until `flaxative-voice` has said what this build
/// encodes, no codec can be picked and "Automatic" names none.
#[must_use]
pub fn model(app: &App) -> AdvancedMediaModel {
    let video = &app.machine.voice.settings.video;
    let caps = app
        .voice
        .streams
        .codecs
        .as_ref()
        .map(|codecs| &codecs.encode);
    let supported =
        |codec: VideoCodec| caps.is_some_and(|caps| caps.iter().any(|c| c.codec == codec));

    // `describeScreenShareEncoderPath(..).codec`: the head of the ranking without a pin.
    let automatic = caps.map(|caps| {
        let unpinned = VideoSettings {
            preferred_screen_share_codec: CodecPreference::Auto,
            ..video.clone()
        };
        rank_codecs(caps, &unpinned)
            .first()
            .copied()
            .unwrap_or(VideoCodec::Vp8)
    });
    let auto_label = automatic.map_or_else(
        || AUTOMATIC.to_owned(),
        |codec| format!("Automatic ({})", codec_label(codec)),
    );
    // A codec encoded in software where some codec has a hardware encoder.
    let in_software_only = |codec: VideoCodec| {
        caps.is_some_and(|caps| {
            caps.iter().any(|cap| cap.hardware)
                && supported(codec)
                && !hardware_encodes(caps, video, codec)
        })
    };
    let mut codecs = vec![Choice::new(CodecPreference::Auto, auto_label)];
    codecs.extend(CodecPreference::ALL.iter().filter_map(|preference| {
        let codec = pinned(*preference)?;
        let label = match codec {
            VideoCodec::Av1 if !video.screen_share_av1 => AV1_TURNED_OFF.to_owned(),
            VideoCodec::H265 if !video.screen_share_hevc_opt_in => {
                "H.265 (requires opt-in)".to_owned()
            }
            // #1163: picking it is honoured, but it is said that it runs in software.
            other if in_software_only(other) => {
                format!("{} (software encoder)", codec_label(other))
            }
            other => codec_label(other).to_owned(),
        };
        Some(Choice::new(*preference, label).disabled(!supported(codec)))
    }));

    let hardware_unavailable = caps.is_some_and(|caps| !caps.iter().any(|cap| cap.hardware));
    let encoder = EncoderControlsModel {
        encoder_modes: vec![
            Choice::new(ScreenShareEncoderMode::Auto, AUTOMATIC),
            Choice::new(ScreenShareEncoderMode::Hardware, PREFER_HARDWARE),
            Choice::new(ScreenShareEncoderMode::Software, "Prefer software"),
        ],
        encoder_mode: video.encoder_mode,
        encoder_path_description: if cfg!(windows) {
            ENCODER_PATH_WINDOWS
        } else if hardware_unavailable {
            ENCODER_PATH_NO_HARDWARE
        } else {
            ENCODER_PATH_DESCRIPTION
        },
        scalability_modes: vec![
            Choice::new(ScreenShareScalabilityMode::Auto, AUTOMATIC),
            Choice::new(ScreenShareScalabilityMode::SingleLayer, "Single layer"),
            Choice::new(ScreenShareScalabilityMode::Temporal, "Temporal layers"),
        ],
        scalability_mode: video.scalability_mode,
        content_hints: vec![
            Choice::new(ScreenShareContentHint::Auto, AUTOMATIC),
            Choice::new(ScreenShareContentHint::Motion, "Motion"),
            Choice::new(ScreenShareContentHint::Detail, "Detail"),
            Choice::new(ScreenShareContentHint::Text, "Text"),
        ],
        content_hint: video.content_hint,
        encoder_gpus: gpu_choices(&app.voice.streams.encoder_gpus),
        encoder_gpu: gpu_index(
            &app.voice.streams.encoder_gpus,
            picked_gpu(
                &app.voice.streams.encoder_gpus,
                video.encoder_gpu.as_deref(),
            ),
        ),
    };
    AdvancedMediaModel {
        codecs,
        codec: video.preferred_screen_share_codec,
        av1: video.screen_share_av1,
        hevc_opt_in: video.screen_share_hevc_opt_in,
        pause_own_preview: video.pause_own_preview_on_unfocus,
        disable_pip_popout: video.disable_pip_popout,
        hide_preview: app.machine.voice.settings.disable_stream_previews,
        encoder,
    }
}

/// "Automatic" and the GPUs that can encode, by their index in `gpus`; `None` with fewer
/// than two.
fn gpu_choices(gpus: &[EncoderGpu]) -> Option<Vec<Choice<Option<u8>>>> {
    if !gpu_choice_offered(gpus) {
        return None;
    }
    let mut choices = vec![Choice::new(None, AUTOMATIC)];
    choices.extend(
        gpus.iter()
            .enumerate()
            .filter(|(_, gpu)| gpu.encoder.is_some())
            .filter_map(|(index, gpu)| {
                Some(Choice::new(Some(u8::try_from(index).ok()?), gpu.label()))
            }),
    );
    Some(choices)
}

fn gpu_index(gpus: &[EncoderGpu], gpu: Option<&EncoderGpu>) -> Option<u8> {
    let gpu = gpu?;
    gpus.iter()
        .position(|other| other.id == gpu.id)
        .and_then(|index| u8::try_from(index).ok())
}

/// The store's action for `message`; none for the dialog's opening and closing (the
/// screen's [`State`](super::State)) and for a codec this build does not encode.
#[must_use]
pub fn update(message: Message, app: &App) -> Option<UserAction> {
    let change = match message {
        Message::Codec(preference) => {
            let page = model(app);
            let allowed = page
                .codecs
                .iter()
                .any(|choice| choice.value == preference && !choice.disabled);
            if !allowed || preference == page.codec {
                return None;
            }
            VoiceSettingChange::PreferredScreenShareCodec(preference)
        }
        Message::Av1(on) => VoiceSettingChange::ScreenShareAv1(on),
        Message::HevcOptIn(on) => VoiceSettingChange::ScreenShareHevcOptIn(on),
        Message::PauseOwnPreview(on) => VoiceSettingChange::PauseOwnPreviewOnUnfocus(on),
        Message::DisablePipPopout(on) => VoiceSettingChange::DisablePipPopout(on),
        Message::HidePreview(on) => VoiceSettingChange::DisableStreamPreviews(on),
        Message::EncoderMode(mode) => VoiceSettingChange::EncoderMode(mode),
        Message::ScalabilityMode(mode) => VoiceSettingChange::ScalabilityMode(mode),
        Message::ContentHint(hint) => VoiceSettingChange::ContentHint(hint),
        Message::EncoderGpu(index) => {
            let gpus = &app.voice.streams.encoder_gpus;
            let id = match index {
                None => None,
                Some(index) => {
                    let gpu = gpus.get(usize::from(index))?;
                    gpu.encoder.as_ref()?;
                    Some(gpu.id.clone())
                }
            };
            VoiceSettingChange::EncoderGpu(id)
        }
        Message::OpenEncoderControls | Message::CloseEncoderControls => return None,
    };
    Some(UserAction::SetVoiceSetting(change))
}

/// Draws the section.
pub fn view<'a>(model: &AdvancedMediaModel) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let switch = |value: bool, on_toggle: fn(bool) -> Message| -> Element<'a, Message> {
        toggler(value).size(20).on_toggle(on_toggle).into()
    };
    let configure = button(
        row![
            svg(icons::svg(IconName::Gear))
                .width(14.0)
                .height(14.0)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().button_secondary_text),
                }),
            text(CONFIGURE).size(BODY_SIZE),
        ]
        .spacing(6.0)
        .align_y(Center),
    )
    .on_press(Message::OpenEncoderControls)
    .style(palette::button::secondary);
    // `SwitchGroup`: full width under its row.
    let preview_group = container(
        column![
            group_switch(
                PAUSE_PREVIEW_LABEL,
                model.pause_own_preview,
                Message::PauseOwnPreview
            ),
            super::border(),
            group_switch(
                DISABLE_POPOUT_LABEL,
                model.disable_pip_popout,
                Message::DisablePipPopout
            ),
            super::border(),
            group_switch(HIDE_PREVIEW_LABEL, model.hide_preview, Message::HidePreview),
        ]
        .spacing(spacing.s2),
    )
    .padding(spacing.s3)
    .width(Fill)
    .style(|theme: &Theme| container::Style {
        border: Border {
            color: theme.colors().background_modifier_accent,
            width: 1.0,
            radius: 8.0.into(),
        },
        ..palette::container::secondary(theme)
    });
    let content = column![
        control_row(
            CODEC_LABEL,
            Some(CODEC_DESCRIPTION),
            dropdown(&model.codecs, &model.codec, CODEC_WIDTH, Message::Codec),
        ),
        control_row(
            AV1_LABEL,
            Some(AV1_DESCRIPTION),
            switch(model.av1, Message::Av1)
        ),
        control_row(
            HEVC_LABEL,
            Some(OPT_IN_DESCRIPTION),
            switch(model.hevc_opt_in, Message::HevcOptIn)
        ),
        column![
            control_row(PREVIEW_LABEL, Some(PREVIEW_DESCRIPTION), space().into()),
            preview_group,
        ]
        .spacing(spacing.s2),
        control_row(ENCODER_LABEL, Some(ENCODER_DESCRIPTION), configure.into()),
    ]
    .spacing(spacing.s4);
    section(TITLE, None, Some(content.into()))
}

/// A `SwitchGroupItem`: the label, the switch at the end.
fn group_switch<'a>(
    label: &str,
    value: bool,
    on_toggle: fn(bool) -> Message,
) -> Element<'a, Message> {
    row![
        text(label.to_owned())
            .size(BODY_SIZE)
            .line_height(Pixels(BODY_LINE_HEIGHT))
            .width(Fill),
        toggler(value).size(20).on_toggle(on_toggle),
    ]
    .spacing(DARK.spacing.s3)
    .align_y(Center)
    .into()
}

/// `screen` with the encoder controls dialog over it, in the middle, on a dimmed backdrop
/// that closes it when clicked (`Modal.Root size="medium"`).
pub fn encoder_controls_over<'a>(
    screen: Element<'a, super::Message>,
    model: &EncoderControlsModel,
) -> Element<'a, super::Message> {
    let close = super::Message::AdvancedMedia(Message::CloseEncoderControls);
    let backdrop = container(space()).width(Fill).height(Fill);
    let backdrop = mouse_area(backdrop.style(modal::backdrop_style)).on_press(close);
    let dialog = opaque(encoder_controls(model).map(super::Message::AdvancedMedia));
    stack![screen, backdrop, container(dialog).center(Fill)].into()
}

/// The dialog: its title and close button, then the three rows.
fn encoder_controls<'a>(model: &EncoderControlsModel) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let close = button(
        container(
            svg(icons::svg(IconName::X))
                .width(CLOSE_GLYPH)
                .height(CLOSE_GLYPH)
                .style(palette::svg::icon),
        )
        .center(Fill),
    )
    .width(CLOSE_BUTTON)
    .height(CLOSE_BUTTON)
    .padding(0)
    .on_press(Message::CloseEncoderControls)
    .style(palette::button::ghost);
    let header = row![
        text(ENCODER_LABEL)
            .size(DIALOG_TITLE_SIZE)
            .font(FONT_SANS_SEMIBOLD)
            .width(Fill),
        close,
    ]
    .align_y(Center);
    let rows = column![
        control_row(
            ENCODER_PATH_LABEL,
            Some(model.encoder_path_description),
            dropdown(
                &model.encoder_modes,
                &model.encoder_mode,
                SMALL_WIDTH,
                Message::EncoderMode
            ),
        ),
        control_row(
            SVC_LABEL,
            Some(SVC_DESCRIPTION),
            dropdown(
                &model.scalability_modes,
                &model.scalability_mode,
                LARGE_WIDTH,
                Message::ScalabilityMode
            ),
        ),
        control_row(
            CONTENT_HINT_LABEL,
            Some(CONTENT_HINT_DESCRIPTION),
            dropdown(
                &model.content_hints,
                &model.content_hint,
                SMALL_WIDTH,
                Message::ContentHint
            ),
        ),
    ]
    .spacing(spacing.s3);
    // #857: only with a choice to make.
    let rows = match &model.encoder_gpus {
        Some(gpus) => rows.push(control_row(
            ENCODING_GPU_LABEL,
            Some(ENCODING_GPU_DESCRIPTION),
            dropdown(gpus, &model.encoder_gpu, GPU_WIDTH, Message::EncoderGpu),
        )),
        None => rows,
    };
    container(
        column![
            container(header).padding(Padding {
                top: spacing.s4,
                bottom: spacing.s2,
                left: spacing.s4,
                right: spacing.s3,
            }),
            container(rows).padding(Padding {
                top: spacing.s2,
                bottom: spacing.s4,
                left: spacing.s4,
                right: spacing.s4,
            }),
        ]
        .width(Fill),
    )
    .width(DIALOG_WIDTH)
    // The rows are shorter than the medium dialog's minimum height.
    .height(DIALOG_MIN_HEIGHT)
    .style(surface(Part::Modal, |theme: &Theme| container::Style {
        border: Border {
            color: theme.colors().background_header_secondary,
            width: 1.0,
            radius: 8.0.into(),
        },
        ..palette::container::secondary(theme)
    }))
    .on_glass(Part::Modal, modal::RADIUS)
}

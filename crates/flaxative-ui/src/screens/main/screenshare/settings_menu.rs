//! The stream settings menu
//! (`fork:fluxer_app/src/features/voice/components/{StreamSettingsMenuContent.tsx,StreamSettingsMenuContent.module.css}`,
//! `StreamSettingsMenuContentStateMachine.ts:191-332`).
//!
//! [`full`] is the menu of the control bar's caret while not sharing: "Streaming mode" with
//! the Gaming / Screen share / Custom radios and their two lines; with Custom, the
//! "Resolution" and "Frame rate" submenus; then the sound checkbox and "Hide preview
//! thumbnail". [`compact_live`] is the part of the active-share menu: "Stream quality"
//! (frame rates, then resolutions) and "Share stream audio".
//!
//! In both, right after the sound checkbox of a screen share (or of a share not started
//! yet) while it is on, the Linux "Audio sources" and "Audio settings" submenus
//! (`AudioSourcePickerLinux.tsx`, `VenmicSettingsSubmenu` of
//! `StreamSettingsMenuContent.tsx:1068-1170`; audio spec §1): what the stream audio
//! captures, from the sound server's nodes the store listed
//! ([`flaxative_core::voice::stream::AudioTargets`]), and the seven capture switches. Both are
//! hidden once the backend answered it has no PipeWire (Windows, macOS, a Linux without a
//! PipeWire daemon); before the answer they show, as the original's while it loads.
//!
//! Which options show, which are premium and what picking one does come from
//! [`stream_settings_model`] (Screen share Task 11): options above the free tier carry the
//! atom badge on an instance with premium and are left out on one without.
//!
//! For a capture device (the picker's Devices tab, or a device share; Capture card spec §5,
//! `StreamSettingsMenuContent.tsx:139,427-445,506-512,812,850-915`): no "Screen share" mode
//! (it counts as "Gaming"), the sound checkbox is "Capture device audio", and while it is on
//! the "Audio device" submenu: "Device audio only" with its subtext, every audio input but
//! the system default by name, then "Listen to this device" with its subtext. Where the
//! backend said it routes applications (PipeWire), "Audio sources" and "Audio settings"
//! come before it: "Entire system audio" and "Include apps" instead of an input, over lists
//! of the device share's own.
//!
//! For an application share (a window, or the game of "Stream <game>"), the same
//! "Audio sources" submenu holds the window share setting, kept apart from the screen's:
//! "Shared window audio" (the default: the application's own sound, the original's window
//! scope), "Entire system audio", and on Linux "Include apps" over the window list; on every
//! OS, since Windows sends a window's process tree through process loopback.
//!
//! Left out: the Windows "Playback devices" (spec §10).

use flaxative_core::App;
use flaxative_core::voice::stream::audio_sources::{self, AudioSourceFilter, AudioSourceItem};
use flaxative_core::voice::stream::device::{
    AUDIO_DEVICE, CAPTURE_DEVICE_AUDIO, DEVICE_AUDIO_ONLY, DEVICE_AUDIO_ONLY_HINT,
    LISTEN_TO_DEVICE, LISTEN_TO_DEVICE_HINT, routed_summary,
};
use flaxative_core::voice::stream::{
    AudioTargets, QualityOption, StreamSettingsModel, stream_settings_model,
};
use flaxative_core::voice::{
    AudioNode, AudioSourceMatch, DeviceShareAudioMode, LinuxAudioCaptureChange,
    ScreenShareAudioSourceMode, StreamingMode, WindowShareAudioMode,
};

use super::{Entry, Message, ShareContext, share_context};

/// `STREAMING_MODE_DESCRIPTOR`.
pub const STREAMING_MODE: &str = "Streaming mode";
/// `RESOLUTION_DESCRIPTOR`.
pub const RESOLUTION: &str = "Resolution";
/// `FRAMERATE_DESCRIPTOR`.
pub const FRAME_RATE: &str = "Frame rate";
/// The sound checkbox of the full menu, for a screen (or a share not started yet) and for
/// a window.
pub const CAPTURE_DESKTOP_AUDIO: &str = "Capture desktop audio";
pub const CAPTURE_APP_AUDIO: &str = "Capture app audio";
/// `SHARE_STREAM_AUDIO_DESCRIPTOR`: the compact variant's.
pub const SHARE_STREAM_AUDIO: &str = "Share stream audio";
pub const HIDE_PREVIEW_THUMBNAIL: &str = "Hide preview thumbnail";
/// `AUDIO_SOURCES_DESCRIPTOR` ("Audio sources: {summaryLabel}"): the submenu's label
/// before the summary.
pub const AUDIO_SOURCES_PREFIX: &str = "Audio sources: ";
/// `CAPTURE_DESCRIPTOR`: the group of the two radios.
pub const CAPTURE: &str = "Capture";
pub const ENTIRE_SYSTEM_AUDIO: &str = "Entire system audio";
/// `SHARED_WINDOW_AUDIO_DESCRIPTOR`: an application share's own sound.
pub const SHARED_WINDOW_AUDIO: &str = "Shared window audio";
/// The "None" radio.
pub const NO_AUDIO: &str = "None";
/// `INCLUDE_APPS_DESCRIPTOR`.
pub const INCLUDE_APPS: &str = "Include apps";
/// `EXCLUDE_FROM_SYSTEM_DESCRIPTOR`.
pub const EXCLUDE_FROM_SYSTEM: &str = "Exclude from system";
pub const REFRESH_AUDIO_SOURCES: &str = "Refresh audio sources";
/// `AUDIO_SETTINGS_DESCRIPTOR`.
pub const AUDIO_SETTINGS: &str = "Audio settings";
pub const ONLY_SPEAKERS: &str = "Only speakers";
pub const ONLY_DEFAULT_SPEAKERS: &str = "Only default speakers";
pub const IGNORE_INPUT_MEDIA: &str = "Ignore input media";
pub const IGNORE_VIRTUAL: &str = "Ignore virtual";
pub const IGNORE_HARDWARE_DEVICES: &str = "Ignore hardware devices";
pub const GRANULAR_SELECTION: &str = "Granular selection";
pub const DEVICE_SELECTION: &str = "Device selection";

/// The full menu.
#[must_use]
pub fn full(app: &App) -> Vec<Entry> {
    full_in(app, share_context(app))
}

/// The full menu for a share of `context`: the picker's gear passes the shown tab's
/// (`shareContext` of `StreamSettingsMenuContent`), `None` is a share not started yet.
#[must_use]
pub fn full_in(app: &App, context: Option<ShareContext>) -> Vec<Entry> {
    let model = stream_settings_model(app);
    let mut entries = vec![Entry::Label {
        text: STREAMING_MODE,
        compact: false,
    }];
    // No mode is premium in the original (`isPremium: false` for all three). A device has
    // no "Screen share" mode: it counts as "Gaming" there.
    let device = context == Some(ShareContext::Device);
    entries.extend(
        model
            .modes
            .iter()
            .filter(|mode| !(device && mode.mode == StreamingMode::Screenshare))
            .map(|mode| Entry::Mode {
                label: mode.label,
                description: mode.description,
                selected: mode.selected
                    || (device
                        && mode.mode == StreamingMode::Gaming
                        && model.mode == StreamingMode::Screenshare),
                badge: false,
                on_select: Message::SetMode(mode.mode),
            }),
    );
    if model.mode == flaxative_core::voice::StreamingMode::Custom {
        entries.push(Entry::Separator);
        entries.push(Entry::Submenu {
            label: RESOLUTION.to_owned(),
            entries: radios(&model.resolutions),
        });
        entries.push(Entry::Submenu {
            label: FRAME_RATE.to_owned(),
            entries: radios(&model.frame_rates),
        });
    }
    entries.push(Entry::Separator);
    entries.push(audio_toggle(app, context, false));
    entries.extend(linux_audio(app, context));
    entries.extend(device_audio(app, context));
    entries.push(Entry::Toggle {
        label: HIDE_PREVIEW_THUMBNAIL.to_owned(),
        checked: app.machine.voice.settings.video.hide_stream_preview,
        on_toggle: Message::HidePreview(!app.machine.voice.settings.video.hide_stream_preview),
    });
    entries
}

/// The compact live variant, inside the active-share menu.
#[must_use]
pub fn compact_live(app: &App) -> Vec<Entry> {
    let model: StreamSettingsModel = stream_settings_model(app);
    let mut quality = vec![Entry::Label {
        text: FRAME_RATE,
        compact: true,
    }];
    quality.extend(radios(&model.frame_rates));
    quality.push(Entry::Label {
        text: RESOLUTION,
        compact: true,
    });
    quality.extend(radios(&model.resolutions));
    let context = share_context(app);
    let mut entries = vec![
        Entry::Submenu {
            label: super::STREAM_QUALITY.to_owned(),
            entries: quality,
        },
        audio_toggle(app, context, true),
    ];
    entries.extend(linux_audio(app, context));
    entries.extend(device_audio(app, context));
    entries
}

/// The radios of a resolution or frame-rate group.
fn radios<T>(options: &[QualityOption<T>]) -> Vec<Entry> {
    options
        .iter()
        .map(|option| Entry::Radio {
            label: option.label.clone(),
            selected: option.selected,
            badge: option.badge,
            on_select: Message::Quality(option.pick.clone()),
        })
        .collect()
}

/// The sound checkbox (`StreamSettingsAudioGroup`): the setting of what the share of
/// `context` captures, the desktop's until a source was chosen (`getShareContextAudio`).
fn audio_toggle(app: &App, context: Option<ShareContext>, compact: bool) -> Entry {
    let checked = captures_audio(app, context);
    let label = match (compact, context) {
        (true, _) => SHARE_STREAM_AUDIO,
        (false, Some(ShareContext::App)) => CAPTURE_APP_AUDIO,
        (false, Some(ShareContext::Device)) => CAPTURE_DEVICE_AUDIO,
        (false, _) => CAPTURE_DESKTOP_AUDIO,
    };
    Entry::Toggle {
        label: label.to_owned(),
        checked,
        on_toggle: Message::CaptureAudio(!checked),
    }
}

/// Whether the share of `context` carries sound: the sound checkbox.
fn captures_audio(app: &App, context: Option<ShareContext>) -> bool {
    let video = &app.machine.voice.settings.video;
    match context {
        Some(ShareContext::App) => video.share_app_audio,
        Some(ShareContext::Device) => video.share_device_audio,
        _ => video.share_desktop_audio,
    }
}

/// The "Audio device" submenu of a capture device while its sound is captured
/// (`showDeviceAudioMenu`); nothing otherwise.
fn device_audio(app: &App, context: Option<ShareContext>) -> Vec<Entry> {
    if context != Some(ShareContext::Device) || !captures_audio(app, context) {
        return Vec::new();
    }
    let video = &app.machine.voice.settings.video;
    // `audioDeviceOptions`: the inputs without the system default.
    let inputs: Vec<_> = app
        .machine
        .voice
        .devices
        .inputs
        .iter()
        .filter(|input| !input.id.is_system_default() && !input.id.0.is_empty())
        .collect();
    // A stored input that is gone is "Device audio only" (spec §5.1).
    let chosen = video
        .device_audio_input
        .as_deref()
        .filter(|chosen| inputs.iter().any(|input| input.id.0 == *chosen));
    // Then "Audio sources" says where the sound comes from.
    let routed = video.device_audio_mode.is_routed();
    let mut entries = vec![Entry::HintedRadio {
        label: DEVICE_AUDIO_ONLY,
        hint: DEVICE_AUDIO_ONLY_HINT,
        selected: !routed && chosen.is_none() && !video.needs_device_microphone(),
        on_select: Message::DeviceAudioInput(None),
    }];
    entries.extend(inputs.iter().map(|input| Entry::Radio {
        label: input.name.clone(),
        selected: !routed && chosen == Some(input.id.0.as_str()),
        badge: false,
        on_select: Message::DeviceAudioInput(Some(input.id.0.clone())),
    }));
    entries.push(Entry::Separator);
    entries.push(Entry::HintedToggle {
        label: LISTEN_TO_DEVICE,
        hint: LISTEN_TO_DEVICE_HINT,
        checked: video.device_audio_monitor,
        on_toggle: Message::DeviceAudioMonitor(!video.device_audio_monitor),
    });
    vec![Entry::Submenu {
        label: AUDIO_DEVICE.to_owned(),
        entries,
    }]
}

/// The "Audio sources" and "Audio settings" submenus, for a screen share (or a share not
/// started yet) while its sound is captured and the backend did not say it has no PipeWire
/// (`showManualAudioSources`; audio spec §3.3); for a device share only once the backend
/// said it routes applications; nothing otherwise.
fn linux_audio(app: &App, context: Option<ShareContext>) -> Vec<Entry> {
    let nodes: &[AudioNode] = match &app.voice.streams.audio_targets {
        // An application share still offers its two radios (Windows has no sound server
        // to list, and sends the window's process tree).
        AudioTargets::Unavailable if context == Some(ShareContext::App) => &[],
        AudioTargets::Unavailable => return Vec::new(),
        AudioTargets::Listed(nodes) => nodes,
        AudioTargets::NotAsked | AudioTargets::Loading => &[],
    };
    if !captures_audio(app, context) {
        return Vec::new();
    }
    let sources = match context {
        Some(ShareContext::App) => return vec![window_audio_submenu(app, nodes)],
        Some(ShareContext::Device) if app.voice.streams.routes_audio() != Some(true) => {
            return Vec::new();
        }
        _ => audio_sources_submenu(app, nodes, context == Some(ShareContext::Device)),
    };
    vec![sources, audio_settings_submenu(app)]
}

/// Device shares use their own lists. Their capture toggle supplies "No audio".
fn audio_sources_submenu(app: &App, nodes: &[AudioNode], device: bool) -> Entry {
    let video = &app.machine.voice.settings.video;
    let filter = AudioSourceFilter::from(&video.linux_capture);
    let system = if device {
        video.device_audio_mode == DeviceShareAudioMode::System
    } else {
        video.audio_source_mode == ScreenShareAudioSourceMode::System
    };
    let mut entries = vec![
        Entry::Label {
            text: CAPTURE,
            compact: false,
        },
        Entry::Radio {
            label: ENTIRE_SYSTEM_AUDIO.to_owned(),
            selected: system,
            badge: false,
            on_select: if device {
                Message::PickDeviceSystemAudio
            } else {
                Message::PickSystemAudio
            },
        },
    ];
    if !device {
        entries.push(Entry::Radio {
            label: NO_AUDIO.to_owned(),
            selected: video.audio_source_mode == ScreenShareAudioSourceMode::None,
            badge: false,
            on_select: Message::PickNoAudio,
        });
    }
    let included = if device {
        audio_sources::device_include_sources(video)
    } else {
        &video.audio_include_sources
    };
    entries.extend(source_group(
        INCLUDE_APPS,
        audio_sources::menu_items(nodes, filter, included),
        included,
        if device {
            Message::ToggleDeviceIncludeSource
        } else {
            Message::ToggleIncludeSource
        },
    ));
    if system {
        let excluded = if device {
            &video.device_audio_exclude_sources
        } else {
            &video.audio_exclude_sources
        };
        entries.extend(source_group(
            EXCLUDE_FROM_SYSTEM,
            audio_sources::menu_items(nodes, filter, excluded),
            excluded,
            if device {
                Message::ToggleDeviceExcludeSource
            } else {
                Message::ToggleExcludeSource
            },
        ));
    }
    entries.push(Entry::Separator);
    entries.push(Entry::Action {
        label: REFRESH_AUDIO_SOURCES,
        danger: false,
        on_press: Message::RefreshAudioSources,
    });
    let summary = if device {
        routed_summary(app).map_or_else(|| AUDIO_DEVICE.to_owned(), |routed| routed.text())
    } else {
        audio_sources::audio_summary(video).label()
    };
    Entry::Submenu {
        label: format!("{AUDIO_SOURCES_PREFIX}{summary}"),
        entries,
    }
}

/// An application share's "Audio sources: <summary>": "Capture" with "Shared window audio"
/// and "Entire system audio", then (on Linux, with listed nodes) "Include apps" over the
/// window share list, then "Refresh audio sources". The screen share setting is not changed
/// from here.
fn window_audio_submenu(app: &App, nodes: &[AudioNode]) -> Entry {
    let video = &app.machine.voice.settings.video;
    let filter = AudioSourceFilter::from(&video.linux_capture);
    let mode = video.window_audio_mode;
    let mut entries = vec![
        Entry::Label {
            text: CAPTURE,
            compact: false,
        },
        Entry::Radio {
            label: SHARED_WINDOW_AUDIO.to_owned(),
            selected: audio_sources::window_audio_summary(video)
                == audio_sources::AudioSummary::SharedWindow,
            badge: false,
            on_select: Message::PickWindowAudio,
        },
        Entry::Radio {
            label: ENTIRE_SYSTEM_AUDIO.to_owned(),
            selected: mode == WindowShareAudioMode::System,
            badge: false,
            on_select: Message::PickWindowSystemAudio,
        },
    ];
    let listed = matches!(app.voice.streams.audio_targets, AudioTargets::Listed(_));
    if listed {
        let include = audio_sources::menu_items(nodes, filter, &video.window_audio_include_sources);
        entries.extend(source_group(
            INCLUDE_APPS,
            include,
            &video.window_audio_include_sources,
            Message::ToggleWindowIncludeSource,
        ));
    }
    if !matches!(app.voice.streams.audio_targets, AudioTargets::Unavailable) {
        entries.push(Entry::Separator);
        entries.push(Entry::Action {
            label: REFRESH_AUDIO_SOURCES,
            danger: false,
            on_press: Message::RefreshAudioSources,
        });
    }
    Entry::Submenu {
        label: format!(
            "{AUDIO_SOURCES_PREFIX}{}",
            audio_sources::window_audio_summary(video).label()
        ),
        entries,
    }
}

/// A titled group of source checkboxes, nothing when there are no items.
fn source_group(
    title: &'static str,
    items: Vec<AudioSourceItem>,
    selected: &[AudioSourceMatch],
    on_toggle: fn(AudioSourceMatch) -> Message,
) -> Vec<Entry> {
    if items.is_empty() {
        return Vec::new();
    }
    let mut entries = vec![
        Entry::Separator,
        Entry::Label {
            text: title,
            compact: false,
        },
    ];
    entries.extend(items.into_iter().map(|item| Entry::Toggle {
        checked: selected.contains(&item.pattern),
        label: item.name,
        on_toggle: on_toggle(item.pattern),
    }));
    entries
}

/// "Audio settings" (`VenmicSettingsSubmenu`): the seven switches in the original's order;
/// "Ignore input media" is not offered while "Device selection" is on, as in the original.
fn audio_settings_submenu(app: &App) -> Entry {
    let capture = &app.machine.voice.settings.video.linux_capture;
    let switches = [
        (
            ONLY_SPEAKERS,
            capture.only_speakers,
            LinuxAudioCaptureChange::OnlySpeakers as fn(bool) -> LinuxAudioCaptureChange,
        ),
        (
            ONLY_DEFAULT_SPEAKERS,
            capture.only_default_speakers,
            LinuxAudioCaptureChange::OnlyDefaultSpeakers,
        ),
        (
            IGNORE_INPUT_MEDIA,
            capture.ignore_input_media,
            LinuxAudioCaptureChange::IgnoreInputMedia,
        ),
        (
            IGNORE_VIRTUAL,
            capture.ignore_virtual,
            LinuxAudioCaptureChange::IgnoreVirtual,
        ),
        (
            IGNORE_HARDWARE_DEVICES,
            capture.ignore_devices,
            LinuxAudioCaptureChange::IgnoreDevices,
        ),
        (
            GRANULAR_SELECTION,
            capture.granular_select,
            LinuxAudioCaptureChange::GranularSelect,
        ),
        (
            DEVICE_SELECTION,
            capture.device_select,
            LinuxAudioCaptureChange::DeviceSelect,
        ),
    ];
    let entries = switches
        .into_iter()
        .filter(|(label, ..)| !(*label == IGNORE_INPUT_MEDIA && capture.device_select))
        .map(|(label, checked, change)| Entry::Toggle {
            label: label.to_owned(),
            checked,
            on_toggle: Message::LinuxAudioCapture(change(!checked)),
        })
        .collect();
    Entry::Submenu {
        label: AUDIO_SETTINGS.to_owned(),
        entries,
    }
}

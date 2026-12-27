//! The screen-share source picker (Screen share spec §10 "Source picker"): a modal over the
//! main screen while the store is picking (`GoLive::Picking`), cloned from
//! `fork:fluxer_app/src/features/voice/components/modals/{ScreenSharePickerModal.tsx,ScreenSharePickerModal.module.css}`
//! and its `screen_share_picker_modal/{PickerGrid,PickerCardButton,NativeDisplayPickerState,PickerEmptyState,useNativePickerCopy}.tsx`.
//!
//! ```text
//! +------------------------------------------------------------+
//! | [ Applications            ][ Entire screen              ]  |  segmented tabs
//! |  +-----------------------+   +-----------------------+     |
//! |  |  thumbnail, 16:9      |   |  (hover: "Share screen") |   |  2-column grid
//! |  +-----------------------+   +-----------------------+     |
//! |  [icon] title                [icon] title                  |
//! | Screen share                                               |
//! | Clearer text • 720p • 30 FPS • Entire system  notice  [⚙]  |  footer
//! +------------------------------------------------------------+
//! ```
//!
//! Clicking a card starts the share at once (`handleCardSelect`): `StartScreenShare`, or
//! `ChangeScreenShareSource` when the picker was opened by "Change stream". Without an
//! in-app picker (Wayland, where the ScreenCast portal chooses) each tab shows the
//! native-picker state with "Open system picker". The gear opens the stream settings menu
//! for the shown tab (the parent's [`MenuOrigin::Picker`](super::MenuOrigin::Picker)); a
//! click beside the modal, and Escape, close it.
//!
//! The third tab, "Devices" (Capture card spec §3; `ScreenSharePickerModal.tsx:196-212,
//! 430-436,1138-1263`), lists the camera's devices without the system default: "Select" on
//! a card previews that device in the card (`PreviewShareDevice`, frames under
//! `VideoKey::DevicePreview`), the footer's "Stream" shares it. Leaving the tab closes the
//! preview; the store closes it with the picker. A device that is the camera is drawn
//! disabled, "In use as your camera". On a desktop without the in-app picker the store opens
//! the picker for the Devices alone ("Share a capture device…" in the share menus): no tabs,
//! only that content.
//!
//! The thumbnails are the capture backend's, one frame per source in the frame bus under
//! `VideoKey::Source { id }`; the store never sees them. Until the shell hands the picker a
//! bus ([`State::frames`], #237), and for a source without a frame yet, a card shows its
//! placeholder icon.

use flaxative_core::voice::camera::CameraAction;
use flaxative_core::voice::settings::ScreenShareAudioSourceMode;
use flaxative_core::voice::stream::device::{
    self, DeviceAudioSummary, HDCP_HINT, IN_USE_AS_CAMERA,
};
use flaxative_core::voice::stream::{
    GoLive, effective_quality_in, entitlement, resolution_label, stream_settings_model,
};
use flaxative_core::voice::{
    DeviceId, SourceChoice, SourceKind, StreamingMode, VoiceSettingChange,
};
use flaxative_core::{App, UserAction};
use flaxative_video::{FrameBus, VideoKey};
use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::keyboard::{self, key};
use iced::widget::text::Wrapping;
use iced::widget::{
    Column, Row, button, column, container, hover, mouse_area, opaque, responsive, row, scrollable,
    space, stack, svg, text,
};
use iced::{
    Center, Color, Element as IcedElement, Event, Fill, Length, Padding, Pixels, Point, Rectangle,
    Size, Vector, border, mouse,
};

use super::{MenuOrigin, Message as ShareMessage, ShareContext};
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_BOLD, FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::palette;
use crate::widgets::button as buttons;
use crate::widgets::glass::OnGlass as _;
use crate::widgets::video::{Fit, video};

/// `APPS_DESCRIPTOR`.
pub const APPLICATIONS: &str = "Applications";
/// `DISPLAYS_DESCRIPTOR`.
pub const ENTIRE_SCREEN: &str = "Entire screen";
/// `SHARE_SCREEN_DESCRIPTOR`: the hover pill of a card.
pub const SHARE_SCREEN: &str = "Share screen";
/// `OPEN_SYSTEM_PICKER_DESCRIPTOR`.
pub const OPEN_SYSTEM_PICKER: &str = "Open system picker";
/// `STREAM_SETTINGS_DESCRIPTOR`: the gear's label.
pub const STREAM_SETTINGS: &str = "Stream settings";
/// `SCREEN_SHARE_PREVIEWS_ENABLED_DESCRIPTOR`.
pub const PREVIEWS_ENABLED: &str = "Screen share previews are enabled.";
/// `SCREEN_SHARE_PREVIEWS_DISABLED_DESCRIPTOR`.
pub const PREVIEWS_DISABLED: &str = "Screen share previews are disabled.";
/// `DISABLE_SCREEN_SHARE_PREVIEWS_DESCRIPTOR`.
pub const DISABLE_PREVIEWS: &str = "Disable";
/// `APP_WINDOW_DESCRIPTOR`, `DISPLAY_DESCRIPTOR`: a card whose source has no title.
pub const APP_WINDOW: &str = "App window";
pub const DISPLAY: &str = "Display";
/// `DEVICES_DESCRIPTOR`: the third tab.
pub const DEVICES: &str = "Devices";
/// `SELECT_DEVICE_DESCRIPTOR`: the hover pill of a device card.
pub const SELECT: &str = "Select";
/// `STREAM_DESCRIPTOR`: the footer's button that shares the selected device.
pub const STREAM: &str = "Stream";

/// `.root { width: min(73.75rem, …); height: min(47.5rem, …); min-height: min(32.5rem, …) }`.
const MAX_WIDTH: f32 = 1180.0;
const MAX_HEIGHT: f32 = 760.0;
const MIN_HEIGHT: f32 = 520.0;
/// `@media (max-width: 900px)`: `height: min(45rem, …); min-height: min(28.75rem, …)`.
const NARROW: f32 = 900.0;
const NARROW_MAX_HEIGHT: f32 = 720.0;
const NARROW_MIN_HEIGHT: f32 = 460.0;
/// `@media (max-width: 520px)`: the gap, the padding and the grid gap shrink.
const TINY: f32 = 520.0;
/// `.root { border-radius: 1rem }`.
const RADIUS: f32 = 16.0;

/// `.tabs { padding: 0.25rem; gap: 0.25rem; border-radius: 0.875rem }`.
const TABS_PADDING: f32 = 4.0;
const TABS_RADIUS: f32 = 14.0;
/// `.tabs > button { padding: 0.75rem 1rem; border-radius: 0.625rem; font-size: 0.9375rem;
/// font-weight: 600; line-height: 1.25rem }`, `.tabIcon { 1.125rem }`, `.tabLabel { gap:
/// 0.5rem }`.
const TAB_PADDING: Padding = Padding {
    top: 12.0,
    right: 16.0,
    bottom: 12.0,
    left: 16.0,
};
const TAB_RADIUS: f32 = 10.0;
const TAB_TEXT: f32 = 15.0;
const TAB_LINE_HEIGHT: f32 = 20.0;
const TAB_ICON: f32 = 18.0;
const TAB_GAP: f32 = 8.0;

/// `.preview { aspect-ratio: 16 / 9; padding: 0.25rem; border: 0.125rem solid; border-radius:
/// 0.75rem }`, `--picker-source-card-border(-hover)`, `--picker-source-card-bg`.
const PREVIEW_PADDING: f32 = 4.0;
const PREVIEW_BORDER: f32 = 2.0;
const PREVIEW_RADIUS: f32 = 12.0;
const CARD_BORDER: Color = palette::on_dark(0.14);
const CARD_BORDER_HOVER: Color = palette::on_dark(0.26);
const CARD_BG: Color = Color::BLACK;
/// `.previewIcon { 2.625rem; color: var(--picker-source-card-muted) }`.
const PLACEHOLDER_ICON: f32 = 42.0;
const CARD_MUTED: Color = palette::PICKER_CARD_MUTED;
/// `.previewOverlay { background: rgb(0 0 0 / 0.52); border-radius: 0.625rem }`.
const OVERLAY: Color = palette::scrim(0.52);
const OVERLAY_RADIUS: f32 = 10.0;
/// `.previewAction { padding: 0.75rem 1.5rem; border-radius: 0.625rem; background: #fff;
/// color: #111; font-size: 0.9375rem; font-weight: 700; line-height: 1.25rem }`.
const PILL_PADDING: Padding = Padding {
    top: 12.0,
    right: 24.0,
    bottom: 12.0,
    left: 24.0,
};
const PILL_TEXT: Color = palette::PICKER_PILL_TEXT;
/// `.cardBody { gap: 0.5rem; padding: 0.625rem 0.25rem 0 }`, `.cardSourceIcon { 1.25rem }`,
/// `.cardTitle { font-size: 0.9375rem; font-weight: 600; line-height: 1.3 }`.
const BODY_PADDING: Padding = Padding {
    top: 10.0,
    right: 4.0,
    bottom: 0.0,
    left: 4.0,
};
const BODY_ICON: f32 = 20.0;
const BODY_GAP: f32 = 8.0;
const CARD_TITLE: f32 = 15.0;
const CARD_TITLE_LINE_HEIGHT: f32 = 15.0 * 1.3;

/// `.state { gap: 0.75rem; padding: 2rem }`, `.stateIcon { 2.625rem }`, `.stateHeading {
/// max-width: 32rem; font-size: 1.25rem; font-weight: 700; line-height: 1.2 }`,
/// `.stateTitle { font-size: 0.875rem; line-height: 1.45 }`.
const STATE_GAP: f32 = 12.0;
const STATE_PADDING: f32 = 32.0;
const STATE_ICON: f32 = 42.0;
const STATE_MAX_WIDTH: f32 = 512.0;
const STATE_HEADING: f32 = 20.0;
const STATE_TEXT: f32 = 14.0;

/// `.footer { padding: 0.875rem var(--picker-pad) var(--picker-pad) }`, `gap: 0.5rem`.
const FOOTER_TOP: f32 = 14.0;
const FOOTER_GAP: f32 = 8.0;
/// `.streamSummaryTitle { font-size: 0.9375rem; font-weight: 700; line-height: 1.25rem }`,
/// `.streamSummaryDetails { font-size: 0.8125rem; font-weight: 500; line-height: 1.125rem }`,
/// `.streamSummary { gap: 0.1875rem }`, the `•` with `margin: 0 0.5rem`.
const SUMMARY_TITLE: f32 = 15.0;
const SUMMARY_DETAILS: f32 = 13.0;
const SUMMARY_GAP: f32 = 3.0;
const SEPARATOR: &str = " • ";
/// `.previewNotice { gap: 0.5rem; font-size: 0.8125rem }`; the small compact button.
const NOTICE_TEXT: f32 = 13.0;
const SMALL_BUTTON_HEIGHT: f32 = 28.0;
/// The square gear button (`square`), its `GearIcon size={18}`.
const GEAR_ICON: f32 = 18.0;
/// `.streamButton { min-width: 8rem }`.
const STREAM_BUTTON_MIN: f32 = 128.0;
/// `.cardSelected .preview { border-color: var(--brand-primary-light); box-shadow: 0 0 0
/// 0.125rem color-mix(… 42%, transparent) }`: the ring drawn outside the border.
const SELECTED_RING: f32 = 2.0;
const SELECTED_RING_ALPHA: f32 = 0.42;
/// `.card:disabled { opacity: 0.7 }`.
const DISABLED_OPACITY: f32 = 0.7;
/// The subtitle of a disabled device card and the HDCP hint: `.stateTitle`'s size.
const SUBTITLE_TEXT: f32 = 13.0;

/// A tab of the picker.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    /// The windows (`apps`), the tab it opens on.
    #[default]
    Applications,
    /// The screens (`displays`).
    EntireScreen,
    /// The cameras and capture devices (`devices`, Capture card spec §3).
    Devices,
}

impl Tab {
    /// What a share chosen here captures (`getPickerShareContext`).
    #[must_use]
    pub const fn context(self) -> ShareContext {
        match self {
            Self::Applications => ShareContext::App,
            Self::EntireScreen => ShareContext::Display,
            Self::Devices => ShareContext::Device,
        }
    }

    const fn kind(self) -> SourceKind {
        match self {
            Self::Applications => SourceKind::Window,
            Self::EntireScreen => SourceKind::Screen,
            Self::Devices => SourceKind::Device,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Applications => APPLICATIONS,
            Self::EntireScreen => ENTIRE_SCREEN,
            Self::Devices => DEVICES,
        }
    }

    const fn icon(self) -> IconName {
        match self {
            Self::Applications => IconName::AppWindow,
            Self::EntireScreen => IconName::Monitor,
            Self::Devices => IconName::VideoCamera,
        }
    }
}

/// The tab the open picker shows: the Devices alone when the store opened it for them,
/// else the one clicked.
#[must_use]
pub fn shown_tab(app: &App, state: &State) -> Tab {
    if app.voice.streams.device.only_devices {
        Tab::Devices
    } else {
        state.tab
    }
}

/// View state of the picker. The picker is open while the store picks; this is only what
/// the window adds to it.
#[derive(Clone, Debug, Default)]
pub struct State {
    /// The tab shown.
    pub tab: Tab,
    /// Where the capture backend's thumbnails are, once the shell has a frame bus.
    pub frames: Option<FrameBus>,
}

/// What the user did in the picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// A tab was clicked.
    Tab(Tab),
    /// A card was clicked: share its source.
    Select(String),
    /// "Open system picker".
    OpenSystemPicker,
    /// The previews notice's "Disable".
    DisablePreviews,
    /// A click beside the modal, or Escape.
    Close,
    /// "Select" on a device card: preview it.
    SelectDevice(DeviceId),
    /// The footer's "Stream": share the selected device.
    StreamDevice,
}

impl Message {
    /// Whether the picker closes with it.
    #[must_use]
    pub const fn leaves(&self) -> bool {
        matches!(
            self,
            Self::Select(_) | Self::OpenSystemPicker | Self::Close | Self::StreamDevice
        )
    }
}

/// A screen or window card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    /// The capture source's id.
    pub id: String,
    /// Its title, or "App window" / "Display" when it has none.
    pub title: String,
    pub kind: SourceKind,
}

impl Card {
    /// Where its thumbnail is.
    #[must_use]
    pub fn key(&self) -> VideoKey {
        VideoKey::Source {
            id: self.id.clone(),
        }
    }
}

/// A card of the Devices tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceCard {
    pub id: DeviceId,
    /// The device's name.
    pub name: String,
    /// It is the camera's: drawn disabled with "In use as your camera".
    pub in_use_as_camera: bool,
    /// It is the one previewed ("Select"): its picture is drawn, its border lit.
    pub selected: bool,
}

impl DeviceCard {
    /// Where its preview is, once it is selected.
    #[must_use]
    pub const fn key(&self) -> VideoKey {
        VideoKey::DevicePreview
    }
}

/// What the picker shows under its tabs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    /// The backend has not listed its sources yet.
    Loading,
    /// No in-app picker: the system's chooses (`NativeDisplayPickerState`).
    SystemPicker {
        title: &'static str,
        description: &'static str,
    },
    /// The tab has nothing to share (`PickerEmptyState`).
    Empty {
        title: &'static str,
        description: &'static str,
    },
    /// The cards of the tab, in the backend's order.
    Grid(Vec<Card>),
    /// The cards of the Devices tab, in the camera list's order.
    Devices(Vec<DeviceCard>),
}

/// The footer's summary of how the share will run (`streamSummary`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    /// The streaming mode: "Gaming", "Screen share" or "Custom".
    pub title: &'static str,
    /// The mode's word, the resolution, the frame rate, the sound.
    pub details: Vec<String>,
}

impl Summary {
    /// The title and the details as one line, `•` between them.
    #[must_use]
    pub fn text(&self) -> String {
        std::iter::once(self.title.to_owned())
            .chain(self.details.iter().cloned())
            .collect::<Vec<_>>()
            .join(SEPARATOR)
    }
}

/// What the open picker shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerModel {
    /// Opened by "Change stream": a card changes the running share's source.
    pub switch: bool,
    pub tab: Tab,
    pub content: Content,
    pub summary: Summary,
    /// The previews notice's state: off while the privacy switch that stops preview uploads
    /// (`VoiceSettings::disable_stream_previews`) is on (#238).
    pub previews_enabled: bool,
    /// Opened for the Devices alone (no in-app picker): no tabs.
    pub only_devices: bool,
    /// The Devices tab's standing line (the HDCP hint); `None` on the other tabs.
    pub hint: Option<&'static str>,
    /// The footer's "Stream" can be pressed: a device is selected.
    pub can_stream: bool,
    /// The selected device sends no picture: the notice over its preview.
    pub no_picture: bool,
}

/// The picker, while the store picks; `None` otherwise.
#[must_use]
pub fn model(app: &App, state: &State) -> Option<PickerModel> {
    let GoLive::Picking { switch } = app.voice.streams.outgoing else {
        return None;
    };
    let only_devices = app.voice.streams.device.only_devices;
    let tab = shown_tab(app, state);
    let selected = app.voice.streams.device.preview.as_ref();
    let content = match &app.voice.streams.capture_sources {
        _ if tab == Tab::Devices => devices_content(app, only_devices),
        None => Content::Loading,
        Some(listed) if !listed.capabilities.in_app_picker => system_picker_copy(tab),
        Some(listed) => {
            let cards: Vec<Card> = listed
                .sources
                .iter()
                .filter(|source| source.kind == tab.kind())
                .map(|source| Card {
                    id: source.id.clone(),
                    title: if source.title.trim().is_empty() {
                        match tab {
                            Tab::Applications => APP_WINDOW,
                            Tab::EntireScreen | Tab::Devices => DISPLAY,
                        }
                        .to_owned()
                    } else {
                        source.title.clone()
                    },
                    kind: source.kind,
                })
                .collect();
            if cards.is_empty() {
                empty_copy(tab)
            } else {
                Content::Grid(cards)
            }
        }
    };
    let devices = tab == Tab::Devices;
    Some(PickerModel {
        switch,
        tab,
        content,
        summary: summary(app, tab),
        previews_enabled: !app.machine.voice.settings.disable_stream_previews,
        only_devices,
        hint: devices.then_some(HDCP_HINT),
        can_stream: devices && selected.is_some(),
        no_picture: devices && selected.is_some() && device::no_picture(app),
    })
}

/// The Devices tab: the camera's devices without the system default, or the original's
/// empty state (`useDeviceEmptyStateCopy`: its Wayland copy for the Devices-only picker).
fn devices_content(app: &App, only_devices: bool) -> Content {
    let selected = app.voice.streams.device.preview.as_ref();
    let cards: Vec<DeviceCard> = device::devices(app)
        .into_iter()
        .map(|item| DeviceCard {
            selected: selected == Some(&item.id),
            id: item.id,
            name: item.name,
            in_use_as_camera: item.in_use_as_camera,
        })
        .collect();
    if !cards.is_empty() {
        return Content::Devices(cards);
    }
    if only_devices {
        Content::Empty {
            title: "No cameras or virtual devices found",
            // `{productName}` is the original's product name
            // (`flaxative_core::selectors::profile::PRODUCT_NAME`).
            description: "Cameras and virtual capture devices are selected here in Fluxer, not \
                in the Wayland system picker. If nothing appears here, check permissions or \
                connect a device.",
        }
    } else {
        Content::Empty {
            title: "No capture devices found",
            description: "Connect a camera or virtual capture device, then try again.",
        }
    }
}

/// `useNativePickerCopy`, Linux/Wayland.
const fn system_picker_copy(tab: Tab) -> Content {
    match tab {
        Tab::Applications => Content::SystemPicker {
            title: "Choose a window in your system picker",
            description: "Wayland's xdg-desktop-portal owns the picker and shows every window \
                and display together. There is no flag that filters it to windows only. Press \
                \"Open system picker\", then choose a window there to get per-app audio.",
        },
        Tab::EntireScreen | Tab::Devices => Content::SystemPicker {
            title: "Choose a display in your system picker",
            description: "Wayland's xdg-desktop-portal owns the picker and shows every window \
                and display together. There is no flag that filters it to displays only. Press \
                \"Open system picker\", then choose a display there to capture desktop audio.",
        },
    }
}

/// `desktopEmptyStateCopy`.
const fn empty_copy(tab: Tab) -> Content {
    match tab {
        Tab::Applications => Content::Empty {
            title: "No application windows found",
            description: "Open an application window, then try again.",
        },
        Tab::EntireScreen | Tab::Devices => Content::Empty {
            title: "No displays found",
            description: "Connect a display, then try again.",
        },
    }
}

/// The footer's summary for a share chosen on `tab` (`ScreenSharePickerModal.tsx:1332-1416`):
/// the mode, its word ("Smoother video", "Clearer text"), the resolution and frame rate the
/// share runs at, and the sound when it is captured (`formatScreenShareAudioSummary`).
fn summary(app: &App, tab: Tab) -> Summary {
    if tab == Tab::Devices {
        return device_summary(app);
    }
    let model = stream_settings_model(app);
    let (title, word) = match model.mode {
        StreamingMode::Gaming => ("Gaming", Some("Smoother video")),
        StreamingMode::Screenshare => ("Screen share", Some("Clearer text")),
        StreamingMode::Custom => ("Custom", None),
    };
    let mut details: Vec<String> = word.map(str::to_owned).into_iter().collect();
    details.push(resolution_label(model.resolution).to_owned());
    details.push(format!("{} FPS", model.frame_rate));
    details.extend(audio_summary(app, tab));
    Summary { title, details }
}

/// The footer's summary of a device share (`resolveScreenShareTarget` with the `device`
/// context): "Screen share" counts as "Gaming" and "Source" as 1440p; the rate the device
/// delivers once it said so; its sound (row 8).
fn device_summary(app: &App) -> Summary {
    let video = &app.machine.voice.settings.video;
    let (title, word) = match video.streaming_mode {
        StreamingMode::Gaming | StreamingMode::Screenshare => ("Gaming", Some("Smoother video")),
        StreamingMode::Custom => ("Custom", None),
    };
    let (resolution, mut fps) = effective_quality_in(
        video,
        entitlement(app).higher_quality,
        flaxative_core::voice::stream::ShareContext::Device,
    );
    let selected = app.voice.streams.device.preview.as_ref();
    if let (Some(_), Some(mode)) = (selected, app.voice.streams.device.mode)
        && mode.fps > 0
    {
        fps = fps.min(mode.fps);
    }
    let mut details: Vec<String> = word.map(str::to_owned).into_iter().collect();
    details.push(resolution_label(resolution).to_owned());
    details.push(format!("{fps} FPS"));
    let sound = match selected {
        Some(video) => device::audio_summary(app, video),
        // Nothing selected: no pairing to tell yet (`{kind: 'unknown'}`).
        None => match device::audio_summary(app, &DeviceId(String::new())) {
            DeviceAudioSummary::NoAudio => DeviceAudioSummary::DeviceAudioOnly,
            other => other,
        },
    };
    details.push(sound.text());
    Summary { title, details }
}

/// The sound of a share chosen on `tab`, `None` when it captures none: a window shares its
/// application's sound where the backend can capture it, else the system's, as the audio
/// source setting says.
fn audio_summary(app: &App, tab: Tab) -> Option<String> {
    let video = &app.machine.voice.settings.video;
    let captured = match tab {
        Tab::Applications => video.share_app_audio,
        Tab::EntireScreen => video.share_desktop_audio,
        Tab::Devices => video.share_device_audio,
    };
    if !captured {
        return None;
    }
    let window_audio = app
        .voice
        .streams
        .capture_sources
        .as_ref()
        .is_some_and(|listed| listed.capabilities.window_audio);
    if tab == Tab::Applications && window_audio {
        // The window share setting ("Shared window" by default), apart from the screen's.
        return Some(
            flaxative_core::voice::stream::audio_sources::window_audio_summary(video).label(),
        );
    }
    Some(match video.audio_source_mode {
        ScreenShareAudioSourceMode::None => "No audio".to_owned(),
        ScreenShareAudioSourceMode::Specific if !video.audio_include_sources.is_empty() => {
            match video.audio_include_sources.len() {
                1 => "1 app".to_owned(),
                n => format!("{n} apps"),
            }
        }
        _ => "Entire system".to_owned(),
    })
}

/// Applies `message` to the view state and says what the store has to be told. Leaving the
/// picker puts it back on its first tab for the next time.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    let switch = matches!(app.voice.streams.outgoing, GoLive::Picking { switch: true });
    let choose = |source: SourceChoice| {
        if switch {
            UserAction::ChangeScreenShareSource(source)
        } else {
            UserAction::StartScreenShare(source)
        }
    };
    if let Message::StreamDevice = message
        && app.voice.streams.device.preview.is_none()
    {
        // The button is disabled without a selection.
        return Vec::new();
    }
    if message.leaves() {
        state.tab = Tab::default();
    }
    match message {
        Message::Tab(tab) => {
            let was = std::mem::replace(&mut state.tab, tab);
            match (was == Tab::Devices, tab == Tab::Devices) {
                // Leaving the Devices closes the previewed device before anything else.
                (true, false) => vec![UserAction::PreviewShareDevice(None)],
                // The list is asked for again as the tab opens; it opens no device.
                (false, true) => vec![UserAction::Camera(CameraAction::ListDevices)],
                _ => Vec::new(),
            }
        }
        Message::SelectDevice(id) => {
            let usable = device::devices(app)
                .into_iter()
                .any(|item| item.id == id && !item.in_use_as_camera);
            if usable {
                vec![UserAction::PreviewShareDevice(Some(id))]
            } else {
                Vec::new()
            }
        }
        Message::StreamDevice => app
            .voice
            .streams
            .device
            .preview
            .clone()
            .map(|id| choose(SourceChoice::Device(id)))
            .into_iter()
            .collect(),
        Message::Select(id) => vec![choose(SourceChoice::Source(id))],
        Message::OpenSystemPicker => vec![choose(SourceChoice::SystemPicker)],
        // The privacy switch, as Advanced → Media's "Hide my stream preview thumbnail" (#238).
        Message::DisablePreviews => vec![UserAction::SetVoiceSetting(
            VoiceSettingChange::DisableStreamPreviews(true),
        )],
        Message::Close => vec![UserAction::CloseScreenSharePicker],
    }
}

/// The modal's size and spacing in a window of `window` (`.root[class]` and its media
/// queries).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub width: f32,
    pub height: f32,
    /// `--picker-pad`.
    pub pad: f32,
    /// `--picker-gap`: between the cards.
    pub gap: f32,
}

/// The modal's [`Metrics`] in a window of `window`.
#[must_use]
pub fn metrics(window: Size) -> Metrics {
    let tiny = window.width <= TINY;
    let (viewport_gap, pad, gap) = if tiny {
        (16.0, 12.0, 8.0)
    } else {
        (
            (window.width * 0.04).clamp(32.0, 64.0),
            (window.width * 0.016).clamp(10.0, 20.0),
            (window.width * 0.014).clamp(8.0, 18.0),
        )
    };
    let (max_height, min_height) = if window.width <= NARROW {
        (NARROW_MAX_HEIGHT, NARROW_MIN_HEIGHT)
    } else {
        (MAX_HEIGHT, MIN_HEIGHT)
    };
    let height = max_height
        .min(window.height - viewport_gap)
        .max(min_height.min(window.height - 16.0));
    Metrics {
        width: MAX_WIDTH.min(window.width - viewport_gap).max(0.0),
        height: height.max(0.0),
        pad,
        gap,
    }
}

/// `base` with the picker of `model` over it: a backdrop that closes it, the modal in the
/// middle. Escape closes it too, unless the gear's menu is open over it (Escape closes that
/// first).
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: PickerModel,
    state: &'a super::State,
    wrap: impl Fn(ShareMessage) -> M + Clone + 'a,
) -> Element<'a, M> {
    let close = wrap(ShareMessage::Picker(Message::Close));
    let escape = state.menu.is_none().then(|| close.clone());
    let frames = state.picker.frames.as_ref();
    let modal = responsive(move |window| {
        let metrics = metrics(window);
        let modal = view(&model, frames, metrics).map(wrap.clone());
        // The modal takes the clicks on it; only the backdrop around it closes.
        container(opaque(modal)).center(Fill).into()
    });
    // Nothing under the backdrop is hovered or clicked.
    let layer = stack![
        opaque(
            mouse_area(
                container(space().width(Fill).height(Fill))
                    .style(crate::widgets::modal::backdrop_style)
            )
            .on_press(close)
        ),
        modal,
    ];
    stack![base, on_escape(layer.into(), escape)].into()
}

/// The modal itself, `metrics.width` × `metrics.height`.
fn view<'a>(
    model: &PickerModel,
    frames: Option<&'a FrameBus>,
    metrics: Metrics,
) -> Element<'a, ShareMessage> {
    let inner_width = metrics.width - 2.0 * metrics.pad;
    let body: Element<'a, ShareMessage> = match &model.content {
        Content::Loading => space().width(Fill).height(Fill).into(),
        Content::SystemPicker { title, description } => state_view(
            model.tab.icon(),
            title,
            description,
            Some(
                buttons::primary(OPEN_SYSTEM_PICKER)
                    .width(Length::Shrink)
                    .on_press(ShareMessage::Picker(Message::OpenSystemPicker)),
            ),
        ),
        Content::Empty { title, description } => {
            state_view(model.tab.icon(), title, description, None)
        }
        Content::Grid(cards) => grid(cards, frames, inner_width, metrics),
        Content::Devices(cards) => {
            device_grid(cards, model.no_picture, frames, inner_width, metrics)
        }
    };
    // The Devices tab's standing hint, over its cards (or its empty state).
    let body: Element<'a, ShareMessage> = match model.hint {
        Some(hint) => column![
            container(
                text(hint)
                    .size(SUBTITLE_TEXT)
                    .line_height(1.45)
                    .style(palette::text::secondary),
            )
            .padding(Padding {
                top: metrics.pad,
                right: metrics.pad,
                bottom: 0.0,
                left: metrics.pad,
            }),
            container(body).width(Fill).height(Fill),
        ]
        .into(),
        None => body,
    };
    // The Devices-only picker has no tabs.
    let tabs = (!model.only_devices).then(|| {
        container(tabs(model.tab)).padding(Padding {
            top: metrics.pad,
            right: metrics.pad,
            bottom: 0.0,
            left: metrics.pad,
        })
    });
    let modal = Column::new()
        .push(tabs)
        .push(container(body).width(Fill).height(Fill))
        .push(footer(model, metrics.pad));
    container(modal)
        .width(metrics.width)
        .height(metrics.height)
        .clip(true)
        .style(crate::theme::skin::surface(
            flaxative_core::theme_css::Part::Modal,
            |theme: &Theme| container::Style {
                background: Some(theme.colors().background_secondary.into()),
                border: border::rounded(RADIUS),
                ..container::Style::default()
            },
        ))
        .on_glass(flaxative_core::theme_css::Part::Modal, RADIUS)
}

/// The segmented tabs (`.tabs`).
fn tabs<'a>(selected: Tab) -> Element<'a, ShareMessage> {
    let tab = |tab: Tab| {
        let on = tab == selected;
        let label = row![
            svg(icons::svg(tab.icon()))
                .width(TAB_ICON)
                .height(TAB_ICON)
                .style(move |theme: &Theme, status| svg::Style {
                    color: Some(tab_text(theme, on, status == svg::Status::Hovered)),
                }),
            text(tab.label())
                .size(TAB_TEXT)
                .line_height(Pixels(TAB_LINE_HEIGHT))
                .font(FONT_SANS_SEMIBOLD)
                .wrapping(Wrapping::None),
        ]
        .spacing(TAB_GAP)
        .align_y(Center);
        button(container(label).center_x(Fill))
            .width(Fill)
            .padding(TAB_PADDING)
            .on_press(ShareMessage::Picker(Message::Tab(tab)))
            .style(move |theme: &Theme, status| {
                let colors = theme.colors();
                let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
                button::Style {
                    background: on.then(|| colors.background_secondary.into()),
                    text_color: tab_text(theme, on, hovered),
                    border: border::rounded(TAB_RADIUS),
                    ..button::Style::default()
                }
            })
    };
    container(
        row![
            tab(Tab::Applications),
            tab(Tab::EntireScreen),
            tab(Tab::Devices)
        ]
        .spacing(TABS_PADDING)
        .width(Fill),
    )
    .padding(TABS_PADDING)
    .width(Fill)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_tertiary.into()),
        border: border::rounded(TABS_RADIUS),
        ..container::Style::default()
    })
    .into()
}

/// A tab's text: `--text-primary` when selected or hovered, `--text-secondary` otherwise.
fn tab_text(theme: &Theme, selected: bool, hovered: bool) -> Color {
    let colors = theme.colors();
    if selected || hovered {
        colors.text_primary
    } else {
        colors.text_secondary
    }
}

/// The 2-column grid of cards (`.grid`), scrolling when it is taller than the modal.
fn grid<'a>(
    cards: &[Card],
    frames: Option<&'a FrameBus>,
    inner_width: f32,
    metrics: Metrics,
) -> Element<'a, ShareMessage> {
    let column_width = ((inner_width - metrics.gap) / 2.0).max(0.0);
    let preview_height = column_width * 9.0 / 16.0;
    let mut rows = Column::new().spacing(metrics.gap).padding(metrics.pad);
    for pair in cards.chunks(2) {
        let mut line = Row::new().spacing(metrics.gap);
        for card in pair {
            line =
                line.push(container(card_view(card, frames, preview_height)).width(column_width));
        }
        rows = rows.push(line);
    }
    scrollable(rows).width(Fill).height(Fill).into()
}

/// A card (`PickerCardButton`): the 16:9 preview with its hover pill, the icon and the
/// title under it. The whole card is the button.
fn card_view<'a>(
    card: &Card,
    frames: Option<&'a FrameBus>,
    preview_height: f32,
) -> Element<'a, ShareMessage> {
    let icon = match card.kind {
        SourceKind::Window => IconName::AppWindow,
        SourceKind::Screen | SourceKind::SystemPicker => IconName::Monitor,
        SourceKind::Device => IconName::Camera,
    };
    let key = card.key();
    let picture: Element<'a, ShareMessage> = match frames {
        Some(bus) if bus.generation(&key).is_some() => video(bus, key, Fit::Contain).into(),
        _ => container(
            svg(icons::svg(icon))
                .width(PLACEHOLDER_ICON)
                .height(PLACEHOLDER_ICON)
                .style(|_: &Theme, _| svg::Style {
                    color: Some(CARD_MUTED),
                }),
        )
        .center(Fill)
        .into(),
    };
    let base = container(picture)
        .padding(PREVIEW_PADDING)
        .width(Fill)
        .height(preview_height)
        .style(|_: &Theme| container::Style {
            background: Some(CARD_BG.into()),
            border: border::rounded(PREVIEW_RADIUS)
                .width(PREVIEW_BORDER)
                .color(CARD_BORDER),
            ..container::Style::default()
        });
    let pill = container(
        text(SHARE_SCREEN)
            .size(TAB_TEXT)
            .line_height(Pixels(TAB_LINE_HEIGHT))
            .font(FONT_SANS_BOLD)
            .wrapping(Wrapping::None)
            .color(PILL_TEXT),
    )
    .padding(PILL_PADDING)
    .style(|_: &Theme| container::Style {
        background: Some(Color::WHITE.into()),
        border: border::rounded(OVERLAY_RADIUS),
        ..container::Style::default()
    });
    let overlay = container(
        container(pill)
            .center(Fill)
            .style(|_: &Theme| container::Style {
                background: Some(OVERLAY.into()),
                border: border::rounded(OVERLAY_RADIUS),
                ..container::Style::default()
            }),
    )
    .padding(PREVIEW_BORDER)
    .width(Fill)
    .height(preview_height)
    .style(|_: &Theme| container::Style {
        border: border::rounded(PREVIEW_RADIUS)
            .width(PREVIEW_BORDER)
            .color(CARD_BORDER_HOVER),
        ..container::Style::default()
    });
    let body = row![
        svg(icons::svg(icon))
            .width(BODY_ICON)
            .height(BODY_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_secondary),
            }),
        container(
            text(card.title.clone())
                .size(CARD_TITLE)
                .line_height(Pixels(CARD_TITLE_LINE_HEIGHT))
                .font(FONT_SANS_SEMIBOLD)
                .wrapping(Wrapping::None),
        )
        .width(Fill)
        .clip(true),
    ]
    .spacing(BODY_GAP)
    .align_y(Center);
    button(column![
        hover(base, overlay),
        container(body).padding(BODY_PADDING)
    ])
    .width(Fill)
    .padding(0)
    .on_press(ShareMessage::Picker(Message::Select(card.id.clone())))
    .style(|theme: &Theme, _| button::Style {
        background: None,
        text_color: theme.colors().text_primary,
        ..button::Style::default()
    })
    .into()
}

/// The 2-column grid of device cards.
fn device_grid<'a>(
    cards: &[DeviceCard],
    no_picture: bool,
    frames: Option<&'a FrameBus>,
    inner_width: f32,
    metrics: Metrics,
) -> Element<'a, ShareMessage> {
    let column_width = ((inner_width - metrics.gap) / 2.0).max(0.0);
    let preview_height = column_width * 9.0 / 16.0;
    let mut rows = Column::new().spacing(metrics.gap).padding(metrics.pad);
    for pair in cards.chunks(2) {
        let mut line = Row::new().spacing(metrics.gap);
        for card in pair {
            line = line.push(
                container(device_card_view(card, no_picture, frames, preview_height))
                    .width(column_width),
            );
        }
        rows = rows.push(line);
    }
    scrollable(rows).width(Fill).height(Fill).into()
}

/// A device card (`PickerCardButton` with `isDeviceCard`): the selected one draws its
/// preview (`object-fit: cover`) inside a lit border, the others their placeholder icon
/// (no device is opened to draw the list); the hover pill says "Select". A device that is
/// the camera is not a button: faded, "In use as your camera" under its name.
fn device_card_view<'a>(
    card: &DeviceCard,
    no_picture: bool,
    frames: Option<&'a FrameBus>,
    preview_height: f32,
) -> Element<'a, ShareMessage> {
    let disabled = card.in_use_as_camera;
    let fade = move |color: Color| {
        if disabled {
            color.scale_alpha(DISABLED_OPACITY)
        } else {
            color
        }
    };
    let key = card.key();
    let picture: Element<'a, ShareMessage> = match frames {
        Some(bus) if card.selected && bus.generation(&key).is_some() => {
            video(bus, key, Fit::Cover).into()
        }
        _ => container(
            svg(icons::svg(IconName::VideoCamera))
                .width(PLACEHOLDER_ICON)
                .height(PLACEHOLDER_ICON)
                .style(move |_: &Theme, _| svg::Style {
                    color: Some(fade(CARD_MUTED)),
                }),
        )
        .center(Fill)
        .into(),
    };
    // The "no picture" notice over the selected device's preview.
    let picture: Element<'a, ShareMessage> = if card.selected && no_picture {
        stack![
            picture,
            container(
                text(device::NO_PICTURE)
                    .size(SUBTITLE_TEXT)
                    .line_height(1.3)
                    .font(FONT_SANS_SEMIBOLD)
                    .align_x(Center)
                    .color(Color::WHITE),
            )
            .padding(16)
            .center(Fill)
            .style(|_: &Theme| container::Style {
                background: Some(OVERLAY.into()),
                border: border::rounded(OVERLAY_RADIUS),
                ..container::Style::default()
            }),
        ]
        .into()
    } else {
        picture
    };
    let selected = card.selected;
    // `.previewDevice { padding: 0 }`.
    let base = container(container(picture).clip(true))
        .padding(PREVIEW_BORDER)
        .width(Fill)
        .height(preview_height)
        .style(move |theme: &Theme| {
            let lit = theme.colors().brand_primary_light;
            container::Style {
                background: Some(CARD_BG.into()),
                border: border::rounded(PREVIEW_RADIUS)
                    .width(PREVIEW_BORDER)
                    .color(if selected { lit } else { fade(CARD_BORDER) }),
                shadow: if selected {
                    iced::Shadow {
                        color: lit.scale_alpha(SELECTED_RING_ALPHA),
                        offset: Vector::ZERO,
                        blur_radius: SELECTED_RING,
                    }
                } else {
                    iced::Shadow::default()
                },
                ..container::Style::default()
            }
        });
    let title = text(card.name.clone())
        .size(CARD_TITLE)
        .line_height(Pixels(CARD_TITLE_LINE_HEIGHT))
        .font(FONT_SANS_SEMIBOLD)
        .wrapping(Wrapping::None)
        .style(move |theme: &Theme| text::Style {
            color: Some(fade(theme.colors().text_primary)),
        });
    let names = column![title].push(disabled.then(|| {
        text(IN_USE_AS_CAMERA)
            .size(SUBTITLE_TEXT)
            .wrapping(Wrapping::None)
            .style(move |theme: &Theme| text::Style {
                color: Some(fade(theme.colors().text_secondary)),
            })
    }));
    let body = row![
        svg(icons::svg(IconName::VideoCamera))
            .width(BODY_ICON)
            .height(BODY_ICON)
            .style(move |theme: &Theme, _| svg::Style {
                color: Some(fade(theme.colors().text_secondary)),
            }),
        container(names).width(Fill).clip(true),
    ]
    .spacing(BODY_GAP)
    .align_y(Center);
    let body = container(body).padding(BODY_PADDING);
    if disabled {
        return column![base, body].width(Fill).into();
    }
    let pill = container(
        text(SELECT)
            .size(TAB_TEXT)
            .line_height(Pixels(TAB_LINE_HEIGHT))
            .font(FONT_SANS_BOLD)
            .wrapping(Wrapping::None)
            .color(PILL_TEXT),
    )
    .padding(PILL_PADDING)
    .style(|_: &Theme| container::Style {
        background: Some(Color::WHITE.into()),
        border: border::rounded(OVERLAY_RADIUS),
        ..container::Style::default()
    });
    let overlay = container(
        container(pill)
            .center(Fill)
            .style(|_: &Theme| container::Style {
                background: Some(OVERLAY.into()),
                border: border::rounded(OVERLAY_RADIUS),
                ..container::Style::default()
            }),
    )
    .padding(PREVIEW_BORDER)
    .width(Fill)
    .height(preview_height)
    .style(|_: &Theme| container::Style {
        border: border::rounded(PREVIEW_RADIUS)
            .width(PREVIEW_BORDER)
            .color(CARD_BORDER_HOVER),
        ..container::Style::default()
    });
    button(column![hover(base, overlay), body])
        .width(Fill)
        .padding(0)
        .on_press(ShareMessage::Picker(Message::SelectDevice(card.id.clone())))
        .style(|theme: &Theme, _| button::Style {
            background: None,
            text_color: theme.colors().text_primary,
            ..button::Style::default()
        })
        .into()
}

/// The centred state of a tab with nothing to pick from (`.state`): the icon, the heading,
/// the explanation and, for the system picker, its button.
fn state_view<'a>(
    icon: IconName,
    title: &'static str,
    description: &'static str,
    action: Option<iced::widget::Button<'a, ShareMessage, Theme>>,
) -> Element<'a, ShareMessage> {
    let content = column![
        svg(icons::svg(icon))
            .width(STATE_ICON)
            .height(STATE_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_secondary),
            }),
        text(title)
            .size(STATE_HEADING)
            .line_height(1.2)
            .font(FONT_SANS_BOLD)
            .align_x(Center)
            .width(Length::Shrink),
        text(description)
            .size(STATE_TEXT)
            .line_height(1.45)
            .align_x(Center)
            .style(palette::text::secondary),
    ]
    .push(action)
    .spacing(STATE_GAP)
    .align_x(Center)
    .max_width(STATE_MAX_WIDTH);
    container(content)
        .center(Fill)
        .padding(STATE_PADDING)
        .into()
}

/// The footer: the summary, the previews notice and the gear.
fn footer<'a>(model: &PickerModel, pad: f32) -> Element<'a, ShareMessage> {
    let summary = column![
        text(model.summary.title)
            .size(SUMMARY_TITLE)
            .line_height(Pixels(20.0))
            .font(FONT_SANS_BOLD)
            .wrapping(Wrapping::None),
        container(
            text(model.summary.details.join(SEPARATOR))
                .size(SUMMARY_DETAILS)
                .line_height(Pixels(18.0))
                .font(FONT_SANS_MEDIUM)
                .wrapping(Wrapping::None)
                .style(palette::text::secondary),
        )
        .width(Fill)
        .clip(true),
    ]
    .spacing(SUMMARY_GAP)
    .width(Fill);
    let notice = row![
        text(if model.previews_enabled {
            PREVIEWS_ENABLED
        } else {
            PREVIEWS_DISABLED
        })
        .size(NOTICE_TEXT)
        .wrapping(Wrapping::None)
        .style(palette::text::secondary),
    ]
    .push(model.previews_enabled.then(|| {
        buttons::secondary(DISABLE_PREVIEWS)
            .width(Length::Shrink)
            .height(SMALL_BUTTON_HEIGHT)
            .padding(Padding {
                top: 5.0,
                right: 10.0,
                bottom: 5.0,
                left: 10.0,
            })
            .on_press(ShareMessage::Picker(Message::DisablePreviews))
    }))
    .spacing(FOOTER_GAP)
    .align_y(Center);
    // `.streamButton`: on the Devices tab, enabled once a device is selected.
    let stream = (model.tab == Tab::Devices).then(|| {
        buttons::primary(STREAM)
            .width(STREAM_BUTTON_MIN)
            .on_press_maybe(
                model
                    .can_stream
                    .then_some(ShareMessage::Picker(Message::StreamDevice)),
            )
    });
    let gear = on_press_at(
        button(
            svg(icons::svg(IconName::Gear))
                .width(GEAR_ICON)
                .height(GEAR_ICON)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().button_secondary_text),
                }),
        )
        .width(buttons::HEIGHT)
        .height(buttons::HEIGHT)
        .padding((buttons::HEIGHT - GEAR_ICON) / 2.0)
        .on_press(ShareMessage::CloseMenu)
        .style(palette::button::secondary),
        |anchor| ShareMessage::OpenMenu {
            origin: MenuOrigin::Picker,
            anchor,
        },
    );
    container(
        row![summary, notice]
            .push(stream)
            .push(gear)
            .spacing(FOOTER_GAP)
            .align_y(Center),
    )
    .padding(Padding {
        top: FOOTER_TOP,
        right: pad,
        bottom: pad,
        left: pad,
    })
    .width(Fill)
    .into()
}

/// `content` that, when it is clicked (left button), publishes what `on_press` makes of the
/// cursor's position in window coordinates, in place of what `content` publishes. The gear
/// opens its menu where it was clicked.
fn on_press_at<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    on_press: impl Fn(Point) -> M + 'a,
) -> Element<'a, M> {
    IcedElement::new(Intercept {
        content: content.into(),
        on_event: Box::new(move |event, cursor| match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => cursor.map(&on_press),
            _ => None,
        }),
        over_only: true,
        first: false,
    })
}

/// `content` that publishes `on_escape` when Escape is pressed and nothing took the key.
pub(crate) fn on_escape<'a, M: Clone + 'a>(
    content: Element<'a, M>,
    on_escape: Option<M>,
) -> Element<'a, M> {
    let Some(message) = on_escape else {
        return content;
    };
    IcedElement::new(Intercept {
        content,
        on_event: Box::new(move |event, _| match event {
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(key::Named::Escape),
                ..
            }) => Some(message.clone()),
            _ => None,
        }),
        over_only: false,
        first: false,
    })
}

/// `content` in the widget [`on_escape`] puts it in, publishing nothing: the shape of a layer
/// whose open state takes Escape while it is closed (#552).
pub(crate) fn inert<'a, M: Clone + 'a>(content: Element<'a, M>) -> Element<'a, M> {
    IcedElement::new(Intercept {
        content,
        on_event: Box::new(|_, _| None),
        over_only: false,
        first: false,
    })
}

/// `content` that publishes `on_escape` when Escape is pressed, before any of its widgets
/// sees the key: a focused text input in it does not take the first Escape to unfocus
/// itself (the identity check closes on the first press, as `Modal.tsx`'s `onEscape`).
pub(crate) fn on_escape_first<'a, M: Clone + 'a>(
    content: Element<'a, M>,
    on_escape: M,
) -> Element<'a, M> {
    IcedElement::new(Intercept {
        content,
        on_event: Box::new(move |event, _| match event {
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(key::Named::Escape),
                ..
            }) => Some(on_escape.clone()),
            _ => None,
        }),
        over_only: false,
        first: true,
    })
}

/// Hands `content` the events; then, unless it took the event, publishes what `on_event`
/// makes of it (with the cursor's position, when the cursor is over `content`) and takes
/// the event. With `over_only`, only events with the cursor over `content` are looked at,
/// and they are looked at before `content` sees them. With `first`, every event is looked
/// at before `content` sees it.
struct Intercept<'a, M> {
    content: Element<'a, M>,
    on_event: OnEvent<'a, M>,
    over_only: bool,
    first: bool,
}

/// What [`Intercept`] makes of an event and the cursor's position over its content.
type OnEvent<'a, M> = Box<dyn Fn(&Event, Option<Point>) -> Option<M> + 'a>;

impl<M> Widget<M, Theme, iced::Renderer> for Intercept<'_, M> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        let over = cursor.position_over(layout.bounds());
        if (self.first || (self.over_only && over.is_some()))
            && let Some(message) = (self.on_event)(event, over)
        {
            shell.publish(message);
            shell.capture_event();
            return;
        }
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        if self.over_only || shell.is_event_captured() {
            return;
        }
        if let Some(message) = (self.on_event)(event, over) {
            shell.publish(message);
            shell.capture_event();
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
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
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metrics_follow_the_css() {
        // A large window: the maximum size, the padding and gap at their clamps' tops.
        let large = metrics(Size::new(1920.0, 1080.0));
        assert_eq!(
            large,
            Metrics {
                width: 1180.0,
                height: 760.0,
                pad: 20.0,
                gap: 18.0
            }
        );
        // 1280 × 720: 4vw = 51.2 px of gap.
        let medium = metrics(Size::new(1280.0, 720.0));
        assert!((medium.width - 1180.0).abs() < f32::EPSILON);
        assert!((medium.height - (720.0 - 51.2)).abs() < 0.01);
        // The narrow layout keeps its minimum height (460) over the 36 px gap (444).
        let narrow = metrics(Size::new(900.0, 480.0));
        assert!((narrow.height - 460.0).abs() < f32::EPSILON);
        // A tiny window: 1 rem of gap.
        let tiny = metrics(Size::new(480.0, 480.0));
        assert!((tiny.width - 464.0).abs() < f32::EPSILON);
        assert!((tiny.pad - 12.0).abs() < f32::EPSILON);
    }

    #[test]
    fn summary_joins_with_bullets() {
        let summary = Summary {
            title: "Custom",
            details: vec!["1080p".to_owned(), "60 FPS".to_owned()],
        };
        assert_eq!(summary.text(), "Custom • 1080p • 60 FPS");
    }
}

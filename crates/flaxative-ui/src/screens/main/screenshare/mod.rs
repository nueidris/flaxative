//! Screen-share controls (Screen share spec §10): the state of the share buttons of the
//! call's control bar and of the connection panel, and the menu they open
//! (`fork:fluxer_app/src/features/voice/components/{VoiceControlBar.tsx:343-416,860-916,ActiveScreenShareMenu.tsx}`,
//! `voice_connection_status/{LocalParticipantControls.tsx:134-268,LocalParticipantControlsStateMachine.ts}`).
//!
//! The control bar's button opens the picker, or ends the running share; its caret and a
//! right-click open the menu: the stream settings ([`settings_menu`]) while not sharing,
//! the active-share menu ([`active_menu`]) while sharing, each followed by "Screen share
//! settings". The panel's media button opens the picker, or, while sharing, the
//! active-share menu alone. Without STREAM both are disabled and say why. The picker
//! ([`picker`]) is a modal over the main screen while the store is picking; its gear opens
//! the stream settings for the tab it shows.
//!
//! [`share_button`] and [`menu`] are the testable half, computed from the store and the
//! view-local [`State`]; [`update`] says what the store is told; [`view`] draws the open
//! menu with [`context_menu`](crate::widgets::context_menu). What is picked in the menu
//! is a [`UserAction`] of Screen share Tasks 10 and 11: the store applies settings to a
//! running share itself.
//!
//! On a desktop without the in-app picker (Wayland: the portal picks), both share menus have
//! "Share a capture device…" (Capture card spec §3): first in the stream settings while not
//! sharing, after "Change stream" while sharing. It opens the picker with the Devices alone.
//!
//! While quick share offers it (Game activity spec §10, `rules::quick_share`), the control
//! bar's menu starts with "Stream <game>" ([`quick_share_button`], [`Entry::QuickShare`]),
//! and the connection panel has the same as a button under its media section; both emit
//! `UserAction::QuickShareGame`. Without an in-app picker they say that the system's dialog
//! opens ([`STREAM_SYSTEM_DIALOG`]).

pub mod active_menu;
pub mod picker;
pub mod settings_menu;

use flaxative_core::games::rules;
use flaxative_core::voice::stream::audio_sources;
use flaxative_core::voice::stream::{
    CannotStream, GoLive, QualityPick, can_stream, is_application_share,
};
use flaxative_core::voice::{
    AudioSourceMatch, DeviceShareAudioMode, LinuxAudioCaptureChange, SourceChoice, StreamingMode,
    VoiceSettingChange,
};
use flaxative_core::{App, SettingsTab, UserAction};
use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::widget::text::Wrapping;
use iced::widget::{button, column, container, row, space, svg, text};
use iced::{
    Center, Element as IcedElement, Event, Fill, Length, Padding, Pixels, Point, Rectangle, Size,
    Vector, border, mouse,
};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS, FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::widgets::context_menu::{self, Item, Menu};
use crate::widgets::inline_flow::measure_text;

/// `VOICE_SHARE_SCREEN_DESCRIPTOR`.
pub const SHARE_YOUR_SCREEN: &str = "Share your screen";
/// `END_SCREEN_SHARE_DESCRIPTOR`.
pub const END_SCREEN_SHARE: &str = "End screen share";
/// `NO_SCREEN_SHARE_PERMISSION_DESCRIPTOR`.
pub const NO_SCREEN_SHARE_PERMISSION: &str = "You can't share your screen in this channel";
/// `CONFIGURE_OR_END_SCREEN_SHARE_DESCRIPTOR`: the panel's button while sharing.
pub const CONFIGURE_OR_END_SCREEN_SHARE: &str = "Configure or end screen share";
/// `WAITING_FOR_CONNECTION_DESCRIPTOR`: the panel's button before the room is up.
pub const WAITING_FOR_CONNECTION: &str = "Waiting for connection...";
/// `VOICE_SCREEN_SHARE_SETTINGS_DESCRIPTOR`: the caret's tooltip and the menu's last row.
pub const SCREEN_SHARE_SETTINGS: &str = "Screen share settings";
/// `STOP_STREAMING_DESCRIPTOR`.
pub const STOP_STREAMING: &str = "Stop streaming";
/// `CHANGE_STREAM_DESCRIPTOR`.
pub const CHANGE_STREAM: &str = "Change stream";
/// `STREAM_QUALITY_DESCRIPTOR`: the compact live variant's submenu.
pub const STREAM_QUALITY: &str = "Stream quality";
/// **New string** (Capture card spec §3): the share menus' row that opens the Devices-only
/// picker where the in-app picker is not offered.
pub const SHARE_CAPTURE_DEVICE: &str = "Share a capture device…";
/// What a premium option says when it is picked without the entitlement. The original
/// opens its Plutonium page there (`PremiumModalCommands.open`), which this client does not
/// have; the notice stands in for it.
pub const PREMIUM_REQUIRED: &str = "Requires Plutonium";
/// **New string** (Game activity spec §10): what "Stream <game>" and the "Stream the game
/// I'm playing" shortcut say where the backend has no in-app picker (the portal's dialog
/// opens, and cannot be skipped).
pub const STREAM_SYSTEM_DIALOG: &str = "Opens your system's screen sharing dialog";

/// **New string** (Game activity spec §10): "Stream <game>".
#[must_use]
pub fn stream_game_label(name: &str) -> String {
    format!("Stream {name}")
}

/// "Stream <game>" (Game activity spec §10): the connection panel's button and the first
/// row of the control bar's menu, while quick share offers it.
#[derive(Clone, PartialEq, Eq)]
pub struct QuickShareButton {
    /// "Stream <game>", the name whole (the view ellipsises it).
    pub label: String,
    /// [`STREAM_SYSTEM_DIALOG`] where the backend has no in-app picker.
    pub tooltip: Option<&'static str>,
}

impl std::fmt::Debug for QuickShareButton {
    /// Names no game (Game activity spec §9.4).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuickShareButton")
            .field("tooltip", &self.tooltip)
            .finish_non_exhaustive()
    }
}

/// "Stream <game>" while [`rules::quick_share`] offers it: in voice where the user may
/// stream, a game running, "Stream button" on, and no share of his open, starting or live.
#[must_use]
pub fn quick_share_button(app: &App) -> Option<QuickShareButton> {
    let offer = rules::quick_share(app)?;
    Some(QuickShareButton {
        label: stream_game_label(&offer.name),
        tooltip: system_dialog(app).then_some(STREAM_SYSTEM_DIALOG),
    })
}

/// Whether a share opens the system's dialog: the backend said it has no in-app picker
/// (as it does at start on Wayland).
#[must_use]
pub fn system_dialog(app: &App) -> bool {
    offers_device_row(app)
}

/// `.contextMenu`'s row text: `.item { font-size: 0.8125rem; line-height: 1.125rem }`.
const ITEM_SIZE: f32 = 13.0;
const ITEM_LINE_HEIGHT: f32 = 18.0;
/// `.item { padding: 0.3125rem 0.5rem; border-radius: 0.375rem; gap: 0.5rem }`.
const ITEM_PADDING: Padding = Padding {
    top: 5.0,
    right: 8.0,
    bottom: 5.0,
    left: 8.0,
};
const ITEM_RADIUS: f32 = 6.0;
const ITEM_GAP: f32 = 8.0;
/// `.modeTitle { font-size: 0.875rem; line-height: 1.125rem }`,
/// `.modeDescription { font-size: 0.6875rem; line-height: 0.875rem }`,
/// `.modeLabelColumn { gap: 0.125rem }`.
const MODE_TITLE_SIZE: f32 = 14.0;
const MODE_TITLE_LINE_HEIGHT: f32 = 18.0;
const MODE_DESCRIPTION_SIZE: f32 = 11.0;
const MODE_DESCRIPTION_LINE_HEIGHT: f32 = 14.0;
const MODE_GAP: f32 = 2.0;
const MODE_HEIGHT: f32 =
    ITEM_PADDING.top + MODE_TITLE_LINE_HEIGHT + MODE_GAP + MODE_DESCRIPTION_LINE_HEIGHT + 5.0;
/// `.groupLabel { padding: 0.25rem 0.5rem 0.125rem; margin-top: 0.125rem; font-size:
/// 0.6875rem; line-height: 1rem; font-weight: 600 }` (uppercase).
const GROUP_LABEL_SIZE: f32 = 11.0;
const GROUP_LABEL_HEIGHT: f32 = 2.0 + 4.0 + 16.0 + 2.0;
/// `.compactLiveGroupLabel { padding: 0.375rem 0.5rem 0.25rem; font-size: 0.875rem;
/// font-weight: 600; line-height: 1.125rem }`.
const COMPACT_LABEL_SIZE: f32 = 14.0;
const COMPACT_LABEL_HEIGHT: f32 = 6.0 + 18.0 + 4.0;
/// `.radioButton { 1rem; border: 0.0625rem }`, `.radioIndicator { 0.375rem }`, in the
/// 1.125rem `.checkboxIndicator`.
const RADIO_SIZE: f32 = 16.0;
const RADIO_DOT: f32 = 6.0;
const INDICATOR_SIZE: f32 = 18.0;
/// The premium badge: the 12 px atom (`remFromPx(12)`).
const BADGE_SIZE: f32 = 12.0;
/// `.checkboxIndicator`: the context menu's checkbox square.
const CHECKBOX_SIZE: f32 = 16.0;
const CHECKBOX_RADIUS: f32 = 4.0;
/// The notice row: two lines of the row text.
const NOTICE_HEIGHT: f32 = 5.0 + 2.0 * ITEM_LINE_HEIGHT + 5.0;

/// A screen-share button: the control bar's or the panel's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShareButton {
    /// A share runs: `--vc-success` on the bar, `--status-online` on the panel.
    pub sharing: bool,
    /// Not disabled.
    pub enabled: bool,
    pub tooltip: &'static str,
}

/// Whether this client's share runs, as the buttons see it (`isScreenShareEnabled`): it is
/// live, also while the switch picker is open.
#[must_use]
pub fn sharing(app: &App) -> bool {
    matches!(
        app.voice.streams.outgoing,
        GoLive::Live { .. } | GoLive::Picking { switch: true }
    )
}

/// Where a share button is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuOrigin {
    /// The call's control bar: its button, its caret.
    ControlBar,
    /// The connection panel's media button.
    Panel,
    /// The source picker's gear: the stream settings for the shown tab.
    Picker,
}

/// The share button of `origin` (`VoiceControlBarStateMachine.ts:95-125`,
/// `LocalParticipantControlsStateMachine.ts`): disabled without STREAM unless a share runs
/// (`!canStream && !isScreenShareEnabled`); the panel's also while the room is not up.
#[must_use]
pub fn share_button(app: &App, origin: MenuOrigin) -> ShareButton {
    let sharing = sharing(app);
    let block = can_stream(app).err().filter(|_| !sharing);
    let tooltip = match (block, origin) {
        (Some(CannotStream::NoPermission), _) => NO_SCREEN_SHARE_PERMISSION,
        (Some(CannotStream::NotConnected), MenuOrigin::Panel) => WAITING_FOR_CONNECTION,
        (_, MenuOrigin::ControlBar) if sharing => END_SCREEN_SHARE,
        (_, MenuOrigin::Panel) if sharing => CONFIGURE_OR_END_SCREEN_SHARE,
        _ => SHARE_YOUR_SCREEN,
    };
    ShareButton {
        sharing,
        enabled: block.is_none(),
        tooltip,
    }
}

/// View state of the screen-share controls.
#[derive(Clone, Debug, Default)]
pub struct State {
    /// The menu, while it is open.
    pub menu: Option<MenuState>,
    /// The source picker's tab and the frame bus its thumbnails come from.
    pub picker: picker::State,
}

/// An open menu.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuState {
    pub origin: MenuOrigin,
    /// Where it opened, in window coordinates.
    pub anchor: Point,
    /// The index of the open submenu among the menu's rows.
    pub submenu: Option<usize>,
    /// A premium option was picked without the entitlement: the notice shows.
    pub premium_notice: bool,
}

/// What the user did on a share button or in the menu.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The button while not sharing: open the picker.
    OpenPicker,
    /// "End screen share", "Stop streaming".
    Stop,
    /// The caret, a right-click on the button, or the panel's button while sharing.
    OpenMenu { origin: MenuOrigin, anchor: Point },
    /// A click outside the menu, or Escape.
    CloseMenu,
    /// Open the submenu at this row index, or close it.
    Submenu(Option<usize>),
    /// "Change stream": the picker in switch mode.
    ChangeStream,
    /// A streaming mode radio.
    SetMode(StreamingMode),
    /// A resolution or frame-rate radio.
    Quality(QualityPick),
    /// "Capture desktop audio", "Capture app audio", "Share stream audio".
    CaptureAudio(bool),
    /// "Hide preview thumbnail".
    HidePreview(bool),
    /// "Audio sources" → "Entire system audio".
    PickSystemAudio,
    /// "Audio sources" → "None".
    PickNoAudio,
    /// An "Include apps" checkbox.
    ToggleIncludeSource(AudioSourceMatch),
    /// An "Exclude from system" checkbox.
    ToggleExcludeSource(AudioSourceMatch),
    /// An application share's "Audio sources" → "Shared window audio".
    PickWindowAudio,
    /// An application share's "Audio sources" → "Entire system audio" (window shares only).
    PickWindowSystemAudio,
    /// An application share's "Include apps" checkbox.
    ToggleWindowIncludeSource(AudioSourceMatch),
    /// A device share's "Audio sources" → "Entire system audio" (device shares only).
    PickDeviceSystemAudio,
    /// A device share's "Include apps" checkbox.
    ToggleDeviceIncludeSource(AudioSourceMatch),
    /// A device share's "Exclude from system" checkbox.
    ToggleDeviceExcludeSource(AudioSourceMatch),
    /// "Refresh audio sources" (the menu stays open).
    RefreshAudioSources,
    /// A checkbox of "Audio settings".
    LinuxAudioCapture(LinuxAudioCaptureChange),
    /// "Screen share settings": Settings → Voice & video.
    OpenSettings,
    /// Something happened in the source picker.
    Picker(picker::Message),
    /// "Share a capture device…": the picker with the Devices alone.
    OpenDevicePicker,
    /// "Audio device": an input by its id, or `None` for "Device audio only".
    DeviceAudioInput(Option<String>),
    /// "Listen to this device".
    DeviceAudioMonitor(bool),
    /// "Stream <game>": quick share (Game activity spec §10).
    QuickShareGame,
}

/// What the running share captures, for its sound (`StreamSettingsShareContext`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareContext {
    /// A screen, or what the system picker chose.
    Display,
    /// A window: its application's sound.
    App,
    /// A capture device: its own audio input (Capture card spec §5).
    Device,
}

/// The running share's context, `None` before a source was published
/// (`shareContextResolved`): its sound setting is then both of them. An application share
/// is a listed window, or the game of "Stream <game>" through the system's dialog
/// ([`is_application_share`]).
#[must_use]
pub fn share_context(app: &App) -> Option<ShareContext> {
    let GoLive::Live { source, .. } = &app.voice.streams.outgoing else {
        return None;
    };
    if matches!(source, SourceChoice::Device(_)) {
        return Some(ShareContext::Device);
    }
    Some(if is_application_share(app) {
        ShareContext::App
    } else {
        ShareContext::Display
    })
}

/// Applies `message` to the view state and says what the store has to be told. Actions
/// close the menu; the radios and the checkboxes leave it open, as the original's.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    let close = |state: &mut State| state.menu = None;
    match message {
        Message::OpenPicker => {
            close(state);
            vec![UserAction::OpenScreenSharePicker { switch: false }]
        }
        Message::Stop => {
            close(state);
            vec![UserAction::StopScreenShare]
        }
        Message::OpenMenu { origin, anchor } => {
            state.menu = Some(MenuState {
                origin,
                anchor,
                submenu: None,
                premium_notice: false,
            });
            // The "Audio sources" submenu lists what plays now, as the original asks the
            // desktop each time it shows (`AudioSourcePickerLinux.tsx` `refresh`).
            vec![UserAction::RefreshAudioSources]
        }
        Message::CloseMenu => {
            close(state);
            Vec::new()
        }
        Message::Submenu(index) => {
            if let Some(menu) = state.menu.as_mut() {
                menu.submenu = index;
            }
            Vec::new()
        }
        Message::ChangeStream => {
            close(state);
            vec![UserAction::OpenScreenSharePicker { switch: true }]
        }
        Message::SetMode(mode) => {
            // `handleModeSelect`: the mode that is on already stays.
            if app.machine.voice.settings.video.streaming_mode == mode {
                Vec::new()
            } else {
                vec![UserAction::SetVoiceSetting(
                    VoiceSettingChange::StreamingMode(mode),
                )]
            }
        }
        Message::Quality(pick) => match pick {
            QualityPick::None => Vec::new(),
            QualityPick::Premium => {
                if let Some(menu) = state.menu.as_mut() {
                    menu.premium_notice = true;
                }
                Vec::new()
            }
            QualityPick::Write(changes) => changes
                .into_iter()
                .map(UserAction::SetVoiceSetting)
                .collect(),
        },
        Message::CaptureAudio(checked) => {
            // `handleCaptureAudioToggle`.
            let mut actions: Vec<UserAction> = match menu_context(state, app) {
                Some(ShareContext::Device) => vec![VoiceSettingChange::ShareDeviceAudio(checked)],
                Some(ShareContext::App) => vec![VoiceSettingChange::ShareAppAudio(checked)],
                Some(ShareContext::Display) => {
                    vec![VoiceSettingChange::ShareDesktopAudio(checked)]
                }
                None => vec![
                    VoiceSettingChange::ShareAppAudio(checked),
                    VoiceSettingChange::ShareDesktopAudio(checked),
                ],
            }
            .into_iter()
            .map(UserAction::SetVoiceSetting)
            .collect();
            actions.push(UserAction::SetMuteStreamAudio(!checked));
            actions
        }
        Message::HidePreview(hidden) => vec![UserAction::SetVoiceSetting(
            VoiceSettingChange::HideStreamPreview(hidden),
        )],
        Message::PickSystemAudio => settings(audio_sources::pick_system()),
        Message::PickNoAudio => settings(audio_sources::pick_none()),
        Message::ToggleIncludeSource(source) => settings(audio_sources::toggle_include(
            &app.machine.voice.settings.video,
            &source,
        )),
        Message::ToggleExcludeSource(source) => settings(audio_sources::toggle_exclude(
            &app.machine.voice.settings.video,
            &source,
        )),
        Message::PickWindowAudio => settings(audio_sources::pick_window_shared()),
        Message::PickWindowSystemAudio => settings(audio_sources::pick_window_system()),
        Message::ToggleWindowIncludeSource(source) => settings(
            audio_sources::toggle_window_include(&app.machine.voice.settings.video, &source),
        ),
        Message::PickDeviceSystemAudio => settings(audio_sources::pick_device_system()),
        Message::ToggleDeviceIncludeSource(source) => settings(
            audio_sources::toggle_device_include(&app.machine.voice.settings.video, &source),
        ),
        Message::ToggleDeviceExcludeSource(source) => settings(
            audio_sources::toggle_device_exclude(&app.machine.voice.settings.video, &source),
        ),
        Message::RefreshAudioSources => vec![UserAction::RefreshAudioSources],
        Message::LinuxAudioCapture(change) => vec![UserAction::SetVoiceSetting(
            VoiceSettingChange::LinuxAudioCapture(change),
        )],
        Message::OpenSettings => {
            close(state);
            vec![UserAction::OpenSettings(Some(SettingsTab::VoiceVideo))]
        }
        Message::Picker(message) => {
            // Leaving the picker takes the gear's menu with it.
            if message.leaves()
                && state
                    .menu
                    .as_ref()
                    .is_some_and(|menu| menu.origin == MenuOrigin::Picker)
            {
                close(state);
            }
            picker::update(&mut state.picker, message, app)
        }
        Message::OpenDevicePicker => {
            close(state);
            vec![UserAction::OpenDevicePicker {
                switch: matches!(app.voice.streams.outgoing, GoLive::Live { .. }),
            }]
        }
        Message::DeviceAudioInput(input) => {
            // `handleAudioDeviceSelect`: the input that is chosen already stays.
            let video = &app.machine.voice.settings.video;
            let mode = if input.is_some() {
                DeviceShareAudioMode::Microphone
            } else {
                DeviceShareAudioMode::Device
            };
            if video.device_audio_input == input && video.device_audio_mode == mode {
                Vec::new()
            } else {
                vec![UserAction::SetVoiceSetting(
                    VoiceSettingChange::DeviceAudioInput(input),
                )]
            }
        }
        Message::DeviceAudioMonitor(on) => vec![UserAction::SetVoiceSetting(
            VoiceSettingChange::DeviceAudioMonitor(on),
        )],
        Message::QuickShareGame => {
            close(state);
            vec![UserAction::QuickShareGame]
        }
    }
}

/// Whether the share menus offer "Share a capture device…": the backend said it has no
/// in-app picker (its Devices tab is then out of reach).
#[must_use]
pub fn offers_device_row(app: &App) -> bool {
    app.voice
        .streams
        .capture_sources
        .as_ref()
        .is_some_and(|listed| !listed.capabilities.in_app_picker)
}

/// The row "Share a capture device…".
pub(crate) fn device_row() -> Entry {
    Entry::Action {
        label: SHARE_CAPTURE_DEVICE,
        danger: false,
        on_press: Message::OpenDevicePicker,
    }
}

/// The store actions writing `changes`.
fn settings(changes: Vec<VoiceSettingChange>) -> Vec<UserAction> {
    changes
        .into_iter()
        .map(UserAction::SetVoiceSetting)
        .collect()
}

/// The share the open menu is about: the picker's shown tab for its gear's menu, else the
/// running share's.
fn menu_context(state: &State, app: &App) -> Option<ShareContext> {
    match state.menu.as_ref().map(|menu| menu.origin) {
        Some(MenuOrigin::Picker) => Some(picker::shown_tab(app, &state.picker).context()),
        _ => share_context(app),
    }
}

/// One row of the menu.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    /// A group's title: "Streaming mode" (`.groupLabel`), or in the compact live variant
    /// "Frame rate" and "Resolution" (`.compactLiveGroupLabel`).
    Label {
        text: &'static str,
        compact: bool,
    },
    /// A streaming mode radio with its two lines.
    Mode {
        label: &'static str,
        description: &'static str,
        selected: bool,
        /// The premium badge.
        badge: bool,
        on_select: Message,
    },
    /// A resolution or frame-rate radio.
    Radio {
        label: String,
        selected: bool,
        badge: bool,
        on_select: Message,
    },
    /// A checkbox row.
    Toggle {
        label: String,
        checked: bool,
        on_toggle: Message,
    },
    /// A radio with a line of smaller text under its label ("Device audio only").
    HintedRadio {
        label: &'static str,
        hint: &'static str,
        selected: bool,
        on_select: Message,
    },
    /// A checkbox row with a line of smaller text under its label ("Listen to this
    /// device").
    HintedToggle {
        label: &'static str,
        hint: &'static str,
        checked: bool,
        on_toggle: Message,
    },
    /// A row that does something; `danger` in the danger colour.
    Action {
        label: &'static str,
        danger: bool,
        on_press: Message,
    },
    /// "Stream <game>" (Game activity spec §10): the game's name, ellipsised by the menu,
    /// and [`STREAM_SYSTEM_DIALOG`] under it where the system's dialog opens.
    QuickShare {
        label: String,
        hint: Option<&'static str>,
        on_press: Message,
    },
    /// A row that opens `entries` beside the menu.
    Submenu {
        label: String,
        entries: Vec<Entry>,
    },
    Separator,
    /// The premium notice.
    Notice(&'static str),
}

impl Entry {
    /// What the row says; `None` for a separator.
    fn label(&self) -> Option<String> {
        match self {
            Self::Label { text: label, .. }
            | Self::Mode { label, .. }
            | Self::HintedToggle { label, .. }
            | Self::HintedRadio { label, .. }
            | Self::Action { label, .. }
            | Self::Notice(label) => Some((*label).to_owned()),
            Self::Radio { label, .. }
            | Self::Toggle { label, .. }
            | Self::QuickShare { label, .. }
            | Self::Submenu { label, .. } => Some(label.clone()),
            Self::Separator => None,
        }
    }
}

/// The open menu's rows.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuModel {
    pub entries: Vec<Entry>,
}

impl MenuModel {
    /// Every row's text in order, a submenu's rows right after the submenu's.
    #[must_use]
    pub fn labels(&self) -> Vec<String> {
        fn walk(entries: &[Entry], out: &mut Vec<String>) {
            for entry in entries {
                out.extend(entry.label());
                if let Entry::Submenu { entries, .. } = entry {
                    walk(entries, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.entries, &mut out);
        out
    }
}

/// The menu that is open, `None` when none is, or when it was opened from the panel and
/// the share has ended since.
#[must_use]
pub fn menu(app: &App, state: &State) -> Option<MenuModel> {
    let open = state.menu.as_ref()?;
    let sharing = sharing(app);
    let mut entries = Vec::new();
    if open.premium_notice {
        entries.push(Entry::Notice(PREMIUM_REQUIRED));
        entries.push(Entry::Separator);
    }
    match open.origin {
        // `StreamSettingsMenuContent` with `applyToLiveStream={false}`: the full menu for
        // the shown tab, without "Screen share settings".
        MenuOrigin::Picker if picker::model(app, &state.picker).is_none() => return None,
        MenuOrigin::Picker => {
            entries.extend(settings_menu::full_in(
                app,
                Some(picker::shown_tab(app, &state.picker).context()),
            ));
        }
        MenuOrigin::Panel if !sharing => return None,
        MenuOrigin::Panel => entries.extend(active_menu::entries(app)),
        MenuOrigin::ControlBar => {
            if sharing {
                entries.extend(active_menu::entries(app));
            } else {
                // "Stream <game>" first (Game activity spec §10).
                if let Some(button) = quick_share_button(app) {
                    entries.push(Entry::QuickShare {
                        label: button.label,
                        hint: button.tooltip,
                        on_press: Message::QuickShareGame,
                    });
                    entries.push(Entry::Separator);
                }
                if offers_device_row(app) {
                    entries.push(device_row());
                    entries.push(Entry::Separator);
                }
                entries.extend(settings_menu::full(app));
            }
            // `renderScreenShareMenu`: "Screen share settings" closes both menus.
            entries.push(Entry::Separator);
            entries.push(Entry::Action {
                label: SCREEN_SHARE_SETTINGS,
                danger: false,
                on_press: Message::OpenSettings,
            });
        }
    }
    Some(MenuModel { entries })
}

/// `base` with the menu of `model` open over it, where `state` says; the messages go
/// through `wrap`.
pub fn view<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &MenuModel,
    state: &MenuState,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let items = model
        .entries
        .iter()
        .map(|entry| item(entry, &wrap))
        .collect();
    let on_submenu = wrap.clone();
    context_menu::view(
        base,
        Menu {
            items,
            anchor: state.anchor,
            open_submenu: state.submenu,
            on_submenu: Box::new(move |index| on_submenu(Message::Submenu(index))),
            on_close: wrap(Message::CloseMenu),
        },
    )
}

fn item<'a, M: Clone + 'a>(entry: &Entry, wrap: &impl Fn(Message) -> M) -> Item<'a, M> {
    match entry {
        Entry::Label { text, compact } => {
            let (label, size, height) = if *compact {
                ((*text).to_owned(), COMPACT_LABEL_SIZE, COMPACT_LABEL_HEIGHT)
            } else {
                (text.to_uppercase(), GROUP_LABEL_SIZE, GROUP_LABEL_HEIGHT)
            };
            Item::Custom {
                content: group_label(label, size),
                height,
            }
        }
        Entry::Mode {
            label,
            description,
            selected,
            badge,
            on_select,
        } => Item::Custom {
            content: radio_row(
                column![
                    text(*label)
                        .size(MODE_TITLE_SIZE)
                        .line_height(Pixels(MODE_TITLE_LINE_HEIGHT))
                        .font(FONT_SANS_MEDIUM)
                        .wrapping(Wrapping::None),
                    text(*description)
                        .size(MODE_DESCRIPTION_SIZE)
                        .line_height(Pixels(MODE_DESCRIPTION_LINE_HEIGHT))
                        .wrapping(Wrapping::None)
                        .style(|theme: &Theme| text::Style {
                            color: Some(theme.colors().text_tertiary),
                        }),
                ]
                .spacing(MODE_GAP)
                .into(),
                *selected,
                *badge,
                wrap(on_select.clone()),
            ),
            height: MODE_HEIGHT,
        },
        Entry::Radio {
            label,
            selected,
            badge,
            on_select,
        } => Item::Wide {
            content: radio_row(
                text(label.clone())
                    .size(ITEM_SIZE)
                    .line_height(Pixels(ITEM_LINE_HEIGHT))
                    .font(FONT_SANS_MEDIUM)
                    .wrapping(Wrapping::None)
                    .into(),
                *selected,
                *badge,
                wrap(on_select.clone()),
            ),
            height: context_menu::ITEM_HEIGHT,
            // `white-space: nowrap` in a `max-content` menu: the whole name shows.
            width: row_width(
                measure_text(label, FONT_SANS_MEDIUM, ITEM_SIZE)
                    + if *badge { ITEM_GAP + BADGE_SIZE } else { 0.0 },
            ),
        },
        Entry::HintedRadio {
            label,
            hint,
            selected,
            on_select,
        } => Item::Wide {
            content: radio_row(
                two_lines(label, hint),
                *selected,
                false,
                wrap(on_select.clone()),
            ),
            height: MODE_HEIGHT,
            width: two_lines_width(label, hint),
        },
        Entry::Toggle {
            label,
            checked,
            on_toggle,
        } => Item::Toggle {
            label: label.clone(),
            checked: *checked,
            on_toggle: wrap(on_toggle.clone()),
        },
        Entry::HintedToggle {
            label,
            hint,
            checked,
            on_toggle,
        } => Item::Wide {
            content: hinted_toggle(label, hint, *checked, wrap(on_toggle.clone())),
            height: MODE_HEIGHT,
            width: two_lines_width(label, hint),
        },
        Entry::Action {
            label,
            danger,
            on_press,
        } => Item::Action {
            label: (*label).to_owned(),
            on_press: wrap(on_press.clone()),
            danger: *danger,
            hint: None,
            disabled: false,
            icon: None,
        },
        Entry::QuickShare {
            label,
            hint,
            on_press,
        } => Item::Action {
            label: label.clone(),
            on_press: wrap(on_press.clone()),
            danger: false,
            hint: hint.map(str::to_owned),
            disabled: false,
            icon: Some(IconName::GameController),
        },
        Entry::Submenu { label, entries } => Item::Submenu {
            label: label.clone(),
            on_press: None,
            items: entries.iter().map(|entry| item(entry, wrap)).collect(),
        },
        Entry::Separator => Item::Separator,
        Entry::Notice(notice) => Item::Custom {
            content: container(
                text(*notice)
                    .size(ITEM_SIZE)
                    .line_height(Pixels(ITEM_LINE_HEIGHT))
                    .font(FONT_SANS_SEMIBOLD)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.colors().plutonium_icon),
                    }),
            )
            .padding(ITEM_PADDING)
            .into(),
            height: NOTICE_HEIGHT,
        },
    }
}

/// A group's title in `--text-tertiary`.
fn group_label<'a, M: 'a>(label: String, size: f32) -> Element<'a, M> {
    container(
        text(label)
            .size(size)
            .line_height(Pixels(if size > GROUP_LABEL_SIZE {
                ITEM_LINE_HEIGHT
            } else {
                16.0
            }))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    )
    .width(Fill)
    .height(Fill)
    .align_y(iced::alignment::Vertical::Bottom)
    .padding(Padding {
        top: 4.0,
        right: 8.0,
        bottom: if size > GROUP_LABEL_SIZE { 4.0 } else { 2.0 },
        left: 8.0,
    })
    .clip(true)
    .into()
}

/// `MenuItemRadio`: the label, the premium badge after it, the radio at the row's end.
/// The camera menu's device radios are these too.
pub(crate) fn radio_row<'a, M: Clone + 'a>(
    label: Element<'a, M>,
    selected: bool,
    badge: bool,
    on_select: M,
) -> Element<'a, M> {
    let badge: Option<Element<'a, M>> = badge.then(|| {
        svg(icons::svg(IconName::Atom))
            .width(BADGE_SIZE)
            .height(BADGE_SIZE)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().plutonium_icon),
            })
            .into()
    });
    // The label takes the room left and is cut at its end (`.modeLabelColumn { flex: 1;
    // min-width: 0 }`, `text-overflow: ellipsis`); the badge and the radio keep theirs.
    let content = row![container(label).width(Fill).clip(true)]
        .push(badge)
        .push(radio(selected))
        .spacing(ITEM_GAP)
        .align_y(Center);
    button(container(content).height(Fill).align_y(Center))
        .width(Fill)
        .height(Fill)
        .padding(ITEM_PADDING)
        .on_press(on_select)
        .style(|theme: &Theme, status| {
            let colors = theme.colors();
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: hovered.then(|| colors.background_modifier_hover.into()),
                text_color: colors.text_primary,
                border: border::rounded(ITEM_RADIUS),
                ..button::Style::default()
            }
        })
        .into()
}

/// The `max-content` width of a menu row whose label column is `label` wide, with the
/// indicator at its end.
fn row_width(label: f32) -> f32 {
    ITEM_PADDING.left + label.ceil() + ITEM_GAP + INDICATOR_SIZE + ITEM_PADDING.right
}

/// [`row_width`] of a row with [`two_lines`].
fn two_lines_width(label: &str, hint: &str) -> f32 {
    row_width(
        measure_text(label, FONT_SANS_MEDIUM, MODE_TITLE_SIZE).max(measure_text(
            hint,
            FONT_SANS,
            MODE_DESCRIPTION_SIZE,
        )),
    )
}

/// `.audioDeviceLabel`: the name (`.audioDeviceName`, 0.875 rem) over its subtext
/// (`.audioDeviceSubtext`, 0.6875 rem, `--text-tertiary`), as a mode's two lines.
fn two_lines<'a, M: 'a>(label: &'static str, hint: &'static str) -> Element<'a, M> {
    column![
        text(label)
            .size(MODE_TITLE_SIZE)
            .line_height(Pixels(MODE_TITLE_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None),
        text(hint)
            .size(MODE_DESCRIPTION_SIZE)
            .line_height(Pixels(MODE_DESCRIPTION_LINE_HEIGHT))
            .font(FONT_SANS)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    ]
    .spacing(MODE_GAP)
    .into()
}

/// A checkbox row with two lines: the label as a mode's title, the hint as its description,
/// the checkbox at the row's end.
fn hinted_toggle<'a, M: Clone + 'a>(
    label: &'static str,
    hint: &'static str,
    checked: bool,
    on_toggle: M,
) -> Element<'a, M> {
    let content = row![
        container(two_lines(label, hint)).width(Fill).clip(true),
        checkbox(checked)
    ]
    .spacing(ITEM_GAP)
    .align_y(Center);
    button(container(content).height(Fill).align_y(Center))
        .width(Fill)
        .height(Fill)
        .padding(ITEM_PADDING)
        .on_press(on_toggle)
        .style(|theme: &Theme, status| {
            let colors = theme.colors();
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: hovered.then(|| colors.background_modifier_hover.into()),
                text_color: colors.text_primary,
                border: border::rounded(ITEM_RADIUS),
                ..button::Style::default()
            }
        })
        .into()
}

/// `.checkboxIndicator` (as the context menu's checkbox rows draw it): an outlined square,
/// filled with `--brand-primary` and a tick when checked.
fn checkbox<'a, M: 'a>(checked: bool) -> Element<'a, M> {
    let tick: Element<'a, M> = if checked {
        svg(icons::svg(IconName::Check))
            .width(CHECKBOX_SIZE - 4.0)
            .height(CHECKBOX_SIZE - 4.0)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_on_brand_primary),
            })
            .into()
    } else {
        space().into()
    };
    container(
        container(tick)
            .center(Length::Fixed(CHECKBOX_SIZE))
            .style(move |theme: &Theme| {
                let colors = theme.colors();
                let (background, border_color) = if checked {
                    (colors.brand_primary, colors.brand_primary)
                } else {
                    (
                        colors.background_tertiary,
                        colors.background_modifier_accent,
                    )
                };
                container::Style {
                    background: Some(background.into()),
                    border: border::rounded(CHECKBOX_RADIUS)
                        .width(1.0)
                        .color(border_color),
                    ..container::Style::default()
                }
            }),
    )
    .center(Length::Fixed(INDICATOR_SIZE))
    .into()
}

/// `.radioButton`: a ring, filled with `--brand-primary` and a dot when selected.
fn radio<'a, M: 'a>(selected: bool) -> Element<'a, M> {
    let dot: Element<'a, M> = if selected {
        container(space().width(RADIO_DOT).height(RADIO_DOT))
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().brand_primary_fill.into()),
                border: border::rounded(RADIO_DOT / 2.0),
                ..container::Style::default()
            })
            .into()
    } else {
        space().into()
    };
    container(
        container(dot)
            .center(Length::Fixed(RADIO_SIZE))
            .style(move |theme: &Theme| {
                let colors = theme.colors();
                let (background, border_color) = if selected {
                    (colors.brand_primary, colors.brand_primary_foreground)
                } else {
                    (
                        colors.background_tertiary,
                        colors.background_modifier_accent,
                    )
                };
                container::Style {
                    background: Some(background.into()),
                    border: border::rounded(RADIO_SIZE / 2.0)
                        .width(1.0)
                        .color(border_color),
                    ..container::Style::default()
                }
            }),
    )
    .center(Length::Fixed(INDICATOR_SIZE))
    .into()
}

/// `content` that reports where the cursor is, in window coordinates, when it is
/// right-clicked. (Not inside a scrollable: there the cursor iced hands down is in the
/// content's coordinates.)
pub fn on_right_press<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    on_press: impl Fn(Point) -> M + 'a,
) -> Element<'a, M> {
    IcedElement::new(RightPress {
        content: content.into(),
        on_press: Box::new(on_press),
    })
}

struct RightPress<'a, M> {
    content: Element<'a, M>,
    on_press: Box<dyn Fn(Point) -> M + 'a>,
}

impl<M> Widget<M, Theme, iced::Renderer> for RightPress<'_, M> {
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
        if shell.is_event_captured() {
            return;
        }
        if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) = event
            && let Some(position) = cursor.position_over(layout.bounds())
        {
            shell.publish((self.on_press)(position));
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
    fn labels_walk_submenus() {
        let model = MenuModel {
            entries: vec![
                Entry::Action {
                    label: STOP_STREAMING,
                    danger: true,
                    on_press: Message::Stop,
                },
                Entry::Separator,
                Entry::Submenu {
                    label: STREAM_QUALITY.to_owned(),
                    entries: vec![Entry::Radio {
                        label: "30 FPS".to_owned(),
                        selected: true,
                        badge: false,
                        on_select: Message::Quality(QualityPick::None),
                    }],
                },
            ],
        };
        assert_eq!(model.labels(), [STOP_STREAMING, STREAM_QUALITY, "30 FPS"]);
    }

    #[test]
    fn mode_rows_fit_two_lines() {
        assert!((MODE_HEIGHT - 44.0).abs() < f32::EPSILON);
    }
}

//! Settings → Appearance (Settings spec §3.2 rows 7, 9–14 and 16, §7): the live message
//! preview over the page, then the sections the original draws in this order
//! (`T/AppearanceTab.tsx:44-118`) that are built:
//!
//! ```text
//! +------------------------------------------+
//! | (preview: five sample messages, inert)   |   `AppearanceTabPreview`
//! +------------------------------------------+
//! Theme             You can pick … in "Themes".  `ThemesLinkContent.tsx`
//! App zoom level                         (↺)    `ScalingTab.tsx:106-155`
//!   [=========o-------------------------]
//!   50%  75%  100%  125%  150%  175%  200%
//! Messages                                      `MessagesTab.tsx:218-303`
//!   Chat font size (↺)                  16px
//!   [=====o-----]  12px  16px  24px
//!   Space between message groups (↺)    16px
//!   ( ) Comfy / ( ) Dense, "Hide user avatars" in Dense
//! Interface: channel-list typing indicator mode and live preview
//! Channel list      Show unread indicator on muted channels  [ ]
//! Active now          Show active now on the home screen  [ ]
//! Streaming privacy
//! Window            Use the system title bar  [ ]  (Flaxative, #1500)
//! ```
//!
//! High dynamic range is not shown (spec §15 D3); "Chat font scaling" is the font size row of
//! Messages, as in the original (`MessagesTab.tsx:249`). Every change goes through the store
//! at once, so the preview (the chat's own message rows, `widgets::message_row`, drawn
//! inert) shows it before the server has answered. The zoom slider sends its value when it is
//! let go (`onValueChange`, not `asValueChanges`); the step sliders send each stop.
//!
//! When the page shows a font size or a spacing between two stops, it writes the stop, as the
//! original does while the page is shown (`ScalingTab.tsx:81-83`, `MessagesTab.tsx:228-231`):
//! [`sync`].

use std::collections::{BTreeSet, HashSet};

use flaxative_core::selectors::settings_pages::{self, AppearancePage};
use flaxative_core::settings::SettingsAction;
use flaxative_core::settings::appearance::{
    self as rules, AppearanceAction, FONT_SIZE_STOPS, GROUP_SPACING_STOPS,
};
use flaxative_core::settings::local::{AppFontKind, LocalChange, ZOOM_DEFAULT, ZOOM_MAX, ZOOM_MIN};
use flaxative_core::settings::queue::PrefsChange;
use flaxative_core::{App, MessageRecord, MessageState, SettingsTab, UserAction};
use fluxer_proto::prefs::ChannelTypingMode;
use fluxer_proto::{Snowflake, UserPartial};
use iced::widget::text::Span;
use iced::widget::{Column, column, container, rich_text, row, slider as iced_slider, span, text};
use iced::widget::{space, stack, toggler};
use iced::{Background, Fill, Gradient, Padding, Pixels, border, gradient};

use super::notifications::form_row;
use super::section;
use crate::Element;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::{DARK, Theme, palette};
use crate::widgets::covered::covered;
use crate::widgets::form::{radio_group, section_with_action};
use crate::widgets::message_row::{self, RowCtx};
use crate::widgets::slider;
use crate::widgets::text_selection::RowSelection;

/// `THEME_DESCRIPTOR` (`i18n/utils/CommonMessageDescriptors.ts:899-900`).
pub const THEME: &str = "Theme";
/// `ThemesLinkContent.tsx:12-23`: the sentence, its link (with the quotes the original
/// writes around it) and its full stop.
pub const THEMES_LINK_BEFORE: &str =
    "You can pick a dark or light theme and change colors and quick CSS in ";
pub const THEMES_LINK: &str = "\"Themes\"";
pub const THEMES_LINK_AFTER: &str = ".";
/// `APP_ZOOM_LEVEL_DESCRIPTOR` (`CommonMessageDescriptors.ts:803-804`).
pub const APP_ZOOM_LEVEL: &str = "App zoom level";
/// `RESET_ZOOM_DESCRIPTOR` (`ScalingTab.tsx:38-41`), the reset button's label.
pub const RESET_ZOOM: &str = "Reset zoom";
pub const APP_FONT: &str = "App font";
pub const USE_SYSTEM_FONT: &str = "Use system font";
pub const USE_SYSTEM_FONT_DESCRIPTION: &str = "Uses an installed system interface font instead of Fluxer Sans when available. Custom theme fonts take precedence.";
/// `MESSAGES_3_DESCRIPTOR` (`settings_utils/section_registry/SharedDescriptors.ts:834-835`).
pub const MESSAGES: &str = "Messages";
/// `CHAT_FONT_SIZE_DESCRIPTOR` (`ScalingTab.tsx:22-25`).
pub const CHAT_FONT_SIZE: &str = "Chat font size";
/// `RESET_FONT_SIZE_DESCRIPTOR` (`ScalingTab.tsx:30-33`).
pub const RESET_FONT_SIZE: &str = "Reset font size";
/// `SPACE_BETWEEN_MESSAGE_GROUPS_DESCRIPTOR` (`user/utils/UserMessageDescriptors.ts:505-506`).
pub const SPACE_BETWEEN_MESSAGE_GROUPS: &str = "Space between message groups";
/// `RESET_SPACING_DESCRIPTOR` (`MessagesTab.tsx:87-90`).
pub const RESET_SPACING: &str = "Reset spacing";
/// `COMFY_DESCRIPTOR`, `DENSE_DESCRIPTOR` (`UserMessageDescriptors.ts:495-501`) and their
/// descriptions (`MessagesTab.tsx:65-73`).
pub const COMFY: &str = "Comfy";
pub const COMFY_DESCRIPTION: &str =
    "Spacious layout with clear visual separation between messages.";
pub const DENSE: &str = "Dense";
pub const DENSE_DESCRIPTION: &str = "Maximizes visible messages with minimal spacing.";
/// `HIDE_USER_AVATARS_DESCRIPTOR` (`MessagesTab.tsx:78-81`).
pub const HIDE_USER_AVATARS: &str = "Hide user avatars";
/// Canonical InterfaceTab.tsx labels and descriptions; one source for the controls and search.
pub const TYPING_INDICATORS: &str = "Channel list typing indicators";
pub const TYPING_PREVIEW_CHANNEL: &str = "general";
pub const TYPING_OPTIONS: [(ChannelTypingMode, &str, Option<&str>); 3] = [
    (
        ChannelTypingMode::Avatars,
        "Typing indicator + avatars",
        Some("Show typing indicator with user avatars in the channel list"),
    ),
    (
        ChannelTypingMode::IndicatorOnly,
        "Typing indicator only",
        Some("Show just the typing indicator without avatars"),
    ),
    (
        ChannelTypingMode::Hidden,
        "Hidden",
        Some("Don't show typing indicators in the channel list"),
    ),
];
/// `CHANNEL_LIST_DESCRIPTOR` (`SharedDescriptors.ts:839-840`).
pub const CHANNEL_LIST: &str = "Channel list";
/// `SHOW_UNREAD_INDICATOR_ON_MUTED_CHANNELS_DESCRIPTOR` (`ChannelListTab.tsx:11-14`).
pub const SHOW_FADED_UNREAD: &str = "Show unread indicator on muted channels";
pub const ACTIVE_NOW: &str = "Active now";
pub const SHOW_ACTIVE_NOW: &str = "Show active now on the home screen";
pub const SHOW_ACTIVE_NOW_DESCRIPTION: &str =
    "See which friends are active in voice, who is already there, and join when you can.";
/// New string (#1500): the section of Flaxative's own window setting, at the end of the page.
pub const WINDOW: &str = "Window";
/// New string (#1500): this machine's `[appearance] system_title_bar`. The original's
/// desktop app has "Use native title bar" in its Desktop tab
/// (`AdvancedDesktopControls.tsx:36-39`); the design of #1500 names and places it here.
pub const USE_SYSTEM_TITLE_BAR: &str = "Use the system title bar";
/// New string (#1500), under the switch.
pub const USE_SYSTEM_TITLE_BAR_DESCRIPTION: &str = "Let the desktop draw the window's title \
    bar and buttons instead of the app. On by default under tiling window managers.";

/// The preview's messages (`MessagesTab.tsx:44-63, 148-154`), each with its minutes after the
/// first.
pub const PREVIEW_MESSAGES: [(&str, i64); 5] = [
    ("This is how messages appear", 0),
    ("With different display modes available", 1),
    ("Customize the spacing and size", 2),
    ("Waiting for you to...", 10),
    ("... turn dense mode on. Nice!", 11),
];

/// `ZOOM_LEVEL_MARKERS` (`Accessibility.ts:39`), in percent.
pub const ZOOM_MARKERS: [u16; 7] = [50, 75, 100, 125, 150, 175, 200];
/// The font size's default and its labelled stops (`ScalingTab.tsx:42-45`).
pub const FONT_SIZE_DEFAULT: u8 = 16;
pub const FONT_SIZE_LABELLED: [u8; 3] = [12, FONT_SIZE_DEFAULT, 24];

/// When the preview's first message was sent: the original uses the moment the page opens;
/// the store has no clock, so the preview shows the Language page's sample time
/// (`FORMAT_SAMPLE_DATE`, 24 November 2026 at 14:30), in UTC.
const PREVIEW_START: i64 = 1_795_530_600;
/// The preview's made-up channel and first message id (`MessagesTab.tsx:125, 159`).
const PREVIEW_CHANNEL: u64 = 1_000_000_000_000_000_031;
const PREVIEW_FIRST_ID: u64 = 1_000_000_000_000_000_040;
/// The original's group timeout (`MESSAGE_GROUP_TIMEOUT`, `MessageGroupingUtils.ts:37`).
const GROUP_TIMEOUT_MINUTES: i64 = 7;
/// The stand-in author when nobody is signed in (`MessagesTab.tsx:111-121`).
const PREVIEW_USER: (u64, &str, &str) = (1_000_000_000_000_000_030, "PreviewUser", "Preview User");
/// `.previewContainer { height: 11rem; padding: 0.125rem 0.75rem 0; border-radius: 0.5rem }`.
const PREVIEW_HEIGHT: f32 = 176.0;
const PREVIEW_PADDING: Padding = Padding {
    top: 2.0,
    right: 12.0,
    bottom: 0.0,
    left: 12.0,
};
const PREVIEW_RADIUS: f32 = 8.0;
/// `.previewOverlay { height: 2rem }`: the fade at the bottom.
const PREVIEW_FADE: f32 = 32.0;
/// `ThemesLinkContent.module.css .text { font-size: 0.875rem; line-height: 1.25rem }`.
const LINK_SIZE: f32 = 14.0;
const LINE: f32 = 20.0;
/// `.slider { --slider-control-height: 1.625rem }`.
const CONTROL_HEIGHT: f32 = 26.0;
/// `StepSliderRow.module.css`: `.row { gap: 0.5rem; padding: 0.25rem 0 }`,
/// `.header { min-height: 1.5rem; gap: 0.5rem }`.
const STEP_ROW_GAP: f32 = 8.0;
const STEP_ROW_PADDING: f32 = 4.0;
/// `.switchWrapper { margin-top: 0.5rem }` above "Hide user avatars".
const SWITCH_MARGIN: f32 = 8.0;

/// One built section of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppearancePanel {
    /// The preview, then "Theme" with its link to the Themes tab.
    Theme,
    /// "App zoom level", in percent.
    Zoom { zoom: u16 },
    AppFont {
        kind: AppFontKind,
        writable: bool,
    },
    /// "Messages": font size, spacing, Comfy or Dense, "Hide user avatars".
    Messages(AppearancePage),
    /// "Interface": channel list typing indicators.
    Interface { mode: ChannelTypingMode },
    /// "Channel list": "Show unread indicator on muted channels".
    ChannelList { faded_unread: bool },
    /// The account's Friends sidebar visibility.
    ActiveNow { shown: bool, writable: bool },
    /// "Window" (#1500): "Use the system title bar", as it applies (the choice, or the
    /// desktop's default while none was made).
    Window { system_title_bar: bool },
}

/// Whether `section` of `tab` is drawn by another one of this page or not at all: "Chat font
/// scaling" is the first row of Messages, "High dynamic range" is not shown (spec §15 D3).
#[must_use]
pub fn folded(tab: SettingsTab, section: &str) -> bool {
    tab == SettingsTab::Appearance && matches!(section, "chat-font-scaling" | "hdr")
}

/// The panel of the Appearance section `id`, when it is built.
#[must_use]
pub fn model(app: &App, id: &str) -> Option<AppearancePanel> {
    let page = settings_pages::appearance_page(app);
    Some(match id {
        "theme" => AppearancePanel::Theme,
        "app-zoom-level" => AppearancePanel::Zoom { zoom: page.zoom },
        "app-font" => AppearancePanel::AppFont {
            kind: settings_pages::app_font(app),
            writable: app.machine.settings.is_some(),
        },
        "messages" => AppearancePanel::Messages(page),
        "interface" => AppearancePanel::Interface {
            mode: settings_pages::accessibility(app).channel_typing_indicator_mode,
        },
        "channel-list" => AppearancePanel::ChannelList {
            faded_unread: page.show_faded_unread_on_muted_channels,
        },
        "active-now" => AppearancePanel::ActiveNow {
            shown: flaxative_core::social::active_now::shown(app),
            writable: app.user_settings.queue.prefs().is_some(),
        },
        "window" => AppearancePanel::Window {
            system_title_bar: crate::app::system_title_bar(
                app,
                crate::widgets::title_bar::tiling_desktop(),
            ),
        },
        _ => return None,
    })
}

/// What the user did on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// The "Themes" link.
    OpenThemes,
    /// The zoom slider is being dragged to this value, in percent.
    Zoom(u16),
    /// The zoom slider was let go.
    ZoomReleased,
    /// The zoom section's reset.
    ZoomReset,
    UseSystemFont(bool),
    /// "Chat font size" moved to this stop.
    FontSize(u8),
    FontSizeReset,
    /// "Space between message groups" moved to this stop.
    Spacing(u8),
    SpacingReset,
    /// Comfy (`false`) or Dense (`true`).
    Compact(bool),
    /// "Hide user avatars".
    HideAvatars(bool),
    /// "Channel list typing indicators".
    ChannelTyping(ChannelTypingMode),
    /// "Show unread indicator on muted channels".
    FadedUnread(bool),
    /// Show the Active now sidebar on Friends.
    ShowActiveNow(bool),
    /// "Use the system title bar" (#1500).
    SystemTitleBar(bool),
    /// Something in the preview, which does nothing.
    Preview,
}

/// What the page keeps itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// The zoom slider's value while it is dragged.
    pub zoom_drag: Option<u16>,
    /// The off-stop values (font size, the mode and its spacing) the page last wrote the
    /// stops for, so that a refused write is not sent again and again.
    snapped: Option<(u64, bool, u64)>,
}

/// Takes in what `message` changes of the page's own state; called before [`update`].
pub fn apply_local(state: &mut State, message: Message) {
    if let Message::Zoom(zoom) = message {
        state.zoom_drag = Some(zoom.clamp(ZOOM_MIN, ZOOM_MAX));
    }
}

/// The store's action for `message`; `None` when it changes nothing.
#[must_use]
pub fn update(state: &mut State, message: Message, app: &App) -> Option<UserAction> {
    let page = settings_pages::appearance_page(app);
    let settings = |action| Some(UserAction::Settings(action));
    let appearance = |action| Some(UserAction::Settings(SettingsAction::Appearance(action)));
    match message {
        // The screen opens the tab (`settings::update`).
        Message::OpenThemes | Message::Preview | Message::Zoom(_) => None,
        Message::ZoomReleased => {
            let zoom = state.zoom_drag.take()?;
            (zoom != page.zoom).then_some(())?;
            settings(SettingsAction::Local(LocalChange::Zoom(zoom)))
        }
        Message::ZoomReset => {
            state.zoom_drag = None;
            appearance(AppearanceAction::ZoomReset)
        }
        Message::UseSystemFont(on) => {
            let kind = if on {
                AppFontKind::System
            } else {
                AppFontKind::FluxerSans
            };
            (app.machine.settings.is_some() && kind != settings_pages::app_font(app)).then_some(
                UserAction::Settings(SettingsAction::Local(LocalChange::AppFont(kind))),
            )
        }
        Message::FontSize(size) if size == page.font_size => None,
        Message::FontSize(size) => appearance(AppearanceAction::SetFontSize(f64::from(size))),
        Message::FontSizeReset => {
            appearance(AppearanceAction::SetFontSize(f64::from(FONT_SIZE_DEFAULT)))
        }
        Message::Spacing(spacing) if spacing == page.group_spacing => None,
        Message::Spacing(spacing) => {
            appearance(AppearanceAction::SetGroupSpacing(f64::from(spacing)))
        }
        Message::SpacingReset => appearance(AppearanceAction::SetGroupSpacing(
            rules::default_group_spacing(page.compact),
        )),
        Message::Compact(compact) if compact == page.compact => None,
        // The appearance account's (multi-instance plan, decision 11), as the sliders.
        Message::Compact(compact) => appearance(AppearanceAction::SetCompact(compact)),
        Message::HideAvatars(hide) => appearance(AppearanceAction::SetHideAvatars(hide)),
        Message::ChannelTyping(mode)
            if mode == settings_pages::accessibility(app).channel_typing_indicator_mode =>
        {
            None
        }
        Message::ChannelTyping(mode) => settings(SettingsAction::WritePrefs(vec![
            PrefsChange::ChannelTypingIndicatorMode(mode),
        ])),
        Message::FadedUnread(on) => settings(SettingsAction::WritePrefs(vec![
            PrefsChange::ShowFadedUnreadOnMutedChannels(on),
        ])),
        Message::ShowActiveNow(on) => (app.user_settings.queue.prefs().is_some()
            && on != flaxative_core::social::active_now::shown(app))
        .then(|| {
            UserAction::Settings(SettingsAction::WritePrefs(vec![
                PrefsChange::ShowActiveNow(on),
            ]))
        }),
        // This machine's, written at once; the shell applies it to the open window.
        Message::SystemTitleBar(on) => {
            settings(SettingsAction::Local(LocalChange::SystemTitleBar(on)))
        }
    }
}

/// What the page has to tell the store after a snapshot: while it is open and shows a font
/// size or a spacing that is not one of the stops, the stop it shows (`useEffect`,
/// `ScalingTab.tsx:81-83`, `MessagesTab.tsx:228-231`), once per value.
pub fn sync(state: &mut State, app: &App) -> Vec<UserAction> {
    if app.ui.settings != Some(SettingsTab::Appearance) {
        state.snapped = None;
        return Vec::new();
    }
    // What the page shows: the appearance account's values (multi-instance plan, decision 11).
    let values = settings_pages::appearance(app);
    let page = settings_pages::appearance_page(app);
    let spacing = if page.compact {
        values.compact_message_group_spacing
    } else {
        values.message_group_spacing
    };
    let font = rules::clamp_font_size(values.font_size);
    let font_off = (font - f64::from(page.font_size)).abs() > f64::EPSILON;
    let spacing_off = (spacing - f64::from(page.group_spacing)).abs() > f64::EPSILON;
    if !font_off && !spacing_off {
        state.snapped = None;
        return Vec::new();
    }
    let seen = Some((font.to_bits(), page.compact, spacing.to_bits()));
    if state.snapped == seen {
        return Vec::new();
    }
    state.snapped = seen;
    let mut actions = Vec::new();
    if font_off {
        actions.push(UserAction::Settings(SettingsAction::Appearance(
            AppearanceAction::SetFontSize(f64::from(page.font_size)),
        )));
    }
    if spacing_off {
        actions.push(UserAction::Settings(SettingsAction::Appearance(
            AppearanceAction::SetGroupSpacing(f64::from(page.group_spacing)),
        )));
    }
    actions
}

/// Draws `panel`. The preview is drawn with the store `app` and, when the shell has them,
/// its loaded `media` (the avatars).
pub fn view<'a>(
    panel: &AppearancePanel,
    app: &App,
    state: &State,
    media: Option<&crate::screens::main::media::State>,
) -> Element<'a, Message> {
    match panel {
        AppearancePanel::Theme => column![preview(app, media), theme_link()]
            .spacing(DARK.spacing.s5)
            .into(),
        AppearancePanel::Zoom { zoom } => zoom_view(state.zoom_drag.unwrap_or(*zoom), *zoom),
        AppearancePanel::AppFont { kind, writable } => section(
            APP_FONT,
            None,
            Some(form_row(
                USE_SYSTEM_FONT,
                Some(USE_SYSTEM_FONT_DESCRIPTION),
                toggler(*kind == AppFontKind::System)
                    .size(20)
                    .on_toggle_maybe((*writable).then_some(Message::UseSystemFont))
                    .style(palette::toggler::form)
                    .into(),
            )),
        ),
        AppearancePanel::Messages(page) => messages_view(page),
        AppearancePanel::Interface { mode } => interface_view(*mode),
        AppearancePanel::ChannelList { faded_unread } => section(
            CHANNEL_LIST,
            None,
            Some(form_row(
                SHOW_FADED_UNREAD,
                None,
                toggler(*faded_unread)
                    .size(20)
                    .on_toggle(Message::FadedUnread)
                    .style(palette::toggler::form)
                    .into(),
            )),
        ),
        AppearancePanel::ActiveNow { shown, writable } => section(
            ACTIVE_NOW,
            None,
            Some(form_row(
                SHOW_ACTIVE_NOW,
                Some(SHOW_ACTIVE_NOW_DESCRIPTION),
                toggler(*shown)
                    .size(20)
                    .on_toggle_maybe((*writable).then_some(Message::ShowActiveNow))
                    .style(palette::toggler::form)
                    .into(),
            )),
        ),
        AppearancePanel::Window { system_title_bar } => section(
            WINDOW,
            None,
            Some(form_row(
                USE_SYSTEM_TITLE_BAR,
                Some(USE_SYSTEM_TITLE_BAR_DESCRIPTION),
                toggler(*system_title_bar)
                    .size(20)
                    .on_toggle(Message::SystemTitleBar)
                    .style(palette::toggler::form)
                    .into(),
            )),
        ),
    }
}

fn interface_view<'a>(mode: ChannelTypingMode) -> Element<'a, Message> {
    use crate::screens::main::channel_typing;
    use crate::theme::icons::{self, IconName};
    use iced::widget::svg;
    let indicator = channel_typing::preview(mode);
    let preview = container(
        row![
            svg(icons::svg(IconName::TextChannel))
                .width(20)
                .height(20)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_secondary)
                }),
            text(TYPING_PREVIEW_CHANNEL).size(16).width(Fill),
        ]
        .push(
            indicator
                .as_ref()
                .map(|indicator| channel_typing::view(indicator, None)),
        )
        .spacing(6)
        .align_y(iced::Center),
    )
    .width(240)
    .padding(8)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_modifier_hover.into()),
        border: border::rounded(6),
        ..container::Style::default()
    });
    let controls = radio_group(&TYPING_OPTIONS, Some(mode), Message::ChannelTyping);
    section(
        TYPING_INDICATORS,
        None,
        Some(column![preview, controls].spacing(DARK.spacing.s5).into()),
    )
}

/// "Theme": the sentence with its link (`ThemesLinkContent.tsx`), in `--text-primary-muted`,
/// the link in `--text-link`.
fn theme_link<'a>() -> Element<'a, Message> {
    let spans: Vec<Span<'a, Message>> = vec![
        span(THEMES_LINK_BEFORE),
        span(THEMES_LINK)
            .link(Message::OpenThemes)
            .color(palette::view_color(|colors| colors.text_link)),
        span(THEMES_LINK_AFTER),
    ];
    let sentence: iced::widget::text::Rich<'a, Message, Message, Theme> = rich_text(spans)
        .on_link_click(std::convert::identity)
        .size(LINK_SIZE)
        .line_height(Pixels(LINE))
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary_muted),
        });
    section(THEME, None, Some(sentence.into()))
}

/// "App zoom level": the slider from 50 to 200 % at `shown` (the dragged value, else the
/// stored one), its markers under it; the reset while the zoom is not 100 %.
fn zoom_view<'a>(shown: u16, stored: u16) -> Element<'a, Message> {
    let reset = (stored != ZOOM_DEFAULT || shown != ZOOM_DEFAULT)
        .then(|| slider::reset_button(Message::ZoomReset, RESET_ZOOM));
    let track = iced_slider(ZOOM_MIN..=ZOOM_MAX, shown, Message::Zoom)
        .on_release(Message::ZoomReleased)
        .step(1u16)
        .width(Fill)
        .height(CONTROL_HEIGHT);
    let marks = slider::marks(
        ZOOM_MARKERS
            .iter()
            .map(|marker| (u32::from(*marker), format!("{marker}%")))
            .collect(),
        u32::from(ZOOM_MIN),
        u32::from(ZOOM_MAX),
        u32::from(ZOOM_DEFAULT),
        true,
    );
    section_with_action(
        APP_ZOOM_LEVEL,
        None,
        reset,
        Some(column![track, marks].width(Fill).into()),
    )
}

/// "Messages" (`MessagesTabContent`): the two step sliders, Comfy or Dense, and "Hide user
/// avatars" in Dense.
fn messages_view<'a>(page: &AppearancePage) -> Element<'a, Message> {
    let font = step_row(&StepRow {
        label: CHAT_FONT_SIZE,
        reset: (page.font_size != FONT_SIZE_DEFAULT)
            .then_some((Message::FontSizeReset, RESET_FONT_SIZE)),
        stops: &FONT_SIZE_STOPS,
        value: page.font_size,
        default: FONT_SIZE_DEFAULT,
        labelled: &FONT_SIZE_LABELLED,
        on_change: Message::FontSize,
    });
    let last_spacing = GROUP_SPACING_STOPS[GROUP_SPACING_STOPS.len() - 1];
    let spacing = step_row(&StepRow {
        label: SPACE_BETWEEN_MESSAGE_GROUPS,
        reset: (page.group_spacing != page.group_spacing_default)
            .then_some((Message::SpacingReset, RESET_SPACING)),
        stops: &GROUP_SPACING_STOPS,
        value: page.group_spacing,
        default: page.group_spacing_default,
        labelled: &[
            GROUP_SPACING_STOPS[0],
            page.group_spacing_default,
            last_spacing,
        ],
        on_change: Message::Spacing,
    });
    let display = radio_group(
        &[
            (false, COMFY, Some(COMFY_DESCRIPTION)),
            (true, DENSE, Some(DENSE_DESCRIPTION)),
        ],
        Some(page.compact),
        Message::Compact,
    );
    let mut content = Column::new()
        .push(font)
        .push(spacing)
        .push(display)
        .spacing(DARK.spacing.s5)
        .width(Fill);
    if let Some(hide) = page.hide_avatars {
        content = content.push(
            container(form_row(
                HIDE_USER_AVATARS,
                None,
                toggler(hide)
                    .size(20)
                    .on_toggle(Message::HideAvatars)
                    .style(palette::toggler::form)
                    .into(),
            ))
            .padding(Padding {
                top: SWITCH_MARGIN,
                ..Padding::ZERO
            }),
        );
    }
    section(MESSAGES, None, Some(content.into()))
}

/// A `StepSliderRow`'s inputs.
struct StepRow<'s> {
    label: &'static str,
    /// The reset button's message and label, while the value is not the default.
    reset: Option<(Message, &'static str)>,
    stops: &'s [u8],
    value: u8,
    default: u8,
    labelled: &'s [u8],
    on_change: fn(u8) -> Message,
}

/// `StepSliderRow`: the label and its reset on the left, the value (`16px`) on the right, the
/// slider over the stops (evenly spaced) under them, the labelled stops' values under the
/// track and a dash at every stop.
fn step_row<'a>(row_model: &StepRow<'_>) -> Element<'a, Message> {
    let pixels = |value: u8| format!("{value}px");
    let stops: Vec<u8> = row_model.stops.to_vec();
    let index = |value: u8| stops.iter().position(|stop| *stop == value).unwrap_or(0);
    let last = u32::try_from(stops.len().saturating_sub(1)).unwrap_or(0);
    let current = u32::try_from(index(row_model.value)).unwrap_or(0);
    let default_index = u32::try_from(index(row_model.default)).unwrap_or(0);
    let marks = stops
        .iter()
        .zip(0u32..)
        .map(|(stop, at)| {
            let label = if row_model.labelled.contains(stop) {
                pixels(*stop)
            } else {
                String::new()
            };
            (at, label)
        })
        .collect();
    let on_change = row_model.on_change;
    let track_stops = stops.clone();
    let track = iced_slider(0..=last, current, move |at| {
        let stop = usize::try_from(at)
            .ok()
            .and_then(|at| track_stops.get(at).copied())
            .unwrap_or(0);
        on_change(stop)
    })
    .step(1u32)
    .width(Fill)
    .height(CONTROL_HEIGHT);
    let label = text(row_model.label)
        .size(LINK_SIZE)
        .line_height(Pixels(LINE))
        .font(FONT_SANS_MEDIUM);
    let mut title = row![label].spacing(STEP_ROW_GAP).align_y(iced::Center);
    if let Some((message, label)) = row_model.reset {
        title = title.push(slider::reset_button(message, label));
    }
    let header = row![
        container(title).width(Fill),
        text(pixels(row_model.value))
            .size(LINK_SIZE)
            .line_height(Pixels(LINE))
            .font(FONT_SANS_MEDIUM)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    ]
    .spacing(STEP_ROW_GAP)
    .height(slider::RESET_SLOT)
    .align_y(iced::Center);
    container(
        column![
            header,
            column![track, slider::marks(marks, 0, last, default_index, true)].width(Fill),
        ]
        .spacing(STEP_ROW_GAP),
    )
    .padding(Padding {
        top: STEP_ROW_PADDING,
        bottom: STEP_ROW_PADDING,
        ..Padding::ZERO
    })
    .width(Fill)
    .into()
}

/// The sample messages of the preview, as the chat draws them with the settings shown now:
/// the signed-in user's, a minute apart then ten minutes later; grouped as the original
/// groups them (`isNewMessageGroup`: the same author within seven minutes), and never in Dense
/// (`shouldGroup = !messageDisplayCompact && !isNewGroup`).
#[must_use]
pub fn preview_records(app: &App) -> Vec<(MessageRecord, bool)> {
    let compact = settings_pages::message_display(app).compact;
    let author = app.session.user().map_or_else(
        || UserPartial {
            id: Snowflake(PREVIEW_USER.0),
            username: PREVIEW_USER.1.to_owned(),
            discriminator: "0000".to_owned(),
            global_name: Some(PREVIEW_USER.2.to_owned()),
            avatar: None,
            avatar_color: None,
            bot: false,
            system: false,
            flags: 0,
            mention_flags: None,
            mention_reply_flags: None,
            tag: None,
        },
        fluxer_proto::UserPrivate::partial,
    );
    let mut previous: Option<i64> = None;
    PREVIEW_MESSAGES
        .iter()
        .zip(0u64..)
        .filter_map(|(&(content, minutes), index)| {
            let timestamp =
                fluxer_proto::Timestamp::from_unix_millis((PREVIEW_START + minutes * 60) * 1000)?;
            let message = fluxer_proto::Message {
                id: Snowflake(PREVIEW_FIRST_ID + index),
                channel_id: Snowflake(PREVIEW_CHANNEL),
                author: author.clone(),
                webhook_id: None,
                r#type: fluxer_proto::MessageType::Default,
                flags: 0,
                content: content.to_owned(),
                timestamp,
                edited_timestamp: None,
                pinned: false,
                mention_everyone: false,
                tts: false,
                mentions: Vec::new(),
                mention_roles: Vec::new(),
                attachments: Vec::new(),
                embeds: Vec::new(),
                reactions: Vec::new(),
                sticker_items: Vec::new(),
                message_snapshots: Vec::new(),
                thread: None,
                mention_channels: Vec::new(),
                message_reference: None,
                referenced_message: None,
                nonce: None,
                call: None,
                poll: None,
            };
            let new_group = previous.is_none_or(|before| minutes - before > GROUP_TIMEOUT_MINUTES);
            previous = Some(minutes);
            Some((
                MessageRecord {
                    message,
                    state: MessageState::Sent,
                },
                !compact && !new_group,
            ))
        })
        .collect()
}

/// `AppearanceTabPreview`: the sample messages in an 11 rem card, cut at its bottom with a
/// fade into `--background-secondary-lighter`; nothing in it reacts to the pointer.
fn preview<'a>(
    app: &App,
    media: Option<&crate::screens::main::media::State>,
) -> Element<'a, Message> {
    let revealed_spoilers = BTreeSet::new();
    let revealed_attachments = HashSet::new();
    let ctx = RowCtx {
        app,
        guild: None,
        utc_offset: time::UtcOffset::UTC,
        now_unix: PREVIEW_START,
        media,
        nodes: None,
        revealed_spoilers: &revealed_spoilers,
        revealed_attachments: &revealed_attachments,
        selection: RowSelection::Off,
        poll: None,
    };
    let rows =
        preview_records(app)
            .iter()
            .fold(Column::new().width(Fill), |rows, (record, grouped)| {
                rows.push(message_row::view(record, *grouped, &ctx).map(|_| Message::Preview))
            });
    let fade = container(space().width(Fill).height(PREVIEW_FADE))
        .width(Fill)
        .height(PREVIEW_FADE)
        .style(|theme: &Theme| {
            let surface = theme.colors().background_secondary_lighter;
            container::Style {
                background: Some(Background::Gradient(Gradient::Linear(
                    gradient::Linear::new(std::f32::consts::PI)
                        .add_stop(0.0, surface.scale_alpha(0.0))
                        .add_stop(1.0, surface),
                ))),
                ..container::Style::default()
            }
        });
    let card = stack![
        container(rows)
            .padding(PREVIEW_PADDING)
            .width(Fill)
            .height(PREVIEW_HEIGHT)
            .clip(true),
        container(fade)
            .width(Fill)
            .height(PREVIEW_HEIGHT)
            .align_y(iced::alignment::Vertical::Bottom),
    ]
    .width(Fill)
    .height(PREVIEW_HEIGHT);
    container(covered(card.into()))
        .width(Fill)
        .height(PREVIEW_HEIGHT)
        .clip(true)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_secondary_lighter.into()),
                border: border::rounded(PREVIEW_RADIUS)
                    .width(1)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        })
        .into()
}

//! Appearance → "Streaming privacy" (Settings plan Task 22; spec §11, row 18;
//! `fork:fluxer_app/src/features/user/components/modals/tabs/appearance_tab/StreamerModeTab.{tsx,module.css}`)
//! and the gate that takes the place of the account pages while it hides personal
//! information (row 24; `streamer_mode/components/StreamerModeGate.{tsx,module.css}`).
//!
//! ```text
//! Streaming privacy
//! Turn on streaming privacy                                   (o  )
//! Mask private details before sharing your screen or stream.
//! Turn on automatically when OBS or XSplit is detected        (  o)
//! Reads the names of the programs running on this computer …
//! When streaming privacy is on
//! Mask private account details like email, linked accounts …  (o  )
//! Mask community invite links                                 (o  )
//! Mute app sound effects                                      (o  )
//! Pause notifications                                         (o  )
//! ```
//!
//! The six switches are the store's `[streamer]` table (`settings::local::StreamerLocal`,
//! written with `LocalChange::Streamer`); what they do is the store's
//! (`flaxative_core::settings::streamer`). The page draws them and never starts the detector by
//! itself: "Turn on automatically" is off by default (spec §15 D6), and only its switch asks
//! the store to watch. Why no detector could be made (`app.machine.streamer.unavailable`) is said
//! under that switch.
//!
//! While [`gated`], Account (with its Security section), Devices and Authorized apps are
//! [`gate_view`] alone: "Account and security details are hidden", with the button that opens
//! this section's tab.

use flaxative_core::games::Reason;
use flaxative_core::settings::streamer;
use flaxative_core::settings::{LocalChange, SettingsAction, StreamerKey, StreamerLocal};
use flaxative_core::{App, SettingsTab, UserAction};
use iced::widget::{Column, column, container, svg, text};
use iced::{Center, Fill, Padding, Pixels, border};

use super::section;
use super::voice_video::switch;
use crate::Element;
use crate::theme::fonts::{FONT_SANS_BOLD, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme, palette};
use crate::widgets::button as buttons;

/// `STREAMER_MODE_DESCRIPTOR` (`user/utils/UserMessageDescriptors.ts:149-152`): the section's
/// title.
pub const SECTION: &str = "Streaming privacy";
/// `ENABLE_STREAMER_MODE_DESCRIPTOR` (`StreamerModeTab.tsx:11-14`).
pub const ENABLE: &str = "Turn on streaming privacy";
/// `STREAMER_MODE_HIDES_YOUR_PERSONAL_INFO_DESCRIPTOR` (`StreamerModeTab.tsx:15-18`).
pub const ENABLE_DESCRIPTION: &str = "Mask private details before sharing your screen or stream.";
/// `AUTOMATICALLY_ENABLE_STREAMER_MODE_DESCRIPTOR` (`StreamerModeTab.tsx:19-22`).
pub const AUTO_ENABLE: &str = "Turn on automatically when OBS or XSplit is detected";
/// New (the original's row has no description): what turning it on lets Flaxative read
/// (spec §11, §15 D6).
pub const AUTO_ENABLE_DESCRIPTION: &str = flaxative_core::product_text!("While this is on, ", " reads the names of the \
     programs running on this computer every 15 seconds to look for OBS or XSplit. It is off \
     until you turn it on.");
/// `IF_STREAMER_MODE_IS_ENABLED_DESCRIPTOR` (`StreamerModeTab.tsx:23-26`): the legend over
/// the four masks.
pub const WHEN_ON: &str = "When streaming privacy is on";
/// `HIDE_PERSONAL_INFORMATION_DESCRIPTOR` (`StreamerModeTab.tsx:27-30`).
pub const HIDE_PERSONAL_INFORMATION: &str =
    "Mask private account details like email, linked accounts, and notes";
/// `HIDE_INVITE_LINKS_DESCRIPTOR` (`StreamerModeTab.tsx:31-34`).
pub const HIDE_INVITE_LINKS: &str = "Mask community invite links";
/// `DISABLE_ALL_SOUND_EFFECTS_DESCRIPTOR` (`StreamerModeTab.tsx:35-38`).
pub const DISABLE_SOUNDS: &str = "Mute app sound effects";
/// `DISABLE_NOTIFICATIONS_DESCRIPTOR` (`StreamerModeTab.tsx:39-42`).
pub const DISABLE_NOTIFICATIONS: &str = "Pause notifications";

/// `STREAMER_MODE_ENABLED_DESCRIPTOR` (`streamer_mode/components/StreamerModeGate.tsx:11-14`):
/// the gate's pill.
pub const GATE_PILL: &str = "Streaming privacy on";
/// `SENSITIVE_SETTINGS_HIDDEN_DESCRIPTOR` (`StreamerModeGate.tsx:15-18`).
pub const GATE_TITLE: &str = "Account and security details are hidden";
/// `TURN_OFF_STREAMER_MODE_TO_VIEW_DESCRIPTOR` (`StreamerModeGate.tsx:19-22`).
pub const GATE_TEXT: &str =
    "Turn off streaming privacy before viewing login or account security details.";
/// `GO_TO_STREAMER_MODE_SETTINGS_DESCRIPTOR` (`StreamerModeGate.tsx:23-26`).
pub const GATE_BUTTON: &str = "Open streaming privacy settings";

/// `.screen { min-height: min(32.5rem, 70vh); padding: var(--spacing-8) var(--spacing-4) }`.
const GATE_MIN_HEIGHT: f32 = 520.0;
/// `.panel { max-width: 27.5rem; gap: var(--spacing-4) }`.
const GATE_WIDTH: f32 = 440.0;
/// `.privacyMark { 5.5rem }`, `.markIcon { 2.625rem }`.
const MARK: f32 = 88.0;
const MARK_ICON: f32 = 42.0;
/// `.statusPill { font-size: 0.875rem; line-height: 1.25rem; padding: var(--spacing-2)
/// var(--spacing-3) }`.
const PILL_SIZE: f32 = 14.0;
const PILL_LINE: f32 = 20.0;
/// `.headline { font-size: 1.25rem; line-height: 1.3 }`.
const HEADLINE_SIZE: f32 = 20.0;
/// `.supportingText { font-size: 0.875rem; line-height: 1.4 }`.
const SUPPORTING_SIZE: f32 = 14.0;
/// `.behaviorLegend { font-size: 1rem; line-height: 1.3 }`.
const LEGEND_SIZE: f32 = 16.0;

/// The section as the store has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamerModel {
    /// The six switches.
    pub switches: StreamerLocal,
    /// Why "Turn on automatically" finds nothing, while it is on and no detector could be
    /// made.
    pub unavailable: Option<Reason>,
}

/// A control of the section or of the gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// One of the six switches.
    Set(StreamerKey, bool),
    /// The gate's "Open streaming privacy settings".
    OpenSettings,
}

/// The section, once the settings are loaded.
#[must_use]
pub fn model(app: &App) -> Option<StreamerModel> {
    let settings = app.machine.settings.as_ref()?;
    let switches = *settings.streamer;
    Some(StreamerModel {
        switches,
        unavailable: app
            .machine
            .streamer
            .unavailable
            .filter(|_| switches.auto_enable),
    })
}

/// What the store is told.
#[must_use]
pub fn update(message: Message) -> UserAction {
    match message {
        Message::Set(key, on) => {
            UserAction::Settings(SettingsAction::Local(LocalChange::Streamer(key, on)))
        }
        // `ComponentBus.dispatch('USER_SETTINGS_TAB_SELECT', {tab: 'appearance', section:
        // 'streamer-mode'})`: the tab (sections have no scroll target here).
        Message::OpenSettings => UserAction::OpenSettings(Some(SettingsTab::Appearance)),
    }
}

/// Whether `tab` is the gate: streaming privacy hides personal information and the tab is
/// Account, Devices or Authorized apps (spec §11's table), or Accounts, which lists every
/// account's username and instance (#1393).
#[must_use]
pub fn gated(app: &App, tab: SettingsTab) -> bool {
    matches!(
        tab,
        SettingsTab::AccountSecurity
            | SettingsTab::Devices
            | SettingsTab::AuthorizedApps
            | SettingsTab::Accounts
    ) && streamer::masks(app).personal_information
}

/// Why "Turn on automatically" finds nothing (new strings, after the game detection
/// sentences of `flaxative_core::games::Reason::sentence`).
#[must_use]
pub const fn unavailable_sentence(reason: Reason) -> &'static str {
    match reason {
        Reason::Forbidden => flaxative_core::product_text!("Detection is turned off for this run of ", "."),
        Reason::Off => "Detection is turned off by the --no-games option.",
        Reason::Sandboxed | Reason::NoProc => reason.sentence(),
        Reason::Unsupported => "Detection is not available on this system.",
        Reason::Failed => "Detection stopped after an error. Turn it off and on again to retry.",
    }
}

/// Draws the section.
pub fn view<'a>(model: &StreamerModel) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let set = |key: StreamerKey| move |on| Message::Set(key, on);
    let switches = model.switches;
    let mut auto = Column::new().spacing(spacing.s2).push(switch(
        AUTO_ENABLE,
        Some(AUTO_ENABLE_DESCRIPTION),
        switches.auto_enable,
        set(StreamerKey::AutoEnable),
    ));
    if let Some(reason) = model.unavailable {
        auto = auto.push(
            text(unavailable_sentence(reason))
                .size(super::BODY_SIZE - 1.0)
                .style(palette::text::danger),
        );
    }
    // `.behaviorLegend { padding: var(--spacing-4) 0 var(--spacing-3) }`, inside the
    // container's `gap: var(--spacing-3)`.
    let legend = container(
        text(WHEN_ON)
            .size(LEGEND_SIZE)
            .line_height(1.3)
            .font(FONT_SANS_SEMIBOLD),
    )
    .padding(Padding {
        top: spacing.s4 - spacing.s3,
        ..Padding::ZERO
    });
    let behaviour = column![
        switch(
            HIDE_PERSONAL_INFORMATION,
            None,
            switches.hide_personal_information,
            set(StreamerKey::HidePersonalInformation),
        ),
        switch(
            HIDE_INVITE_LINKS,
            None,
            switches.hide_invite_links,
            set(StreamerKey::HideInviteLinks),
        ),
        switch(
            DISABLE_SOUNDS,
            None,
            switches.disable_sounds,
            set(StreamerKey::DisableSounds),
        ),
        switch(
            DISABLE_NOTIFICATIONS,
            None,
            switches.disable_notifications,
            set(StreamerKey::DisableNotifications),
        ),
    ]
    .spacing(spacing.s3);
    let content = column![
        switch(
            ENABLE,
            Some(ENABLE_DESCRIPTION),
            switches.enabled,
            set(StreamerKey::Enabled),
        ),
        auto,
        legend,
        behaviour,
    ]
    .spacing(spacing.s3);
    section(SECTION, None, Some(content.into()))
}

/// `StreamerModeGate`: the eye mark, "Streaming privacy on", the headline, the sentence and
/// "Open streaming privacy settings", centred.
pub fn gate_view<'a>() -> Element<'a, Message> {
    let spacing = DARK.spacing;
    // `.privacyMark { background: #5865f2; color: #fff }`: the brand and its text.
    let mark = container(
        svg(icons::svg(IconName::EyeSlash))
            .width(MARK_ICON)
            .height(MARK_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().brand_primary_fill),
            }),
    )
    .center(MARK)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().brand_primary.into()),
        border: border::rounded(MARK / 2.0),
        ..container::Style::default()
    });
    let pill = container(
        text(GATE_PILL)
            .size(PILL_SIZE)
            .line_height(Pixels(PILL_LINE))
            .font(FONT_SANS_SEMIBOLD),
    )
    .padding([spacing.s2, spacing.s3])
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_secondary.into()),
        border: border::rounded(theme.tokens().radii.sm)
            .width(1.0)
            .color(theme.colors().background_modifier_accent),
        text_color: Some(theme.colors().text_primary),
        ..container::Style::default()
    });
    let panel = column![
        mark,
        pill,
        text(GATE_TITLE)
            .size(HEADLINE_SIZE)
            .line_height(1.3)
            .font(FONT_SANS_BOLD)
            .align_x(Center),
        text(GATE_TEXT)
            .size(SUPPORTING_SIZE)
            .line_height(1.4)
            .align_x(Center)
            .style(palette::text::secondary),
        buttons::primary(GATE_BUTTON)
            .width(iced::Length::Shrink)
            .on_press(Message::OpenSettings),
    ]
    .spacing(spacing.s4)
    .align_x(Center)
    .max_width(GATE_WIDTH);
    container(panel)
        .center_x(Fill)
        .center_y(GATE_MIN_HEIGHT)
        .padding([spacing.s8, spacing.s4])
        .into()
}

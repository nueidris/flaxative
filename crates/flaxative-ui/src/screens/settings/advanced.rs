//! Advanced → Experimental: switches of the native client that the original does not have
//! because it does not need them. For now one: end-to-end encrypted voice (Voice spec §8),
//! off until the native client's encrypted frames are verified against the original's.
//! Then, after the media and chat sections, "Updates" (Text chat 73): the version, the
//! update channel, the manual check and "Install updates automatically when quitting"
//! ([`updates_view`]). Under the version (or a development build's notice), the folder the
//! app is installed in with "Open folder" (#614): the original runs from wherever its
//! installer put it and has no such line, but Flaxative's Windows Setup.exe installs into
//! `%LocalAppData%\Flaxative\current`, which nothing else tells the user. Under "Check for
//! updates", "What's new" ([`whats_new_view`]): the changelog lines of an offered update, or
//! of the version running behind an expander (the original has no such list). The rest of the
//! Advanced tab is the parity long tail's.

use flaxative_core::App;
use flaxative_core::selectors::{ChangeLine, UpdateSettingsModel, WhatsNew};
use flaxative_core::update::UpdateAction;
use flaxative_core::voice::VoiceSettingChange;
use fluxer_proto::update::Channel;
use iced::widget::{button as iced_button, column, row, text};
use iced::{Center, Fill, Pixels};

use super::{Choice, Message, section, switch};
use crate::Element;
use crate::app::TITLE as PRODUCT;
use crate::widgets::button;

/// The section's heading.
pub const EXPERIMENTAL: &str = "Experimental";
/// What the section says about itself.
pub const EXPERIMENTAL_DESCRIPTION: &str =
    "Features of this client that are not finished. They may not work with other clients.";
/// The end-to-end encryption switch.
pub const E2EE_LABEL: &str = "End-to-end encrypted voice";
/// What the switch does, under it.
pub const E2EE_DESCRIPTION: &str = "Join voice channels that require end-to-end encryption. \
     Whether others hear you has not been verified with the other Fluxer apps. Changing this \
     reconnects to the server.";
/// The optional location-tab strip is experimental, matching the upstream stable default.
pub const LOCATION_TABS_LABEL: &str = "Location tabs";
pub const LOCATION_TABS_DESCRIPTION: &str = "Show tabs for saved channels, with grouping and split view. This experimental feature is off by default.";

/// What the Experimental section shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExperimentalModel {
    /// The end-to-end encrypted voice switch.
    pub e2ee: bool,
    /// Whether the optional native location-tab strip is enabled.
    pub location_tabs: bool,
}

/// The switches as the voice settings have them.
#[must_use]
pub fn model(app: &App) -> ExperimentalModel {
    ExperimentalModel {
        e2ee: app.machine.voice.settings.experimental_e2ee,
        location_tabs: app.machine.settings.as_ref().is_some_and(|settings| settings.desktop_tabs.enabled),
    }
}

/// The store's action for the end-to-end encryption switch.
#[must_use]
pub fn e2ee_change(on: bool) -> VoiceSettingChange {
    VoiceSettingChange::ExperimentalE2ee(on)
}

/// Draws the Experimental section.
pub fn view<'a>(model: &ExperimentalModel) -> Element<'a, Message> {
    let content = column![
        switch(E2EE_LABEL, model.e2ee, Message::ExperimentalE2eeToggled),
        super::body_text(E2EE_DESCRIPTION),
        switch(LOCATION_TABS_LABEL, model.location_tabs, Message::LocationTabsToggled),
        super::body_text(LOCATION_TABS_DESCRIPTION),
    ]
    .spacing(crate::theme::DARK.spacing.s2);
    section(
        EXPERIMENTAL,
        Some(EXPERIMENTAL_DESCRIPTION),
        Some(content.into()),
    )
}

/// Advanced → "Updates" (Text chat 73, update §6.2), where the original keeps
/// `AutomaticUpdatesControl`.
pub const UPDATES: &str = "Updates";
/// A development build's only text (the original's "Development build" modal, update §4.6).
pub const DEV_BUILD_NOTICE: &str = "This is a development build. It does not update itself.";
/// The channel dropdown's label.
pub const UPDATE_CHANNEL: &str = "Update channel";
/// The switch; on is `UpdateSettings::automatic` (the original's "Disable automatic updates",
/// inverted).
pub const INSTALL_ON_QUIT: &str = "Install updates automatically when quitting";
/// The manual check.
pub const CHECK_FOR_UPDATES: &str = "Check for updates";
/// "Check for updates" on one line.
const CHECK_BUTTON_WIDTH: f32 = 148.0;
/// What the stable entry says while `stable.json` is not published.
pub const NO_STABLE_YET: &str = "No stable release yet";
/// The install location's label.
pub const INSTALL_LOCATION: &str = "Install location";
/// The button that opens the install location in the file manager.
pub const OPEN_FOLDER: &str = "Open folder";
/// "Open folder" on one line, as wide as "Check for updates".
const OPEN_FOLDER_WIDTH: f32 = CHECK_BUTTON_WIDTH;
/// What each channel is.
pub const NIGHTLY_DESCRIPTION: &str = "Every build that passes CI. Changes often and may break.";
pub const STABLE_DESCRIPTION: &str = "Releases marked stable by hand.";

/// What the Updates section shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdatesContent {
    /// A development build: this text only.
    DevelopmentBuild(&'static str),
    Controls(UpdatesControls),
}

/// The Updates section of a release build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdatesControls {
    /// "Current version 2026.1113.412 (Nightly)".
    pub version_line: String,
    /// Nightly, then Stable (disabled while unpublished).
    pub channels: Vec<Choice<Channel>>,
    pub channel: Channel,
    /// What the followed channel is.
    pub channel_description: &'static str,
    /// What the last check found, beside "Check for updates".
    pub status_line: Option<String>,
    pub check_enabled: bool,
    /// The install-on-quit switch.
    pub automatic: bool,
    pub automatic_help: String,
    /// "What's new" under "Check for updates".
    pub whats_new: Option<WhatsNew>,
}

/// What the Updates section shows for `model`.
#[must_use]
pub fn updates_content(model: &UpdateSettingsModel) -> UpdatesContent {
    if model.development_build {
        return UpdatesContent::DevelopmentBuild(DEV_BUILD_NOTICE);
    }
    let stable_unpublished = model.stable_published == Some(false);
    let channels = vec![
        Choice::new(Channel::Nightly, "Nightly"),
        Choice::new(
            Channel::Stable,
            if stable_unpublished {
                format!("Stable ({NO_STABLE_YET})")
            } else {
                "Stable".to_owned()
            },
        )
        .disabled(stable_unpublished),
    ];
    UpdatesContent::Controls(UpdatesControls {
        version_line: model.version_line.clone(),
        channels,
        channel: model.channel,
        channel_description: match model.channel {
            Channel::Nightly => NIGHTLY_DESCRIPTION,
            Channel::Stable => STABLE_DESCRIPTION,
        },
        status_line: model.status_line.clone(),
        check_enabled: model.check_enabled,
        automatic: model.automatic,
        automatic_help: format!(
            "Updates download in the background and install when you quit {PRODUCT}. Off: \
             they download and install only when you click the update button."
        ),
        whats_new: model.whats_new.clone(),
    })
}

/// What the store hears of an Updates control; `None` for the stable entry while it is
/// disabled.
#[must_use]
pub fn update_action(action: UpdateAction, app: &App) -> Option<UpdateAction> {
    let disabled = matches!(action, UpdateAction::SetChannel(Channel::Stable))
        && app.machine.update.stable_published == Some(false);
    (!disabled).then_some(action)
}

/// "Install location" over the folder, "Open folder" beside them (#614).
fn install_location_view<'a>(location: &str) -> Element<'a, Message> {
    let spacing = crate::theme::DARK.spacing;
    let lines = column![
        super::body_text(INSTALL_LOCATION),
        text(location.to_owned())
            .size(super::BODY_SIZE)
            .line_height(Pixels(super::BODY_LINE_HEIGHT)),
    ]
    .spacing(spacing.s1)
    .width(Fill);
    row![
        lines,
        button::secondary(OPEN_FOLDER)
            .width(OPEN_FOLDER_WIDTH)
            .on_press(Message::Update(UpdateAction::OpenInstallLocation)),
    ]
    .spacing(spacing.s3)
    .align_y(Center)
    .into()
}

/// A text button in `--text-link`, 14 px: the "What's new" toggles and issue numbers.
fn text_link<'a>(label: String, message: Message) -> Element<'a, Message> {
    iced_button(
        text(label)
            .size(super::BODY_SIZE)
            .line_height(Pixels(super::BODY_LINE_HEIGHT)),
    )
    .padding(0)
    .style(|theme: &crate::theme::Theme, status| {
        let colors = theme.colors();
        iced_button::Style {
            background: None,
            text_color: match status {
                iced_button::Status::Hovered | iced_button::Status::Pressed => colors.text_primary,
                iced_button::Status::Active | iced_button::Status::Disabled => colors.text_link,
            },
            ..iced_button::Style::default()
        }
    })
    .on_press(message)
    .into()
}

/// One changelog line: a bullet, the text (a highlight in `--text-primary` semibold, the rest
/// in `--text-secondary`), the issue number at the end as a link to its page.
fn change_line<'a>(line: &ChangeLine) -> Element<'a, Message> {
    // A word longer than the line (a URL, a hash) breaks where the line ends.
    let body = text(line.text.clone())
        .size(super::BODY_SIZE)
        .line_height(Pixels(super::BODY_LINE_HEIGHT))
        .wrapping(text::Wrapping::WordOrGlyph)
        .width(Fill);
    let body = if line.highlight {
        body.font(crate::theme::fonts::FONT_SANS_SEMIBOLD)
            .style(crate::theme::palette::text::default)
    } else {
        body.style(crate::theme::palette::text::secondary)
    };
    row![super::body_text("•"), body]
        .push(line.issue.map(|issue| {
            text_link(
                format!("#{issue}"),
                Message::Update(UpdateAction::OpenIssue(issue)),
            )
        }))
        .spacing(crate::theme::DARK.spacing.s2)
        .into()
}

/// "What's new": the title (a label, or the expander's button when up to date), the lines,
/// "Show all changes" / "Show fewer changes".
pub fn whats_new_view<'a>(model: &WhatsNew) -> Element<'a, Message> {
    let spacing = crate::theme::DARK.spacing;
    let title: Element<'a, Message> = if model.expander {
        text_link(
            model.title.clone(),
            Message::Update(UpdateAction::ShowAllChanges(!model.expanded)),
        )
    } else {
        text(model.title.clone())
            .size(super::BODY_SIZE)
            .line_height(Pixels(super::BODY_LINE_HEIGHT))
            .font(crate::theme::fonts::FONT_SANS_SEMIBOLD)
            .style(crate::theme::palette::text::default)
            .into()
    };
    let lines = column(model.lines.iter().map(change_line)).spacing(spacing.s1);
    column![title]
        .push((!model.lines.is_empty()).then_some(lines))
        .push(model.toggle.map(|(label, all)| {
            text_link(
                label.to_owned(),
                Message::Update(UpdateAction::ShowAllChanges(all)),
            )
        }))
        .spacing(spacing.s2)
        .into()
}

/// Draws the Updates section.
pub fn updates_view<'a>(model: &UpdateSettingsModel) -> Element<'a, Message> {
    let spacing = crate::theme::DARK.spacing;
    let location = model.install_location.as_deref().map(install_location_view);
    let content: Element<'a, Message> = match updates_content(model) {
        UpdatesContent::DevelopmentBuild(notice) => column![super::body_text(notice)]
            .push(location)
            .spacing(spacing.s4)
            .into(),
        UpdatesContent::Controls(controls) => {
            let channel = column![
                super::labelled_value(
                    UPDATE_CHANNEL,
                    super::dropdown(&controls.channels, &controls.channel, 240.0, |channel| {
                        Message::Update(UpdateAction::SetChannel(channel))
                    }),
                ),
                super::body_text(controls.channel_description),
            ]
            .spacing(spacing.s2);
            let check = row![
                // Wide enough for its label on one line (the shared button is 96 px).
                button::secondary(CHECK_FOR_UPDATES)
                    .width(CHECK_BUTTON_WIDTH)
                    .on_press_maybe(
                        controls
                            .check_enabled
                            .then_some(Message::Update(UpdateAction::CheckNow)),
                    ),
            ]
            .push(
                button::secondary("Aurora releases")
                    .on_press(Message::Update(UpdateAction::OpenReleases)),
            )
            .push(controls.status_line.as_deref().map(super::body_text))
            .spacing(spacing.s3)
            .align_y(Center);
            let automatic = column![
                super::switch(INSTALL_ON_QUIT, controls.automatic, |on| {
                    Message::Update(UpdateAction::SetAutomatic(on))
                }),
                super::body_text(&controls.automatic_help),
            ]
            .spacing(spacing.s2);
            column![super::body_text(&controls.version_line)]
                .push(location)
                .push(channel)
                .push(check)
                .push(controls.whats_new.as_ref().map(whats_new_view))
                .push(automatic)
                .spacing(spacing.s4)
                .into()
        }
    };
    section(UPDATES, None, Some(content))
}

// --- The Advanced rows of Settings spec §12 (Settings plan Task 20) -----------------------

/// The Appearance section's heading (`LOOK_AND_FEEL_DESCRIPTOR`,
/// `UserMessageDescriptors.ts:437-438`).
pub const APPEARANCE: &str = "Appearance";
/// `KEYBOARD_HINTS_DESCRIPTOR` (`SharedDescriptors.ts:30-31`).
pub const KEYBOARD_HINTS: &str = "Keyboard hints";
/// `CHOOSE_WHETHER_TOOLTIPS_SHOW_KEYBOARD_SHORTCUT_HINTS_DESCRIPTOR` (`AppearanceIndex.ts`).
pub const KEYBOARD_HINTS_DESCRIPTION: &str = "Keybind hints in tooltips";
/// `VOICE_CHANNEL_JOIN_BEHAVIOR_DESCRIPTOR` (`AppearanceIndex.ts:27-30`).
pub const VOICE_JOIN_BEHAVIOR: &str = "Voice channel join behavior";
/// `CHOOSE_WHETHER_JOINING_A_COMMUNITY_VOICE_CHANNEL_ASKS_DESCRIPTOR` (`AppearanceIndex.ts:
/// 36-39`).
pub const VOICE_JOIN_BEHAVIOR_DESCRIPTION: &str =
    "Confirmation or double-click for community voice joins";
/// `REQUIRE_DOUBLE_CLICK_TO_JOIN_VOICE_DESCRIPTOR` (`AdvancedAppearanceControls.tsx:25-26`).
pub const REQUIRE_DOUBLE_CLICK: &str = "Require double-click to join voice channels";
/// `CONFIRM_BEFORE_JOINING_VOICE_CHANNELS_DESCRIPTOR` (`UserMessageDescriptors.ts:372-373`).
pub const CONFIRM_BEFORE_JOINING: &str = "Confirm before joining voice channels";
/// The canonical advanced accessibility category and its desktop scrolling control.
pub const ACCESSIBILITY: &str = "Accessibility";
pub const SMOOTH_SCROLLING: &str = "Smooth scrolling";
pub const SMOOTH_SCROLLING_DESCRIPTION: &str =
    "Glide mouse-wheel steps instead of jumping. Reduce motion overrides this setting. Changes apply immediately.";
/// The Developer section's heading (`DEVELOPER_DESCRIPTOR`, `UserMessageDescriptors.ts:
/// 457-458`).
pub const DEVELOPER: &str = "Developer";
/// `DEVELOPER_MODE_DESCRIPTOR` (`SharedDescriptors.ts:515-516`).
pub const DEVELOPER_MODE: &str = "Developer mode";
/// The account-synced Favorites rail control.
pub const ENABLE_FAVORITES: &str = "Enable favorites";
/// `ENABLE_DEVELOPER_MODE_DESCRIPTOR` (`UserMessageDescriptors.ts:417-418`), the row's
/// description (`ClientDeveloperSettingsIndex.ts:23`).
pub const DEVELOPER_MODE_DESCRIPTION: &str = "Enable developer mode";

/// The Advanced row sections: Appearance after Experimental, Accessibility before media/chat,
/// and Developer after Chat (the original's category order, `AdvancedSettingsCategories.ts:24-35`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowsSection {
    /// "Keyboard hints" and "Voice channel join behavior".
    Appearance(AppearanceRows),
    Accessibility { smooth_scrolling: bool, writable: bool },
    /// "Developer mode".
    Developer { developer_mode: bool },
}

/// The Appearance section's switches as the account has them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppearanceRows {
    /// On unless `hide_keyboard_hints` (`HideKeyboardHintsControl` inverts it).
    pub keyboard_hints: bool,
    pub require_double_click: bool,
    /// Account-synced visibility of the Favorites rail entry.
    pub show_favorites: bool,
    pub favorites_writable: bool,
    /// "Confirm before joining voice channels": off and disabled while a double click is
    /// required (`settings::accessibility::confirm_join_switch`).
    pub confirm_join: bool,
    pub confirm_join_disabled: bool,
}

/// A switch of those sections.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowMessage {
    KeyboardHints(bool),
    RequireDoubleClick(bool),
    ShowFavorites(bool),
    ConfirmBeforeJoining(bool),
    DeveloperMode(bool),
    SmoothScrolling(bool),
}

/// The Appearance section.
#[must_use]
pub fn appearance_rows(app: &App) -> RowsSection {
    let values = flaxative_core::selectors::settings_pages::accessibility(app);
    let (confirm_join, confirm_join_disabled) =
        flaxative_core::settings::accessibility::confirm_join_switch(&values);
    RowsSection::Appearance(AppearanceRows {
        keyboard_hints: !values.hide_keyboard_hints,
        require_double_click: values.voice_channel_join_requires_double_click,
        show_favorites: values.show_favorites,
        favorites_writable: app.user_settings.queue.prefs().is_some(),
        confirm_join,
        confirm_join_disabled,
    })
}

/// The desktop control's stored value, not the effective motion policy.
#[must_use]
pub fn accessibility_rows(app: &App) -> RowsSection {
    RowsSection::Accessibility {
        smooth_scrolling: flaxative_core::selectors::settings_pages::accessibility_local(app)
            .smooth_scrolling,
        writable: app.machine.settings.is_some(),
    }
}

/// The Developer section.
#[must_use]
pub fn developer_rows(app: &App) -> RowsSection {
    RowsSection::Developer {
        developer_mode: app.user_settings.developer_mode(),
    }
}

/// The store's action for a switch: a local preference, a synced-preferences write, or the account's
/// `developer_mode`, using the existing local or account settings action.
#[must_use]
pub fn row_action(message: RowMessage) -> flaxative_core::UserAction {
    use flaxative_core::settings::{PrefsChange, SettingsAction};
    let prefs = |change| SettingsAction::WritePrefs(vec![change]);
    flaxative_core::UserAction::Settings(match message {
        RowMessage::KeyboardHints(on) => prefs(PrefsChange::HideKeyboardHints(!on)),
        RowMessage::RequireDoubleClick(on) => {
            prefs(PrefsChange::VoiceChannelJoinRequiresDoubleClick(on))
        }
        RowMessage::ShowFavorites(on) => prefs(PrefsChange::ShowFavorites(on)),
        RowMessage::ConfirmBeforeJoining(on) => {
            prefs(PrefsChange::ConfirmBeforeJoiningVoiceChannels(on))
        }
        RowMessage::DeveloperMode(on) => flaxative_core::settings::developer_mode_change(on),
        RowMessage::SmoothScrolling(on) => {
            SettingsAction::Local(flaxative_core::settings::LocalChange::SmoothScrolling(on))
        }
    })
}

/// Draws one of the sections.
pub fn rows_view<'a>(section_model: RowsSection) -> Element<'a, Message> {
    use super::advanced_chat::compact_switch;
    use super::voice_video::control_row;
    let spacing = crate::theme::DARK.spacing;
    let message = Message::AdvancedRows;
    match section_model {
        RowsSection::Appearance(rows) => {
            let group = column![
                group_row(
                    REQUIRE_DOUBLE_CLICK,
                    compact_switch(rows.require_double_click, false, move |on| {
                        message(RowMessage::RequireDoubleClick(on))
                    }),
                    false,
                ),
                group_row(
                    CONFIRM_BEFORE_JOINING,
                    compact_switch(rows.confirm_join, rows.confirm_join_disabled, move |on| {
                        message(RowMessage::ConfirmBeforeJoining(on))
                    }),
                    rows.confirm_join_disabled,
                ),
            ]
            .spacing(spacing.s3);
            let content = column![
                control_row(
                    ENABLE_FAVORITES,
                    None,
                    compact_switch(rows.show_favorites, !rows.favorites_writable, move |on| {
                        message(RowMessage::ShowFavorites(on))
                    }),
                ),
                control_row(
                    KEYBOARD_HINTS,
                    Some(KEYBOARD_HINTS_DESCRIPTION),
                    compact_switch(rows.keyboard_hints, false, move |on| {
                        message(RowMessage::KeyboardHints(on))
                    }),
                ),
                column![
                    control_row(
                        VOICE_JOIN_BEHAVIOR,
                        Some(VOICE_JOIN_BEHAVIOR_DESCRIPTION),
                        iced::widget::space().into(),
                    ),
                    group,
                ]
                .spacing(spacing.s3),
            ]
            .spacing(spacing.s4);
            section(APPEARANCE, None, Some(content.into()))
        }
        RowsSection::Accessibility { smooth_scrolling, writable } => section(
            ACCESSIBILITY,
            None,
            Some(control_row(
                SMOOTH_SCROLLING,
                Some(SMOOTH_SCROLLING_DESCRIPTION),
                compact_switch(smooth_scrolling, !writable, move |on| {
                    message(RowMessage::SmoothScrolling(on))
                }),
            )),
        ),
        RowsSection::Developer { developer_mode } => section(
            DEVELOPER,
            None,
            Some(control_row(
                DEVELOPER_MODE,
                Some(DEVELOPER_MODE_DESCRIPTION),
                compact_switch(developer_mode, false, move |on| {
                    message(RowMessage::DeveloperMode(on))
                }),
            )),
        ),
    }
}

/// A `SwitchGroupItem`: its label, the switch at the end; dimmed when disabled.
fn group_row<'a>(
    label: &'static str,
    switch: Element<'a, Message>,
    disabled: bool,
) -> Element<'a, Message> {
    row![
        text(label)
            .size(super::BODY_SIZE)
            .line_height(Pixels(super::BODY_LINE_HEIGHT))
            .width(Fill)
            .style(move |theme: &crate::theme::Theme| text::Style {
                color: disabled.then_some(theme.colors().text_tertiary),
            }),
        switch,
    ]
    .spacing(crate::theme::DARK.spacing.s3)
    .align_y(Center)
    .into()
}

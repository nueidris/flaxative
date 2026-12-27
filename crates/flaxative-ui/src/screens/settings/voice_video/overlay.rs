//! Settings → Voice & video → Overlay (Overlay plan, Task 11; spec §9): the in-game voice
//! overlay's section, after "Audio" and "Video". There is no original to copy (the web app
//! has no overlay), so every string here is new; the rows are the page's existing ones
//! (switch, dropdown, slider, button).
//!
//! - "Show a voice overlay over games", the switch, with its description.
//! - The availability notice (spec §6.4): why no back end can show the overlay, or why it
//!   stopped; "Experimental on GNOME"; on Windows always the exclusive-fullscreen note.
//! - "Position", "Size", "Opacity", "Horizontal offset", "Vertical offset" (#1059), "Display"
//!   (only with two outputs or more), "Show",
//!   "When", "Show myself", "Show camera and stream marks", "Show when someone joins or
//!   leaves", "Show in screen captures" with its description per platform (spec §11).
//! - "Show a preview": the real panel for ten seconds, through `OverlayAction::Preview`.
//! - The shortcut hint: "Toggle with <combo>" or "No shortcut set", and a link to Settings →
//!   Shortcuts.
//!
//! Every control but the switch and the preview is disabled while the overlay is off; a
//! disabled control's message is dropped by [`update`]. The switch cannot be turned on while
//! no back end can show the overlay, and can always be turned off.
//!
//! Keys are never logged: the shortcut hint's `Debug` prints no combo.

use std::fmt;

use flaxative_core::overlay::{
    CaptureExclusion, OFFSET_MAX, OPACITY_MAX, OPACITY_MIN, OverlayAction, OverlayAvailability,
    OverlayBackend, OverlayCorner, OverlayList, OverlaySettingChange, OverlaySettings, OverlaySize,
    ShowWhen,
};
use flaxative_core::shell::ShortcutAction;
use flaxative_core::{App, SettingsTab, UserAction};
use iced::widget::{Column, button, column, pick_list, row, slider, text, toggler};
use iced::{Background, Center, Fill, Pixels};

use super::control_row;
use crate::Element;
use crate::screens::settings::keybinds::combo_caps;
use crate::screens::settings::{BODY_LINE_HEIGHT, BODY_SIZE, Choice, section};
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::{DARK, Theme, palette};

/// The section's heading, as the settings skeleton names it.
pub const TITLE: &str = "Overlay";
/// The main switch.
pub const ENABLE_LABEL: &str = "Show a voice overlay over games";
/// The main switch's description.
pub const ENABLE_DESCRIPTION: &str =
    "A small panel shows who is in your call and who is talking while another app is in front.";
/// The note of the X11 back end through XWayland (spec §18 Q11).
pub const EXPERIMENTAL_NOTE: &str = "Experimental on GNOME";
/// The note on Windows, always (spec §6.3, §9).
pub const FULLSCREEN_NOTE: &str =
    "Not shown over games in exclusive fullscreen. Use borderless or windowed mode.";
/// "Position".
pub const POSITION_LABEL: &str = "Position";
/// "Size".
pub const SIZE_LABEL: &str = "Size";
/// "Opacity".
pub const OPACITY_LABEL: &str = "Opacity";
/// "Horizontal offset" (#1059).
pub const OFFSET_X_LABEL: &str = "Horizontal offset";
/// "Vertical offset" (#1059).
pub const OFFSET_Y_LABEL: &str = "Vertical offset";
/// The offsets' slider step, in logical pixels.
const OFFSET_STEP: u16 = 5;
/// "Display".
pub const DISPLAY_LABEL: &str = "Display";
/// The "Display" entry that lets the back end choose.
pub const AUTOMATIC: &str = "Automatic";
/// "Show".
pub const LIST_LABEL: &str = "Show";
/// "When".
pub const WHEN_LABEL: &str = "When";
/// "Show myself".
pub const SHOW_SELF_LABEL: &str = "Show myself";
/// "Show camera and stream marks".
pub const MEDIA_MARKS_LABEL: &str = "Show camera and stream marks";
/// "Show when someone joins or leaves".
pub const NOTES_LABEL: &str = "Show when someone joins or leaves";
/// "Show in screen captures".
pub const CAPTURES_LABEL: &str = "Show in screen captures";
/// Its description on Windows, where the window is kept out of captures (spec §11).
pub const CAPTURE_WINDOWS_EXCLUDED: &str = flaxative_core::product_text!("When off, the overlay is left out of screenshots, \
     recordings and screen shares, ", "'s and other apps'.");
/// Its description on Windows, where the window cannot be kept out of captures (before
/// Windows 10 2004, or until the back end has said it can).
pub const CAPTURE_WINDOWS_HIDDEN: &str = flaxative_core::product_text!("When off, the overlay hides while you share your \
     screen from ", ". Other apps that record your screen will include it.");
/// Its description on Linux, where nothing keeps a window out of captures (spec §11).
pub const CAPTURE_LINUX: &str = flaxative_core::product_text!("When off, the overlay hides while you share a screen from \
     ", "; on Wayland, during every share, since the system picker does not say whether \
     you chose a screen or a window. When on, it stays, and viewers of a whole-screen share \
     see it; window shares never include it. On Linux, other apps that record your whole \
     screen will include the overlay.");
/// "Show a preview".
pub const PREVIEW_LABEL: &str = "Show a preview";
/// The shortcut hint without a combo (`NO_SHORTCUT_SET_DESCRIPTOR`, as Settings → Shortcuts).
pub const NO_SHORTCUT: &str = crate::screens::settings::keybinds::NO_SHORTCUT;
/// The link of the shortcut hint.
pub const SHORTCUTS_LINK: &str = "Change in Shortcuts";
/// The note under "When" while "Only while a game is running" is chosen and game detection
/// is off: the overlay then behaves as "Only while Flaxative is not focused" (Game activity
/// spec §11).
pub const NEEDS_DETECTION_NOTE: &str = "Needs game detection (Privacy & safety → Game activity)";

/// `controlWidth="small"` of `CompactComboboxRow`, as the video section's dropdowns; the
/// longer "When" entries get more room.
const DROPDOWN_WIDTH: f32 = 160.0;
const WIDE_DROPDOWN_WIDTH: f32 = 280.0;
/// The notes under the switch: `.frameRateNote`'s 13 px.
const NOTE_SIZE: f32 = 13.0;

/// What the user did in the overlay section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// A control changed a setting (the switch included).
    Set(OverlaySettingChange),
    /// "Show a preview".
    Preview,
    /// The shortcut hint's link: Settings → Shortcuts.
    OpenShortcuts,
}

/// Which description and notes the section shows: the back end's platform, else the one
/// the client was built for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Windows,
    /// Wayland or X11.
    Linux,
}

impl Platform {
    /// The platform the client was built for.
    #[must_use]
    pub const fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else {
            Self::Linux
        }
    }

    /// The back end's platform when one is ready, else [`Platform::current`].
    #[must_use]
    pub const fn of(availability: &OverlayAvailability) -> Self {
        match availability {
            OverlayAvailability::Ready {
                backend: OverlayBackend::Windows,
                ..
            } => Self::Windows,
            OverlayAvailability::Ready {
                backend: OverlayBackend::LayerShell | OverlayBackend::X11,
                ..
            } => Self::Linux,
            _ => Self::current(),
        }
    }
}

/// The shortcut hint: "Toggle with <combo>" or "No shortcut set". Its `Debug` prints no
/// key.
#[derive(Clone, PartialEq, Eq)]
pub struct ShortcutHint {
    pub text: String,
}

impl fmt::Debug for ShortcutHint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ShortcutHint(…)")
    }
}

/// What the overlay section shows.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "the section's switches and states, one field each"
)]
pub struct OverlayModel {
    /// "Show a voice overlay over games".
    pub enabled: bool,
    /// The switch can be flipped: always to turn it off, to turn it on only while a back end
    /// may show it.
    pub switch_enabled: bool,
    /// The other controls can be used: the overlay is on.
    pub controls_enabled: bool,
    /// "Show a preview" can be pressed: no reason says the overlay cannot be shown.
    pub preview_enabled: bool,
    /// Why the overlay is not shown (spec §6.4), or why it stopped.
    pub notice: Option<String>,
    /// "Experimental on GNOME".
    pub experimental: bool,
    /// The exclusive-fullscreen note (Windows).
    pub fullscreen_note: bool,
    /// "Position".
    pub corners: Vec<Choice<OverlayCorner>>,
    pub corner: OverlayCorner,
    /// "Size".
    pub sizes: Vec<Choice<OverlaySize>>,
    pub size: OverlaySize,
    /// "Opacity", in percent.
    pub opacity: u8,
    /// "Horizontal offset" and "Vertical offset", in logical pixels.
    pub offset_x: u16,
    pub offset_y: u16,
    /// "Display": "Automatic" and the outputs; `None` (hidden) with fewer than two.
    pub displays: Option<Vec<Choice<Option<String>>>>,
    /// The chosen output; `None` is "Automatic".
    pub output: Option<String>,
    /// "Show".
    pub lists: Vec<Choice<OverlayList>>,
    pub list: OverlayList,
    /// "When".
    pub whens: Vec<Choice<ShowWhen>>,
    pub show_when: ShowWhen,
    /// The note under "When": "Only while a game is running" is chosen and game detection
    /// is off (Game activity spec §11).
    pub when_note: Option<&'static str>,
    /// "Show myself".
    pub show_self: bool,
    /// "Show camera and stream marks".
    pub media_marks: bool,
    /// "Show when someone joins or leaves".
    pub join_leave_notes: bool,
    /// "Show in screen captures".
    pub in_captures: bool,
    /// Its description, per platform (spec §11).
    pub capture_description: &'static str,
    /// The platform the notes and descriptions are for.
    pub platform: Platform,
    /// "Toggle with <combo>" or "No shortcut set".
    pub shortcut: ShortcutHint,
}

/// The label of a corner.
#[must_use]
pub const fn corner_label(corner: OverlayCorner) -> &'static str {
    match corner {
        OverlayCorner::TopLeft => "Top left",
        OverlayCorner::TopRight => "Top right",
        OverlayCorner::BottomLeft => "Bottom left",
        OverlayCorner::BottomRight => "Bottom right",
    }
}

/// The label of a size.
#[must_use]
pub const fn size_label(size: OverlaySize) -> &'static str {
    match size {
        OverlaySize::Small => "Small",
        OverlaySize::Medium => "Medium",
        OverlaySize::Large => "Large",
    }
}

/// The label of a "Show" choice.
#[must_use]
pub const fn list_label(list: OverlayList) -> &'static str {
    match list {
        OverlayList::Everyone => "Everyone in the call",
        OverlayList::SpeakingOnly => "Only people speaking",
    }
}

/// The label of a "When" choice.
#[must_use]
pub const fn when_label(when: ShowWhen) -> &'static str {
    match when {
        ShowWhen::Unfocused => flaxative_core::product_text!("Only while ", " is not focused"),
        ShowWhen::Always => "Whenever I am in a call",
        ShowWhen::GameRunning => "Only while a game is running",
    }
}

/// The overlay's settings in the store; the defaults before the startup load.
fn settings_of(app: &App) -> OverlaySettings {
    app.machine
        .settings
        .as_ref()
        .map(|settings| (*settings.overlay).clone())
        .unwrap_or_default()
}

/// What the availability notice says, if anything.
fn notice(availability: &OverlayAvailability) -> Option<String> {
    match availability {
        OverlayAvailability::Unavailable(reason) => Some(reason.sentence().to_owned()),
        OverlayAvailability::Failed(reason) => Some(format!(
            "The overlay stopped after an error: {reason}. Turn it off and on again to retry."
        )),
        OverlayAvailability::Unknown | OverlayAvailability::Ready { .. } => None,
    }
}

/// The description of "Show in screen captures" (spec §11).
const fn capture_description(
    platform: Platform,
    availability: &OverlayAvailability,
) -> &'static str {
    match (platform, availability) {
        (
            Platform::Windows,
            OverlayAvailability::Ready {
                exclusion: CaptureExclusion::Excluded,
                ..
            },
        ) => CAPTURE_WINDOWS_EXCLUDED,
        (Platform::Windows, _) => CAPTURE_WINDOWS_HIDDEN,
        (Platform::Linux, _) => CAPTURE_LINUX,
    }
}

/// The shortcut hint, from "Toggle voice overlay"'s first combo.
fn shortcut_hint(app: &App) -> ShortcutHint {
    let combos = app
        .machine
        .shell
        .keybinds
        .effective(ShortcutAction::ToggleOverlay);
    let text = combos.first().map_or_else(
        || NO_SHORTCUT.to_owned(),
        |combo| format!("Toggle with {}", combo_caps(combo).join("+")),
    );
    ShortcutHint { text }
}

/// Computes the overlay section from the store, for the platform its back end runs on.
#[must_use]
pub fn model(app: &App) -> OverlayModel {
    model_for(app, Platform::of(&app.machine.overlay.availability))
}

/// [`model`] for `platform` (the notes and descriptions of another OS, for its screenshot).
#[must_use]
pub fn model_for(app: &App, platform: Platform) -> OverlayModel {
    let settings = settings_of(app);
    let availability = &app.machine.overlay.availability;
    let blocked = matches!(availability, OverlayAvailability::Unavailable(_));
    let outputs = &app.machine.overlay.outputs;
    let displays = (outputs.len() >= 2).then(|| {
        let mut displays = vec![Choice::new(None, AUTOMATIC)];
        displays.extend(
            outputs
                .iter()
                .map(|output| Choice::new(Some(output.name.clone()), output.name.clone())),
        );
        // A display chosen before and not connected now stays listed.
        if let Some(chosen) = &settings.output
            && !outputs.iter().any(|output| output.name == *chosen)
        {
            displays.push(Choice::new(Some(chosen.clone()), chosen.clone()));
        }
        displays
    });
    OverlayModel {
        enabled: settings.enabled,
        switch_enabled: settings.enabled || !blocked,
        controls_enabled: settings.enabled,
        preview_enabled: !blocked,
        notice: notice(availability),
        experimental: matches!(
            availability,
            OverlayAvailability::Ready {
                experimental: true,
                ..
            }
        ),
        fullscreen_note: platform == Platform::Windows,
        corners: OverlayCorner::ALL
            .into_iter()
            .map(|corner| Choice::new(corner, corner_label(corner)))
            .collect(),
        corner: settings.corner,
        sizes: OverlaySize::ALL
            .into_iter()
            .map(|size| Choice::new(size, size_label(size)))
            .collect(),
        size: settings.size,
        opacity: settings.opacity,
        offset_x: settings.offset_x,
        offset_y: settings.offset_y,
        displays,
        output: settings.output.clone(),
        lists: OverlayList::ALL
            .into_iter()
            .map(|list| Choice::new(list, list_label(list)))
            .collect(),
        list: settings.list,
        whens: ShowWhen::ALL
            .into_iter()
            .map(|when| Choice::new(when, when_label(when)))
            .collect(),
        show_when: settings.show_when,
        when_note: (settings.show_when == ShowWhen::GameRunning
            && !flaxative_core::games::detecting(
                app.machine
                    .settings
                    .as_ref()
                    .map(|settings| &*settings.games),
            ))
        .then_some(NEEDS_DETECTION_NOTE),
        show_self: settings.show_self,
        media_marks: settings.media_marks,
        join_leave_notes: settings.join_leave_notes,
        in_captures: settings.in_captures,
        capture_description: capture_description(platform, availability),
        platform,
        shortcut: shortcut_hint(app),
    }
}

/// The store's action for `message`: none for a control that is disabled.
#[must_use]
pub fn update(message: Message, app: &App) -> Option<UserAction> {
    let model = model(app);
    let action = match message {
        Message::Set(OverlaySettingChange::Enabled(on)) => {
            if !model.switch_enabled || (on && !model.preview_enabled) {
                return None;
            }
            OverlayAction::Set(OverlaySettingChange::Enabled(on))
        }
        Message::Set(change) => {
            if !model.controls_enabled {
                return None;
            }
            let change = match change {
                OverlaySettingChange::Opacity(value) => {
                    OverlaySettingChange::Opacity(value.clamp(OPACITY_MIN, OPACITY_MAX))
                }
                OverlaySettingChange::OffsetX(value) => {
                    OverlaySettingChange::OffsetX(value.min(OFFSET_MAX))
                }
                OverlaySettingChange::OffsetY(value) => {
                    OverlaySettingChange::OffsetY(value.min(OFFSET_MAX))
                }
                other => other,
            };
            OverlayAction::Set(change)
        }
        Message::Preview => {
            if !model.preview_enabled {
                return None;
            }
            OverlayAction::Preview
        }
        Message::OpenShortcuts => {
            return Some(UserAction::OpenSettings(Some(SettingsTab::Keybinds)));
        }
    };
    Some(UserAction::Overlay(action))
}

/// Draws the section.
pub fn view<'a>(model: &OverlayModel) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let on = model.controls_enabled;
    let set = |change: fn(bool) -> OverlaySettingChange| move |value| Message::Set(change(value));

    let main = toggler(model.enabled)
        .size(20)
        .on_toggle_maybe(
            model
                .switch_enabled
                .then_some(|value| Message::Set(OverlaySettingChange::Enabled(value))),
        )
        .style(palette::toggler::form);
    let mut group = Column::new().spacing(spacing.s3).push(control_row(
        ENABLE_LABEL,
        Some(ENABLE_DESCRIPTION),
        main.into(),
    ));
    let notes: Vec<&str> = model
        .notice
        .as_deref()
        .into_iter()
        .chain(model.experimental.then_some(EXPERIMENTAL_NOTE))
        .chain(model.fullscreen_note.then_some(FULLSCREEN_NOTE))
        .collect();
    if !notes.is_empty() {
        group = group.push(Column::with_children(notes.into_iter().map(note)).spacing(spacing.s1));
    }

    group = group
        .push(labelled_dropdown(
            POSITION_LABEL,
            &model.corners,
            &model.corner,
            DROPDOWN_WIDTH,
            on,
            |corner| Message::Set(OverlaySettingChange::Corner(corner)),
        ))
        .push(labelled_dropdown(
            SIZE_LABEL,
            &model.sizes,
            &model.size,
            DROPDOWN_WIDTH,
            on,
            |size| Message::Set(OverlaySettingChange::Size(size)),
        ))
        .push(opacity_slider(model.opacity, on))
        .push(offset_slider(
            OFFSET_X_LABEL,
            model.offset_x,
            on,
            OverlaySettingChange::OffsetX,
        ))
        .push(offset_slider(
            OFFSET_Y_LABEL,
            model.offset_y,
            on,
            OverlaySettingChange::OffsetY,
        ));
    if let Some(displays) = &model.displays {
        group = group.push(labelled_dropdown(
            DISPLAY_LABEL,
            displays,
            &model.output,
            DROPDOWN_WIDTH,
            on,
            |output| Message::Set(OverlaySettingChange::Output(output)),
        ));
    }
    group = group
        .push(labelled_dropdown(
            LIST_LABEL,
            &model.lists,
            &model.list,
            WIDE_DROPDOWN_WIDTH,
            on,
            |list| Message::Set(OverlaySettingChange::List(list)),
        ))
        .push(labelled_dropdown(
            WHEN_LABEL,
            &model.whens,
            &model.show_when,
            WIDE_DROPDOWN_WIDTH,
            on,
            |when| Message::Set(OverlaySettingChange::ShowWhen(when)),
        ))
        .push(model.when_note.map(note))
        .push(switch(
            SHOW_SELF_LABEL,
            None,
            model.show_self,
            on,
            set(OverlaySettingChange::ShowSelf),
        ))
        .push(switch(
            MEDIA_MARKS_LABEL,
            None,
            model.media_marks,
            on,
            set(OverlaySettingChange::MediaMarks),
        ))
        .push(switch(
            NOTES_LABEL,
            None,
            model.join_leave_notes,
            on,
            set(OverlaySettingChange::JoinLeaveNotes),
        ))
        .push(switch(
            CAPTURES_LABEL,
            Some(model.capture_description),
            model.in_captures,
            on,
            set(OverlaySettingChange::InCaptures),
        ));

    let preview = button(text(PREVIEW_LABEL).size(BODY_SIZE))
        .on_press_maybe(model.preview_enabled.then_some(Message::Preview))
        .style(palette::button::secondary);
    let link = button(
        text(SHORTCUTS_LINK)
            .size(BODY_SIZE)
            .style(palette::text::link),
    )
    .padding(0)
    .on_press(Message::OpenShortcuts)
    .style(|_theme: &Theme, _status| button::Style::default());
    let hint = row![
        text(model.shortcut.text.clone())
            .size(BODY_SIZE)
            .line_height(Pixels(BODY_LINE_HEIGHT))
            .style(palette::text::secondary),
        link,
    ]
    .spacing(spacing.s2)
    .align_y(Center);
    group = group.push(
        row![preview, iced::widget::space().width(Fill), hint]
            .spacing(spacing.s3)
            .align_y(Center),
    );
    section(TITLE, None, Some(group.into()))
}

/// A note under the switch: 13 px in `--text-primary-muted`, as the video section's.
pub(crate) fn note<'a, M: 'a>(content: &str) -> Element<'a, M> {
    text(content.to_owned())
        .size(NOTE_SIZE)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary_muted),
        })
        .into()
}

/// A switch of the section, disabled (and dimmed) unless `enabled`.
pub(crate) fn switch<'a, M: 'a>(
    label: &str,
    description: Option<&str>,
    value: bool,
    enabled: bool,
    on_toggle: impl Fn(bool) -> M + 'a,
) -> Element<'a, M> {
    // Canonical FormSwitch rows are 44 px tall with a 16 px control gap.
    // Iced sizes the track at twice its height; 22 gives the upstream 44 px width.
    let control = toggler(value)
        .size(22)
        .on_toggle_maybe(enabled.then_some(on_toggle))
        .style(palette::toggler::form);
    super::super::notifications::form_row(label, description, control.into())
}

/// A dropdown row of the section. Disabled, it lists nothing and is drawn dimmed; whatever
/// it sends is dropped by [`update`].
pub(crate) fn labelled_dropdown<'a, T, M>(
    label: &str,
    choices: &[Choice<T>],
    selected: &T,
    width: f32,
    enabled: bool,
    on_pick: impl Fn(T) -> M + 'a,
) -> Element<'a, M>
where
    T: Clone + PartialEq + 'a,
    M: Clone + 'a,
{
    let current = choices
        .iter()
        .find(|choice| choice.value == *selected)
        .cloned();
    let listed = if enabled {
        choices.to_vec()
    } else {
        Vec::new()
    };
    let control = pick_list(listed, current, move |choice: Choice<T>| {
        on_pick(choice.value)
    })
    .text_size(BODY_SIZE)
    .width(width)
    .style(move |theme: &Theme, status| {
        let style = palette::pick_list::default(theme, status);
        if enabled {
            style
        } else {
            iced::widget::pick_list::Style {
                text_color: theme.colors().text_tertiary,
                handle_color: style.handle_color.scale_alpha(0.5),
                ..style
            }
        }
    });
    control_row(label, None, control.into())
}

/// "Opacity": 30–100 %, the value on the right, dimmed while disabled.
fn opacity_slider<'a>(value: u8, enabled: bool) -> Element<'a, Message> {
    let rail = slider(OPACITY_MIN..=OPACITY_MAX, value, |value| {
        Message::Set(OverlaySettingChange::Opacity(value))
    })
    .width(Fill)
    .style(move |theme: &Theme, status| {
        let style = palette::slider::default(theme, status);
        if enabled { style } else { dim_slider(style) }
    });
    labelled_slider(OPACITY_LABEL, rail.into(), format!("{value}%"))
}

/// "Horizontal offset" or "Vertical offset": 0–1000 px from the corner, beyond the margin,
/// the value on the right, dimmed while disabled (#1059).
fn offset_slider<'a>(
    label: &'a str,
    value: u16,
    enabled: bool,
    change: fn(u16) -> OverlaySettingChange,
) -> Element<'a, Message> {
    let rail = slider(0..=OFFSET_MAX, value, move |value| {
        Message::Set(change(value))
    })
    .step(OFFSET_STEP)
    .width(Fill)
    .style(move |theme: &Theme, status| {
        let style = palette::slider::default(theme, status);
        if enabled { style } else { dim_slider(style) }
    });
    labelled_slider(label, rail.into(), format!("{value} px"))
}

/// A slider row: the label above, the rail with the value on its right.
fn labelled_slider<'a>(
    label: &'a str,
    rail: Element<'a, Message>,
    value: String,
) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    column![
        text(label)
            .size(BODY_SIZE)
            .line_height(Pixels(BODY_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM),
        row![
            rail,
            text(value)
                .size(BODY_SIZE)
                .width(64)
                .style(palette::text::secondary),
        ]
        .spacing(spacing.s3)
        .align_y(Center),
    ]
    .spacing(spacing.s2)
    .into()
}

/// A slider at half opacity, as Notifications' disabled master volume.
fn dim_slider(style: slider::Style) -> slider::Style {
    let dim = |background: Background| match background {
        Background::Color(color) => Background::Color(color.scale_alpha(0.5)),
        other => other,
    };
    slider::Style {
        rail: slider::Rail {
            backgrounds: (dim(style.rail.backgrounds.0), dim(style.rail.backgrounds.1)),
            ..style.rail
        },
        handle: slider::Handle {
            background: dim(style.handle.background),
            border_color: style.handle.border_color.scale_alpha(0.5),
            ..style.handle
        },
    }
}

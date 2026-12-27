//! Buttons with the metrics of the web app's `Button`
//! (`fork:fluxer_app/src/features/ui/button/Button.module.css`): 36 px high, 13 px semibold
//! label, 7 × 12 px padding. Colours come from the theme's button styles.
//!
//! Each constructor returns iced's `Button`, so the caller adds `.on_press(..)` (a button
//! without it is disabled and drawn at half opacity, like the web app's) and `.width(..)`.

use iced::widget::{Button, button, text};
use iced::{Center, Length, Padding};

use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::palette;

/// `.button { height: 2.25rem }`.
pub const HEIGHT: f32 = 36.0;
/// `.button { min-width: 4.5rem }`.
pub const MIN_WIDTH: f32 = 72.0;
/// `.button { font-size: 0.8125rem }`.
const LABEL_SIZE: f32 = 13.0;
/// `.button { line-height: 1.125rem }`.
const LABEL_LINE_HEIGHT: f32 = 18.0;
/// `.button { padding: 0.4375rem 0.75rem }`.
const PADDING: Padding = Padding {
    top: 7.0,
    right: 12.0,
    bottom: 7.0,
    left: 12.0,
};

fn label<'a>(label: &str) -> iced::widget::Text<'a, Theme> {
    text(label.to_owned())
        .size(LABEL_SIZE)
        .line_height(iced::Pixels(LABEL_LINE_HEIGHT))
        .font(FONT_SANS_SEMIBOLD)
        .align_x(Center)
        .align_y(Center)
}

fn labelled<'a, Message: 'a>(name: &str) -> Button<'a, Message, Theme> {
    button(label(name).width(Length::Fill))
        .height(HEIGHT)
        .width(MIN_WIDTH)
        .padding(PADDING)
}

/// A form action whose full label determines its width. Use in a wrapping group at narrow
/// widths rather than breaking a long label inside the default fixed 72 px button.
pub fn secondary_fit<'a, Message: 'a>(name: &str) -> Button<'a, Message, Theme> {
    button(label(name).wrapping(iced::widget::text::Wrapping::None))
        .height(HEIGHT)
        .padding(PADDING)
        .clip(true)
        .style(palette::button::secondary)
}

/// The brand-coloured button of a form's main action.
pub fn primary<'a, Message: 'a>(label: &str) -> Button<'a, Message, Theme> {
    labelled(label).style(palette::button::primary)
}

/// The neutral button of a secondary action.
pub fn secondary<'a, Message: 'a>(label: &str) -> Button<'a, Message, Theme> {
    labelled(label).style(palette::button::secondary)
}

/// A text-only button, for the quiet links under a form ("Back to sign-in"): 14 px,
/// `--text-tertiary`, `--text-primary` when hovered.
pub fn link<'a, Message: 'a>(label: &str) -> Button<'a, Message, Theme> {
    button(text(label.to_owned()).size(14.0).align_x(Center))
        .padding(0)
        .style(|theme: &Theme, status| {
            let colors = theme.colors();
            button::Style {
                background: None,
                text_color: match status {
                    button::Status::Hovered | button::Status::Pressed => colors.text_primary,
                    button::Status::Active | button::Status::Disabled => colors.text_tertiary,
                },
                ..button::Style::default()
            }
        })
}

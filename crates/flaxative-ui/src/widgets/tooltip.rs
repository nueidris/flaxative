//! Tooltips with the look of the web app's (`fork:fluxer_app/src/features/ui/tooltip/Tooltip.module.css`):
//! a small bordered card with a 13 px medium label, shown next to the hovered widget.
//!
//! [`tooltip_with_keybind`] is the original's `TooltipWithKeybind`
//! (`features/ui/keybind_hint/KeybindHint.tsx:164-183`): the label over the shortcut's key
//! caps, which "Keyboard hints" (the synced `hide_keyboard_hints`, Settings plan Task 20)
//! leaves out ([`shown_keys`]).

use flaxative_core::theme_css::{Part, States};
use iced::widget::tooltip::Position;
use iced::widget::{Tooltip, container, text, tooltip};
use iced::{Background, Center, Color, Padding, Pixels, border};

use crate::Element;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::{Theme, skin};
use crate::widgets::glass::OnGlass as _;

/// `.tooltip { max-width: 11.875rem }`.
const MAX_WIDTH: f32 = 190.0;
/// `.tooltip { border-radius: 0.5rem }`.
const RADIUS: f32 = 8.0;
/// `.tooltip { font-size: 0.8125rem }`.
const LABEL_SIZE: f32 = 13.0;
/// `.tooltip { line-height: 1.125rem }`.
const LABEL_LINE_HEIGHT: f32 = 18.0;
/// `.tooltipContent { padding: 0.4375rem 0.625rem }`.
const PADDING: Padding = Padding {
    top: 7.0,
    right: 10.0,
    bottom: 7.0,
    left: 10.0,
};
/// Distance between the widget and its tooltip.
const GAP: f32 = 8.0;

/// `content` with a tooltip saying `label` at `position`. An empty label shows no card.
pub fn tooltip_for<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    label: &str,
    position: Position,
) -> Tooltip<'a, Message, Theme> {
    let card: Element<'a, Message> = if label.is_empty() {
        iced::widget::space().into()
    } else {
        container(
            text(label.to_owned())
                .size(LABEL_SIZE)
                .line_height(Pixels(LABEL_LINE_HEIGHT))
                .font(FONT_SANS_MEDIUM)
                .align_x(Center),
        )
        .max_width(MAX_WIDTH)
        .padding(PADDING)
        .style(card_style)
        .on_glass(Part::Tooltip, RADIUS)
    };
    tooltip(content, card, position).gap(GAP).padding(0)
}

/// `content` with a tooltip saying `label` with `below` under it (the guild rail's mute line,
/// Daily use 30), `gap` apart.
pub fn tooltip_with<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    label: &str,
    below: Element<'a, Message>,
    gap: f32,
    position: Position,
) -> Tooltip<'a, Message, Theme> {
    let card = container(
        iced::widget::column![
            text(label.to_owned())
                .size(LABEL_SIZE)
                .line_height(Pixels(LABEL_LINE_HEIGHT))
                .font(FONT_SANS_MEDIUM),
            below,
        ]
        .spacing(gap),
    )
    .max_width(MAX_WIDTH)
    .padding(PADDING)
    .style(card_style)
    .on_glass(Part::Tooltip, RADIUS);
    tooltip(content, card, position).gap(GAP).padding(0)
}

/// A tooltip's label that is a name (a community's, #655): its Unicode emoji drawn as
/// images from `images` (the glyph until loaded), wrapping as the label does. A name without
/// emoji is the plain label.
fn name_label<'a, Message: Clone + 'a>(
    label: &str,
    images: Option<&crate::widgets::emoji::EmojiImages<'_>>,
) -> Element<'a, Message> {
    let has_emoji = crate::widgets::emoji_text::pieces(label, None)
        .iter()
        .any(|piece| matches!(piece, crate::widgets::emoji_text::Piece::Emoji { .. }));
    if !has_emoji {
        return text(label.to_owned())
            .size(LABEL_SIZE)
            .line_height(Pixels(LABEL_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM)
            .align_x(Center)
            .into();
    }
    crate::widgets::emoji_text::flow(
        label,
        images,
        FONT_SANS_MEDIUM,
        LABEL_SIZE,
        LABEL_LINE_HEIGHT,
        None,
    )
    .into()
}

/// [`tooltip_for`] for a name: its emoji drawn as images ([`name_label`]).
pub fn name_tooltip_for<'a, Message: Clone + 'a>(
    content: impl Into<Element<'a, Message>>,
    label: &str,
    images: Option<&crate::widgets::emoji::EmojiImages<'_>>,
    position: Position,
) -> Tooltip<'a, Message, Theme> {
    if label.is_empty() {
        return tooltip_for(content, label, position);
    }
    let card = container(name_label(label, images))
        .max_width(MAX_WIDTH)
        .padding(PADDING)
        .style(name_card_style)
        .on_glass(Part::Tooltip, RADIUS);
    tooltip(content, card, position).gap(GAP).padding(0)
}

/// [`tooltip_with`] for a name: its emoji drawn as images ([`name_label`]).
pub fn name_tooltip_with<'a, Message: Clone + 'a>(
    content: impl Into<Element<'a, Message>>,
    label: &str,
    images: Option<&crate::widgets::emoji::EmojiImages<'_>>,
    below: Element<'a, Message>,
    gap: f32,
    position: Position,
) -> Tooltip<'a, Message, Theme> {
    let card = container(iced::widget::column![name_label(label, images), below].spacing(gap))
        .max_width(MAX_WIDTH)
        .padding(PADDING)
        .style(name_card_style)
        .on_glass(Part::Tooltip, RADIUS);
    tooltip(content, card, position).gap(GAP).padding(0)
}

/// `.keybindHint { gap: 0.125rem }`, `.tooltipContent { gap: 0.375rem }`.
const KEY_GAP: f32 = 2.0;
const HINT_GAP: f32 = 6.0;
/// `.key { min-width: 1.25rem; height: 1.25rem; padding: 0 0.3125rem; border-radius:
/// 0.25rem; font-size: 0.6875rem; font-weight: 600 }`.
const KEY_SIZE: f32 = 20.0;
const KEY_PADDING: f32 = 5.0;
const KEY_RADIUS: f32 = 4.0;
const KEY_TEXT: f32 = 11.0;

/// The key caps a tooltip shows under its label: `keys` unless "Keyboard hints" is off
/// (`hints` false) or there are none (`shouldShowKeybind`).
#[must_use]
pub fn shown_keys<'k>(keys: &'k [&'k str], hints: bool) -> Option<&'k [&'k str]> {
    (hints && !keys.is_empty()).then_some(keys)
}

/// `content` with a tooltip saying `label` over the key caps of `keys` (`None`: the label
/// alone, as [`tooltip_for`]).
pub fn tooltip_with_keybind<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    label: &str,
    keys: Option<&[&str]>,
    position: Position,
) -> Tooltip<'a, Message, Theme> {
    let Some(keys) = keys else {
        return tooltip_for(content, label, position);
    };
    let caps = keys.iter().fold(
        iced::widget::row![].spacing(KEY_GAP).align_y(Center),
        |caps, key| caps.push(key_cap(key)),
    );
    let card = container(
        iced::widget::column![
            text(label.to_owned())
                .size(LABEL_SIZE)
                .line_height(Pixels(LABEL_LINE_HEIGHT))
                .font(FONT_SANS_MEDIUM)
                .align_x(Center),
            caps,
        ]
        .spacing(HINT_GAP)
        .align_x(Center),
    )
    .max_width(MAX_WIDTH)
    .padding(PADDING)
    .style(card_style)
    .on_glass(Part::Tooltip, RADIUS);
    tooltip(content, card, position).gap(GAP).padding(0)
}

/// `.key`: one key cap, upper case, on `--background-secondary` in `--text-secondary`, dark
/// in the light theme ([`crate::theme::palette::keybind_hint`]).
fn key_cap<'a, Message: 'a>(key: &str) -> Element<'a, Message> {
    container(
        text(key.to_uppercase())
            .size(KEY_TEXT)
            .line_height(Pixels(KEY_SIZE))
            .font(FONT_SANS_SEMIBOLD),
    )
    .height(KEY_SIZE)
    .padding(Padding {
        top: 0.0,
        right: KEY_PADDING,
        bottom: 0.0,
        left: KEY_PADDING,
    })
    .center_x(iced::Length::Shrink)
    .style(|theme: &Theme| {
        let (background, text_color) = crate::theme::palette::keybind_hint(theme);
        container::Style {
            background: Some(background.into()),
            text_color: Some(text_color),
            border: border::rounded(KEY_RADIUS),
            ..container::Style::default()
        }
    })
    .into()
}

/// `--tooltip-surface` (`--form-surface-background`, which is `--background-tertiary` in the
/// dark theme) with a `--background-modifier-accent` border.
///
/// The web app's `--tooltip-shadow` is left out: the software renderer does not count a
/// shadow as part of what a widget draws, so it stays on screen after the tooltip is gone.
fn card_style(theme: &Theme) -> container::Style {
    let colors = theme.colors();
    let native = container::Style {
        background: Some(crate::theme::palette::form_surface(theme).into()),
        text_color: Some(colors.text_primary),
        border: border::rounded(RADIUS)
            .width(1)
            .color(colors.background_modifier_accent),
        ..container::Style::default()
    };
    skin::dressed(theme, Part::Tooltip, States::NONE, native)
}

/// Keep rail labels readable even when a theme clears the tooltip surface.
fn name_card_style(theme: &Theme) -> container::Style {
    let mut card = card_style(theme);
    let base = crate::theme::palette::form_surface(theme);
    let mut background = match card.background {
        Some(Background::Color(color)) => color,
        Some(Background::Gradient(_)) => return card,
        None => base,
    };
    background.a = background.a.max(0.9);
    card.background = Some(background.into());
    let foreground = card.text_color.unwrap_or(theme.colors().text_primary);
    let luminance = |color: Color| {
        let [r, g, b, _] = color.into_linear();
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let bg = luminance(skin::over(background, base));
    let fg = luminance(skin::over(foreground, background));
    if (fg.max(bg) + 0.05) / (fg.min(bg) + 0.05) < 4.5 {
        card.text_color = Some(if bg > 0.179 {
            Color::BLACK
        } else {
            Color::WHITE
        });
    }
    card
}

//! The badge after a name (`UserTag`): "BOT" on a bot's account, "Community" on a crossposted
//! copy. `.tag { padding: 0 0.35rem; border-radius: 0.25rem }`, `.tagSm { font-size:
//! 0.625rem; min-height: 0.9375rem }`.

use iced::widget::text::LineHeight;
use iced::widget::{container, text};
use iced::{Padding, Pixels};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::widgets::inline_flow::measure_text;

/// The badge of a bot's account.
pub const BOT: &str = "BOT";
/// `.userTagOffset { margin-inline-start: 0.35rem }`: between a name and its badge.
pub const GAP: f32 = 5.6;
/// `.tagSm { min-height: 0.9375rem }`.
pub const HEIGHT: f32 = 15.0;
const PADDING_X: f32 = 5.6;
const RADIUS: f32 = 4.0;
const SIZE: f32 = 10.0;

/// The badge with `label` in the middle of a line `line` high, at `opacity` (an offline
/// member's row is faded). It starts at a whole pixel: half a pixel would blur its edges.
pub fn view<'a, M: 'a>(label: &str, line: f32, opacity: f32) -> Element<'a, M> {
    let badge = container(
        text(label.to_uppercase())
            .size(SIZE)
            .line_height(LineHeight::Absolute(Pixels(HEIGHT)))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(text::Wrapping::None)
            .style(move |theme: &Theme| text::Style {
                color: Some(theme.colors().brand_primary_fill.scale_alpha(opacity)),
            }),
    )
    .padding(Padding::ZERO.horizontal(PADDING_X))
    .style(move |theme: &Theme| container::Style {
        background: Some(theme.colors().brand_primary.scale_alpha(opacity).into()),
        border: iced::border::rounded(RADIUS),
        ..container::Style::default()
    });
    container(badge)
        .height(line)
        .padding(Padding::ZERO.top(((line - HEIGHT) / 2.0).floor().max(0.0)))
        .into()
}

/// How wide [`view`] draws `label`.
#[must_use]
pub fn width(label: &str) -> f32 {
    measure_text(&label.to_uppercase(), FONT_SANS_SEMIBOLD, SIZE).ceil() + 2.0 * PADDING_X
}

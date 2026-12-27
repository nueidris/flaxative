//! The red "LIVE" pill of somebody who shares their screen
//! (`fork:fluxer_app/src/features/ui/components/LiveBadge.{tsx,module.css}`): at the end of
//! a voice participant's state icons in the sidebar ([`LiveBadgeTone::Default`]) and in a
//! stream tile's HUD ([`LiveBadgeTone::VoiceTile`]), with the tooltip "Screen sharing".

use flaxative_core::theme_css::Part;
use iced::widget::tooltip::Position;
use iced::widget::{container, text};
use iced::{Color, Padding, Pixels, border};

use crate::Element;
use crate::screens::main::call::VOICE_HUD_BORDER;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::palette;
use crate::theme::skin::surface;
use crate::widgets::tooltip::tooltip_for;

/// `.liveBadge { background-color: rgb(220 38 38) }`.
pub const COLOR: Color = palette::voice_call::LIVE_RED;
/// The badge's text: "Live" with `text-transform: uppercase`.
pub const LABEL: &str = "LIVE";
/// `SCREEN_SHARING_DESCRIPTOR`, the badge's tooltip.
pub const TOOLTIP: &str = "Screen sharing";
/// `.liveBadge { font-size: 0.625rem; line-height: 1 }`.
pub(crate) const LABEL_SIZE: f32 = 10.0;
/// `.liveBadge { padding: 0.125rem 0.375rem }`.
pub(crate) const PADDING: Padding = Padding {
    top: 2.0,
    right: 6.0,
    bottom: 2.0,
    left: 6.0,
};
/// `.liveBadgeOnVoiceTile { height: 1.25rem }`.
pub const VOICE_TILE_HEIGHT: f32 = 20.0;
/// `.liveBadgeOnVoiceTile { padding: 0 0.375rem }`.
const VOICE_TILE_PADDING: Padding = Padding {
    top: 0.0,
    right: 6.0,
    bottom: 0.0,
    left: 6.0,
};
/// `.liveBadgeOnVoiceTile { border-radius: 0.4375rem }`.
const VOICE_TILE_RADIUS: f32 = 7.0;
/// `.liveBadgeOnVoiceTile { border: 0.0625rem solid var(--voice-hud-material-border) }`.
const VOICE_TILE_BORDER: f32 = 1.0;

/// Where the badge is drawn (`LiveBadgeProps.tone`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LiveBadgeTone {
    /// The pill of the sidebar's state icons.
    #[default]
    Default,
    /// The HUD of a stream tile: 1.25 rem high, the HUD's border and corners.
    VoiceTile,
}

/// The badge in `tone`, with its tooltip.
pub fn live_badge<'a, Message: 'a>(tone: LiveBadgeTone) -> Element<'a, Message> {
    let label = text(LABEL)
        .size(LABEL_SIZE)
        .line_height(Pixels(LABEL_SIZE))
        .font(FONT_SANS_SEMIBOLD);
    let badge = match tone {
        LiveBadgeTone::Default => {
            container(label)
                .padding(PADDING)
                .style(surface(Part::LiveBadge, |_: &Theme| container::Style {
                    background: Some(COLOR.into()),
                    // `.liveBadge { color: white }`
                    text_color: Some(Color::WHITE),
                    // `border-radius: 624.9375rem`: a pill.
                    border: border::rounded((LABEL_SIZE + PADDING.top + PADDING.bottom) / 2.0),
                    ..container::Style::default()
                }))
        }
        LiveBadgeTone::VoiceTile => container(label)
            .padding(VOICE_TILE_PADDING)
            .center_y(VOICE_TILE_HEIGHT)
            .style(surface(Part::LiveBadge, |_: &Theme| container::Style {
                background: Some(COLOR.into()),
                text_color: Some(Color::WHITE),
                border: border::rounded(VOICE_TILE_RADIUS)
                    .width(VOICE_TILE_BORDER)
                    .color(VOICE_HUD_BORDER),
                ..container::Style::default()
            })),
    };
    tooltip_for(badge, TOOLTIP, Position::Top).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_tones_build() {
        let _: Element<'_, ()> = live_badge(LiveBadgeTone::Default);
        let _: Element<'_, ()> = live_badge(LiveBadgeTone::VoiceTile);
        assert_eq!(LiveBadgeTone::default(), LiveBadgeTone::Default);
    }
}

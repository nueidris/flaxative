//! The bar that replaces the composer (Daily use 37b, spec §3.9): the fork's
//! `feat/channel/components/barriers/BarrierComponents.{tsx,module.css}` (`BarrierBase`): in
//! the composer's box, an icon where the plus button is, the text, and a button ("Unblock",
//! "Follow") or the timeout's countdown on the right.
//!
//! Which barrier stands where is the core's [`composer_barrier`]. Two of its answers draw no
//! bar here: [`Barrier::NoPermission`] keeps the composer, disabled with "You can't send
//! messages in this channel." ([`super::options`]), and [`Barrier::ThreadLocked`] is the
//! thread's own notice, which already takes the composer's place (`threads::notices`).

use flaxative_core::App;
use flaxative_core::selectors::composer::{Barrier, BarrierAction, composer_barrier};
use std::time::Duration;

use fluxer_proto::{Snowflake, Timestamp};
use iced::widget::{Row, button, container, row, svg, text};
use iced::{Fill, Padding, Pixels, border};

use super::{BOX_HEIGHT, BOX_PADDING_Y, Message, UPLOAD_GAP, buttons};
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_MONO, FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::palette;

/// `.icon svg { width: var(--textarea-button-icon-size) }`: 1.375 rem.
const ICON_SIZE: f32 = 22.0;
/// `.message { font-size: 0.875rem; line-height: var(--textarea-line-height) }`.
const MESSAGE_SIZE: f32 = 14.0;
const MESSAGE_LINE_HEIGHT: f32 = 22.0;
/// `Button small` and `.timer`: `--textarea-button-height`, 2 rem.
const CONTROL_HEIGHT: f32 = 32.0;
/// `.timer { border-radius: 0.375rem }`.
const TIMER_RADIUS: f32 = 6.0;
/// `.timer { padding: 0 0.75rem }`.
const TIMER_PADDING_X: f32 = 12.0;

/// What the bar shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BarrierView {
    /// The icon left of the text (`ProhibitIcon`, `InfoIcon`, `TimerIcon`,
    /// `MegaphoneSimpleIcon`, all `weight="fill"`).
    pub icon: IconName,
    pub message: String,
    /// The button on the right: "Unblock" (`Button small`) or "Follow" (`variant="secondary"`).
    pub action: Option<BarrierAction>,
    /// The timeout's "M:SS" on the right (`CountdownTimer`); none once it is over.
    pub countdown: Option<String>,
}

/// The bar over the composer of `channel`; `None` when the composer shows (also while it is
/// only disabled) or the thread's notice stands in its place.
#[must_use]
pub fn model(app: &App, channel: Snowflake) -> Option<BarrierView> {
    let barrier = composer_barrier(app, channel)?;
    let icon = match &barrier {
        Barrier::BlockedUser { .. } => IconName::Prohibit,
        Barrier::SystemDm => IconName::Info,
        Barrier::TimedOut { .. } => IconName::Timer,
        Barrier::AnnouncementFollow { .. } => IconName::MegaphoneSimple,
        Barrier::ThreadLocked | Barrier::NoPermission => return None,
    };
    Some(BarrierView {
        icon,
        message: barrier.message(),
        action: barrier.action(),
        countdown: barrier.countdown(),
    })
}

/// Whether the composer of `channel` takes text: not while a bar stands in its place, the
/// thread's lock notice hides it, or it shows disabled (no SEND_MESSAGES): whatever
/// [`composer_barrier`] answers. A key typed while no text box has the focus, Tab and
/// Ctrl+Shift+U then do nothing there (Daily use 35).
#[must_use]
pub fn takes_text(app: &App, channel: Snowflake) -> bool {
    composer_barrier(app, channel).is_none()
}

/// When the timeout shown over the composer of `channel` ends, while it shows: the shell runs
/// a timer for it then (`CountdownTimer` ticks each second, `BarrierComponents.tsx:103-118`),
/// so that the "M:SS" counts down and the bar lifts at the end. `None` for any other bar.
#[must_use]
pub fn countdown(app: &App, channel: Snowflake) -> Option<Timestamp> {
    match composer_barrier(app, channel)? {
        Barrier::TimedOut { until, .. } => Some(until),
        _ => None,
    }
}

/// How long until the countdown's shown seconds (`remaining_ms` rounded up) change, with
/// `remaining_ms` left: the timer's next wake-up. Zero once it is over.
#[must_use]
pub fn until_next_second(remaining_ms: u64) -> Duration {
    match remaining_ms % 1000 {
        0 if remaining_ms > 0 => Duration::from_secs(1),
        part => Duration::from_millis(part),
    }
}

/// The bar, laid out as the composer is (its margins, box and height), so that the message
/// list keeps its place when one replaces the other.
pub fn view<'a>(model: &BarrierView) -> Element<'a, Message> {
    let icon = container(
        svg(icons::svg(model.icon))
            .width(ICON_SIZE)
            .height(ICON_SIZE)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    )
    .width(buttons::SIZE)
    .height(CONTROL_HEIGHT)
    .center_x(buttons::SIZE)
    .center_y(CONTROL_HEIGHT);
    let message = container(
        text(model.message.clone())
            .size(MESSAGE_SIZE)
            .line_height(Pixels(MESSAGE_LINE_HEIGHT))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    )
    .width(Fill)
    .padding(Padding {
        // `.contentAreaDense`: the text's line sits in the middle of the 2 rem controls.
        top: (CONTROL_HEIGHT - MESSAGE_LINE_HEIGHT) / 2.0,
        ..Padding::ZERO
    });
    let side =
        |content: Element<'a, Message>| container(content).padding([0.0, buttons::SIDE_PADDING]);
    let mut layout: Row<'a, Message, Theme> = row![side(icon.into()), message]
        .spacing(UPLOAD_GAP)
        .padding([BOX_PADDING_Y, 0.0]);
    if let Some(action) = model.action {
        layout = layout.push(side(action_button(action)));
    } else if let Some(countdown) = &model.countdown {
        layout = layout.push(side(timer(countdown)));
    }
    // `.barrierLayout { min-height: var(--textarea-min-height) }`: the padding and one row
    // of controls make the composer's height.
    debug_assert!((BOX_PADDING_Y * 2.0 + CONTROL_HEIGHT - BOX_HEIGHT).abs() < f32::EPSILON);
    container(super::boxed(layout))
        .padding(super::margins())
        .width(Fill)
        .into()
}

/// `Button small`: 2 rem high, 0.375 × 0.625 rem padding; "Follow" is secondary.
fn action_button<'a>(action: BarrierAction) -> Element<'a, Message> {
    button(
        text(action.label())
            .size(13)
            .line_height(Pixels(18.0))
            .font(FONT_SANS_MEDIUM),
    )
    .height(CONTROL_HEIGHT)
    .padding([7, 10])
    .on_press(Message::Barrier(action))
    .style(match action {
        BarrierAction::Unblock { .. } => palette::button::primary,
        BarrierAction::Follow { .. } => palette::button::secondary,
    })
    .into()
}

/// `.timer`: monospace 0.875 rem semibold on `--background-secondary-alt`.
fn timer<'a>(countdown: &str) -> Element<'a, Message> {
    container(
        text(countdown.to_owned())
            .size(14)
            .line_height(Pixels(20.0))
            .font(iced::Font {
                weight: FONT_SANS_SEMIBOLD.weight,
                ..FONT_MONO
            })
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            }),
    )
    .height(CONTROL_HEIGHT)
    .center_y(CONTROL_HEIGHT)
    .padding([0.0, TIMER_PADDING_X])
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_secondary_alt.into()),
        border: border::rounded(TIMER_RADIUS),
        ..container::Style::default()
    })
    .into()
}

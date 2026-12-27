//! What the message list draws around its rows besides the day separators (Text chat spec
//! §3.5 "Dividers", §9.9; `fork:fluxer_app/src/features/channel/components/
//! {ChannelDivider.module.css,NewMessagesBar.tsx,ChannelMessages.{tsx,module.css}}`):
//!
//! - [`new_messages_divider`]: the red line with the "NEW" badge before the first message
//!   that arrived since the user last read the channel (`.unreadContainer`, `.unreadLine`,
//!   `.unreadBadge`);
//! - [`new_messages_bar`]: the banner over the top of the list while the channel is unread,
//!   "{n} new messages since {time}" (a click jumps to the first of them) and "Mark as read"
//!   (`.newMessagesBarBanner`);
//! - [`jump_to_present_bar`]: the pill at the bottom of the list while the loaded messages
//!   do not reach the newest one, "You're viewing older messages" and "Jump to present"
//!   (`.newMessagesBar.messageBottomPill.jumpToPresentBar`).
//!
//! The texts are the desktop ones of the original (`NewMessagesBar` uses the shorter "{n}
//! new since {time}" and "Mark read" only in its mobile layout).

use flaxative_core::theme_css::Part;
use flaxative_core::time::{TimeSettings, format};
use iced::widget::{button, container, row, space, text};
use iced::{Border, Center, Fill, Padding, Pixels, border};
use time::{OffsetDateTime, UtcOffset};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_BOLD, FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::palette;
use crate::theme::skin::surface;
use crate::widgets::glass::OnGlass as _;

/// The badge of the new-messages divider.
pub const NEW: &str = "NEW";
/// `.unreadContainer { height: var(--message-group-spacing) }`: 1rem.
pub const DIVIDER_HEIGHT: f32 = 16.0;
/// `.unreadContainer { padding: 0 var(--divider-size) }`.
const DIVIDER_PADDING_X: f32 = 16.0;
/// `.unreadLine { height: 0.125rem; opacity: 0.4 }`.
const DIVIDER_LINE: f32 = 2.0;
const DIVIDER_LINE_OPACITY: f32 = 0.4;
/// `.unreadBadge { font-size: 0.625rem; padding-inline: 0.5rem; border-radius: 0.1875rem;
/// opacity: 0.9 }`.
const BADGE_TEXT_SIZE: f32 = 10.0;
const BADGE_PADDING_X: f32 = 8.0;
const BADGE_RADIUS: f32 = 3.0;
const BADGE_OPACITY: f32 = 0.9;

/// "Mark as read" (`MARK_AS_READ_DESCRIPTOR`).
pub const MARK_AS_READ: &str = "Mark as read";
/// The visible height of `.newMessagesBarBanner` (2.5rem, of which 0.5rem is above the list).
pub const BANNER_HEIGHT: f32 = 32.0;
/// `.newMessagesBarBanner { inset-inline: 0.5rem }`.
pub const BANNER_INSET: f32 = 8.0;
/// `.newMessagesBarBanner { border-radius: 0 0 0.5rem 0.5rem }`.
const BANNER_RADIUS: f32 = 8.0;
/// `.newMessagesBarBannerText`, `.newMessagesBarBannerAction`: 0.875rem, `padding: 0 0.75rem`.
const BANNER_TEXT_SIZE: f32 = 14.0;
const BANNER_PADDING_X: f32 = 12.0;

/// `YOU_RE_VIEWING_OLDER_MESSAGES_DESCRIPTOR`.
pub const VIEWING_OLDER_MESSAGES: &str = "You're viewing older messages";
/// `JUMP_TO_PRESENT_DESCRIPTOR`.
pub const JUMP_TO_PRESENT: &str = "Jump to present";
/// `.messageBottomPill { bottom: 0.625rem }`.
pub const PILL_MARGIN: f32 = 10.0;
/// `.newMessagesBar { min-height: 2.75rem; padding-block: 0.375rem; padding-inline: 0.875rem
/// 0.5rem; gap: 0.5rem }`.
const PILL_MIN_HEIGHT: f32 = 44.0;
const PILL_PADDING: Padding = Padding {
    top: 6.0,
    right: 8.0,
    bottom: 6.0,
    left: 14.0,
};
const PILL_GAP: f32 = 8.0;
/// `.newMessagesBarText { font-size: 0.875rem; line-height: 1.25 }`.
const PILL_TEXT_SIZE: f32 = 14.0;

/// The new-messages divider: a line in `--status-danger` at 40 % across the row, the "NEW"
/// badge at its end. [`DIVIDER_HEIGHT`] high.
pub fn new_messages_divider<'a, Message: 'a>() -> Element<'a, Message> {
    let line = container(space())
        .width(Fill)
        .height(DIVIDER_LINE)
        .style(|theme: &Theme| container::Style {
            background: Some(
                theme
                    .colors()
                    .status_danger
                    .scale_alpha(DIVIDER_LINE_OPACITY)
                    .into(),
            ),
            ..container::Style::default()
        });
    let badge = container(
        text(NEW)
            .size(BADGE_TEXT_SIZE)
            .font(FONT_SANS_BOLD)
            .line_height(Pixels(DIVIDER_HEIGHT)),
    )
    .height(DIVIDER_HEIGHT)
    .center_y(DIVIDER_HEIGHT)
    .padding(Padding {
        left: BADGE_PADDING_X,
        right: BADGE_PADDING_X,
        ..Padding::ZERO
    })
    .style(|theme: &Theme| container::Style {
        text_color: Some(iced::Color::WHITE),
        background: Some(
            theme
                .colors()
                .status_danger
                .scale_alpha(BADGE_OPACITY)
                .into(),
        ),
        border: border::rounded(BADGE_RADIUS),
        ..container::Style::default()
    });
    container(row![line, badge].align_y(Center))
        .width(Fill)
        .height(DIVIDER_HEIGHT)
        .padding(Padding {
            left: DIVIDER_PADDING_X,
            right: DIVIDER_PADDING_X,
            ..Padding::ZERO
        })
        .into()
}

/// The text of the new-messages bar: "1 new message since …", "{n} new messages since …",
/// with the time the first of them was sent as the original's `getFormattedCompactDateTime`
/// (`11/24/26, 2:30 PM`, or the account's date format: `flaxative_core::time::format`).
#[must_use]
pub fn new_messages_text(
    count: usize,
    since: OffsetDateTime,
    offset: UtcOffset,
    settings: TimeSettings,
) -> String {
    let time = format::compact_date_time(since, offset, settings);
    if count == 1 {
        format!("1 new message since {time}")
    } else {
        format!("{count} new messages since {time}")
    }
}

/// The new-messages bar: `label` (a click sends `on_jump`) on the left, "Mark as read"
/// (`on_mark_read`) on the right, on `--brand-primary`, [`BANNER_HEIGHT`] high.
pub fn new_messages_bar<'a, Message: Clone + 'a>(
    label: String,
    on_jump: Message,
    on_mark_read: Message,
) -> Element<'a, Message> {
    let text_button = |content: Element<'a, Message>, on_press: Message, width| {
        button(container(content).center_y(Fill))
            .height(Fill)
            .width(width)
            .padding(Padding {
                left: BANNER_PADDING_X,
                right: BANNER_PADDING_X,
                ..Padding::ZERO
            })
            .on_press(on_press)
            .style(|theme: &Theme, _| button::Style {
                background: None,
                text_color: theme.colors().brand_primary_fill,
                ..button::Style::default()
            })
    };
    let label = text(label)
        .size(BANNER_TEXT_SIZE)
        .font(FONT_SANS_MEDIUM)
        .wrapping(text::Wrapping::None);
    let action = text(MARK_AS_READ)
        .size(BANNER_TEXT_SIZE)
        .font(FONT_SANS_SEMIBOLD)
        .wrapping(text::Wrapping::None);
    container(
        row![
            text_button(label.into(), on_jump, iced::Length::Fill),
            text_button(action.into(), on_mark_read, iced::Length::Shrink),
        ]
        .height(Fill),
    )
    .width(Fill)
    .height(BANNER_HEIGHT)
    .style(|theme: &Theme| container::Style {
        text_color: Some(theme.colors().brand_primary_fill),
        background: Some(theme.colors().brand_primary.into()),
        border: Border {
            radius: border::Radius {
                top_left: 0.0,
                top_right: 0.0,
                bottom_right: BANNER_RADIUS,
                bottom_left: BANNER_RADIUS,
            },
            ..Border::default()
        },
        ..container::Style::default()
    })
    .into()
}

/// The "Jump to present" pill: "You're viewing older messages" in `--text-secondary`, then
/// the compact primary button, which sends `on_jump`.
pub fn jump_to_present_bar<'a, Message: Clone + 'a>(on_jump: Message) -> Element<'a, Message> {
    let jump = button(
        text(JUMP_TO_PRESENT)
            .size(PILL_TEXT_SIZE)
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(text::Wrapping::None),
    )
    .padding([6, 12])
    .on_press(on_jump)
    .style(|theme: &Theme, status| {
        let style = palette::button::primary(theme, status);
        button::Style {
            border: border::rounded(theme.tokens().radii.full),
            ..style
        }
    });
    container(
        row![
            text(VIEWING_OLDER_MESSAGES)
                .size(PILL_TEXT_SIZE)
                .line_height(1.25)
                .font(FONT_SANS_MEDIUM)
                .wrapping(text::Wrapping::None)
                .style(palette::text::secondary),
            jump,
        ]
        .spacing(PILL_GAP)
        .align_y(Center),
    )
    .padding(PILL_PADDING)
    .height(iced::Length::Shrink)
    .center_y(PILL_MIN_HEIGHT)
    .style(surface(Part::JumpToPresent, |theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            text_color: Some(colors.text_primary),
            // `color-mix(in srgb, var(--background-textarea) 90%, var(--background-tertiary) 10%)`
            background: Some(
                palette::mix(colors.background_textarea, colors.background_tertiary, 10.0).into(),
            ),
            border: Border {
                color: colors.background_modifier_accent.scale_alpha(0.8),
                width: 1.0,
                radius: theme.tokens().radii.full.into(),
            },
            ..container::Style::default()
        }
    }))
    .on_glass(
        Part::JumpToPresent,
        crate::theme::view_theme().tokens().radii.full,
    )
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;

    #[test]
    fn bar_text_counts_and_dates_like_the_original() {
        let since = datetime!(2026-11-09 22:03 UTC);
        assert_eq!(
            new_messages_text(1, since, UtcOffset::UTC, TimeSettings::default()),
            "1 new message since 11/9/26, 10:03 PM"
        );
        assert_eq!(
            new_messages_text(
                12,
                since,
                UtcOffset::from_hms(2, 0, 0).expect("offset"),
                TimeSettings::default()
            ),
            "12 new messages since 11/10/26, 12:03 AM"
        );
    }
}

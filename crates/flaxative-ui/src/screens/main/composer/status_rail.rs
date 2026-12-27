//! The status rail over the composer box (`textarea/InputWrapper.module.css` `.statusRail`,
//! 1.5 rem): who is typing on the left (`TypingUsers.tsx`: the avatars of the first five,
//! 12 px, overlapping, then the line), the slowmode indicator on the right
//! (`SlowmodeIndicator.{tsx,module.css}`).

use flaxative_core::media_urls::default_avatar_index;
use flaxative_core::selectors::composer::Slowmode;
use flaxative_core::selectors::members::display_name;
use flaxative_core::theme_css::Part;
use flaxative_core::{App, Avatar, typing_users};
use fluxer_proto::Snowflake;
use iced::widget::tooltip::Position;
use iced::widget::{container, row, space, svg, text};
use iced::{Center, Fill, Padding, Pixels};

use crate::Element;
use crate::screens::main::media;
use crate::screens::main::threads::notices;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::icons::{self, IconName};
use crate::widgets::avatar;
use crate::widgets::panel::boxed;
use crate::widgets::tooltip::tooltip_for;

/// `--composer-status-row-height`: 1.5 rem.
pub const HEIGHT: f32 = 24.0;
/// `--composer-status-line-height`.
const LINE_HEIGHT: f32 = 18.0;
/// The typing text (`--message-typing-text-font-size`).
const TYPING_TEXT_SIZE: f32 = 11.0;

/// How high the rail is: [`HEIGHT`], and the box a theme draws round the typing line.
///
/// The CSS box belongs inside the status row. Its vertical padding is reserved even while
/// nobody types, so typing never moves the composer or the last message.
#[must_use]
pub fn rail_height() -> f32 {
    let Some(skin) = crate::theme::view_theme().skin() else {
        return HEIGHT;
    };
    let [top, _, bottom, _] = skin.padding(Part::TypingSlot);
    let line = skin.line(Part::TypingSlot);
    HEIGHT + top.unwrap_or_default() + bottom.unwrap_or_default() + 2.0 * line
}

/// The space a theme leaves between the messages panel and the composer's box in `channel`.
///
/// The rail is then the end of the messages panel, which the list keeps free, and the space
/// is under the rail. So the typing line is over neither the last message nor the panel's
/// edge, however small the space is.
#[must_use]
pub fn panel_gap(app: &App, channel: Snowflake) -> Option<f32> {
    crate::theme::view_theme()
        .skin()
        .and_then(|skin| skin.gaps(Part::Chat).1)
        .filter(|_| {
            // A barrier has no status rail, and a thread's notice is over it.
            super::barrier::model(app, channel).is_none() && notices::model(app, channel).is_none()
        })
}

/// `.label { font-size: 0.75rem; line-height: 1rem }`, the clock 12 px.
const SLOWMODE_TEXT_SIZE: f32 = 12.0;
const CLOCK_SIZE: f32 = 12.0;
/// `.container { gap: 0.25rem }`.
const SLOWMODE_GAP: f32 = 4.0;

/// The most names the typing line spells out
/// (`TYPING_ROLLING_MAX_NAMES` in `fork:fluxer_app/src/features/typing/rolling/TypingSendThrottle.ts`).
pub const TYPING_MAX_NAMES: usize = 3;
/// The typing avatars (`<AvatarStack size={12} maxVisible={AVATAR_THRESHOLD}>`,
/// `AVATAR_THRESHOLD = 5` in `TypingUsers.tsx`), #211.
pub const TYPING_AVATAR_SIZE: f32 = 12.0;
pub const TYPING_MAX_AVATARS: usize = 5;
/// `resolveAvatarStackOverlapPx`: `round(-0.35 × size)`, so each avatar starts 8 px after
/// the previous one.
const TYPING_AVATAR_STEP: f32 = 8.0;
/// `.typingIndicator + .typingAvatarContainer, … + .typingText { margin-inline-start:
/// 0.375rem }`, used between the avatars and the line.
const TYPING_AVATAR_GAP: f32 = 6.0;

/// What the typing line says about more people than that
/// (`fork:fluxer_app/src/features/typing/utils/TypingTierText.ts`).
pub const SEVERAL_PEOPLE_ARE_TYPING: &str = "Several people are typing...";

/// The typing line for the people typing, by display name: "Ada is typing...", "Ada and Bob
/// are typing...", "Ada, Bob and Cy are typing...", then [`SEVERAL_PEOPLE_ARE_TYPING`].
/// `None` when nobody is typing.
#[must_use]
pub fn typing_summary(names: &[String]) -> Option<String> {
    match names {
        [] => None,
        [a] => Some(format!("{a} is typing...")),
        [a, b] => Some(format!("{a} and {b} are typing...")),
        [a, b, c] => Some(format!("{a}, {b} and {c} are typing...")),
        _ => Some(SEVERAL_PEOPLE_ARE_TYPING.to_owned()),
    }
}

/// The typing line of `channel`.
#[must_use]
pub fn typing(app: &App, channel: Snowflake) -> Option<String> {
    let guild = app
        .channels
        .by_id
        .get(&channel)
        .and_then(|channel| channel.guild_id);
    let names: Vec<String> = typing_users(app, channel)
        .into_iter()
        .map(|user| display_name(app, user, guild))
        .collect();
    typing_summary(&names)
}

/// Who is typing in `channel`, as avatars: the first [`TYPING_MAX_AVATARS`] (by user
/// id, the order of the line), and how many more are typing (the stack's "+N").
#[must_use]
pub fn typing_avatars(app: &App, channel: Snowflake) -> TypingAvatars {
    let guild = app
        .channels
        .by_id
        .get(&channel)
        .and_then(|channel| channel.guild_id);
    let users = typing_users(app, channel);
    let more = users.len().saturating_sub(TYPING_MAX_AVATARS);
    let shown = users
        .into_iter()
        .take(TYPING_MAX_AVATARS)
        .map(|user| match app.users.get(user) {
            Some(partial) => crate::widgets::message_row::author_avatar(app, guild, partial),
            None => Avatar::Default(default_avatar_index(user)),
        })
        .collect();
    TypingAvatars { shown, more }
}

/// The typing avatars of a channel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TypingAvatars {
    /// At most [`TYPING_MAX_AVATARS`].
    pub shown: Vec<Avatar>,
    /// The people typing beyond those.
    pub more: usize,
}

/// The slowmode indicator as it reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlowmodeView {
    /// "Slowmode is active (mm:ss)" while a cooldown runs, else "Slowmode is enabled".
    pub label: String,
    /// A cooldown runs: `--status-danger`.
    pub active: bool,
    /// The tooltip ("Slowmode is set to … for this channel.").
    pub tooltip: String,
}

/// `formatSlowmodeTime`: `mm:ss`, or `hh:mm:ss` from an hour.
#[must_use]
pub fn format_time(seconds: u32) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
    if hours > 0 {
        format!("{hours:02}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

/// `formatSlowmodeDuration` in English: "5s", "2m", "2m 30s", "1h", "1h 5m", "2d" as
/// `Intl.NumberFormat` writes short units ("5 sec", "2 min", "1 hr", "2 days").
#[must_use]
pub fn format_duration(seconds: u32) -> String {
    let seconds = seconds.max(1);
    if seconds < 60 {
        format!("{seconds} sec")
    } else if seconds < 3600 {
        let (minutes, rest) = (seconds / 60, seconds % 60);
        if rest == 0 {
            format!("{minutes} min")
        } else {
            format!("{minutes} min {rest} sec")
        }
    } else if seconds < 86_400 {
        let hours = seconds / 3600;
        let minutes = (seconds % 3600 + 30) / 60;
        if minutes == 0 {
            format!("{hours} hr")
        } else {
            format!("{hours} hr {minutes} min")
        }
    } else {
        let days = (seconds + 43_200) / 86_400;
        if days == 1 {
            "1 day".to_owned()
        } else {
            format!("{days} days")
        }
    }
}

/// The indicator of `slowmode` in a channel whose rate limit is `rate` seconds.
#[must_use]
pub fn slowmode(slowmode: Slowmode, rate: u32, immune: bool) -> SlowmodeView {
    let duration = format_duration(rate);
    let tooltip = if immune {
        format!("Slowmode is set to {duration}, but you are immune.")
    } else if slowmode.active {
        format!("Slowmode is set to {duration}. Wait before sending another message.")
    } else {
        format!("Slowmode is set to {duration} for this channel.")
    };
    SlowmodeView {
        label: if slowmode.active {
            format!("Slowmode is active ({})", format_time(slowmode.remaining_s))
        } else {
            "Slowmode is enabled".to_owned()
        },
        active: slowmode.active,
        tooltip,
    }
}

/// The avatars of `typing` drawn from what `media` has loaded (default avatars without
/// it): each [`TYPING_AVATAR_SIZE`], overlapping, then "+N" for the rest.
fn avatar_stack<'a, Message: 'a>(
    typing: &TypingAvatars,
    media: Option<&media::State>,
) -> Option<Element<'a, Message>> {
    if typing.shown.is_empty() {
        return None;
    }
    let count = typing.shown.len();
    #[expect(clippy::cast_precision_loss, reason = "at most five avatars")]
    let width = TYPING_AVATAR_STEP * (count - 1) as f32 + TYPING_AVATAR_SIZE;
    let mut stack = iced::widget::Stack::new()
        .width(width)
        .height(TYPING_AVATAR_SIZE);
    for (index, picture) in typing.shown.iter().enumerate() {
        let source = match (picture, media) {
            (Avatar::Default(index), _) => avatar::Source::Default(*index),
            (picture, Some(media)) => media.avatar(picture, media::Animate::No),
            (Avatar::Remote(_), None) => avatar::Source::Placeholder,
        };
        #[expect(clippy::cast_precision_loss, reason = "at most five avatars")]
        let left = TYPING_AVATAR_STEP * index as f32;
        stack = stack.push(
            container(avatar::view(source, TYPING_AVATAR_SIZE, None)).padding(Padding {
                left,
                ..Padding::ZERO
            }),
        );
    }
    let mut stack = row![stack].align_y(Center).spacing(2.0);
    if typing.more > 0 {
        stack = stack.push(
            text(format!("+{}", typing.more))
                .size(TYPING_TEXT_SIZE)
                .line_height(Pixels(LINE_HEIGHT))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
        );
    }
    Some(stack.into())
}

/// The rail: `typing` on the left, `slowmode` on the right, at least [`HEIGHT`] high, `inset` from
/// the sides of the composer box.
pub fn view<'a, Message: 'a>(
    typing: Option<&str>,
    slowmode: Option<&SlowmodeView>,
    inset: f32,
) -> Element<'a, Message> {
    view_with_avatars(typing, &TypingAvatars::default(), None, slowmode, inset)
}

/// [`view`] with the avatars of who is typing before the line.
pub fn view_with_avatars<'a, Message: 'a>(
    typing: Option<&str>,
    avatars: &TypingAvatars,
    media: Option<&media::State>,
    slowmode: Option<&SlowmodeView>,
    inset: f32,
) -> Element<'a, Message> {
    let line_shown = typing.is_some();
    let line = text(typing.unwrap_or_default().to_owned())
        .font(FONT_SANS_MEDIUM)
        .size(TYPING_TEXT_SIZE)
        .line_height(Pixels(LINE_HEIGHT))
        .wrapping(text::Wrapping::None)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary_muted),
        });
    let stack = typing.and_then(|_| avatar_stack(avatars, media));
    let typing = row![]
        .push(stack)
        .push(line)
        .spacing(TYPING_AVATAR_GAP)
        .align_y(Center);
    let typing: Element<'a, Message> = if line_shown {
        boxed(Part::TypingSlot, typing)
    } else {
        typing.into()
    };
    let mut rail = row![container(typing).width(Fill).clip(true)].align_y(Center);
    if let Some(slowmode) = slowmode {
        let active = slowmode.active;
        let color = move |theme: &Theme| {
            if active {
                theme.colors().status_danger
            } else {
                theme.colors().text_primary_muted
            }
        };
        let indicator = row![
            svg(icons::svg(IconName::Clock))
                .width(CLOCK_SIZE)
                .height(CLOCK_SIZE)
                .style(move |theme: &Theme, _| svg::Style {
                    color: Some(color(theme)),
                }),
            text(slowmode.label.clone())
                .size(SLOWMODE_TEXT_SIZE)
                .line_height(Pixels(16.0))
                .font(FONT_SANS_MEDIUM)
                .wrapping(text::Wrapping::None)
                .style(move |theme: &Theme| text::Style {
                    color: Some(color(theme)),
                }),
        ]
        .spacing(SLOWMODE_GAP)
        .align_y(Center);
        let indicator = boxed(Part::SlowmodeSlot, indicator);
        rail = rail.push(tooltip_for(indicator, &slowmode.tooltip, Position::Top));
    } else {
        rail = rail.push(space().width(0));
    }
    container(rail)
        .width(Fill)
        .height(rail_height())
        .align_y(Center)
        .padding(Padding {
            top: 0.0,
            right: inset,
            bottom: 0.0,
            left: inset,
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slowmode_times() {
        assert_eq!(format_time(65), "01:05");
        assert_eq!(format_time(3725), "01:02:05");
        assert_eq!(format_duration(5), "5 sec");
        assert_eq!(format_duration(150), "2 min 30 sec");
        assert_eq!(format_duration(3600), "1 hr");
        let active = slowmode(
            Slowmode {
                remaining_s: 9,
                active: true,
            },
            10,
            false,
        );
        assert_eq!(active.label, "Slowmode is active (00:09)");
        let idle = slowmode(
            Slowmode {
                remaining_s: 0,
                active: false,
            },
            10,
            false,
        );
        assert_eq!(idle.label, "Slowmode is enabled");
        assert_eq!(idle.tooltip, "Slowmode is set to 10 sec for this channel.");
    }
}

//! System messages (`fork:fluxer_app/src/features/channel/components/SystemMessage.tsx` and the
//! components `MessageComponentUtils.tsx:33-105` picks per type; strings of
//! `features/messaging/utils/SystemMessageUtils.tsx:17-144` and the components' `<Trans>`): an
//! icon in the avatar column, the sentence in `--text-tertiary` with the people in it as
//! medium-weight names (their profile on click) and its links, then the time.
//!
//! The thread starter (21) is not drawn here ([`model`] returns `None`; the message view
//! draws it as the parent's message, `screens::main::threads::starter`, when
//! [`is_thread_starter`] says so), nor are plain messages, replies and the client's own
//! system messages.

use fluxer_proto::Snowflake;
use iced::widget::text::LineHeight;
use iced::widget::{Row, button, container, mouse_area, svg, text};
use iced::{Color, Element as IcedElement, Padding, Pixels};

use crate::Element;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::icons::{self, IconName};
use crate::theme::palette;
use crate::theme::{Theme, view_message_line};
use crate::widgets::popout;

// The text builders live in core so narration says the same words (read aloud plan Task 2).
pub use flaxative_core::chat::system_text::*;

/// `--system-message-icon-size`: 1.125rem.
const ICON_SIZE: f32 = 18.0;
/// `--system-message-icon-opacity`.
const ICON_OPACITY: f32 = 0.6;
/// `.systemMessageIconWrapper { padding-block-start: 0.15em }`.
const ICON_TOP: f32 = 2.4;
/// The message text size.
const TEXT_SIZE: f32 = 16.0;
/// The width of a space of the 16 px text, between the words of the sentence.
const SPACE: f32 = 4.4;
/// `.systemMessageTimestamp { margin-inline-start: 0.25rem }`, 0.75rem at 60 %.
const TIME_GAP: f32 = 4.0;
const TIME_SIZE: f32 = 12.0;
const TIME_OPACITY: f32 = 0.6;
/// `GuildJoinMessage.module.css .icon`, also the follow and recipient-add icons.
const GREEN: Color = palette::GREEN_500;
/// `RecipientRemoveMessage.module.css .icon`.
const RED: Color = palette::RED_500;

/// The icon of a system message.
#[must_use]
pub fn icon_name(icon: SystemIcon) -> IconName {
    match icon {
        SystemIcon::Join | SystemIcon::FollowAdd => IconName::ArrowRightBold,
        SystemIcon::Pin => IconName::PushPin,
        SystemIcon::RecipientAdd => IconName::UserPlusBold,
        SystemIcon::RecipientRemove => IconName::UserMinusBold,
        SystemIcon::NameChange => IconName::PencilSimpleBold,
        SystemIcon::IconChange => IconName::ImageSquareBold,
        SystemIcon::Call => IconName::Phone,
        SystemIcon::MissedCall => IconName::PhoneMirrored,
        SystemIcon::ThreadCreated => IconName::ChatsBold,
        SystemIcon::Poll => IconName::Poll,
    }
}

/// The icon's own colour; `None` takes the text's.
#[must_use]
pub fn icon_color(icon: SystemIcon, theme: &Theme) -> Option<Color> {
    match icon {
        SystemIcon::Join | SystemIcon::FollowAdd | SystemIcon::RecipientAdd => Some(GREEN),
        SystemIcon::RecipientRemove => Some(RED),
        SystemIcon::Call => Some(theme.colors().status_online),
        SystemIcon::MissedCall => Some(theme.colors().text_tertiary_muted),
        SystemIcon::Pin
        | SystemIcon::NameChange
        | SystemIcon::IconChange
        | SystemIcon::ThreadCreated
        | SystemIcon::Poll => None,
    }
}

/// What the user did in a system message.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// A person's name was clicked at `bounds`.
    OpenProfile {
        user_id: Snowflake,
        bounds: iced::Rectangle,
    },
    /// The pointer entered (`hovered`) or left a person's name: resting there fetches the
    /// profile (`useUserProfileHoverPreload`, #218).
    HoverProfile {
        user_id: Snowflake,
        hovered: bool,
    },
    Link(Link),
}

/// The icon, in the avatar column (`.systemMessageIconWrapper`).
pub fn icon<'a>(model: &SystemModel) -> Element<'a, Message> {
    let kind = model.icon;
    container(
        svg(icons::svg(icon_name(kind)))
            .width(ICON_SIZE)
            .height(ICON_SIZE)
            .style(move |theme: &Theme, _| svg::Style {
                color: Some(
                    icon_color(kind, theme)
                        .unwrap_or(theme.colors().text_chat)
                        .scale_alpha(ICON_OPACITY),
                ),
            }),
    )
    .padding(Padding {
        top: ICON_TOP,
        ..Padding::ZERO
    })
    .center_x(crate::theme::tokens::DARK.layout.message_avatar)
    .into()
}

/// The sentence and its time (`.systemMessageContent`), wrapping word by word.
pub fn content<'a>(model: &SystemModel, time: &str, full_date: &str) -> Element<'a, Message> {
    let mut pieces: Vec<Element<'a, Message>> = Vec::new();
    let mut space_before = false;
    let push =
        |pieces: &mut Vec<Element<'a, Message>>, piece: Element<'a, Message>, space: bool| {
            if space {
                pieces.push(
                    container(piece)
                        .padding(Padding {
                            left: SPACE,
                            ..Padding::ZERO
                        })
                        .into(),
                );
            } else {
                pieces.push(piece);
            }
        };
    for part in &model.parts {
        match part {
            Part::Text(content) => {
                // One widget per word, so the sentence wraps between words.
                let mut first = true;
                for word in content.split(' ') {
                    if !first {
                        space_before = true;
                    }
                    first = false;
                    if word.is_empty() {
                        continue;
                    }
                    push(&mut pieces, words(word), space_before);
                    space_before = false;
                }
            }
            Part::User {
                user_id,
                name,
                color,
            } => {
                let user_id = *user_id;
                let color = color.map(palette::server_color);
                let label = strong(name.clone(), move |theme: &Theme| {
                    color.unwrap_or(theme.colors().text_primary)
                });
                let piece = popout::trigger(label, move |bounds| Message::OpenProfile {
                    user_id,
                    bounds,
                });
                let piece = iced::widget::mouse_area(piece)
                    .on_enter(Message::HoverProfile {
                        user_id,
                        hovered: true,
                    })
                    .on_exit(Message::HoverProfile {
                        user_id,
                        hovered: false,
                    })
                    .into();
                push(&mut pieces, piece, space_before);
                space_before = false;
            }
            Part::Name(name) => {
                push(
                    &mut pieces,
                    strong(name.clone(), |theme: &Theme| theme.colors().text_primary),
                    space_before,
                );
                space_before = false;
            }
            Part::Link { label, link } => {
                // `.callLink`: `--text-link`; every other link `--text-primary`.
                let call_link = matches!(link, Link::JoinCall(_));
                let piece = mouse_area(
                    button(strong(label.clone(), move |theme: &Theme| {
                        if call_link {
                            theme.colors().text_link
                        } else {
                            theme.colors().text_primary
                        }
                    }))
                    .padding(0)
                    .style(|_: &Theme, _| button::Style::default())
                    .on_press(Message::Link(link.clone())),
                )
                .interaction(iced::mouse::Interaction::Pointer);
                push(&mut pieces, piece.into(), space_before);
                space_before = false;
            }
        }
    }
    let time = text(time.to_owned())
        .size(TIME_SIZE)
        .line_height(LineHeight::Absolute(Pixels(view_message_line())))
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary_muted.scale_alpha(TIME_OPACITY)),
        });
    pieces.push(
        container(crate::widgets::tooltip::tooltip_for(
            time,
            full_date,
            iced::widget::tooltip::Position::Top,
        ))
        .padding(Padding {
            left: SPACE + TIME_GAP,
            ..Padding::ZERO
        })
        .into(),
    );
    IcedElement::from(Row::with_children(pieces).wrap())
}

fn words<'a>(word: &str) -> Element<'a, Message> {
    text(word.to_owned())
        .size(TEXT_SIZE)
        .line_height(LineHeight::Absolute(Pixels(view_message_line())))
        .wrapping(text::Wrapping::None)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_tertiary),
        })
        .into()
}

/// `.systemMessageLink`: medium weight, `--text-primary` (a person: their role colour).
fn strong<'a>(label: String, color: impl Fn(&Theme) -> Color + 'a) -> Element<'a, Message> {
    text(label)
        .size(TEXT_SIZE)
        .line_height(LineHeight::Absolute(Pixels(view_message_line())))
        .font(FONT_SANS_MEDIUM)
        .wrapping(text::Wrapping::None)
        .style(move |theme: &Theme| text::Style {
            color: Some(color(theme)),
        })
        .into()
}

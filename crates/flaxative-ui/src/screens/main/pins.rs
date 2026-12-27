//! The pins popout (`channel/components/popouts/ChannelPinsPopout.{tsx,module.css}`,
//! `app/components/shared/ChannelPinsContent.tsx`, `MessagePreview.module.css`): "Pinned
//! messages" in a 4.25 rem header with the pin icon, then the channel's pins newest first as
//! message cards with "Jump" and, for who may unpin, an X on hover; the next page is asked for
//! once the list is scrolled past 80 %. A spinner while the first page loads, "No pinned
//! messages" when there are none, "You've reached the end" after the last one.
//!
//! The popout is 480 × 640 (min 320 × 200), opened under the header's pin button
//! (`position="bottom-end"`), shrunk to the window.
//!
//! A pin is its message as the channel shows it (`MessagePreviewContext.LIST_POPOUT`): its
//! links, mentions, author, pictures and embeds answer a click as they do in the channel,
//! and a right click opens the message's menu (#848). "Jump" closes the popout and brings
//! the message to the middle of its channel, loading the history around it when it is not
//! loaded; the card itself is not a jump on the desktop (only the mobile layout taps it).

use flaxative_core::theme_css::Part;
use flaxative_core::{App, UserAction};
use fluxer_proto::{ChannelType, Message as ProtoMessage, Permissions, Snowflake};
use iced::widget::{Column, button, column, container, row, scrollable, svg, text};
use iced::{Border, Center, Fill, Length, Padding, Pixels};

use crate::Element;
use crate::screens::main::message_actions;
use crate::screens::main::search::results::{
    CardCtx, card, jump_button, message_preview, state_view,
};
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::skin::surface;
use crate::theme::{Theme, palette};
use crate::widgets::glass::OnGlass as _;
use crate::widgets::message_row;
use crate::widgets::tooltip::tooltip_for;

/// `CHANNEL_PINS_POPOUT_DEFAULT_SIZE`.
pub const WIDTH: f32 = 480.0;
pub const HEIGHT: f32 = 640.0;
/// `CHANNEL_PINS_POPOUT_MIN_SIZE`.
pub const MIN_WIDTH: f32 = 320.0;
pub const MIN_HEIGHT: f32 = 200.0;
/// `--pins-popout-header-height`.
const HEADER_HEIGHT: f32 = 68.0;
/// The share of the list scrolled past which the next page is asked for.
const LOAD_POINT: f32 = 0.8;
/// `.previewCard`: 0.5 rem corners.
const CARD_RADIUS: f32 = 8.0;
/// `.actionIconButton`: 1.5 rem with a 1 rem X.
const ICON_BUTTON: f32 = 24.0;

/// What the user did in the popout.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// A click outside it, or Escape.
    Close,
    /// The list was scrolled: `offset` from its top, `viewport` high, of `content` in all.
    Scrolled {
        offset: f32,
        viewport: f32,
        content: f32,
    },
    Jump {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// The X of a pin: "Unpin message" (the store asks to confirm, with this popout's
    /// strings; Shift skips it).
    Unpin {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// Something happened in a pin's message (a link, a mention, a picture): what happens
    /// in its row in the channel (`main::update` takes it).
    Row {
        channel_id: Snowflake,
        message_id: Snowflake,
        event: message_row::Message,
    },
    /// A pin was right-clicked at `position` (window coordinates): the message's menu
    /// (`main::update` takes it).
    Menu {
        channel_id: Snowflake,
        message_id: Snowflake,
        position: iced::Point,
    },
}

/// What the popout shows under its header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Body {
    /// The first page is on its way.
    Loading,
    Empty {
        heading: &'static str,
        text: &'static str,
    },
    /// The pins, in [`PinsModel::cards`].
    Cards,
}

/// The popout's model.
#[derive(Clone, Debug, PartialEq)]
pub struct PinsModel {
    pub channel_id: Snowflake,
    /// "Pinned messages".
    pub title: &'static str,
    pub body: Body,
    /// The pinned messages, newest pin first.
    pub cards: Vec<ProtoMessage>,
    pub has_more: bool,
    /// The next page is on its way.
    pub loading: bool,
    /// The user may unpin: anyone in a DM, else with Manage Messages.
    pub can_unpin: bool,
    /// The end state after the last pin: its heading and line.
    pub end: Option<(&'static str, &'static str)>,
}

/// Whether a list scrolled to `offset`, `viewport` high, of `content` in all, is past the
/// point where the next page is asked for: `(scrollTop + offsetHeight) / scrollHeight > 0.8`.
#[must_use]
pub fn past_load_point(offset: f32, viewport: f32, content: f32) -> bool {
    content > 0.0 && (offset + viewport) / content > LOAD_POINT
}

/// The model of the open popout; `None` while it is closed.
#[must_use]
pub fn model(app: &App) -> Option<PinsModel> {
    let channel_id = app.chat.pins.open?;
    let channel = app.channels.by_id.get(&channel_id)?;
    let dm = matches!(
        channel.r#type,
        ChannelType::Dm | ChannelType::GroupDm | ChannelType::DmPersonalNotes
    );
    let can_unpin = dm
        || app.session.user().is_some_and(|me| {
            app.guilds
                .permissions_in(me.id, channel)
                .contains(Permissions::MANAGE_MESSAGES)
        });
    let list = app.chat.pins.by_channel.get(&channel_id);
    let cards: Vec<ProtoMessage> = list
        .map(|list| list.items.iter().map(|pin| pin.message.clone()).collect())
        .unwrap_or_default();
    let loading = list.is_some_and(|list| list.loading.is_some());
    let has_more = list.is_some_and(|list| list.has_more);
    let fetched = list.is_some_and(|list| list.loading.is_none() || !list.items.is_empty());
    let body = if !fetched {
        Body::Loading
    } else if cards.is_empty() {
        Body::Empty {
            heading: "No pinned messages",
            text: "Pinned messages show up here.",
        }
    } else {
        Body::Cards
    };
    let end = (body == Body::Cards && !has_more).then_some((
        "You've reached the end",
        if channel.guild_id.is_some() {
            "Members with \"Pin messages\" can pin messages for everyone."
        } else {
            "Pin messages here for everyone to see."
        },
    ));
    Some(PinsModel {
        channel_id,
        title: "Pinned messages",
        body,
        cards,
        has_more,
        loading,
        can_unpin,
        end,
    })
}

/// What `message` tells the store. `actions` is the message actions' view state: the X
/// marks its unpin confirm as this popout's, and Shift held skips it.
#[must_use]
pub fn update(
    message: Message,
    app: &App,
    actions: &mut message_actions::State,
) -> Vec<UserAction> {
    match message {
        Message::Close => vec![UserAction::ClosePins],
        Message::Scrolled {
            offset,
            viewport,
            content,
        } => {
            let wants_more = model(app).is_some_and(|model| model.has_more && !model.loading);
            if wants_more && past_load_point(offset, viewport, content) {
                vec![UserAction::LoadMorePins]
            } else {
                Vec::new()
            }
        }
        Message::Jump {
            channel_id,
            message_id,
        } => {
            let mut actions = vec![UserAction::ClosePins];
            actions.extend(crate::screens::main::search::jump(
                app, channel_id, message_id,
            ));
            actions
        }
        Message::Unpin {
            channel_id,
            message_id,
        } => {
            // `handleUnpin`: Shift unpins at once, else "Send this pin back in time?".
            actions.pins_unpin = (!actions.shift).then_some((channel_id, message_id));
            vec![UserAction::PinMessage {
                channel_id,
                message_id,
                pin: false,
                confirmed: actions.shift,
            }]
        }
        // The message view's (`main::update` takes them first).
        Message::Row { .. } | Message::Menu { .. } => Vec::new(),
    }
}

/// The popout card, `size` (width, height) shrunk to what the window leaves.
pub fn view<'a>(model: &PinsModel, ctx: CardCtx<'_>, size: (f32, f32)) -> Element<'a, Message> {
    let header = container(
        row![
            svg(icons::svg(IconName::PushPin))
                .width(24.0)
                .height(24.0)
                .style(palette::svg::icon_muted),
            text(model.title)
                .size(16.0)
                .line_height(Pixels(20.0))
                .font(FONT_SANS_SEMIBOLD),
        ]
        .spacing(4.0)
        .align_y(Center),
    )
    .width(Fill)
    .height(HEADER_HEIGHT)
    .padding(16.0)
    .center_y(HEADER_HEIGHT);

    let body: Element<'a, Message> = match &model.body {
        Body::Loading => container(
            svg(icons::svg(IconName::CircleNotch))
                .width(32.0)
                .height(32.0)
                .style(palette::svg::icon_muted),
        )
        .center(Fill)
        .into(),
        Body::Empty { heading, text } => {
            container(state_view(IconName::Sparkle, 80.0, heading, text))
                .center(Fill)
                .into()
        }
        Body::Cards => {
            let mut list = Column::new().width(Fill);
            for message in &model.cards {
                let (channel_id, message_id) = (message.channel_id, message.id);
                let preview = message_preview(message, ctx, move |event| Message::Row {
                    channel_id,
                    message_id,
                    event,
                });
                let preview = crate::screens::main::message_actions::row_input(
                    preview,
                    move |position| Message::Menu {
                        channel_id,
                        message_id,
                        position,
                    },
                    None,
                );
                let mut actions = row![jump_button(Message::Jump {
                    channel_id: message.channel_id,
                    message_id: message.id,
                })]
                .spacing(4.0);
                if model.can_unpin {
                    actions = actions.push(unpin_button(message));
                }
                list = list.push(card(preview, actions.into(), false, CARD_RADIUS));
            }
            if model.loading {
                list = list.push(
                    container(
                        svg(icons::svg(IconName::CircleNotch))
                            .width(24.0)
                            .height(24.0)
                            .style(palette::svg::icon_muted),
                    )
                    .center_x(Fill)
                    .height(80.0)
                    .center_y(80.0),
                );
            }
            if let Some((heading, detail)) = model.end {
                list = list.push(
                    container(state_view(IconName::FlagCheckered, 48.0, heading, detail))
                        .center_x(Fill)
                        .padding([24.0, 0.0]),
                );
            }
            scrollable(container(list).padding(Padding {
                top: 8.0,
                right: 12.0,
                bottom: 12.0,
                left: 12.0,
            }))
            .height(Fill)
            .on_scroll(|viewport| Message::Scrolled {
                offset: viewport.absolute_offset().y,
                viewport: viewport.bounds().height,
                content: viewport.content_bounds().height,
            })
            .style(palette::scrollable::default)
            .into()
        }
    };

    let (width, height) = size;
    container(column![header, body])
        .width(Length::Fixed(width.max(MIN_WIDTH)))
        .height(Length::Fixed(height.max(MIN_HEIGHT)))
        .clip(true)
        .style(surface(Part::Pins, |theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_tertiary.into()),
                text_color: Some(colors.text_primary),
                border: Border {
                    color: colors.background_modifier_accent,
                    width: 1.0,
                    radius: 8.0.into(),
                },
                ..container::Style::default()
            }
        }))
        .on_glass(Part::Pins, 8.0)
}

/// The X that unpins (`renderUnpinButton`), with "Unpin message" as its label.
fn unpin_button<'a>(message: &ProtoMessage) -> Element<'a, Message> {
    let button = button(
        container(svg(icons::svg(IconName::X)).width(16.0).height(16.0).style(
            |theme: &Theme, status| svg::Style {
                color: Some(if status == svg::Status::Hovered {
                    theme.colors().text_primary
                } else {
                    theme.colors().text_primary_muted
                }),
            },
        ))
        .center(Fill),
    )
    .width(ICON_BUTTON)
    .height(ICON_BUTTON)
    .padding(0)
    .on_press(Message::Unpin {
        channel_id: message.channel_id,
        message_id: message.id,
    })
    .style(|theme: &Theme, _| button::Style {
        background: Some(theme.colors().background_primary.into()),
        border: Border {
            radius: 4.0.into(),
            ..Border::default()
        },
        ..button::Style::default()
    });
    tooltip_for(
        button,
        "Unpin message",
        iced::widget::tooltip::Position::Top,
    )
    .into()
}

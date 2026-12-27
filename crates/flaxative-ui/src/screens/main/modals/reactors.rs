//! The reactors modal (`fork:fluxer_app/src/features/messaging/components/modals/MessageReactionsModal.tsx`,
//! `MessageReactionsModal.module.css`, and `app/components/shared/MessageReactionsContent.tsx`):
//! 36.25 × 27.5 rem, a 6 rem column of the message's emoji (a tab each, the selected one
//! ringed) beside the list of who reacted with the selected one: their avatar, name and tag.
//! The list loads 100 at a time as it is scrolled past 80 %. The user's own reaction, and
//! anyone's for a moderator (MANAGE_MESSAGES), has an X that removes it ("Remove reaction").
//!
//! The content is the store's (`chat.reactions.reactors`); whether the modal shows is the
//! message view's state, set when a reaction tooltip is clicked and cleared by
//! [`Message::Close`].

use flaxative_core::chat::EmojiRef;
use flaxative_core::chat::reactions::same_emoji;
use flaxative_core::theme_css::Part;
use flaxative_core::{App, Avatar, UserAction};
use fluxer_proto::{Permissions, ReactionEmoji, Snowflake, UserPartial};
use iced::widget::text::LineHeight;
use iced::widget::{
    Column, button, column, container, mouse_area, opaque, row, scrollable, space, stack, svg, text,
};
use iced::{Center, Fill, Length, Padding, Pixels, border};

use crate::Element;
use crate::screens::main::media;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::skin::surface;
use crate::widgets::glass::OnGlass as _;
use crate::widgets::message_content::reactions;
use crate::widgets::{avatar, emoji, message_row, modal, tooltip};

/// `.modalRoot { width: 36.25rem }`.
pub const WIDTH: f32 = 580.0;
/// `.modalRoot { height: 27.5rem }`.
pub const HEIGHT: f32 = 440.0;
/// `REMOVE_REACTION_DESCRIPTOR`.
pub const REMOVE_REACTION: &str = "Remove reaction";
/// `LOADING_REACTIONS_DESCRIPTOR`.
pub const LOADING: &str = "Loading reactions";
/// The list asks for its next page once scrolled past this share of its height.
pub const LOAD_MORE_AT: f32 = 0.8;

/// `.modalRoot { border-radius: 1rem }`.
const RADIUS: f32 = 16.0;
/// `.sidebar { width: 6rem }`.
const SIDEBAR: f32 = 96.0;
/// `.filtersListVertical { gap: 0.25rem; padding: 0.35rem 0.35rem 0.45rem 0.35rem }`.
const FILTER_GAP: f32 = 4.0;
const FILTER_PADDING: Padding = Padding {
    top: 5.6,
    right: 5.6,
    bottom: 7.2,
    left: 5.6,
};
/// `.filterButton { border-radius: 0.6rem }`; the selected one's 0.125rem ring.
const FILTER_RADIUS: f32 = 9.6;
const FILTER_RING: f32 = 2.0;
/// `.reactionListContainer { padding: 0.45rem; padding-top: 0 }`.
const LIST_PADDING: Padding = Padding {
    top: 0.0,
    right: 7.2,
    bottom: 7.2,
    left: 7.2,
};
/// `.reactionListPanel { border-radius: 0.5rem; padding: 0.2rem 0 }`.
const PANEL_RADIUS: f32 = 8.0;
const PANEL_PADDING_Y: f32 = 3.2;
/// `.reactorItem { gap: 0.4rem; padding: 0.55rem 0.85rem; min-height: 2.75rem }`.
const ROW_GAP: f32 = 6.4;
const ROW_PADDING: Padding = Padding {
    top: 8.8,
    right: 13.6,
    bottom: 8.8,
    left: 13.6,
};
/// `avatarSize = 24`.
const AVATAR: f32 = 24.0;
/// `.reactorName { font-size: 0.95rem; font-weight: 600 }`, `.reactorTag { 0.75rem }`.
const NAME_SIZE: f32 = 15.2;
const TAG_SIZE: f32 = 12.0;
/// `.reactorInfo { gap: 0.35rem }`.
const INFO_GAP: f32 = 5.6;
/// `.removeReactionIcon`: 1rem.
const REMOVE_ICON: f32 = 16.0;

/// One emoji's tab.
#[derive(Clone, Debug, PartialEq)]
pub struct ReactorTab {
    pub emoji: EmojiRef,
    pub reaction: ReactionEmoji,
    pub count: u32,
    pub selected: bool,
}

/// One reactor.
#[derive(Clone, Debug, PartialEq)]
pub struct ReactorRow {
    pub user_id: Snowflake,
    /// Their nickname in the guild, else their name.
    pub name: String,
    /// `user.tag`: the username, with `#discriminator` unless it is all zeros.
    pub tag: String,
    pub avatar: Avatar,
    /// The X that removes this reaction: the user's own, or anyone's for a moderator.
    pub removable: bool,
}

impl ReactorRow {
    pub(super) fn of(
        app: &App,
        guild: Option<Snowflake>,
        user: &UserPartial,
        removable: bool,
    ) -> Self {
        Self {
            user_id: user.id,
            name: message_row::author_name(app, guild, user),
            tag: tag(user),
            avatar: message_row::author_avatar(app, guild, user),
            removable,
        }
    }
}

/// What the modal shows.
#[derive(Clone, Debug, PartialEq)]
pub struct ReactorsModel {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    /// The selected emoji.
    pub emoji: ReactionEmoji,
    pub tabs: Vec<ReactorTab>,
    pub rows: Vec<ReactorRow>,
    pub has_more: bool,
    pub loading: bool,
}

fn tag(user: &UserPartial) -> String {
    if !user.discriminator.is_empty() && user.discriminator.chars().all(|c| c == '0') {
        user.username.clone()
    } else {
        format!("{}#{}", user.username, user.discriminator)
    }
}

/// The modal's model, while the store has reactors open.
#[must_use]
pub fn model(app: &App) -> Option<ReactorsModel> {
    let reactors = app.chat.reactions.reactors.as_ref()?;
    let channel = app.channels.by_id.get(&reactors.channel_id);
    let guild = channel.and_then(|channel| channel.guild_id);
    let me = app.session.user().map(|user| user.id);
    let moderator = match (channel, me) {
        (Some(channel), Some(me)) if guild.is_some() => app
            .guilds
            .permissions_in(me, channel)
            .contains(Permissions::MANAGE_MESSAGES),
        _ => false,
    };
    let tabs =
        flaxative_core::chat::reactions::reactions(app, reactors.channel_id, reactors.message_id)
            .into_iter()
            .map(|reaction| {
                let emoji = reaction.emoji.reaction_emoji();
                ReactorTab {
                    selected: same_emoji(&emoji, &reactors.emoji),
                    emoji: reaction.emoji,
                    reaction: emoji,
                    count: reaction.count,
                }
            })
            .collect();
    let rows = reactors
        .users
        .iter()
        .map(|user| ReactorRow::of(app, guild, user, moderator || Some(user.id) == me))
        .collect();
    Some(ReactorsModel {
        channel_id: reactors.channel_id,
        message_id: reactors.message_id,
        emoji: reactors.emoji.clone(),
        tabs,
        rows,
        has_more: reactors.has_more,
        loading: reactors.loading.is_some(),
    })
}

/// What the user did in the modal.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// Another emoji's tab.
    Select(ReactionEmoji),
    /// The list was scrolled to this share of its height (0 at the top, 1 at the end).
    Scrolled(f32),
    /// The X of this reactor's row.
    Remove(Snowflake),
    /// The backdrop or Escape.
    Close,
}

/// Applies `message` to whether the modal is `open` and says what the store has to be told.
pub fn update(open: &mut bool, message: Message, app: &App) -> Vec<UserAction> {
    if message == Message::Close {
        *open = false;
        return Vec::new();
    }
    let Some(model) = model(app) else {
        return Vec::new();
    };
    match message {
        Message::Select(emoji) => vec![UserAction::OpenReactors {
            channel_id: model.channel_id,
            message_id: model.message_id,
            emoji,
        }],
        Message::Scrolled(at) if at > LOAD_MORE_AT && model.has_more && !model.loading => {
            vec![UserAction::LoadMoreReactors]
        }
        Message::Remove(user_id) => {
            let mine = app.session.user().is_some_and(|me| me.id == user_id);
            vec![UserAction::RemoveReaction {
                channel_id: model.channel_id,
                message_id: model.message_id,
                emoji: model.emoji,
                user_id: (!mine).then_some(user_id),
            }]
        }
        Message::Scrolled(_) | Message::Close => Vec::new(),
    }
}

/// `base` with the modal of `model` over it: a backdrop that closes it, the card in the
/// middle. Escape closes it too.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &ReactorsModel,
    app: &'a App,
    state: &'a media::State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Close);
    let card = view(model, app, state).map(wrap);
    let layer = stack![
        opaque(
            mouse_area(container(space().width(Fill).height(Fill)).style(modal::backdrop_style))
                .on_press(close.clone())
        ),
        container(opaque(card)).center(Fill),
    ];
    stack![
        base,
        crate::screens::main::screenshare::picker::on_escape(layer.into(), Some(close))
    ]
    .into()
}

/// The card.
pub fn view<'a>(
    model: &ReactorsModel,
    app: &'a App,
    state: &'a media::State,
) -> Element<'a, Message> {
    let draw = reactions::Draw {
        images: emoji_images(app, state),
        // Still: hover is not tracked per tab yet.
        animate: false,
        hovered: None,
    };
    let tabs = Column::with_children(model.tabs.iter().map(|tab| tab_button(tab, draw)))
        .spacing(FILTER_GAP)
        .padding(FILTER_PADDING)
        .align_x(iced::Right)
        .width(Fill);
    let sidebar = container(scrollable(tabs).height(Fill))
        .width(SIDEBAR)
        .height(Fill);

    let panel = people_panel(
        &model.rows,
        model.loading.then_some(LOADING),
        state,
        Message::Scrolled,
        Some(Message::Remove),
    );
    let content = container(panel)
        .padding(LIST_PADDING)
        .width(Fill)
        .height(Fill);
    container(row![sidebar, content])
        .width(WIDTH)
        .height(HEIGHT)
        .clip(true)
        .style(surface(Part::Modal, |theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary.into()),
            border: border::rounded(RADIUS),
            ..container::Style::default()
        }))
        .on_glass(Part::Modal, RADIUS)
}

/// `.reactionListPanel`: the scrolled list of `rows`, or `note` while there are none.
/// `on_scroll` hears the share of its height it is at; `on_remove` is the X of the removable
/// rows.
pub(super) fn people_panel<'a, M: Clone + 'a>(
    rows: &[ReactorRow],
    note: Option<&'static str>,
    state: &'a media::State,
    on_scroll: fn(f32) -> M,
    on_remove: Option<fn(Snowflake) -> M>,
) -> Element<'a, M> {
    let mut list = Column::new().width(Fill);
    for (index, reactor) in rows.iter().enumerate() {
        list = list.push(reactor_row(reactor, index == 0, state, on_remove));
    }
    if let Some(note) = note.filter(|_| rows.is_empty()) {
        list = list.push(
            container(text(note).size(13.6).style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }))
            .center_x(Fill)
            .padding(16),
        );
    }
    let list = scrollable(list)
        .height(Fill)
        .on_scroll(move |viewport| on_scroll(viewport.relative_offset().y));
    container(list)
        .width(Fill)
        .height(Fill)
        .padding(Padding {
            top: PANEL_PADDING_Y,
            bottom: PANEL_PADDING_Y,
            ..Padding::ZERO
        })
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_secondary_lighter.into()),
                border: border::rounded(PANEL_RADIUS)
                    .width(1)
                    .color(colors.border_color),
                ..container::Style::default()
            }
        })
        .into()
}

fn emoji_images<'a>(app: &'a App, state: &'a media::State) -> Option<emoji::EmojiImages<'a>> {
    let flaxative_core::Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        return None;
    };
    Some(emoji::EmojiImages {
        images: &state.images,
        endpoints,
        elapsed: state.elapsed,
    })
}

/// `ReactionFilterButton`: the pill without its own colours, ringed while selected, with
/// the emoji's name in a tooltip on its left.
fn tab_button<'a>(tab: &ReactorTab, draw: reactions::Draw<'_>) -> Element<'a, Message> {
    let selected = tab.selected;
    let emoji = container(emoji_view(&tab.emoji, draw)).padding(Padding {
        top: 2.0,
        bottom: 2.0,
        ..Padding::ZERO
    });
    let count = text(tab.count.to_string())
        .size(16.0)
        .line_height(LineHeight::Absolute(Pixels(16.0)))
        .font(FONT_SANS_SEMIBOLD)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_tertiary),
        });
    let inner = row![emoji, count]
        .spacing(6)
        .align_y(Center)
        .padding(Padding {
            top: 2.0,
            right: 6.0,
            bottom: 2.0,
            left: 6.0,
        });
    let button = button(inner)
        .padding(1)
        .style(move |theme: &Theme, status| {
            let colors = theme.colors();
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: (selected || hovered).then(|| colors.background_modifier_hover.into()),
                border: border::rounded(FILTER_RADIUS)
                    .width(if selected { FILTER_RING } else { 0.0 })
                    .color(colors.background_modifier_accent_focus),
                ..button::Style::default()
            }
        })
        .on_press(Message::Select(tab.reaction.clone()));
    tooltip::tooltip_for(
        button,
        &reactions::emoji_name(&tab.emoji),
        iced::widget::tooltip::Position::Left,
    )
    .into()
}

fn emoji_view<'a>(emoji: &EmojiRef, draw: reactions::Draw<'_>) -> Element<'a, Message> {
    let widget_emoji = reactions::to_widget_emoji(emoji);
    match draw.images {
        Some(images) => emoji::view(&widget_emoji, reactions::EMOJI_SIZE, &images, draw.animate),
        None => match emoji {
            EmojiRef::Unicode(surrogates) => text(surrogates.clone()).size(16).into(),
            EmojiRef::Custom { .. } => space()
                .width(reactions::EMOJI_SIZE)
                .height(reactions::EMOJI_SIZE)
                .into(),
        },
    }
}

/// `.reactorItem`: avatar, name, tag, and the X when it may be removed.
fn reactor_row<'a, M: Clone + 'a>(
    reactor: &ReactorRow,
    first: bool,
    state: &'a media::State,
    on_remove: Option<fn(Snowflake) -> M>,
) -> Element<'a, M> {
    let picture = match &reactor.avatar {
        Avatar::Default(index) => avatar::Source::Default(*index),
        remote => state.avatar(remote, media::Animate::No),
    };
    let info = row![
        text(reactor.name.clone())
            .size(NAME_SIZE)
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(text::Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_chat),
            }),
        text(reactor.tag.clone())
            .size(TAG_SIZE)
            .wrapping(text::Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_chat_muted),
            }),
    ]
    .spacing(INFO_GAP)
    .align_y(Center)
    .width(Fill);
    let mut line = row![
        avatar::view_on(
            picture,
            AVATAR,
            None,
            crate::theme::view_color(|colors| colors.background_secondary_lighter)
        ),
        info
    ]
    .spacing(ROW_GAP)
    .align_y(Center);
    if let Some(on_remove) = on_remove.filter(|_| reactor.removable) {
        let remove = button(
            svg(icons::svg(IconName::X))
                .width(REMOVE_ICON)
                .height(REMOVE_ICON)
                .style(|theme: &Theme, status| svg::Style {
                    color: Some(match status {
                        svg::Status::Hovered => theme.colors().text_chat,
                        svg::Status::Idle => theme.colors().text_chat_muted,
                    }),
                }),
        )
        .padding(0)
        .style(|_: &Theme, _| button::Style::default())
        .on_press(on_remove(reactor.user_id));
        line = line.push(
            container(tooltip::tooltip_for(
                remove,
                REMOVE_REACTION,
                iced::widget::tooltip::Position::Top,
            ))
            .padding(Padding {
                left: 8.0,
                ..Padding::ZERO
            }),
        );
    }
    let row = container(line)
        .padding(ROW_PADDING)
        .width(Fill)
        .height(Length::Shrink);
    if first {
        return row.into();
    }
    column![
        container(space().width(Fill).height(1)).style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_header_secondary.into()),
            ..container::Style::default()
        }),
        row
    ]
    .into()
}

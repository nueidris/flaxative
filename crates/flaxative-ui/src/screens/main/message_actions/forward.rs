//! The forward modal (`fork:fluxer_app/src/features/messaging/components/modals/ForwardModal.{tsx,module.css}`,
//! `app/components/dialogs/shared/ForwardDestinationSelection.ts`): "Forward message", a
//! search over the channels and DMs the message can go to, up to five of them chosen, "Add a
//! comment (optional)" and "Send ({n}/{limit})". The store sends one forward per destination
//! and the comment after each (`UserAction::Forward`). From the lightbox, "Forward media"
//! opens the same modal for one attachment (`MediaViewerModal.tsx:462-493`, Daily use 37a),
//! which sends `UserAction::ForwardAttachment`.
//!
//! The destinations are the DMs and group DMs, most recent first, then the guilds' text and
//! announcement channels the user may send in; the channel the message is in is not offered.
//! (The original orders its first fifteen by the user's forward history and channel frecency,
//! which this client does not keep; a search looks at all of them, as here.)

use flaxative_core::chat::forward_needs_token_warning;
use flaxative_core::theme_css::Part;
use flaxative_core::{App, MediaItem, UserAction};
use fluxer_proto::{Channel, ChannelType, Permissions, Snowflake};
use iced::widget::text::LineHeight;
use iced::widget::{
    Column, button, column, container, row, scrollable, space, svg, text, text_input,
};
use iced::{Center, Fill, Padding, Pixels, border};

use super::State as ActionsState;
use super::confirm::{backdrop_over, card_style, title};
use crate::Element;
use crate::screens::main::channel_name;
use crate::screens::main::screenshare::picker::on_escape;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::glass::OnGlass as _;
use crate::widgets::{button as buttons, modal};

/// `MAX_FORWARD_DESTINATIONS`.
pub const LIMIT: usize = 5;
/// `FORWARD_MESSAGE_DESCRIPTOR`.
pub const TITLE: &str = "Forward message";
/// `SEARCH_DESCRIPTOR`.
pub const SEARCH: &str = "Search";
/// `ADD_A_COMMENT_OPTIONAL_DESCRIPTOR`.
pub const COMMENT_PLACEHOLDER: &str = "Add a comment (optional)";
/// `.root.small { width: 27.5rem }`.
pub const WIDTH: f32 = 440.0;
/// The destination list's height.
const LIST_HEIGHT: f32 = 320.0;
/// A destination row: 2.75 rem, its icon 1.25 rem, the checkbox 1.25 rem.
const ROW_HEIGHT: f32 = 44.0;
const ROW_ICON: f32 = 20.0;
const CHECKBOX: f32 = 20.0;
const CHECKBOX_RADIUS: f32 = 4.0;
const ROW_RADIUS: f32 = 6.0;
const ROW_PADDING: Padding = Padding {
    top: 0.0,
    right: 8.0,
    bottom: 0.0,
    left: 8.0,
};
const ROW_GAP: f32 = 10.0;
const NAME_SIZE: f32 = 14.0;
const DETAIL_SIZE: f32 = 12.0;
/// `.layout { padding: 1rem }`, `.footerSection { gap: 0.75rem }`.
const PADDING: f32 = 16.0;
const GAP: f32 = 12.0;
/// The inputs: 2.75 rem (`.messageInputContainer { min-height: 2.75rem }`).
const INPUT_PADDING: Padding = Padding {
    top: 12.0,
    right: 12.0,
    bottom: 12.0,
    left: 12.0,
};
const INPUT_RADIUS: f32 = 8.0;

/// The open modal: the message, the search, the chosen destinations in the order they were
/// chosen, the comment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    pub query: String,
    pub selected: Vec<Snowflake>,
    pub comment: String,
    /// The one attachment or embed forwarded ("Forward media"), else the whole message.
    pub media: Option<MediaItem>,
}

impl State {
    /// The modal opened for a message.
    #[must_use]
    pub fn new(channel_id: Snowflake, message_id: Snowflake) -> Self {
        Self {
            channel_id,
            message_id,
            query: String::new(),
            selected: Vec::new(),
            comment: String::new(),
            media: None,
        }
    }

    /// The modal opened for one attachment or embed of a message ("Forward media").
    #[must_use]
    pub fn for_media(channel_id: Snowflake, message_id: Snowflake, media: MediaItem) -> Self {
        Self {
            media: Some(media),
            ..Self::new(channel_id, message_id)
        }
    }

    /// Chooses `channel`, or unchooses it; a sixth is refused.
    pub fn toggle(&mut self, channel: Snowflake) {
        if let Some(index) = self.selected.iter().position(|id| *id == channel) {
            self.selected.remove(index);
        } else if self.selected.len() < LIMIT {
            self.selected.push(channel);
        }
    }
}

/// What a destination is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DestinationKind {
    Dm,
    GroupDm,
    Channel,
}

/// One destination of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Destination {
    pub channel_id: Snowflake,
    pub kind: DestinationKind,
    pub name: String,
    /// The guild's name, for a guild channel.
    pub detail: Option<String>,
    pub selected: bool,
    /// It can be chosen: it is chosen, or fewer than five are.
    pub enabled: bool,
}

/// What the modal shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForwardModel {
    pub rows: Vec<Destination>,
    /// "Send (n/5)".
    pub send_label: String,
    pub can_send: bool,
}

/// What the user did in the modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    Query(String),
    Toggle(Snowflake),
    Comment(String),
    Send,
    /// The X, Escape, a click on the backdrop.
    Close,
}

/// `SEND_SELECTED_COUNT_SELECTION_LIMIT_DESCRIPTOR`.
#[must_use]
pub fn send_label(count: usize, limit: usize) -> String {
    format!("Send ({count}/{limit})")
}

/// Whether the user may send in `channel`: always in a DM, with VIEW_CHANNEL and
/// SEND_MESSAGES in a guild.
fn can_send(app: &App, me: Snowflake, channel: &Channel) -> bool {
    channel.guild_id.is_none()
        || app
            .guilds
            .permissions_in(me, channel)
            .contains(Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES)
}

/// The modal's model.
#[must_use]
pub fn model(app: &App, state: &State) -> ForwardModel {
    let me = app.session.user().map(|user| user.id);
    let query = state.query.trim().to_lowercase();
    let mut dms: Vec<&Channel> = Vec::new();
    let mut channels: Vec<&Channel> = Vec::new();
    for channel in app.channels.by_id.values() {
        if channel.id == state.channel_id || !me.is_some_and(|me| can_send(app, me, channel)) {
            continue;
        }
        match channel.r#type {
            ChannelType::Dm | ChannelType::GroupDm => dms.push(channel),
            ChannelType::GuildText | ChannelType::GuildAnnouncement => channels.push(channel),
            _ => {}
        }
    }
    // The latest conversation first.
    dms.sort_by_key(|channel| std::cmp::Reverse((channel.last_message_id, channel.id)));
    // By guild, then as the sidebar orders channels.
    channels.sort_by_key(|channel| (channel.guild_id, channel.position, channel.id));
    let full = state.selected.len() >= LIMIT;
    let rows = dms
        .into_iter()
        .chain(channels)
        .map(|channel| {
            let kind = match channel.r#type {
                ChannelType::Dm => DestinationKind::Dm,
                ChannelType::GroupDm => DestinationKind::GroupDm,
                _ => DestinationKind::Channel,
            };
            let detail = channel.guild_id.and_then(|guild| {
                app.guilds
                    .by_id
                    .get(&guild)
                    .map(|record| record.guild.name.clone())
            });
            let selected = state.selected.contains(&channel.id);
            Destination {
                channel_id: channel.id,
                kind,
                name: channel_name(app, channel),
                detail,
                selected,
                enabled: selected || !full,
            }
        })
        .filter(|row| query.is_empty() || row.name.to_lowercase().contains(&query))
        .collect();
    ForwardModel {
        rows,
        send_label: send_label(state.selected.len(), LIMIT),
        can_send: !state.selected.is_empty(),
    }
}

/// Applies `message` to the open modal and says what the store is told. The modal stays open
/// under the token warning, so that a cancel goes back to it.
pub fn update(state: &mut ActionsState, message: Message, app: &App) -> Vec<UserAction> {
    let Some(open) = &mut state.forward else {
        return Vec::new();
    };
    match message {
        Message::Query(query) => open.query = query,
        Message::Toggle(channel) => open.toggle(channel),
        Message::Comment(comment) => open.comment = comment,
        Message::Close => state.forward = None,
        Message::Send => {
            if open.selected.is_empty() {
                return Vec::new();
            }
            let action = match open.media {
                Some(media) => UserAction::ForwardAttachment {
                    channel_id: open.channel_id,
                    message_id: open.message_id,
                    media,
                    destinations: open.selected.clone(),
                    comment: open.comment.trim().to_owned(),
                },
                None => UserAction::Forward {
                    channel_id: open.channel_id,
                    message_id: open.message_id,
                    destinations: open.selected.clone(),
                    comment: open.comment.trim().to_owned(),
                },
            };
            let warns = forward_needs_token_warning(
                app,
                (open.channel_id, open.message_id),
                open.media.is_some(),
                &open.selected,
                &open.comment,
            );
            if !warns {
                state.forward = None;
            }
            return vec![action];
        }
    }
    Vec::new()
}

/// `base` with the modal over it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &App,
    state: &State,
    names: Option<&crate::widgets::emoji::EmojiImages<'_>>,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Close);
    let card = view_with(&model(app, state), state, names).map(wrap);
    iced::widget::stack![
        base,
        on_escape(backdrop_over(card, close.clone()), Some(close)),
    ]
    .into()
}

/// The card.
pub fn view<'a>(model: &ForwardModel, state: &State) -> Element<'a, Message> {
    view_with(model, state, None)
}

/// [`view`] with the destinations' names' emoji drawn as images from `names` (#655).
pub fn view_with<'a>(
    model: &ForwardModel,
    state: &State,
    names: Option<&crate::widgets::emoji::EmojiImages<'_>>,
) -> Element<'a, Message> {
    let close = button(
        svg(icons::svg(IconName::X))
            .width(ROW_ICON)
            .height(ROW_ICON)
            .style(palette::svg::icon),
    )
    .padding(0)
    .style(|_: &Theme, _| button::Style::default())
    .on_press(Message::Close);
    let header = row![title(TITLE), space().width(Fill), close].align_y(Center);
    let search = text_input(SEARCH, &state.query)
        .on_input(Message::Query)
        .size(NAME_SIZE)
        .padding(INPUT_PADDING)
        .style(input_style);
    let rows = Column::with_children(
        model
            .rows
            .iter()
            .map(|destination| destination_row(destination, names)),
    );
    let list = scrollable(rows).height(LIST_HEIGHT);
    let comment = text_input(COMMENT_PLACEHOLDER, &state.comment)
        .on_input(Message::Comment)
        .size(NAME_SIZE)
        .padding(INPUT_PADDING)
        .style(input_style);
    let send = buttons::primary(&model.send_label).width(iced::Length::Shrink);
    let send = if model.can_send {
        send.on_press(Message::Send)
    } else {
        send
    };
    let footer = row![
        space().width(Fill),
        buttons::secondary(super::confirm::CANCEL).on_press(Message::Close),
        send,
    ]
    .spacing(8.0);
    container(
        column![header, search, list, comment, footer]
            .spacing(GAP)
            .padding(PADDING),
    )
    .width(WIDTH)
    .style(card_style)
    .on_glass(Part::Modal, modal::RADIUS)
}

/// A destination: its icon, its name (and guild), the checkbox.
fn destination_row<'a>(
    destination: &Destination,
    names: Option<&crate::widgets::emoji::EmojiImages<'_>>,
) -> Element<'a, Message> {
    let icon = match destination.kind {
        DestinationKind::Dm => IconName::At,
        DestinationKind::GroupDm => IconName::Users,
        DestinationKind::Channel => IconName::Hash,
    };
    // The name's emoji as images (#655).
    let mut lines = Column::new().push(
        crate::widgets::emoji_text::name(&destination.name, names)
            .size(NAME_SIZE)
            .line_height(18.0)
            .font(FONT_SANS_MEDIUM),
    );
    if let Some(detail) = &destination.detail {
        lines = lines.push(
            text(detail.clone())
                .size(DETAIL_SIZE)
                .line_height(LineHeight::Absolute(Pixels(16.0)))
                .style(palette::text::muted)
                .wrapping(text::Wrapping::None),
        );
    }
    let selected = destination.selected;
    let check: Element<'a, Message> = if selected {
        svg(icons::svg(IconName::Check))
            .width(CHECKBOX - 6.0)
            .height(CHECKBOX - 6.0)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_on_brand_primary),
            })
            .into()
    } else {
        space().into()
    };
    let checkbox = container(check)
        .center(CHECKBOX)
        .style(move |theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: selected.then(|| colors.brand_primary.into()),
                border: border::rounded(CHECKBOX_RADIUS)
                    .width(1)
                    .color(if selected {
                        colors.brand_primary
                    } else {
                        colors.text_primary_muted
                    }),
                ..container::Style::default()
            }
        });
    let content = row![
        svg(icons::svg(icon))
            .width(ROW_ICON)
            .height(ROW_ICON)
            .style(palette::svg::icon_muted),
        container(lines).width(Fill),
        checkbox,
    ]
    .spacing(ROW_GAP)
    .align_y(Center);
    let enabled = destination.enabled;
    let row = button(container(content).height(ROW_HEIGHT).align_y(Center))
        .width(Fill)
        .padding(ROW_PADDING)
        .style(move |theme: &Theme, status| {
            let colors = theme.colors();
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: (hovered && enabled).then(|| colors.background_modifier_hover.into()),
                text_color: if enabled {
                    colors.text_primary
                } else {
                    colors.text_primary_muted
                },
                border: border::rounded(ROW_RADIUS),
                ..button::Style::default()
            }
        });
    if enabled {
        row.on_press(Message::Toggle(destination.channel_id)).into()
    } else {
        row.into()
    }
}

/// The search and comment fields: `--background-tertiary` with a
/// `--background-modifier-accent` border.
fn input_style(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let colors = theme.colors();
    text_input::Style {
        background: colors.background_tertiary.into(),
        border: border::rounded(INPUT_RADIUS).width(1).color(match status {
            text_input::Status::Focused { .. } => colors.brand_primary,
            _ => colors.background_modifier_accent,
        }),
        icon: colors.text_primary_muted,
        placeholder: colors.text_primary_muted,
        value: colors.text_primary,
        selection: colors.text_selection,
    }
}

//! The message context menu (#129; `fork:fluxer_app/src/features/ui/action_menu/MessageContextMenu.tsx:423-664`,
//! `channel/components/MessageActionMenu.tsx`), on [`context_menu`]: the four quick
//! reactions in a row, "Add reaction" with a submenu of 16 and "Other reaction…" (the emoji
//! picker), "View reactions"; Edit, Reply, Forward, Create thread; Copy text, Pin/Unpin,
//! Bookmark, Mark as unread, Copy message link, Suppress embeds ("Publish" of an
//! announcement message after Create thread, from [`publish`]); "Remove reactions" (a
//! submenu of the message's emoji), "Remove all reactions", Delete; Copy message ID. A failed
//! message has "Try again" and Delete.
//!
//! The groups and items are the store's ([`ActionsModel::menu`](flaxative_core::chat::ActionsModel));
//! items a permission denies are left out, as the original hides them, and Edit in a closed or
//! locked thread is disabled with the reason under it. [`model`] is the testable half,
//! [`over`] draws the open menu over the screen.
//!
//! A right click on an invite card (#632) opens the menu of its message with the card's
//! "Copy community ID" (a guild invite) and "Copy channel ID" in a group after it
//! (`InviteEmbedContextMenu.tsx`; [`State::invite`]). Its "Report community" is not offered:
//! the client has no community report.
//!
//! A right click on the message that holds the text selection (#946) opens the menu with
//! [`COPY`] first, in a group of its own, and without the reactions' items
//! (`MessageContextMenu.tsx`: `hasSelectionGroup` replaces `renderReactionsHeader`). The
//! text is taken when the menu opens ([`State::copy`]): a press on the item clears the
//! selection before the item acts.

use flaxative_core::App;
use flaxative_core::chat::{ActionBlock, EmojiRef, MessageAction};
use flaxative_core::selectors::quick_reactions;
use fluxer_proto::{ReactionEmoji, Snowflake};
use iced::widget::text::LineHeight;
use iced::widget::{Row, button, container, row, text};
use iced::{Center, Fill, Padding, Pixels, Point, Rectangle, Size, border};
use url::Url;

use super::{Message, label};
use crate::Element;
use crate::screens::main::announcements::publish;
use crate::screens::main::expressions::emoji_grid;
use crate::screens::main::screenshare::picker::on_escape;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::widgets::context_menu::{self, ITEM_HEIGHT, Item, Menu};
use crate::widgets::emoji::{self, EmojiImages};
use crate::widgets::text_selection::SelectedText;

/// `COPY_DESCRIPTOR` (`MessageContextMenu.tsx`): copies the selected text.
pub const COPY: &str = "Copy";

/// `OTHER_REACTION_DESCRIPTOR`.
pub const OTHER_REACTION: &str = "Other reaction…";
/// How many emoji the "Add reaction" submenu offers.
pub const ADD_REACTION_COUNT: usize = 16;
/// How many quick reactions the menu's first row has.
pub const QUICK_REACTION_COUNT: usize = 4;
/// `.quickReactionItem`: a row of square emoji buttons.
const QUICK_ROW_HEIGHT: f32 = 40.0;
pub const QUICK_EMOJI: f32 = 24.0;
/// `.emojiSubmenuIcon`: the emoji before a submenu row's name.
const SUBMENU_EMOJI: f32 = 18.0;
/// `.item`: padding, radius, gap and type, as `context_menu`'s rows.
const ITEM_PADDING: Padding = Padding {
    top: 5.0,
    right: 8.0,
    bottom: 5.0,
    left: 8.0,
};
const ITEM_RADIUS: f32 = 6.0;
const ITEM_GAP: f32 = 8.0;
const LABEL_SIZE: f32 = 13.0;
const LABEL_LINE_HEIGHT: f32 = 18.0;

/// An open message menu: whose, where (window coordinates), which submenu is open.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    pub position: Point,
    pub submenu: Option<usize>,
    /// The text selected in the message when the menu opened: the menu starts with
    /// [`COPY`].
    pub copy: Option<SelectedText>,
    /// The ids of the invite card the menu opened on: its copy rows end the menu.
    pub invite: Option<InviteIds>,
}

/// `COPY_COMMUNITY_ID_DESCRIPTOR` and `COPY_CHANNEL_ID_DESCRIPTOR`: the invite card's rows.
pub const COPY_COMMUNITY_ID: &str = "Copy community ID";
pub const COPY_CHANNEL_ID: &str = "Copy channel ID";

/// What an invite card's menu can copy (`InviteEmbed.tsx` `handleContextMenu`): the
/// invite's guild, and its channel (a guild's or the group DM).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InviteIds {
    pub guild: Option<Snowflake>,
    pub channel: Option<Snowflake>,
}

impl InviteIds {
    /// Whether there is nothing to copy (the card has no menu of its own).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.guild.is_none() && self.channel.is_none()
    }

    /// The rows, in the original's order: the community's, then the channel's.
    #[must_use]
    pub fn rows(&self) -> Vec<(&'static str, flaxative_core::IdKind, Snowflake)> {
        use flaxative_core::IdKind;
        let mut rows = Vec::new();
        if let Some(guild) = self.guild {
            rows.push((COPY_COMMUNITY_ID, IdKind::Guild, guild));
        }
        if let Some(channel) = self.channel {
            rows.push((COPY_CHANNEL_ID, IdKind::Channel, channel));
        }
        rows
    }
}

/// The reactions' items, which the menu leaves out when it starts with [`COPY`].
fn is_reaction_header(action: MessageAction) -> bool {
    matches!(
        action,
        MessageAction::QuickReactions(_)
            | MessageAction::AddReaction
            | MessageAction::ViewReactions
    )
}

/// What a row of the menu is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// A plain item.
    Plain,
    /// The quick reactions, in one row.
    QuickReactions(Vec<EmojiRef>),
    /// "Add reaction": these emoji, then "Other reaction…".
    AddReaction(Vec<EmojiRef>),
    /// "Remove reactions": the message's emoji.
    RemoveReactions(Vec<ReactionEmoji>),
}

/// A row of the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuRow {
    pub action: MessageAction,
    pub label: &'static str,
    pub danger: bool,
    /// Why the row is disabled, on a line under its label.
    pub blocked: Option<&'static str>,
    pub kind: RowKind,
}

/// The menu: groups of rows, a line between groups.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuModel {
    pub groups: Vec<Vec<MenuRow>>,
}

/// The menu of `message_id`.
#[must_use]
pub fn model(app: &App, channel_id: Snowflake, message_id: Snowflake) -> MenuModel {
    let actions = publish::actions(app, channel_id, message_id, false);
    let reactions = || -> Vec<ReactionEmoji> {
        flaxative_core::chat::known::message(app, channel_id, message_id)
            .map(|(_, message)| {
                message
                    .reactions
                    .iter()
                    .filter(|reaction| reaction.count > 0)
                    .map(|reaction| reaction.emoji.clone())
                    .collect()
            })
            .unwrap_or_default()
    };
    let groups = actions
        .menu
        .into_iter()
        .map(|group| {
            group
                .items
                .into_iter()
                .filter(|item| !item.reason.is_some_and(ActionBlock::hides))
                .map(|item| MenuRow {
                    action: item.action,
                    label: label(item.action),
                    danger: item.danger,
                    blocked: item.reason.and_then(ActionBlock::text),
                    kind: match item.action {
                        MessageAction::QuickReactions(n) => {
                            RowKind::QuickReactions(quick_reactions(app, Some(channel_id), usize::from(n)))
                        }
                        MessageAction::AddReaction => {
                            RowKind::AddReaction(quick_reactions(app, Some(channel_id), ADD_REACTION_COUNT))
                        }
                        MessageAction::RemoveReactions => RowKind::RemoveReactions(reactions()),
                        _ => RowKind::Plain,
                    },
                })
                .collect::<Vec<_>>()
        })
        .filter(|group| !group.is_empty())
        .collect();
    MenuModel { groups }
}

/// The animated emoji of the open menu: the quick-reaction row's, which play whatever
/// "Animate emoji" says (`QuickReactionsRow.tsx`, `renderQuickReactionEmoji`), and the "Add
/// reaction" submenu's while animated emoji play (`getReactionSubmenuEmojiSrc`, #552).
#[must_use]
pub fn wanted_animated(app: &App, state: &State) -> Vec<Url> {
    let flaxative_core::Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        return Vec::new();
    };
    let submenu = crate::screens::main::media::animate_emoji(app);
    model(app, state.channel_id, state.message_id)
        .groups
        .iter()
        .flatten()
        .filter_map(|entry| match &entry.kind {
            RowKind::QuickReactions(emoji) => Some((emoji, QUICK_EMOJI)),
            RowKind::AddReaction(emoji) if submenu => Some((emoji, SUBMENU_EMOJI)),
            _ => None,
        })
        .flat_map(|(emoji, size)| emoji.iter().map(move |emoji| (emoji, size)))
        .filter(|(emoji, _)| matches!(emoji, EmojiRef::Custom { animated: true, .. }))
        .filter_map(|(emoji, size)| {
            emoji::url(&emoji_grid::to_widget(emoji), endpoints, size, true)
        })
        .collect()
}

/// `base` with the open menu over it. Escape closes it, as a click outside does.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &App,
    state: &State,
    images: Option<EmojiImages<'_>>,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let mut model = model(app, state.channel_id, state.message_id);
    if state.copy.is_some() {
        for group in &mut model.groups {
            group.retain(|entry| !is_reaction_header(entry.action));
        }
        model.groups.retain(|group| !group.is_empty());
    }
    let invite = state.invite.map(|ids| ids.rows()).unwrap_or_default();
    if model.groups.is_empty() && state.copy.is_none() && invite.is_empty() {
        return closed(base);
    }
    let (channel_id, message_id) = (state.channel_id, state.message_id);
    let action = {
        let wrap = wrap.clone();
        move |action, anchor| {
            wrap(Message::Action {
                channel_id,
                message_id,
                action,
                anchor,
            })
        }
    };
    let react = {
        let wrap = wrap.clone();
        move |emoji: &EmojiRef| {
            wrap(Message::QuickReaction {
                channel_id,
                message_id,
                emoji: emoji.clone(),
            })
        }
    };
    let images = images.as_ref();
    let mut items: Vec<Item<'a, M>> = Vec::new();
    if state.copy.is_some() {
        items.push(Item::Action {
            label: COPY.to_owned(),
            on_press: wrap(Message::CopySelection),
            danger: false,
            hint: None,
            disabled: false,
            icon: None,
        });
    }
    for (index, group) in model.groups.iter().enumerate() {
        if index > 0 || state.copy.is_some() {
            items.push(Item::Separator);
        }
        for entry in group {
            items.push(match &entry.kind {
                RowKind::Plain => Item::Action {
                    label: entry.label.to_owned(),
                    on_press: action(entry.action, None),
                    danger: entry.danger,
                    hint: entry.blocked.map(str::to_owned),
                    disabled: entry.blocked.is_some(),
                    icon: None,
                },
                RowKind::QuickReactions(emoji) => Item::Custom {
                    content: Row::with_children(emoji.iter().map(|emoji| {
                        // The row plays animated emoji always (`renderQuickReactionEmoji`).
                        quick_button(
                            emoji_picture(emoji, QUICK_EMOJI, images, true),
                            react(emoji),
                        )
                    }))
                    .spacing(ITEM_GAP)
                    .into(),
                    height: QUICK_ROW_HEIGHT,
                },
                RowKind::AddReaction(emoji) => {
                    // The submenu plays animated emoji while they play elsewhere
                    // (`useReactionSubmenuEmojiSrc`, `useShouldAnimate`).
                    let animate = crate::screens::main::media::animate_emoji(app);
                    let mut rows: Vec<Item<'a, M>> = emoji
                        .iter()
                        .map(|emoji| Item::Custom {
                            content: emoji_row(
                                emoji_picture(emoji, SUBMENU_EMOJI, images, animate),
                                shortcode(emoji),
                                react(emoji),
                            ),
                            height: ITEM_HEIGHT,
                        })
                        .collect();
                    // The picker opens where the menu is.
                    let anchor = Rectangle::new(state.position, Size::ZERO);
                    rows.push(Item::Action {
                        label: OTHER_REACTION.to_owned(),
                        on_press: action(MessageAction::AddReaction, Some(anchor)),
                        danger: false,
                        hint: None,
                        disabled: false,
                        icon: None,
                    });
                    Item::Submenu {
                        label: entry.label.to_owned(),
                        on_press: None,
                        items: rows,
                    }
                }
                RowKind::RemoveReactions(reactions) => Item::Submenu {
                    label: entry.label.to_owned(),
                    on_press: None,
                    items: reactions
                        .iter()
                        .map(|reaction| {
                            let emoji = to_emoji(reaction);
                            Item::Custom {
                                content: emoji_row(
                                    emoji_picture(&emoji, SUBMENU_EMOJI, images, false),
                                    shortcode(&emoji),
                                    wrap(Message::RemoveReactions {
                                        channel_id,
                                        message_id,
                                        emoji: reaction.clone(),
                                    }),
                                ),
                                height: ITEM_HEIGHT,
                            }
                        })
                        .collect(),
                },
            });
        }
    }
    if !invite.is_empty() && !items.is_empty() {
        items.push(Item::Separator);
    }
    for (label, kind, id) in invite {
        items.push(Item::Action {
            label: label.to_owned(),
            on_press: wrap(Message::CopyId(kind, id)),
            danger: false,
            hint: None,
            disabled: false,
            icon: None,
        });
    }
    let close = wrap(Message::CloseMenu);
    let submenu = wrap.clone();
    let menu = context_menu::view(
        base,
        Menu {
            items,
            anchor: state.position,
            open_submenu: state.submenu,
            on_submenu: Box::new(move |index| submenu(Message::Submenu(index))),
            on_close: close.clone(),
        },
    );
    on_escape(menu, Some(close))
}

/// `base` as [`over`] has it while no menu is open: the same layers, nothing over it, so
/// that the menu opening or closing leaves the screen's widget state alone (#552).
pub fn closed<'a, M: Clone + 'a>(base: Element<'a, M>) -> Element<'a, M> {
    crate::screens::main::screenshare::picker::inert(crate::widgets::covered::alone(base))
}

/// A reaction as the pickers name emoji.
fn to_emoji(reaction: &ReactionEmoji) -> EmojiRef {
    match reaction.id {
        Some(id) => EmojiRef::Custom {
            id,
            name: reaction.name.clone(),
            animated: reaction.animated,
        },
        None => EmojiRef::Unicode(reaction.name.clone()),
    }
}

/// `getEmojiNameWithColons`: `:name:` (the Unicode emoji's first name).
#[must_use]
pub fn shortcode(emoji: &EmojiRef) -> String {
    let name = match emoji {
        EmojiRef::Unicode(surrogates) => flaxative_emoji::dataset()
            .by_surrogate(surrogates)
            .map_or_else(|| surrogates.clone(), |emoji| emoji.name().to_owned()),
        EmojiRef::Custom { name, .. } => name.clone(),
    };
    format!(":{name}:")
}

/// `emoji` at `size`: its image (playing when `animate`), else the Unicode glyph, else
/// nothing.
fn emoji_picture<'a, M: 'a>(
    emoji: &EmojiRef,
    size: f32,
    images: Option<&EmojiImages<'_>>,
    animate: bool,
) -> Element<'a, M> {
    let widget = emoji_grid::to_widget(emoji);
    match (images, widget) {
        (Some(images), widget) => emoji::view(&widget, size, images, animate),
        (None, emoji::EmojiRef::Unicode(glyph)) => text(glyph)
            .size(size * 0.85)
            .line_height(LineHeight::Absolute(Pixels(size)))
            .into(),
        (None, emoji::EmojiRef::Custom { .. }) => {
            iced::widget::space().width(size).height(size).into()
        }
    }
}

/// `.quickReactionItem`: a square button around one emoji.
fn quick_button<'a, M: Clone + 'a>(picture: Element<'a, M>, on_press: M) -> Element<'a, M> {
    button(container(picture).center(QUICK_ROW_HEIGHT))
        .width(QUICK_ROW_HEIGHT)
        .height(QUICK_ROW_HEIGHT)
        .padding(0)
        .style(item_style)
        .on_press(on_press)
        .into()
}

/// A submenu row with an emoji and its name.
fn emoji_row<'a, M: Clone + 'a>(
    picture: Element<'a, M>,
    name: String,
    on_press: M,
) -> Element<'a, M> {
    button(
        row![
            picture,
            text(name)
                .size(LABEL_SIZE)
                .line_height(Pixels(LABEL_LINE_HEIGHT))
                .font(FONT_SANS_MEDIUM)
                .width(Fill),
        ]
        .spacing(ITEM_GAP)
        .align_y(Center),
    )
    .width(Fill)
    .height(ITEM_HEIGHT)
    .padding(ITEM_PADDING)
    .style(item_style)
    .on_press(on_press)
    .into()
}

/// `.item`: `--text-primary`, `--background-modifier-hover` when hovered.
fn item_style(theme: &Theme, status: button::Status) -> button::Style {
    let colors = theme.colors();
    button::Style {
        background: matches!(status, button::Status::Hovered | button::Status::Pressed)
            .then(|| colors.background_modifier_hover.into()),
        text_color: colors.text_primary,
        border: border::rounded(ITEM_RADIUS),
        ..button::Style::default()
    }
}

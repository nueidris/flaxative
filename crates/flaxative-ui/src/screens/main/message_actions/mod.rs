//! What can be done with one message (Text chat spec §3.6, §9.6; #129): the [`hover_bar`] over
//! the hovered row (Shift expands it), the message context menu ([`menu`], on a right click or
//! the bar's More), the [`confirm`] modals in front of delete, pin, unpin, suppress embeds and
//! remove all reactions (Shift-click skips them), and the [`forward`] modal.
//!
//! Which items there are, in which order and whether the user may use them is the store's
//! ([`flaxative_core::selectors::message_actions`]); this module names and draws them and turns a
//! click into the `UserAction`s the store understands ([`update`]). [`State`] is the view
//! state: whether Shift is held, the open menu, the open forward modal, the "Remove all
//! reactions" confirm (the store has no confirm for it) and whether the pointer is on a bar.
//! The bar's "Add reaction" and the menu's "Other reaction…" open the expression picker,
//! which is the main screen's: [`Outcome::picker`] says so.
//!
//! "Create thread" opens Text chat 31's create pane, which is the main screen's:
//! [`Outcome::create_thread`] says so.

pub mod confirm;
pub mod forward;
pub mod hover_bar;
pub mod menu;

use flaxative_core::chat::{CopyWhat, EmojiRef, MessageAction, PickTarget};
use flaxative_core::selectors::message_actions;
use flaxative_core::{App, MessageState, ReportAction, UserAction};
use fluxer_proto::{ReactionEmoji, Snowflake};
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, overlay, renderer};
use iced::{Element as IcedElement, Event, Length, Point, Rectangle, Size, Vector, mouse};

use super::expressions;
use crate::Element;
use crate::theme::Theme;
use crate::theme::icons::IconName;
use crate::widgets::context_menu;

/// Between the bar's More and the menu it opens to its left (`openFromElementLeftStart`).
const MENU_GAP: f32 = 8.0;

/// The view state of the message actions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// Shift is held: the bar expands, and a click skips the confirms.
    pub shift: bool,
    /// The open context menu.
    pub menu: Option<menu::State>,
    /// The open forward modal.
    pub forward: Option<forward::State>,
    /// The "Remove all reactions" confirm, for this message (channel, message).
    pub remove_all: Option<(Snowflake, Snowflake)>,
    /// The pointer is on the hover bar of this message (the bar floats over the row's top
    /// edge, so the row itself no longer counts as hovered then).
    pub bar_hovered: Option<Snowflake>,
    /// The pointer is on this bar quick reaction (message, animated custom emoji): it plays
    /// even with "Animate emoji" off.
    pub quick_reaction_hovered: Option<(Snowflake, Snowflake)>,
    /// The store's unpin confirm of this message (channel, message) was asked by the X in
    /// the pins popout: it shows that popout's own strings (`ChannelPinsContent.tsx`).
    pub pins_unpin: Option<(Snowflake, Snowflake)>,
}

impl State {
    /// Closes the menu and the modals of this view (another channel opened).
    pub fn close_all(&mut self) {
        self.menu = None;
        self.forward = None;
        self.remove_all = None;
        self.bar_hovered = None;
        self.quick_reaction_hovered = None;
        self.pins_unpin = None;
    }
}

/// What the user did with a message's actions.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// An item of the bar or the menu was clicked; `anchor` is the clicked button's bounds
    /// in window coordinates, for what opens beside it (the menu, the emoji picker).
    Action {
        channel_id: Snowflake,
        message_id: Snowflake,
        action: MessageAction,
        anchor: Option<Rectangle>,
    },
    /// A quick reaction (the bar's, the menu's row, the "Add reaction" submenu) was clicked.
    QuickReaction {
        channel_id: Snowflake,
        message_id: Snowflake,
        emoji: EmojiRef,
    },
    /// An emoji of the "Remove reactions" submenu: everyone's reactions with it go.
    RemoveReactions {
        channel_id: Snowflake,
        message_id: Snowflake,
        emoji: ReactionEmoji,
    },
    /// The row was right-clicked at `position` (window coordinates).
    OpenMenu {
        channel_id: Snowflake,
        message_id: Snowflake,
        position: Point,
    },
    /// An invite card of the row was right-clicked at `position` (window coordinates): the
    /// message menu with the card's "Copy community ID" and "Copy channel ID" after it
    /// (`InviteEmbedContextMenu.tsx`, #632).
    OpenInviteMenu {
        channel_id: Snowflake,
        message_id: Snowflake,
        ids: menu::InviteIds,
        position: Point,
    },
    /// The invite menu's "Copy community ID" or "Copy channel ID".
    CopyId(flaxative_core::IdKind, Snowflake),
    /// Open a submenu of the menu, or close it.
    Submenu(Option<usize>),
    /// A click outside the menu, or Escape.
    CloseMenu,
    /// The menu's "Copy": the text that was selected when it opened goes to the clipboard
    /// (the shell takes it from [`menu::State::copy`] before it gets here; #946).
    CopySelection,
    /// The pointer entered or left the hover bar of this message.
    BarHovered {
        message_id: Snowflake,
        entered: bool,
    },
    /// The pointer entered or left the bar's quick reaction of animated custom emoji
    /// `emoji` (it plays while hovered, `QuickReactionButton`'s `isHovering`).
    QuickReactionHovered {
        message_id: Snowflake,
        emoji: Snowflake,
        entered: bool,
    },
    /// The row was double-clicked.
    DoubleClick {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// Something happened in a confirm modal.
    Confirm(confirm::Message),
    /// Something happened in the forward modal.
    Forward(forward::Message),
}

/// What [`update`] asks for besides the state it changed.
#[derive(Clone, Debug, Default)]
pub struct Outcome {
    /// What the store is told.
    pub actions: Vec<UserAction>,
    /// The expression picker opens (`Message::Open` with a reaction target).
    pub picker: Option<expressions::Message>,
    /// The thread create pane opens on this message (`(channel, message)`).
    pub create_thread: Option<(Snowflake, Snowflake)>,
}

impl Outcome {
    fn actions(actions: Vec<UserAction>) -> Self {
        Self {
            actions,
            picker: None,
            create_thread: None,
        }
    }
}

/// The original's name of an item (`CommonMessageDescriptors.ts`, `MessageActionMenu.tsx`,
/// `MessageContextMenu.tsx`, `MessageActionBar.tsx`). The quick reactions have none.
#[must_use]
pub const fn label(action: MessageAction) -> &'static str {
    match action {
        MessageAction::QuickReactions(_) => "",
        MessageAction::AddReaction => "Add reaction",
        MessageAction::ViewReactions => "View reactions",
        MessageAction::Edit => "Edit message",
        MessageAction::Reply => "Reply",
        MessageAction::Forward => "Forward",
        MessageAction::CreateThread => "Create thread",
        MessageAction::CopyText => "Copy text",
        // `MessageActionMenu.tsx:407-421` (read aloud).
        MessageAction::SpeakMessage => "Speak message",
        MessageAction::StopSpeaking => "Stop speaking",
        MessageAction::Pin => "Pin message",
        MessageAction::Unpin => "Unpin message",
        MessageAction::Bookmark => "Bookmark message",
        MessageAction::RemoveBookmark => "Remove bookmark",
        MessageAction::MarkUnread => "Mark as unread",
        MessageAction::CopyLink => "Copy message link",
        MessageAction::SuppressEmbeds => "Suppress embeds",
        MessageAction::UnsuppressEmbeds => "Unsuppress embeds",
        MessageAction::RemoveReactions => "Remove reactions",
        MessageAction::RemoveAllReactions => "Remove all reactions",
        MessageAction::Delete => "Delete message",
        MessageAction::CopyId => "Copy message ID",
        MessageAction::More => "More",
        MessageAction::Retry => "Try again",
        MessageAction::Publish => "Publish",
        MessageAction::Published => "Published",
        MessageAction::ReportMessage => "Report message",
        MessageAction::EndPoll => "End poll now",
    }
}

/// The icon of an item of the bar (`ContextMenuIcons.tsx`, drawn at 20 px).
#[must_use]
pub const fn icon(action: MessageAction) -> IconName {
    match action {
        MessageAction::AddReaction | MessageAction::QuickReactions(_) => IconName::Smiley,
        MessageAction::Edit => IconName::PencilSimple,
        MessageAction::Reply => IconName::ArrowBendUpLeft,
        MessageAction::Forward => IconName::ArrowBendUpRight,
        MessageAction::CreateThread => IconName::Chats,
        MessageAction::CopyId => IconName::Snowflake,
        MessageAction::CopyLink => IconName::Link,
        MessageAction::MarkUnread => IconName::EnvelopeOpen,
        MessageAction::Pin | MessageAction::Unpin => IconName::PushPin,
        MessageAction::Bookmark | MessageAction::RemoveBookmark => IconName::BookmarkSimple,
        MessageAction::Delete
        | MessageAction::RemoveReactions
        | MessageAction::RemoveAllReactions => IconName::Trash,
        MessageAction::Retry => IconName::ArrowsClockwise,
        MessageAction::Publish | MessageAction::Published => IconName::Megaphone,
        MessageAction::ReportMessage => IconName::Flag,
        MessageAction::EndPoll => IconName::Poll,
        MessageAction::SpeakMessage => IconName::SpeakerHigh,
        MessageAction::StopSpeaking => IconName::SpeakerSlash,
        MessageAction::More
        | MessageAction::ViewReactions
        | MessageAction::CopyText
        | MessageAction::SuppressEmbeds
        | MessageAction::UnsuppressEmbeds => IconName::DotsThree,
    }
}

/// Applies `message` and says what the store is told and whether the picker opens.
pub fn update(state: &mut State, message: Message, app: &App) -> Outcome {
    match message {
        Message::Action {
            channel_id,
            message_id,
            action,
            anchor,
        } => {
            state.menu = None;
            state.pins_unpin = None;
            click(state, app, (channel_id, message_id), action, anchor)
        }
        Message::QuickReaction {
            channel_id,
            message_id,
            emoji,
        } => {
            state.menu = None;
            Outcome::actions(vec![UserAction::PickEmoji {
                target: PickTarget::Reaction {
                    channel_id,
                    message_id,
                },
                emoji,
                keep_open: false,
            }])
        }
        Message::RemoveReactions {
            channel_id,
            message_id,
            emoji,
        } => {
            state.menu = None;
            Outcome::actions(vec![UserAction::RemoveAllReactions {
                channel_id,
                message_id,
                emoji: Some(emoji),
            }])
        }
        Message::OpenMenu {
            channel_id,
            message_id,
            position,
        } => {
            state.menu = menu::model(app, channel_id, message_id)
                .groups
                .iter()
                .any(|group| !group.is_empty())
                .then_some(menu::State {
                    channel_id,
                    message_id,
                    position,
                    submenu: None,
                    copy: None,
                    invite: None,
                });
            Outcome::actions(menu_bookmark(app, channel_id, message_id))
        }
        // The card's ids make a group of their own: the menu always has a row.
        Message::OpenInviteMenu {
            channel_id,
            message_id,
            ids,
            position,
        } => {
            state.menu = (!ids.is_empty()).then_some(menu::State {
                channel_id,
                message_id,
                position,
                submenu: None,
                copy: None,
                invite: Some(ids),
            });
            Outcome::actions(menu_bookmark(app, channel_id, message_id))
        }
        Message::CopyId(kind, id) => {
            state.menu = None;
            Outcome::actions(vec![UserAction::CopyId(kind, id)])
        }
        Message::Submenu(index) => {
            if let Some(menu) = &mut state.menu {
                menu.submenu = index;
            }
            Outcome::default()
        }
        Message::CloseMenu | Message::CopySelection => {
            state.menu = None;
            Outcome::default()
        }
        Message::BarHovered {
            message_id,
            entered,
        } => {
            if entered {
                state.bar_hovered = Some(message_id);
            } else if state.bar_hovered == Some(message_id) {
                state.bar_hovered = None;
                state.quick_reaction_hovered = None;
            }
            Outcome::default()
        }
        Message::QuickReactionHovered {
            message_id,
            emoji,
            entered,
        } => {
            if entered {
                state.quick_reaction_hovered = Some((message_id, emoji));
            } else if state.quick_reaction_hovered == Some((message_id, emoji)) {
                state.quick_reaction_hovered = None;
            }
            Outcome::default()
        }
        Message::DoubleClick {
            channel_id,
            message_id,
        } => Outcome::actions(double_click(app, channel_id, message_id, state.shift)),
        Message::Confirm(message) => Outcome::actions(confirm::update(state, message, app)),
        Message::Forward(message) => Outcome::actions(forward::update(state, message, app)),
    }
}

/// Whether `action` shows the message's bookmark state.
const fn shows_bookmark(action: MessageAction) -> bool {
    matches!(
        action,
        MessageAction::Bookmark | MessageAction::RemoveBookmark
    )
}

/// The menu of `message_id` opened: its bookmark item needs a current state
/// (`MessageActionMenu.tsx:186-192`).
fn menu_bookmark(app: &App, channel_id: Snowflake, message_id: Snowflake) -> Vec<UserAction> {
    menu::model(app, channel_id, message_id)
        .groups
        .iter()
        .flatten()
        .any(|row| shows_bookmark(row.action))
        .then_some(UserAction::RefreshBookmark {
            channel_id,
            message_id,
        })
        .into_iter()
        .collect()
}

/// The bar of `message_id` is on screen: with its bookmark button (only the bar Shift
/// expands has one) it needs a current state (`MessageActionBar.tsx:308-314`).
#[must_use]
pub fn bar_bookmark(
    state: &State,
    app: &App,
    channel_id: Snowflake,
    message_id: Snowflake,
) -> Option<UserAction> {
    hover_bar::model(app, channel_id, message_id, state.shift)?
        .iter()
        .any(|entry| matches!(entry, hover_bar::BarEntry::Button(button) if shows_bookmark(button.action)))
        .then_some(UserAction::RefreshBookmark {
            channel_id,
            message_id,
        })
}

/// `messageDoubleClickActions`: the user's own message is edited, another is replied to.
fn double_click(
    app: &App,
    channel_id: Snowflake,
    message_id: Snowflake,
    shift: bool,
) -> Vec<UserAction> {
    if !app.chat.settings.message_double_click_actions {
        return Vec::new();
    }
    let sent = app
        .messages
        .by_channel
        .get(&channel_id)
        .and_then(|channel| channel.items.get(&message_id))
        .is_some_and(|record| record.state == MessageState::Sent);
    if !sent {
        return Vec::new();
    }
    let bar = message_actions(app, channel_id, message_id, false).bar;
    let has = |action| bar.iter().any(|item| item.action == action && item.enabled);
    if has(MessageAction::Edit) {
        vec![UserAction::StartEdit {
            channel_id,
            message_id,
        }]
    } else if has(MessageAction::Reply) {
        vec![UserAction::StartReply {
            channel_id,
            message_id,
            mention: !shift,
        }]
    } else {
        Vec::new()
    }
}

/// What a click on `action` does.
fn click(
    state: &mut State,
    app: &App,
    (channel_id, message_id): (Snowflake, Snowflake),
    action: MessageAction,
    anchor: Option<Rectangle>,
) -> Outcome {
    let shift = state.shift;
    let actions = match action {
        // Drawn as emoji buttons, which send `QuickReaction`.
        MessageAction::QuickReactions(_)
        // The submenus open on hover.
        | MessageAction::RemoveReactions => Vec::new(),
        // Text chat 31's create pane.
        MessageAction::CreateThread => {
            return Outcome {
                create_thread: Some((channel_id, message_id)),
                ..Outcome::default()
            };
        }
        MessageAction::AddReaction => {
            return Outcome {
                actions: Vec::new(),
                create_thread: None,
                picker: Some(expressions::Message::Open {
                    target: PickTarget::Reaction {
                        channel_id,
                        message_id,
                    },
                    anchor,
                }),
            };
        }
        MessageAction::More => {
            let position = anchor.map_or(Point::ORIGIN, |anchor| {
                Point::new(
                    (anchor.x - context_menu::WIDTH - MENU_GAP).max(0.0),
                    anchor.y,
                )
            });
            state.menu = Some(menu::State {
                channel_id,
                message_id,
                position,
                submenu: None,
                copy: None,
                invite: None,
            });
            menu_bookmark(app, channel_id, message_id)
        }
        MessageAction::ViewReactions => first_reaction(app, channel_id, message_id)
            .map(|emoji| UserAction::OpenReactors {
                channel_id,
                message_id,
                emoji,
            })
            .into_iter()
            .collect(),
        MessageAction::Edit => vec![UserAction::StartEdit {
            channel_id,
            message_id,
        }],
        MessageAction::Reply => vec![UserAction::StartReply {
            channel_id,
            message_id,
            mention: !shift,
        }],
        MessageAction::Forward => {
            state.forward = Some(forward::State::new(channel_id, message_id));
            Vec::new()
        }
        MessageAction::CopyText => vec![UserAction::CopyMessage(
            CopyWhat::Text,
            channel_id,
            message_id,
        )],
        // Read aloud (Task 14): the machine's speaker.
        MessageAction::SpeakMessage => vec![UserAction::ReadAloud(
            flaxative_core::read_aloud::machine::ReadAloudAction::SpeakMessage {
                channel_id,
                message_id,
            },
        )],
        MessageAction::StopSpeaking => vec![UserAction::ReadAloud(
            flaxative_core::read_aloud::machine::ReadAloudAction::StopSpeaking,
        )],
        MessageAction::CopyLink => vec![UserAction::CopyMessage(
            CopyWhat::Link,
            channel_id,
            message_id,
        )],
        MessageAction::CopyId => vec![UserAction::CopyMessage(
            if shift { CopyWhat::IdPair } else { CopyWhat::Id },
            channel_id,
            message_id,
        )],
        MessageAction::Pin | MessageAction::Unpin => vec![UserAction::PinMessage {
            channel_id,
            message_id,
            pin: action == MessageAction::Pin,
            confirmed: shift,
        }],
        MessageAction::Bookmark | MessageAction::RemoveBookmark => {
            vec![UserAction::ToggleBookmark {
                channel_id,
                message_id,
            }]
        }
        MessageAction::MarkUnread => vec![UserAction::MarkUnread {
            channel_id,
            message_id,
        }],
        // The menu toggles without asking (`requestToggleSuppressEmbeds`); the embed's X
        // asks first.
        MessageAction::SuppressEmbeds | MessageAction::UnsuppressEmbeds => {
            vec![UserAction::SuppressEmbeds {
                channel_id,
                message_id,
                confirmed: true,
            }]
        }
        MessageAction::RemoveAllReactions => {
            if shift {
                vec![UserAction::RemoveAllReactions {
                    channel_id,
                    message_id,
                    emoji: None,
                }]
            } else {
                state.remove_all = Some((channel_id, message_id));
                Vec::new()
            }
        }
        MessageAction::Delete => vec![UserAction::DeleteMessage {
            channel_id,
            message_id,
            confirmed: shift,
        }],
        MessageAction::Publish => vec![UserAction::Crosspost {
            channel_id,
            message_id,
            confirmed: shift,
        }],
        // Shown disabled.
        MessageAction::Published => Vec::new(),
        MessageAction::EndPoll => vec![UserAction::EndPoll {
            channel_id,
            message_id,
            confirmed: false,
        }],
        // The report flow (Daily use 23; its modal is Daily use 39).
        MessageAction::ReportMessage => vec![UserAction::Report(ReportAction::Open {
            channel_id,
            message_id,
        })],
        // The failed message's provisional id is its nonce.
        MessageAction::Retry => vec![UserAction::RetrySend {
            nonce: message_id.to_string(),
        }],
    };
    Outcome::actions(actions)
}

/// The first reaction of the message: "View reactions" opens the reactors on it.
fn first_reaction(
    app: &App,
    channel_id: Snowflake,
    message_id: Snowflake,
) -> Option<ReactionEmoji> {
    flaxative_core::chat::known::message(app, channel_id, message_id)?
        .1
        .reactions
        .first()
        .map(|reaction| reaction.emoji.clone())
}

/// `row` that reports a right click (where, in window coordinates) and, with `on_double`, a
/// double click: the message's context menu and the double-click setting.
pub fn row_input<'a, M: Clone + 'a>(
    row: Element<'a, M>,
    on_right: impl Fn(Point) -> M + 'a,
    on_double: Option<M>,
) -> Element<'a, M> {
    let row: Element<'a, M> = match on_double {
        Some(message) => iced::widget::mouse_area(row)
            .on_double_click(message)
            .into(),
        None => row,
    };
    IcedElement::new(RightClick {
        content: row,
        on_right: Box::new(on_right),
    })
}

/// Reports a right press with the pointer's window position. Inside the message list the
/// layout and the cursor iced hands down are in the list's content coordinates; the pointer's
/// window position comes with every move, so the difference is the offset to add back (as
/// `popout::trigger` does).
struct RightClick<'a, M> {
    content: Element<'a, M>,
    on_right: Box<dyn Fn(Point) -> M + 'a>,
}

/// Window position minus the position iced reports, from the last pointer move.
#[derive(Default)]
struct Offset(Vector);

impl<M> Widget<M, Theme, iced::Renderer> for RightClick<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Offset>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Offset::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        if let Event::Mouse(mouse::Event::CursorMoved { position }) = event
            && let Some(local) = cursor.position()
        {
            let offset: &mut Offset = tree.state.downcast_mut();
            offset.0 = *position - local;
        }
        if shell.is_event_captured() {
            return;
        }
        if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) = event
            && let Some(position) = cursor.position_over(layout.bounds())
        {
            let offset: &Offset = tree.state.downcast_ref();
            shell.publish((self.on_right)(position + offset.0));
            shell.capture_event();
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

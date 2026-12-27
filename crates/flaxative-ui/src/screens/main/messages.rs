//! The message view of the main screen: the message list of the selected channel with the
//! composer under it.
//!
//! [`State`] is the view-local part: the composer's text boxes, which spoilers are revealed,
//! and the parsed Markdown of the open channel (parsed once per message, on the snapshot
//! that brings it, not on every frame). [`model`] is the testable half of what is shown;
//! [`view`] draws the list with only the rows that show (see
//! [`message_list`](crate::widgets::message_list)); [`update`] turns what the user does
//! into the `UserAction`s the store understands: a click on a reply line, a pin message's
//! link or a forward's source jumps; a reaction pill toggles; "Click to view all reactions"
//! opens the [reactors modal](super::modals::reactors), whose open state is kept here.
//! The hovered row has the [hover bar](super::message_actions::hover_bar) at its top
//! right, a right click opens the message's context menu, and a double click edits or
//! replies when the setting is on; their state is [`State::actions`].
//!
//! Around the list (Text chat 33, spec §9.9): the new-messages divider before the first
//! unread message, the new-messages bar over the top of the list while the channel is unread
//! ("Mark as read" acks it), the "Jump to present" pill at its bottom while the loaded
//! messages do not reach the newest one, and the list's report of whether it is at its end
//! (`UserAction::ViewportAtBottom`), from which the store acks the channel being read (#60).
//!
//! A thread's messages (in the full view and in the side panel, Text chat 44) start with its
//! [welcome section](super::threads::welcome) once the history reaches the start; its
//! starter message (type 21) is drawn as the [parent's message](super::threads::starter);
//! the composer has the thread's [notices](super::threads::notices) over it, or the locked
//! one in its place.
//!
//! The text of the list's messages can be selected with the mouse, within one message
//! (#946, [`text_selection`]): the selection is [`State`]'s, [`update`] makes and extends it
//! from what the rows report, [`State::sync_to`] drops it when its channel changes or its
//! message is edited, deleted or opened for editing, and [`selected_text`] is what Ctrl+C
//! and the menu's "Copy" copy.

use std::collections::{BTreeSet, HashMap, HashSet};

use flaxative_core::chat::navigation;
use flaxative_core::chat::poll_model;
use flaxative_core::chat::thread_admin::StarterModel;
use flaxative_core::selectors::{MessageListItem, message_list_with_offset};
use flaxative_core::theme_css::Part;
use flaxative_core::{App, MessageState, UserAction};
use fluxer_markdown_parser::Node;
use fluxer_proto::Snowflake;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Renderer as _, Shell, Widget, overlay, renderer};
use iced::widget::container;
use iced::{Event, Fill, Length, Point, Rectangle, Size, Vector, mouse};
use time::UtcOffset;
use url::Url;

use super::composer::status_rail::{self, panel_gap};
use super::composer::{self, ComposerOptions};
use super::message_actions::{self, hover_bar};
use super::modals::{poll_voters, reactors};
use crate::Element;
use crate::theme::{Theme, skin};
use crate::widgets::day_separator;
use crate::widgets::message_content::{
    attachments, audio, forward, poll, reactions, reply_preview, system,
};
use crate::widgets::message_list::blocked_group::{self, BlockedGroupView};
use crate::widgets::message_list::{MessageList, ScrollMemory, dividers};
use crate::widgets::message_row::{self, RowCtx, RowModel};
use crate::widgets::panel::panel;
use crate::widgets::rich_text::{self, parse_message};
use crate::widgets::text_selection::{self, List, RowSelection, SelectedText, TextSelection};

/// The composer never takes more than this share of the message view.
pub const COMPOSER_MAX_SHARE: f32 = 0.5;

/// A message's content and what the parser made of it.
#[derive(Clone, Debug)]
struct Parsed {
    content: String,
    nodes: Vec<Node>,
    /// The texts of its poll, which does not change.
    poll: Vec<Node>,
}

/// The view-local state of the message view.
#[derive(Clone, Debug)]
pub struct State {
    /// The channel the rest belongs to.
    channel: Option<Snowflake>,
    /// The composer: its text box, the inline edit box and the plus menu.
    pub composer: composer::State,
    /// Revealed spoilers, by message and spoiler index.
    revealed: HashMap<Snowflake, BTreeSet<usize>>,
    /// Revealed spoilered attachments, by attachment id.
    revealed_attachments: HashSet<Snowflake>,
    /// The parsed content of the channel's messages.
    parsed: HashMap<Snowflake, Parsed>,
    /// The current time in Unix seconds, for relative `<t:…>` timestamps.
    pub now_unix: i64,
    /// The reactors modal is open (its content is the store's `chat.reactions.reactors`).
    reactors_open: bool,
    /// What the user has picked on the channel's polls, by message.
    polls: HashMap<Snowflake, poll::Local>,
    /// The modal of a poll's voters is open (its content is the store's `chat.polls.voters`).
    voters_open: bool,
    /// The message actions: Shift, the open context menu, the forward modal, the hovered
    /// bar (Text chat 29).
    pub actions: message_actions::State,
    /// The follow modal and the open community card (Text chat 48).
    pub announcements: super::announcements::State,
    /// Which list this is, for its text selection.
    list: List,
    /// The text selected in one of the list's messages (#946).
    selection: Option<TextSelection>,
    /// Where the list is, kept for when its account is shown again (multi-instance plan
    /// Task 19).
    scroll: ScrollMemory,
    /// The ticket of the last request for the list to go to its end
    /// (`MessageList::to_end`, #418).
    to_end: u64,
}

impl Default for State {
    fn default() -> Self {
        Self {
            channel: None,
            composer: composer::State::default(),
            revealed: HashMap::new(),
            revealed_attachments: HashSet::new(),
            parsed: HashMap::new(),
            now_unix: 0,
            reactors_open: false,
            polls: HashMap::new(),
            voters_open: false,
            actions: message_actions::State::default(),
            announcements: super::announcements::State::default(),
            list: List::Channel,
            selection: None,
            scroll: ScrollMemory::default(),
            to_end: 0,
        }
    }
}

impl State {
    /// The state of the message view of `list` (the thread side panel's is
    /// [`List::ThreadPanel`]).
    #[must_use]
    pub fn for_list(list: List) -> Self {
        Self {
            list,
            ..Self::default()
        }
    }

    /// The account leaves the screen: the list comes back where it is now when the account
    /// is shown again ([`ScrollMemory::park`]).
    pub(crate) fn park_scroll(&self) {
        self.scroll.park();
    }

    /// The ticket of the last request for the list to go to its end (#418).
    #[must_use]
    pub fn to_end(&self) -> u64 {
        self.to_end
    }

    /// The text selection in this list's messages.
    #[must_use]
    pub fn text_selection(&self) -> Option<&TextSelection> {
        self.selection.as_ref()
    }

    /// Drops the text selection; whether there was one.
    pub fn clear_text_selection(&mut self) -> bool {
        self.selection.take().is_some()
    }

    /// The button that drags the selection went up.
    pub fn end_selection_drag(&mut self) {
        if let Some(selection) = &mut self.selection {
            selection.dragging = false;
        }
    }

    /// Brings the state up to date with a new snapshot of the store: another channel gets
    /// its own draft in the text box, and new or edited messages are parsed.
    pub fn sync(&mut self, app: &App) {
        self.sync_to(app, app.ui.selected_channel);
    }

    /// [`sync`](Self::sync) for the messages of `channel` instead of the selected channel's:
    /// the thread side panel keeps its own state for its thread.
    pub fn sync_to(&mut self, app: &App, channel: Option<Snowflake>) {
        if channel != self.channel {
            self.channel = channel;
            self.revealed.clear();
            self.revealed_attachments.clear();
            self.parsed.clear();
            self.reactors_open = false;
            self.polls.clear();
            self.voters_open = false;
            self.actions.close_all();
            self.announcements.close_all();
            self.selection = None;
        }
        if let Some(channel) = channel {
            self.composer.sync(app, channel);
        }
        let Some(messages) = channel.and_then(|channel| app.messages.by_channel.get(&channel))
        else {
            self.parsed.clear();
            return;
        };
        for (id, record) in &messages.items {
            let content = &record.message.content;
            if self
                .parsed
                .get(id)
                .is_none_or(|parsed| parsed.content != *content)
            {
                self.parsed.insert(
                    *id,
                    Parsed {
                        content: content.clone(),
                        nodes: parse_message(content),
                        poll: poll::text_nodes(&record.message),
                    },
                );
            }
        }
        // Deleted messages, and provisional ids the server's message has replaced.
        if self.parsed.len() > messages.items.len() {
            self.parsed.retain(|id, _| messages.items.contains_key(id));
        }
        // The selection goes with its message: deleted, edited, or being edited.
        if let Some(selection) = &self.selection {
            let kept = messages
                .items
                .get(&selection.message)
                .is_some_and(|record| {
                    text_selection::content_hash(&record.message.content) == selection.content
                })
                && self.composer.editing() != Some(selection.message);
            if !kept {
                self.selection = None;
            }
        }
    }

    /// The parsed content and poll texts of the open channel's messages, in no particular
    /// order.
    pub fn parsed_nodes(&self) -> impl Iterator<Item = &[Node]> {
        self.parsed
            .values()
            .flat_map(|parsed| [parsed.nodes.as_slice(), parsed.poll.as_slice()])
    }

    /// The spoilered attachments the user has revealed in the open channel.
    #[must_use]
    pub fn revealed_attachments(&self) -> &HashSet<Snowflake> {
        &self.revealed_attachments
    }

    /// The spoilers of `message`'s text the user has revealed in this view.
    #[must_use]
    pub fn revealed_spoilers(&self, message: Snowflake) -> Option<&BTreeSet<usize>> {
        self.revealed.get(&message)
    }

    /// What the user has picked on `message`'s poll in this view.
    #[must_use]
    pub fn poll(&self, message: Snowflake) -> Option<&poll::Local> {
        self.polls.get(&message)
    }

    /// The channel this state was last synced to.
    #[must_use]
    pub fn channel(&self) -> Option<Snowflake> {
        self.channel
    }

    /// Whether the reactors modal is open.
    #[must_use]
    pub fn reactors_open(&self) -> bool {
        self.reactors_open
    }

    /// Whether the modal of a poll's voters is open.
    #[must_use]
    pub fn voters_open(&self) -> bool {
        self.voters_open
    }

    /// What is typed into the composer.
    #[must_use]
    pub fn draft_text(&self) -> String {
        self.composer.text()
    }
}

/// What the user did in the message view.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Composer(composer::Message),
    /// The row of a group of messages from blocked users was clicked: reveal the group
    /// starting at `first_id`, or hide it when it is `revealed` (Daily use 37b).
    BlockedGroup {
        first_id: Snowflake,
        revealed: bool,
    },
    /// The list was scrolled close to its oldest message.
    ReachedTop,
    /// "Retry" of the failed message with this nonce was clicked.
    Retry {
        nonce: String,
    },
    /// "Cancel upload" of the pending message with this nonce was clicked.
    CancelUpload {
        nonce: String,
    },
    /// A link or a spoiler of this message was clicked.
    RichText {
        message: Snowflake,
        event: rich_text::Message,
    },
    /// Something of an attachment of this message was clicked.
    Attachment {
        message: Snowflake,
        event: attachments::Message,
    },
    /// Something of an embed of this message was clicked.
    Embed {
        message: Snowflake,
        event: crate::widgets::message_content::embed::Message,
    },
    /// Something of an invite card was clicked (Daily use 34a).
    Invite(crate::widgets::message_content::invite::Message),
    /// The pointer entered or left this message's row.
    Hovered {
        message: Snowflake,
        entered: bool,
    },
    /// An author's avatar or name was clicked at `bounds` (window coordinates).
    OpenProfile {
        user_id: Snowflake,
        bounds: iced::Rectangle,
    },
    /// The pointer entered (`hovered`) or left an author's avatar or name (#218).
    HoverProfile {
        user_id: Snowflake,
        hovered: bool,
    },
    /// An author's community tag chip was clicked at `bounds` (#1530; `main::update` takes it
    /// before it gets here).
    OpenTagCard {
        guild_id: Snowflake,
        bounds: iced::Rectangle,
    },
    /// A message author was right-pressed at `position` (window coordinates): the user menu
    /// of `user_id`, about `message` of `channel_id` (`main::update` takes it before it gets
    /// here; Daily use 31). `message` is `None` for a mention.
    OpenUserMenu {
        user_id: Snowflake,
        channel_id: Snowflake,
        message: Option<Snowflake>,
        position: iced::Point,
    },
    /// A button of a DM's welcome section (`main::update` takes it before it gets here).
    Dms(super::dms::Message),
    /// Something happened on a reply line.
    Reply(reply_preview::Message),
    /// Something happened in a forwarded snapshot.
    Forward(forward::Message),
    /// Something happened in a system message.
    System(system::Message),
    /// Something happened in the reactions row of `message`.
    Reactions {
        message: Snowflake,
        event: reactions::Message,
    },
    /// Something happened in the reactors modal.
    Reactors(reactors::Message),
    /// Something happened on the poll of `message`.
    Poll {
        message: Snowflake,
        event: poll::Message,
    },
    /// Something happened in the modal of a poll's voters.
    PollVoters(poll_voters::Message),
    /// Something happened in a message's hover bar, its context menu, a confirm or the
    /// forward modal.
    Actions(message_actions::Message),
    /// The thread chip under a message was clicked: open the thread in the side panel.
    OpenThread(Snowflake),
    /// The list reached (`true`) or left (`false`) its end.
    AtBottom(bool),
    /// The messages the list shows now (their ids): its GIFVs play while in view (Text
    /// chat 67; `main::update` takes it).
    VisibleRows(Vec<Snowflake>),
    /// The text of the new-messages bar was clicked: jump to the first unread message.
    JumpToFirstUnread,
    /// "Mark as read" of the new-messages bar.
    MarkRead,
    /// "Jump to present" of the pill at the bottom of the list.
    JumpToPresent,
    /// This message was double-clicked (only sent while "Double-click a message to edit or
    /// reply" is on).
    DoubleClicked(Snowflake),
    /// A thread's composer notice: "Join thread".
    ThreadNotice(super::threads::notices::Message),
    /// Something happened in a forum post's actions under its starter (Text chat 45;
    /// `main::update` takes "React to post", which opens the emoji picker).
    PostActions(super::forum::post_actions::Message),
    /// The publish nudge, or a crossposted copy's author (Text chat 48).
    Announcements(super::announcements::Message),
}

/// `UserAction::OpenProfile` of `user_id` next to `bounds`, in the channel's guild.
fn open_profile(
    app: &App,
    channel_id: Snowflake,
    user_id: Snowflake,
    bounds: iced::Rectangle,
) -> UserAction {
    UserAction::OpenProfile {
        user_id,
        guild_id: guild_of(app, channel_id),
        anchor: flaxative_core::ProfileAnchor {
            x: bounds.x,
            y: bounds.y,
            width: bounds.width,
            height: bounds.height,
        },
    }
}

/// Applies `message` to the view-local state and says what the store has to be told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    let Some(channel_id) = app.ui.selected_channel else {
        return Vec::new();
    };
    update_in(state, message, app, channel_id)
}

/// [`update`] for the message view of `channel_id` (the thread side panel's).
pub fn update_in(
    state: &mut State,
    message: Message,
    app: &App,
    channel_id: Snowflake,
) -> Vec<UserAction> {
    match message {
        Message::Composer(message) => composer::update(
            &mut state.composer,
            message,
            app,
            channel_id,
            std::time::Instant::now(),
        ),
        Message::BlockedGroup { first_id, revealed } => vec![UserAction::RevealBlockedGroup {
            channel_id,
            message_id: (!revealed).then_some(first_id),
        }],
        Message::ReachedTop => vec![UserAction::ScrolledToOldest(channel_id)],
        Message::Retry { nonce } => vec![UserAction::RetrySend { nonce }],
        Message::CancelUpload { nonce } => vec![UserAction::CancelUpload { nonce }],
        // Hovering is the media state's, the welcome's buttons the DMs' (`main::update`
        // takes them before they get here).
        Message::Hovered { .. }
        | Message::Dms(_)
        | Message::OpenUserMenu { .. }
        | Message::OpenTagCard { .. } => Vec::new(),
        // In the channel's guild, `None` in a DM.
        Message::OpenProfile { user_id, bounds }
        | Message::RichText {
            event: rich_text::Message::UserPopout { user_id, bounds },
            ..
        }
        | Message::Forward(forward::Message::RichText(rich_text::Message::UserPopout {
            user_id,
            bounds,
        }))
        | Message::Reply(reply_preview::Message::OpenProfile { user_id, bounds })
        | Message::System(system::Message::OpenProfile { user_id, bounds }) => {
            vec![open_profile(app, channel_id, user_id, bounds)]
        }
        Message::HoverProfile { user_id, hovered }
        | Message::Reply(reply_preview::Message::HoverProfile { user_id, hovered })
        | Message::System(system::Message::HoverProfile { user_id, hovered }) => {
            vec![UserAction::HoverProfile {
                user_id,
                guild_id: guild_of(app, channel_id),
                hovered,
            }]
        }
        Message::Reply(reply_preview::Message::Jump {
            channel_id,
            message_id,
        })
        | Message::Forward(forward::Message::Jump {
            channel_id,
            message_id,
        })
        | Message::System(system::Message::Link(system::Link::JumpToMessage {
            channel_id,
            message_id,
        })) => vec![UserAction::JumpToMessage {
            channel_id,
            message_id,
        }],
        Message::Attachment { message, event } => match event {
            attachments::Message::Open(index) => vec![UserAction::OpenMedia {
                channel_id,
                message_id: message,
                index,
            }],
            // Attachment URLs are server data: one that is not a URL is not opened.
            attachments::Message::OpenUrl(url) => Url::parse(&url)
                .map(|url| vec![UserAction::OpenUrl(url)])
                .unwrap_or_default(),
            attachments::Message::RevealSpoiler(attachment) => {
                state.revealed_attachments.insert(attachment);
                Vec::new()
            }
            attachments::Message::Download { url, filename } => {
                vec![UserAction::SaveAttachment { url, filename }]
            }
            // Play, stop, seek, rate and mute; the drags and the hover are the cards' view
            // state (`main::update` takes them first).
            attachments::Message::Audio(event) => {
                audio::action(message, &event).into_iter().collect()
            }
            // "Delete" asks first unless Shift is held (`useDeleteAttachment.tsx:33`).
            attachments::Message::Delete(attachment_id) => vec![UserAction::DeleteAttachment {
                channel_id,
                message_id: message,
                attachment_id,
                confirmed: state.actions.shift,
            }],
            // The saved media modal is the screen's (`main::update` takes it first).
            attachments::Message::Favorite(_) => Vec::new(),
            // The media menu is the main screen's (`main::update` takes it first).
            attachments::Message::Menu { .. } => Vec::new(),
            // A text file's preview: up to 100 lines, or back to 6 (#377).
            attachments::Message::ToggleTextPreview(attachment) => {
                vec![UserAction::ToggleTextPreview(attachment)]
            }
            attachments::Message::CopyTextPreview(attachment) => {
                vec![UserAction::CopyTextPreview(attachment)]
            }
            // Its menu is the main screen's (`main::update` takes it first).
            attachments::Message::TextPreviewMenu { .. } => Vec::new(),
            // The players' (`main::update` takes them first).
            attachments::Message::Video(_) => Vec::new(),
        },
        Message::Embed { message, event } => {
            use crate::widgets::message_content::embed::Message as Embed;
            match event {
                // Embed links are server data: one that is not a URL is not opened; the
                // others go through the external-link warning (Text chat 43).
                Embed::OpenUrl(url) => external(url),
                Embed::Suppress => vec![UserAction::SuppressEmbeds {
                    channel_id,
                    message_id: message,
                    confirmed: false,
                }],
                // An embed's spoiler: its own key in the message's set (#381).
                Embed::Spoiler(key) => {
                    let revealed = state.revealed.entry(message).or_default();
                    if !revealed.remove(&key) {
                        revealed.insert(key);
                    }
                    Vec::new()
                }
                // The players' (`main::update` takes them first).
                Embed::Video(_) => Vec::new(),
                // The media menu is the main screen's (`main::update` takes it first).
                Embed::Menu { .. } => Vec::new(),
                // The lightbox on the embed's gallery or picture (#319, #475).
                Embed::OpenMedia { embed, index } => vec![UserAction::OpenEmbedMedia {
                    channel_id,
                    message_id: message,
                    embed_index: embed,
                    index,
                }],
            }
        }
        Message::System(system::Message::Link(system::Link::OpenPins(channel))) => {
            vec![UserAction::OpenPins(channel)]
        }
        Message::System(system::Message::Link(system::Link::OpenThread(thread)))
        | Message::OpenThread(thread) => vec![UserAction::OpenThread(thread)],
        // `THREAD_BROWSER_OPEN`: the channel's thread browser.
        Message::System(system::Message::Link(system::Link::SeeAllThreads(channel))) => {
            vec![UserAction::OpenThreadBrowser(channel)]
        }
        // `CallCommands.joinCall`.
        Message::System(system::Message::Link(system::Link::JoinCall(channel))) => {
            vec![UserAction::AcceptCall(channel)]
        }
        Message::ThreadNotice(super::threads::notices::Message::Join(thread)) => {
            vec![UserAction::JoinThread(thread)]
        }
        Message::Forward(forward::Message::RichText(event)) => rich_text_event(state, None, event),
        Message::Invite(event) => crate::widgets::message_content::invite::update(app, event),
        Message::Reactions { message, event } => match event {
            reactions::Message::Context(..) => Vec::new(),
            reactions::Message::Toggle(emoji) => vec![UserAction::ToggleReaction {
                channel_id,
                message_id: message,
                emoji,
            }],
            reactions::Message::OpenReactors(emoji) => {
                state.reactors_open = true;
                vec![UserAction::OpenReactors {
                    channel_id,
                    message_id: message,
                    emoji,
                }]
            }
            // `ReactionTooltip.tsx:69-89`: the first reactors, for the tooltip's names.
            reactions::Message::TooltipOpened(emoji) => vec![UserAction::OpenReactionTooltip {
                channel_id,
                message_id: message,
                emoji,
            }],
            // The media state's (`main::update` takes it first).
            reactions::Message::Hover { .. } => Vec::new(),
            // The emoji picker is the main screen's (`main::update` takes it first).
            reactions::Message::AddReaction(_) => Vec::new(),
        },
        Message::Reactors(event) => reactors::update(&mut state.reactors_open, event, app),
        Message::Poll { message, event } => {
            let record = app
                .messages
                .by_channel
                .get(&channel_id)
                .and_then(|messages| messages.items.get(&message));
            let Some(model) = record.and_then(|record| poll_model(app, &record.message)) else {
                return Vec::new();
            };
            let local = state.polls.entry(message).or_default();
            let action = poll::update(local, &event, &model, (channel_id, message));
            state.voters_open |= matches!(action, Some(UserAction::OpenPollVoters { .. }));
            action.into_iter().collect()
        }
        Message::PollVoters(event) => poll_voters::update(&mut state.voters_open, event, app),
        // The emoji picker it may ask for is the main screen's (`main::update` takes
        // these first).
        Message::Actions(message) => actions(state, message, app).actions,
        Message::RichText {
            message,
            event: rich_text::Message::Select(event),
        } => {
            select(state, app, channel_id, message, event);
            Vec::new()
        }
        Message::RichText { message, event } => rich_text_event(state, Some(message), event),
        // The players' (`main::update` takes it first).
        Message::VisibleRows(_) => Vec::new(),
        Message::AtBottom(at_bottom) => vec![UserAction::ViewportAtBottom {
            channel_id,
            at_bottom,
        }],
        Message::JumpToFirstUnread => first_unread(app, channel_id)
            .map(|message_id| {
                vec![UserAction::JumpToMessage {
                    channel_id,
                    message_id,
                }]
            })
            .unwrap_or_default(),
        // The original's `onScrollToPresentAndAck`: to the newest messages, and read. With
        // the newest loaded, the list goes to its end (`scrollSetToBottom`, #418).
        Message::MarkRead => {
            let mut actions = Vec::new();
            if navigation::jump_to_present(app, channel_id) {
                actions.push(UserAction::JumpToPresent(channel_id));
            } else {
                state.to_end += 1;
            }
            actions.push(UserAction::MarkRead(channel_id));
            actions
        }
        Message::JumpToPresent => vec![UserAction::JumpToPresent(channel_id)],
        Message::Announcements(message) => super::announcements::update(
            &mut state.announcements,
            message,
            app,
            state.actions.shift,
        ),
        Message::DoubleClicked(message_id) => {
            double_click(app, channel_id, message_id, state.actions.shift)
                .into_iter()
                .collect()
        }
        Message::PostActions(message) => super::forum::post_actions::update(message),
    }
}

/// `url` opened as an external link (`openExternalUrlWithWarning`): nothing when it is not
/// a URL.
fn external(url: String) -> Vec<UserAction> {
    match Url::parse(&url) {
        Ok(_) => vec![UserAction::OpenExternal { url }],
        Err(_) => Vec::new(),
    }
}

/// Applies a message action and says what it asks for. "View reactions" opens the
/// reactors modal.
pub fn actions(
    state: &mut State,
    message: message_actions::Message,
    app: &App,
) -> message_actions::Outcome {
    let outcome = message_actions::update(&mut state.actions, message, app);
    if outcome
        .actions
        .iter()
        .any(|action| matches!(action, UserAction::OpenReactors { .. }))
    {
        state.reactors_open = true;
    }
    outcome
}

/// The loaded emoji images, when there is the media state and the user is logged in.
#[must_use]
pub fn emoji_images<'a>(
    app: &'a App,
    media: Option<&'a crate::screens::main::media::State>,
) -> Option<crate::widgets::emoji::EmojiImages<'a>> {
    let media = media?;
    let flaxative_core::Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        return None;
    };
    Some(crate::widgets::emoji::EmojiImages {
        images: &media.images,
        endpoints,
        elapsed: media.elapsed,
    })
}

/// The row of `message_id` as the list draws it, alone: the confirm modals' preview. A
/// message that is not loaded (a pin, a search result, #849) is drawn from its listed copy.
#[must_use]
pub fn preview<'a>(
    app: &'a App,
    state: &'a State,
    media: Option<&'a crate::screens::main::media::State>,
    channel_id: Snowflake,
    message_id: Snowflake,
) -> Option<Element<'a, message_row::Message>> {
    let (state_of, message) = flaxative_core::chat::known::message(app, channel_id, message_id)?;
    let record = flaxative_core::MessageRecord {
        message: message.clone(),
        state: state_of,
    };
    let guild = guild_of(app, channel_id);
    let ctx = row_ctx(
        app,
        state,
        media,
        guild,
        message_id,
        &record.message.content,
    );
    Some(message_row::view(&record, false, &ctx))
}

/// A double click on a message (the original's `ChannelMessage.handleDoubleClick`, with
/// "Double-click a message to edit or reply" on): the user's own message is edited inline,
/// anyone else's (or a forward, or a poll) is replied to. Nothing for a message that is not sent, not
/// written by a user (a system message), already being edited or replied to, or in a channel
/// the user cannot send to.
/// With Shift held (Text chat 29) the reply does not mention the author.
fn double_click(
    app: &App,
    channel_id: Snowflake,
    message_id: Snowflake,
    shift: bool,
) -> Option<UserAction> {
    use flaxative_core::selectors::composer::composer;
    use fluxer_proto::MessageType;

    if !app.chat.settings.message_double_click_actions {
        return None;
    }
    let record = app
        .messages
        .by_channel
        .get(&channel_id)?
        .items
        .get(&message_id)?;
    let message = &record.message;
    if record.state != MessageState::Sent
        || !matches!(message.r#type, MessageType::Default | MessageType::Reply)
    {
        return None;
    }
    let composer = composer(app, channel_id);
    if !composer.can_send
        || composer
            .editing
            .as_ref()
            .is_some_and(|editing| editing.message_id == message_id)
    {
        return None;
    }
    let mine = app
        .session
        .user()
        .is_some_and(|me| me.id == message.author.id);
    if mine && message.message_snapshots.is_empty() && message.poll.is_none() {
        return Some(UserAction::StartEdit {
            channel_id,
            message_id,
        });
    }
    if composer
        .reply
        .as_ref()
        .is_some_and(|reply| reply.message_id == message_id)
    {
        return None;
    }
    Some(UserAction::StartReply {
        channel_id,
        message_id,
        mention: !shift,
    })
}

/// The first loaded message of `channel` after the read state's last read one, while the
/// channel is unread (what the new-messages bar jumps to).
fn first_unread(app: &App, channel: Snowflake) -> Option<Snowflake> {
    navigation::new_messages_bar(app, channel)?;
    let last_read = app
        .read_state
        .by_channel
        .get(&channel)
        .and_then(|state| state.last_message_id);
    app.messages
        .by_channel
        .get(&channel)?
        .items
        .iter()
        .find(|(id, record)| Some(**id) > last_read && record.state == MessageState::Sent)
        .map(|(id, _)| *id)
}

/// A link or a spoiler of a message's text (`message`; a forward's snapshot has no
/// spoiler state of its own yet) was clicked.
fn rich_text_event(
    state: &mut State,
    message: Option<Snowflake>,
    event: rich_text::Message,
) -> Vec<UserAction> {
    match event {
        // Message content is server data: a link that is not a URL is not opened; the others
        // go through the external-link warning (Text chat 43).
        rich_text::Message::LinkClicked(url) => external(url),
        // A mention's menu is the main screen's (`main::update` takes it before it gets here).
        rich_text::Message::UserMenu { .. } => Vec::new(),
        // Not reached: `update` opens the mentioned user's popout before it gets here.
        rich_text::Message::UserPopout { .. } => Vec::new(),
        rich_text::Message::SpoilerToggled(index) => {
            if let Some(message) = message {
                let revealed = state.revealed.entry(message).or_default();
                if !revealed.remove(&index) {
                    revealed.insert(index);
                }
            }
            Vec::new()
        }
        // `update_in` takes a message's selection before it gets here; a forward's text is
        // not selectable.
        rich_text::Message::Select(_) => Vec::new(),
    }
}

/// The text of the blocks of `message` of `channel`, as its row draws them with the
/// selection on; empty when the message is not loaded.
fn selectable_texts(
    app: &App,
    state: &State,
    channel: Snowflake,
    message: Snowflake,
) -> (Vec<text_selection::BlockText>, u64) {
    let Some(record) = app
        .messages
        .by_channel
        .get(&channel)
        .and_then(|messages| messages.items.get(&message))
    else {
        return (Vec::new(), 0);
    };
    let ctx = row_ctx(
        app,
        state,
        None,
        guild_of(app, channel),
        message,
        &record.message.content,
    );
    (
        message_row::selectable_blocks(record, &ctx),
        text_selection::content_hash(&record.message.content),
    )
}

/// A press or a drag on the text of `message` of `channel`: a press starts the selection
/// (a caret, the word or the block), a drag moves its focus.
fn select(
    state: &mut State,
    app: &App,
    channel: Snowflake,
    message: Snowflake,
    event: text_selection::Event,
) {
    match event {
        text_selection::Event::Press { pos, clicks } => {
            let (blocks, content) = selectable_texts(app, state, channel, message);
            if blocks.is_empty() {
                return;
            }
            let (anchor, focus) = text_selection::press(&blocks, pos, clicks);
            state.selection = Some(TextSelection {
                list: state.list,
                message,
                anchor,
                focus,
                dragging: true,
                content,
            });
        }
        text_selection::Event::Drag(pos) => {
            if let Some(selection) = &mut state.selection
                && selection.message == message
                && selection.dragging
            {
                selection.focus = pos;
            }
        }
    }
}

/// The text selected in the messages of `channel` (this state's), when something is.
#[must_use]
pub fn selected_text(state: &State, app: &App, channel: Snowflake) -> Option<SelectedText> {
    let selection = state
        .selection
        .as_ref()
        .filter(|selection| selection.is_selected())?;
    let (blocks, content) = selectable_texts(app, state, channel, selection.message);
    if content != selection.content {
        return None;
    }
    text_selection::copied_text(&blocks, &selection.marks())
}

/// What the message view shows, as plain data.
#[derive(Clone, Debug, PartialEq)]
pub struct MessagesModel {
    /// The open channel.
    pub channel: Option<Snowflake>,
    /// The composer's placeholder: "Message #general", "Message @Ada".
    pub placeholder: String,
    /// The loaded messages, oldest first (day separators are not rows of the model), without
    /// those of blocked users in a group that is not revealed.
    pub rows: Vec<RowModel>,
    /// The rows of the groups of messages from blocked users, oldest first (Daily use 37b).
    pub blocked_groups: Vec<BlockedGroupView>,
    /// The typing line under the composer.
    pub typing: Option<String>,
    /// The message the new-messages divider is drawn before.
    pub divider_before: Option<Snowflake>,
    /// The new-messages bar over the list, while the channel is unread.
    pub new_messages: Option<NewMessagesModel>,
    /// The "Jump to present" pill shows: the loaded messages do not reach the newest one.
    pub jump_to_present: bool,
}

/// The new-messages bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewMessagesModel {
    /// "{n} new messages since {time}".
    pub text: String,
    /// What a click on the text jumps to.
    pub first_unread: Option<Snowflake>,
}

/// The new-messages bar of `channel`, as the user's clock shows its time.
fn new_messages(app: &App, channel: Snowflake, offset: UtcOffset) -> Option<NewMessagesModel> {
    let bar = navigation::new_messages_bar(app, channel)?;
    Some(NewMessagesModel {
        text: dividers::new_messages_text(
            bar.count,
            bar.since.as_offset_date_time(),
            offset,
            flaxative_core::selectors::settings_pages::time_settings(app),
        ),
        first_unread: first_unread(app, channel),
    })
}

pub(super) fn guild_of(app: &App, channel: Snowflake) -> Option<Snowflake> {
    app.channels
        .by_id
        .get(&channel)
        .and_then(|channel| channel.guild_id)
}

fn row_ctx<'a>(
    app: &'a App,
    state: &'a State,
    media: Option<&'a crate::screens::main::media::State>,
    guild: Option<Snowflake>,
    message: Snowflake,
    content: &str,
) -> RowCtx<'a> {
    static NONE_REVEALED: BTreeSet<usize> = BTreeSet::new();
    RowCtx {
        app,
        guild,
        utc_offset: app.utc_offset(),
        now_unix: state.now_unix,
        media,
        nodes: state
            .parsed
            .get(&message)
            .filter(|parsed| parsed.content == content)
            .map(|parsed| parsed.nodes.as_slice()),
        revealed_spoilers: state.revealed.get(&message).unwrap_or(&NONE_REVEALED),
        revealed_attachments: &state.revealed_attachments,
        poll: state.poll(message),
        selection: crate::widgets::text_selection::RowSelection::Off,
    }
}

/// The channels whose messages show: the selected one, and the thread open in the side
/// panel.
pub fn shown_channels(app: &App) -> impl Iterator<Item = Snowflake> {
    let selected = app.ui.selected_channel;
    let thread = app
        .chat
        .threads
        .open_panel
        .filter(|thread| Some(*thread) != selected);
    selected.into_iter().chain(thread)
}

/// The avatars of the authors of the messages the open channel's (and the open thread's)
/// replies point at (16 px, #211) and of who is typing (12 px, #211), and the custom and
/// Unicode emoji of their reactions: more images the message view may show.
#[must_use]
pub fn content_images(
    app: &App,
) -> (
    Vec<flaxative_core::Avatar>,
    Vec<flaxative_core::chat::EmojiRef>,
) {
    let mut avatars = Vec::new();
    let mut emoji = Vec::new();
    for channel in shown_channels(app) {
        for candidate in flaxative_core::selectors::quick_reactions(
            app,
            Some(channel),
            message_actions::menu::ADD_REACTION_COUNT,
        ) {
            if !emoji.contains(&candidate) {
                emoji.push(candidate);
            }
        }
        let Some(messages) = app.messages.by_channel.get(&channel) else {
            continue;
        };
        let guild = guild_of(app, channel);
        content_images_of(app, messages, guild, &mut avatars, &mut emoji);
        // The avatars of who is typing, over the composer (#211).
        avatars.extend(composer::status_rail::typing_avatars(app, channel).shown);
    }
    if let Some(model) = reactors::model(app) {
        emoji.extend(model.tabs.into_iter().map(|tab| tab.emoji));
        avatars.extend(model.rows.into_iter().map(|row| row.avatar));
    }
    if let Some(model) = poll_voters::model(app) {
        avatars.extend(model.rows.into_iter().map(|row| row.avatar));
    }
    (avatars, emoji)
}

/// The animated quick reactions that play now in `state`'s view: those of the hover bar of
/// the hovered row (or of the bar under the pointer) and those of the open context menu's
/// row.
#[must_use]
pub fn actions_wanted_animated(
    app: &App,
    state: &State,
    media: &crate::screens::main::media::State,
) -> Vec<url::Url> {
    let actions = &state.actions;
    let mut urls = Vec::new();
    let hovered_row = match media.hovered {
        Some(crate::screens::main::media::Hovered::Message(id)) => Some(id),
        _ => None,
    };
    for id in hovered_row.into_iter().chain(actions.bar_hovered) {
        let Some(channel) = shown_channels(app).find(|channel| {
            app.messages
                .by_channel
                .get(channel)
                .is_some_and(|messages| messages.items.contains_key(&id))
        }) else {
            continue;
        };
        let hovered = actions
            .quick_reaction_hovered
            .filter(|(message, _)| *message == id)
            .map(|(_, emoji)| emoji);
        urls.extend(hover_bar::wanted_animated(
            app,
            channel,
            id,
            actions.shift,
            hovered,
        ));
    }
    if let Some(menu) = &actions.menu {
        urls.extend(message_actions::menu::wanted_animated(app, menu));
    }
    urls
}

/// The reactions of the shown messages: each emoji with its message.
#[must_use]
pub fn reacted_emoji(app: &App) -> Vec<(Snowflake, flaxative_core::chat::EmojiRef)> {
    shown_channels(app)
        .filter_map(|channel| app.messages.by_channel.get(&channel))
        .flat_map(|messages| messages.items.values())
        .flat_map(|record| {
            record
                .message
                .reactions
                .iter()
                .map(|reaction| (record.message.id, reactions::from_reaction(&reaction.emoji)))
        })
        .collect()
}

pub(super) fn content_images_of(
    app: &App,
    messages: &flaxative_core::ChannelMessages,
    guild: Option<Snowflake>,
    avatars: &mut Vec<flaxative_core::Avatar>,
    emoji: &mut Vec<flaxative_core::chat::EmojiRef>,
) {
    for record in messages.items.values() {
        if let Some(reply_preview::ReplyPreview::Loaded(reply)) =
            reply_preview::model(app, &record.message, guild)
        {
            avatars.push(reply.avatar);
        }
        emoji.extend(
            record
                .message
                .reactions
                .iter()
                .map(|reaction| reactions::from_reaction(&reaction.emoji)),
        );
        emoji.extend(poll::emoji_shown(&record.message));
    }
}

/// The author avatar of every loaded message of the open channel and of the thread open in
/// the side panel, by message id: what the message views may show.
#[must_use]
pub fn author_avatars(app: &App, _state: &State) -> Vec<(Snowflake, flaxative_core::Avatar)> {
    shown_channels(app)
        .flat_map(|channel| {
            let guild = guild_of(app, channel);
            app.messages
                .by_channel
                .get(&channel)
                .into_iter()
                .flat_map(|messages| messages.items.values())
                .flat_map(move |record| {
                    let author = &record.message.author;
                    let own = (
                        record.message.id,
                        message_row::author_avatar(app, guild, author),
                    );
                    // A thread's starter shows the parent's message, with its author.
                    let parent = match super::threads::starter::model(app, &record.message) {
                        Some(StarterModel::Message(parent)) => Some((
                            parent.id,
                            message_row::author_avatar(app, guild, &parent.author),
                        )),
                        _ => None,
                    };
                    std::iter::once(own).chain(parent)
                })
        })
        .collect()
}

/// The author and quoted-starter avatars for one location tab's message list.
pub(super) fn author_avatars_in_channel(
    app: &App,
    channel: Snowflake,
) -> Vec<(Snowflake, flaxative_core::Avatar)> {
    let guild = guild_of(app, channel);
    app.messages
        .by_channel
        .get(&channel)
        .into_iter()
        .flat_map(|messages| messages.items.values())
        .flat_map(|record| {
            let own = (
                record.message.id,
                message_row::author_avatar(app, guild, &record.message.author),
            );
            let parent = match super::threads::starter::model(app, &record.message) {
                Some(StarterModel::Message(parent)) => Some((
                    parent.id,
                    message_row::author_avatar(app, guild, &parent.author),
                )),
                _ => None,
            };
            std::iter::once(own).chain(parent)
        })
        .collect()
}

/// The model of the message view. It has a row for every loaded message, which the view
/// never builds: this is for tests and for callers that need the data.
#[must_use]
pub fn model(app: &App, state: &State) -> MessagesModel {
    let Some(channel) = app.ui.selected_channel else {
        return MessagesModel {
            channel: None,
            placeholder: String::new(),
            rows: Vec::new(),
            blocked_groups: Vec::new(),
            typing: None,
            divider_before: None,
            new_messages: None,
            jump_to_present: false,
        };
    };
    let guild = guild_of(app, channel);
    let timeline = message_list_with_offset(app, channel, app.utc_offset());
    let divider_before = timeline
        .iter()
        .skip_while(|item| !matches!(item, MessageListItem::NewMessagesMarker))
        .find_map(|item| match item {
            MessageListItem::Message { record, .. } => Some(record.message.id),
            MessageListItem::BlockedGroup { first_id, .. } => Some(*first_id),
            _ => None,
        });
    let blocked_groups = timeline
        .iter()
        .filter_map(|item| match item {
            MessageListItem::BlockedGroup {
                first_id,
                count,
                revealed,
            } => Some(BlockedGroupView::new(*first_id, *count, *revealed)),
            _ => None,
        })
        .collect();
    let rows = timeline
        .into_iter()
        .filter_map(|item| match item {
            MessageListItem::DaySeparator(_)
            | MessageListItem::NewMessagesMarker
            | MessageListItem::BlockedGroup { .. } => None,
            MessageListItem::Message {
                record,
                grouped_with_previous,
                ..
            } => {
                let message = &record.message;
                let ctx = row_ctx(app, state, None, guild, message.id, &message.content);
                Some(message_row::model(record, grouped_with_previous, &ctx))
            }
        })
        .collect();
    let composer = composer::model(app, channel, &composer::options(app, channel));
    MessagesModel {
        channel: Some(channel),
        placeholder: composer.placeholder,
        rows,
        blocked_groups,
        typing: composer.typing,
        divider_before,
        new_messages: new_messages(app, channel, app.utc_offset()),
        jump_to_present: navigation::jump_to_present(app, channel),
    }
}

/// Draws the message view of the selected channel; an empty chat surface when there is none.
pub fn view<'a>(app: &'a App, state: &'a State) -> Element<'a, Message> {
    view_with_media(app, state, None)
}

/// [`view`] with the loaded avatars of `media` (without, authors show default avatars).
pub fn view_with_media<'a>(
    app: &'a App,
    state: &'a State,
    media: Option<&'a crate::screens::main::media::State>,
) -> Element<'a, Message> {
    let Some(channel) = app.ui.selected_channel else {
        return container(iced::widget::space())
            .width(Fill)
            .height(Fill)
            .style(skin::surface(Part::ChannelEmpty, surface))
            .into();
    };
    view_channel(
        app,
        state,
        media,
        channel,
        &composer::options(app, channel),
        crate::widgets::composer::EDITOR_ID,
    )
}

/// The message list of `channel` with its composer (set up by `options`, the text box's
/// widget id `editor_id`): the selected channel's in the middle of the screen, a thread's
/// in the side panel.
pub fn view_channel<'a>(
    app: &'a App,
    state: &'a State,
    media: Option<&'a crate::screens::main::media::State>,
    channel: Snowflake,
    options: &ComposerOptions,
    editor_id: &'static str,
) -> Element<'a, Message> {
    view_channel_with_list_id(
        app,
        state,
        media,
        channel,
        options,
        editor_id,
        crate::widgets::message_list::ID,
    )
}

/// `view_channel` with a distinct list operation id for a second visible message surface.
pub fn view_channel_with_list_id<'a>(
    app: &'a App,
    state: &'a State,
    media: Option<&'a crate::screens::main::media::State>,
    channel: Snowflake,
    options: &ComposerOptions,
    editor_id: &'static str,
    list_id: &'static str,
) -> Element<'a, Message> {
    let guild = guild_of(app, channel);
    let composer_view = composer::model(app, channel, options);
    let edit_view = composer_view.clone();
    let images = emoji_images(app, media);
    let double_click = app.chat.settings.message_double_click_actions;
    let items = message_list_with_offset(app, channel, app.utc_offset());
    // A DM's welcome (Text chat 32), or a thread's (Text chat 44), heads its first row once
    // the history reaches the start.
    let reached_start = app
        .messages
        .by_channel
        .get(&channel)
        .is_some_and(|messages| messages.reached_start);
    let welcome = reached_start
        .then(|| flaxative_core::selectors::dm_welcome(app, channel))
        .flatten();
    let thread_welcome = reached_start
        .then(|| super::threads::welcome::model(app, channel))
        .flatten();
    let has_welcome = welcome.is_some() || thread_welcome.is_some();
    // Personal notes have their own section (Text chat 43).
    let notes = matches!(
        welcome,
        Some(flaxative_core::selectors::DmWelcome::PersonalNotes)
    );
    let welcome_height = if thread_welcome.is_some() {
        super::threads::welcome::HEIGHT
    } else if notes {
        super::dms::notes::WELCOME_HEIGHT
    } else {
        super::dms::welcome::HEIGHT
    };
    let welcome_status = flaxative_core::selectors::dm_row(app, channel).and_then(|row| row.status);
    let fallback_media = crate::screens::main::media::State::default();
    let welcome_view =
        move |media: &crate::screens::main::media::State| -> Option<Element<'a, Message>> {
            if let Some(section) = &thread_welcome {
                let names = crate::screens::main::media::name_images(app, media);
                return Some(super::threads::welcome::view(section, names.as_ref()));
            }
            welcome.as_ref().map(|welcome| {
                if notes {
                    return super::dms::notes::welcome(super::dms::notes::own_avatar(app, media));
                }
                super::dms::welcome::view(channel, welcome, welcome_status.clone(), media)
                    .map(Message::Dms)
            })
        };
    let input = composer_with_notice(app, state, &composer_view, editor_id, media, channel);
    if items.is_empty()
        && let Some(section) = welcome_view(media.unwrap_or(&fallback_media))
    {
        let overlays = composer::popup(app, &composer_view, media)
            .map(|popup| (Place::Popup, popup.map(Message::Composer)))
            .into_iter()
            .collect();
        let section = container(section)
            .width(Fill)
            .height(Fill)
            .align_bottom(Fill)
            .padding(iced::Padding::ZERO.bottom(under_the_rail(panel_gap(app, channel))))
            .into();
        return chat(app, channel, section, input, overlays);
    }
    let first = items.first().cloned().filter(|_| has_welcome);
    let first_for_measure = first.clone();
    // A forum post's actions follow its starter message (Text chat 45).
    let post_actions = super::forum::post_actions::model(app, channel);
    let starter = post_actions.map(|actions| actions.starter);
    let is_starter = move |item: &MessageListItem<'_>| matches!(item, MessageListItem::Message { record, .. } if Some(record.message.id) == starter);
    // Comfy or Dense, the spacing and the font size (Settings spec §7.1).
    let display = flaxative_core::selectors::settings_pages::message_display(app);
    // The rows of a revealed blocked group sit on its shaded background (#601).
    let revealed = std::rc::Rc::new(blocked_group::revealed_rows(&items));
    let revealed_for_measure = std::rc::Rc::clone(&revealed);
    let list = MessageList::new(
        items,
        move |item, width| {
            let shaded = revealed_for_measure
                .edge(item)
                .map_or(0.0, blocked_group::Edge::extra_height);
            let welcome = if first_for_measure.as_ref() == Some(item) {
                welcome_height
            } else {
                0.0
            };
            let actions = if is_starter(item) {
                super::forum::post_actions::HEIGHT
            } else {
                0.0
            };
            welcome
                + actions
                + shaded
                + match item {
                    MessageListItem::DaySeparator(_) => day_separator::HEIGHT,
                    MessageListItem::NewMessagesMarker => dividers::DIVIDER_HEIGHT,
                    MessageListItem::BlockedGroup { .. } => blocked_group::HEIGHT,
                    MessageListItem::Message {
                        record,
                        grouped_with_previous,
                        ..
                    } => match super::threads::starter::model(app, &record.message) {
                        // A thread's starter is drawn as the parent's message.
                        Some(StarterModel::Message(parent)) => {
                            message_row::estimate_height_in(
                                &super::threads::starter::record(&parent),
                                false,
                                width,
                                &display,
                            ) + super::threads::starter::DIVIDER_HEIGHT
                        }
                        Some(StarterModel::Deleted) => super::threads::starter::DELETED_HEIGHT,
                        Some(StarterModel::Loading) => 0.0,
                        None => message_row::estimate_height_in(
                            record,
                            *grouped_with_previous,
                            width,
                            &display,
                        ),
                    },
                }
        },
        move |item| {
            let row = row_view(
                app,
                state,
                media,
                (channel, guild),
                (&edit_view, images, double_click),
                item,
            );
            let row = match revealed.edge(item) {
                Some(edge) => blocked_group::shade(row, edge),
                None => row,
            };
            let row = match post_actions.filter(|_| is_starter(item)) {
                Some(actions) => iced::widget::column![
                    row,
                    super::forum::post_actions::view(&actions).map(Message::PostActions)
                ]
                .into(),
                None => row,
            };
            match (first.as_ref() == Some(item))
                .then(|| welcome_view(media.unwrap_or(&fallback_media)))
                .flatten()
            {
                Some(section) => iced::widget::column![section, row].into(),
                None => row,
            }
        },
    )
    .id(list_id)
    .key(Some(channel))
    .memory(&state.scroll)
    .end_space(under_the_rail(panel_gap(app, channel)))
    .metrics(message_row::layout_metrics(app))
    .reveal(navigation::reveal(app, channel))
    .to_end(state.to_end)
    .smooth_wheel(super::media::smooth_scrolling(app))
    .on_reach_top(Message::ReachedTop)
    .on_at_bottom(Message::AtBottom)
    .on_visible(Message::VisibleRows);

    let mut overlays = Vec::new();
    if let Some(popup) =
        composer::popup(app, &composer_view, media).map(|popup| popup.map(Message::Composer))
    {
        overlays.push((Place::Popup, popup));
    }
    if let Some(bar) = new_messages(app, channel, app.utc_offset()) {
        overlays.push((
            Place::Top,
            dividers::new_messages_bar(bar.text, Message::JumpToFirstUnread, Message::MarkRead),
        ));
    }
    if navigation::jump_to_present(app, channel) {
        overlays.push((
            Place::Bottom,
            dividers::jump_to_present_bar(Message::JumpToPresent),
        ));
    }

    // The plus menu is drawn over the whole screen by `main::view` (its anchor is in window
    // coordinates).
    chat(app, channel, list.into(), input, overlays)
}

/// How much of the messages panel's end the status rail takes for a [`panel_gap`].
fn under_the_rail(gap: Option<f32>) -> f32 {
    gap.map_or(0.0, |_| status_rail::rail_height())
}

/// `list` as the messages panel over `input`, on the chat surface.
fn chat<'a>(
    app: &App,
    channel: Snowflake,
    list: Element<'a, Message>,
    input: Element<'a, Message>,
    overlays: Vec<(Place, Element<'a, Message>)>,
) -> Element<'a, Message> {
    let list = panel(
        Part::Messages,
        |_: &Theme| container::Style::default(),
        list,
    );
    container(ChatColumn {
        panes: [list, input],
        overlays,
        gap: panel_gap(app, channel),
    })
    .width(Fill)
    .height(Fill)
    .style(skin::surface(Part::Chat, surface))
    .into()
}

/// The composer of `channel`; a thread's has its notice over it, or (locked) in its place.
fn composer_with_notice<'a>(
    app: &'a App,
    state: &'a State,
    composer_view: &composer::ComposerView,
    editor_id: &'static str,
    media: Option<&'a crate::screens::main::media::State>,
    channel: Snowflake,
) -> Element<'a, Message> {
    use super::threads::notices;
    // A barrier takes the composer's place (Daily use 37b).
    if let Some(barrier) = composer::barrier::model(app, channel) {
        return composer::barrier::view(&barrier).map(Message::Composer);
    }
    let notice = notices::model(app, channel);
    let notice_view =
        notice.map(|notice| notices::view(notice, channel).map(Message::ThreadNotice));
    if notice.is_some_and(flaxative_core::chat::thread_admin::ThreadNotice::hides_composer) {
        return notice_view.unwrap_or_else(|| iced::widget::space().into());
    }
    let input = composer::view_with(app, &state.composer, composer_view, editor_id, media)
        .map(Message::Composer);
    match notice_view {
        Some(notice) => iced::widget::column![notice, input].into(),
        None => input,
    }
}

/// What a row's `message` is for the message view; `id` is the row's message, in `channel`.
pub(crate) fn row_message(
    channel: Snowflake,
    id: Snowflake,
    message: message_row::Message,
) -> Message {
    match message {
        message_row::Message::Retry { nonce } => Message::Retry { nonce },
        message_row::Message::CancelUpload { nonce } => Message::CancelUpload { nonce },
        message_row::Message::RichText(event) => Message::RichText { message: id, event },
        message_row::Message::Poll(event) => match event {
            poll::Message::Question(event) => Message::RichText { message: id, event },
            poll::Message::ViewPoll {
                channel_id,
                message_id,
            } => Message::System(system::Message::Link(system::Link::JumpToMessage {
                channel_id,
                message_id,
            })),
            event => Message::Poll { message: id, event },
        },
        message_row::Message::Attachment(event) => Message::Attachment { message: id, event },
        message_row::Message::Embed(event) => Message::Embed { message: id, event },
        message_row::Message::Invite(crate::widgets::message_content::invite::Message::Menu {
            ids,
            position,
        }) => Message::Actions(message_actions::Message::OpenInviteMenu {
            channel_id: channel,
            message_id: id,
            ids,
            position,
        }),
        message_row::Message::Invite(event) => Message::Invite(event),
        message_row::Message::Hovered(entered) => Message::Hovered {
            message: id,
            entered,
        },
        message_row::Message::OpenProfile { user_id, bounds } => {
            Message::OpenProfile { user_id, bounds }
        }
        message_row::Message::HoverAuthor { user_id, hovered } => {
            Message::HoverProfile { user_id, hovered }
        }
        message_row::Message::OpenTagCard { guild_id, bounds } => {
            Message::OpenTagCard { guild_id, bounds }
        }
        message_row::Message::OpenUserMenu { user_id, position } => Message::OpenUserMenu {
            user_id,
            channel_id: channel,
            message: Some(id),
            position,
        },
        message_row::Message::Reply(event) => Message::Reply(event),
        message_row::Message::Forward(event) => Message::Forward(event),
        message_row::Message::System(event) => Message::System(event),
        message_row::Message::Reactions(event) => Message::Reactions { message: id, event },
        message_row::Message::OpenThread(thread) => Message::OpenThread(thread),
        message_row::Message::OpenCrosspostCard { message_id, bounds } => {
            Message::Announcements(super::announcements::Message::OpenCard {
                channel_id: channel,
                message_id,
                bounds,
            })
        }
        message_row::Message::Editor(message) => {
            Message::Composer(composer::Message::EditArea(message))
        }
    }
}

/// What a starter's row (the parent's message `parent`, drawn in the thread) passes on: its
/// author's profile, its links and spoilers, and the hover; what acts on the message itself
/// belongs to the parent's channel and is not sent from the thread.
fn starter_message(parent: Snowflake, message: message_row::Message) -> Message {
    match message {
        message_row::Message::OpenProfile { user_id, bounds } => {
            Message::OpenProfile { user_id, bounds }
        }
        message_row::Message::OpenTagCard { guild_id, bounds } => {
            Message::OpenTagCard { guild_id, bounds }
        }
        message_row::Message::RichText(event) => Message::RichText {
            message: parent,
            event,
        },
        message_row::Message::Hovered(entered) => Message::Hovered {
            message: parent,
            entered,
        },
        message_row::Message::HoverAuthor { user_id, hovered } => {
            Message::HoverProfile { user_id, hovered }
        }
        _ => Message::Hovered {
            message: parent,
            entered: false,
        },
    }
}

/// One row of the message list; the message being edited shows `edit_view`'s edit box.
/// The hovered row (or the one the pointer is on the bar of) gets the hover bar (Text chat
/// 29), a right click its context menu, a double click the `double_click` action.
fn row_view<'a>(
    app: &'a App,
    state: &'a State,
    media: Option<&'a crate::screens::main::media::State>,
    (channel, guild): (Snowflake, Option<Snowflake>),
    (edit_view, images, double_click): (
        &composer::ComposerView,
        Option<crate::widgets::emoji::EmojiImages<'a>>,
        bool,
    ),
    item: &MessageListItem<'a>,
) -> Element<'a, Message> {
    match item {
        MessageListItem::DaySeparator(day) => day_separator::view(*day),
        MessageListItem::NewMessagesMarker => dividers::new_messages_divider(),
        MessageListItem::BlockedGroup {
            first_id,
            count,
            revealed,
        } => blocked_group::view(
            &BlockedGroupView::new(*first_id, *count, *revealed),
            Message::BlockedGroup {
                first_id: *first_id,
                revealed: *revealed,
            },
        ),
        MessageListItem::Message {
            record,
            grouped_with_previous,
            ..
        } => {
            let id = record.message.id;
            // A thread's starter: the parent's message, in the parent's guild.
            if let Some(starter) = super::threads::starter::model(app, &record.message) {
                let parent_ctx = row_ctx(app, state, media, guild, id, "");
                let parent_ctx = RowCtx {
                    nodes: None,
                    ..parent_ctx
                };
                let parent = match &starter {
                    StarterModel::Message(parent) => parent.id,
                    _ => id,
                };
                return super::threads::starter::view(&starter, &parent_ctx)
                    .map(move |message| starter_message(parent, message));
            }
            let ctx = RowCtx {
                selection: RowSelection::On(
                    state
                        .selection
                        .as_ref()
                        .filter(|selection| selection.message == id)
                        .map(TextSelection::marks),
                ),
                ..row_ctx(app, state, media, guild, id, &record.message.content)
            };
            let editor = (state.composer.editing() == Some(id))
                .then(|| composer::edit_box(app, &state.composer, edit_view))
                .flatten();
            let row = message_row::view_tight(
                record,
                *grouped_with_previous,
                &ctx,
                editor.map(|editor| editor.map(message_row::Message::Editor)),
            );
            let row: Element<'a, Message> =
                row.map(move |message| row_message(channel, id, message));
            // The publish nudge under the user's newest unpublished message, in line with
            // the content (`CrosspostPublishNudge`, Text chat 48).
            let row: Element<'a, Message> = if super::announcements::nudge::shows(app, channel, id)
            {
                iced::widget::Column::new()
                    .push(row)
                    .push(
                        container(super::announcements::nudge::view(channel, id).map(|event| {
                            Message::Announcements(super::announcements::Message::Nudge(event))
                        }))
                        .padding(iced::Padding {
                            left: message_row::CONTENT_INSET,
                            bottom: 2.0,
                            ..iced::Padding::ZERO
                        }),
                    )
                    .into()
            } else {
                row
            };
            // The hover bar over the hovered row (or while the pointer is on it).
            let shown = media.is_some_and(|media| {
                media.is_hovered(crate::screens::main::media::Hovered::Message(id))
            }) || state.actions.bar_hovered == Some(id);
            let bar = shown
                .then(|| hover_bar::model(app, channel, id, state.actions.shift))
                .flatten()
                .map(|entries| {
                    let hovered = state
                        .actions
                        .quick_reaction_hovered
                        .filter(|(message, _)| *message == id)
                        .map(|(_, emoji)| emoji);
                    hover_bar::view(
                        &entries,
                        channel,
                        id,
                        images,
                        crate::screens::main::media::animate_emoji(app),
                        hovered,
                    )
                    .map(Message::Actions)
                });
            // `.messageHovered` and `.contextMenuActive`: `--background-modifier-hover` while
            // the row is hovered and while its context menu is open (the menu covers the
            // pointer, `ChannelMessage.tsx:682-686`). A mentioned row keeps its own.
            let menu_open = state
                .actions
                .menu
                .as_ref()
                .is_some_and(|menu| menu.message_id == id);
            // Always the container, so the row's widget tree keeps its shape.
            let lit = (shown || menu_open) && !message_row::mentions_me(app, &record.message);
            let row: Element<'a, Message> = container(row)
                .width(Fill)
                .style(move |theme: &Theme| container::Style {
                    background: lit.then(|| theme.colors().background_modifier_hover.into()),
                    ..container::Style::default()
                })
                .into();
            let row = message_row::spaced(app, row, *grouped_with_previous);
            let row = hover_bar::over(row, bar, *grouped_with_previous);
            message_actions::row_input(
                row,
                move |position| {
                    Message::Actions(message_actions::Message::OpenMenu {
                        channel_id: channel,
                        message_id: id,
                        position,
                    })
                },
                // Text chat 33's double click (`ChannelMessage.handleDoubleClick`).
                (double_click && state.composer.editing() != Some(id))
                    .then_some(Message::DoubleClicked(id)),
            )
        }
    }
}

/// `--background-secondary-lighter` with `--text-chat`: the chat surface.
fn surface(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(theme.colors().background_secondary_lighter.into()),
        text_color: Some(theme.colors().text_chat),
        ..container::Style::default()
    }
}

/// Where an element drawn over the message view goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// The composer's popup (the autocomplete, the `@everyone` confirm): over the bottom of
    /// the list, its lower edge [`composer::POPUP_OFFSET`] above the composer's box.
    Popup,
    /// The new-messages bar: across the top of the list, [`dividers::BANNER_INSET`] in from
    /// its sides.
    Top,
    /// The "Jump to present" pill: in the middle, [`dividers::PILL_MARGIN`] above the
    /// bottom of the list.
    Bottom,
}

/// The message list above the composer. The composer is as high as its text needs, up to
/// [`COMPOSER_MAX_SHARE`] of the whole; the list gets the rest. The overlays (the composer's
/// popup, the bars) are drawn over the list, each on a layer of its own, in order: what is
/// drawn last sees the pointer first, and what it is over the elements under it do not get.
struct ChatColumn<'a> {
    /// The list and the composer.
    panes: [Element<'a, Message>; 2],
    overlays: Vec<(Place, Element<'a, Message>)>,
    /// The space between the list and the composer's box when a theme sets it
    /// ([`panel_gap`]): the list ends where the status rail does. Without one it ends where
    /// the rail begins.
    gap: Option<f32>,
}

impl<'a> ChatColumn<'a> {
    fn children(&self) -> impl Iterator<Item = &Element<'a, Message>> {
        self.panes
            .iter()
            .chain(self.overlays.iter().map(|(_, element)| element))
    }

    fn children_mut(&mut self) -> impl Iterator<Item = &mut Element<'a, Message>> {
        self.panes
            .iter_mut()
            .chain(self.overlays.iter_mut().map(|(_, element)| element))
    }

    /// The index of the topmost overlay under `cursor`, among all children.
    fn overlay_under(layout: Layout<'_>, cursor: mouse::Cursor) -> Option<usize> {
        layout
            .children()
            .enumerate()
            .skip(2)
            .filter(|(_, layout)| cursor.is_over(layout.bounds()))
            .map(|(index, _)| index)
            .max()
    }
}

impl Widget<Message, Theme, iced::Renderer> for ChatColumn<'_> {
    fn children(&self) -> Vec<Tree> {
        ChatColumn::children(self).map(Tree::new).collect()
    }

    /// `Tree::diff_children` compares each child's tag first and rebuilds a tree that does
    /// not match. This tree may be one another stateless view left in the column's place
    /// (the compact call over the chat, the DM call header), so calling the children's
    /// `diff` directly would hand the message list a stateless tree to downcast.
    fn diff(&self, tree: &mut Tree) {
        let children: Vec<&Element<'_, Message>> = ChatColumn::children(self).collect();
        tree.diff_children(&children);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = limits.max();
        let [list, input] = &mut self.panes;
        let (list_tree, rest) = match tree.children.split_first_mut() {
            Some(split) => split,
            None => return layout::Node::new(size),
        };
        let Some((input_tree, overlay_trees)) = rest.split_first_mut() else {
            return layout::Node::new(size);
        };
        let limits = |width: f32, height: f32| {
            layout::Limits::new(Size::ZERO, Size::new(width.max(0.0), height.max(0.0)))
        };

        let composer_height = size.height * COMPOSER_MAX_SHARE;
        let input_node = input.as_widget_mut().layout(
            input_tree,
            renderer,
            &limits(size.width, composer_height),
        );
        let input_height = input_node.size().height;
        let input_top = (size.height - input_height).max(0.0);
        let list_height = input_top + under_the_rail(self.gap);
        let list_node =
            list.as_widget_mut()
                .layout(list_tree, renderer, &limits(size.width, list_height));
        let mut children = vec![list_node, input_node.move_to(Point::new(0.0, input_top))];
        for ((place, overlay), overlay_tree) in self.overlays.iter_mut().zip(overlay_trees) {
            let node = match place {
                Place::Popup => {
                    // The bottom of the popup is this far above the box (under the status
                    // rail).
                    let bottom =
                        input_top + status_rail::rail_height() + self.gap.unwrap_or_default()
                            - composer::POPUP_OFFSET;
                    let margins = composer::margins();
                    let width = size.width - margins.left - margins.right;
                    let node = overlay.as_widget_mut().layout(
                        overlay_tree,
                        renderer,
                        &limits(width, bottom),
                    );
                    let height = node.size().height;
                    node.move_to(Point::new(margins.left, (bottom - height).max(0.0)))
                }
                Place::Top => {
                    let width = size.width - 2.0 * dividers::BANNER_INSET;
                    overlay
                        .as_widget_mut()
                        .layout(overlay_tree, renderer, &limits(width, list_height))
                        .move_to(Point::new(dividers::BANNER_INSET, 0.0))
                }
                Place::Bottom => {
                    let node = overlay.as_widget_mut().layout(
                        overlay_tree,
                        renderer,
                        &limits(size.width - 32.0, list_height),
                    );
                    let pill = node.size();
                    node.move_to(Point::new(
                        ((size.width - pill.width) / 2.0).max(0.0),
                        (list_height
                            - under_the_rail(self.gap)
                            - pill.height
                            - dividers::PILL_MARGIN)
                            .max(0.0),
                    ))
                }
            };
            children.push(node);
        }
        layout::Node::with_children(size, children)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds());
        operation.traverse(&mut |operation| {
            self.children_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
                .for_each(|((pane, state), layout)| {
                    pane.as_widget_mut()
                        .operate(state, layout, renderer, operation);
                });
        });
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        // The overlays are on top: the topmost one under the pointer sees it, the rest do
        // not.
        let top = ChatColumn::overlay_under(layout, cursor);
        let mut children: Vec<_> = self
            .children_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
            .enumerate()
            .collect();
        for (index, ((pane, tree), layout)) in children.iter_mut().rev() {
            let cursor = match top {
                Some(top) if top != *index => mouse::Cursor::Unavailable,
                _ => cursor,
            };
            pane.as_widget_mut().update(
                tree, event, *layout, cursor, renderer, clipboard, shell, viewport,
            );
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
        let mut children = ChatColumn::children(self)
            .zip(&tree.children)
            .zip(layout.children())
            .collect::<Vec<_>>();
        if let Some(top) = ChatColumn::overlay_under(layout, cursor)
            && let Some(((overlay, tree), layout)) = children.get(top)
        {
            return overlay
                .as_widget()
                .mouse_interaction(tree, *layout, cursor, viewport, renderer);
        }
        children.truncate(2);
        children
            .into_iter()
            .map(|((pane, tree), layout)| {
                pane.as_widget()
                    .mouse_interaction(tree, layout, cursor, viewport, renderer)
            })
            .max()
            .unwrap_or_default()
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
        let top = ChatColumn::overlay_under(layout, cursor);
        for (index, ((pane, tree), layout)) in ChatColumn::children(self)
            .zip(&tree.children)
            .zip(layout.children())
            .enumerate()
        {
            let Some(visible) = layout.bounds().intersection(viewport) else {
                continue;
            };
            let cursor = match top {
                Some(top) if top != index => mouse::Cursor::Unavailable,
                _ => cursor,
            };
            if index >= 2 {
                // An overlay goes on a layer of its own, over the list's text and images.
                renderer.with_layer(visible, |renderer| {
                    pane.as_widget()
                        .draw(tree, renderer, theme, style, layout, cursor, &visible);
                });
            } else {
                pane.as_widget()
                    .draw(tree, renderer, theme, style, layout, cursor, &visible);
            }
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        let children: Vec<overlay::Element<'b, Message, Theme, iced::Renderer>> = self
            .panes
            .iter_mut()
            .chain(self.overlays.iter_mut().map(|(_, element)| element))
            .zip(&mut tree.children)
            .zip(layout.children())
            .filter_map(|((pane, tree), layout)| {
                pane.as_widget_mut()
                    .overlay(tree, layout, renderer, viewport, translation)
            })
            .collect();
        (!children.is_empty()).then(|| overlay::Group::with_children(children).overlay())
    }
}

impl<'a> From<ChatColumn<'a>> for Element<'a, Message> {
    fn from(column: ChatColumn<'a>) -> Self {
        Element::new(column)
    }
}

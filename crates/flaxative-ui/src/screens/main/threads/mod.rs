//! Threads (Text chat spec §9.7, §3.7): the [`chip`] under a message that started a thread,
//! the side [`panel`] with the thread's messages and composer, the [`create`] pane in its
//! place while a thread is being started, and the thread rows of the sidebar under their
//! parent channel (`fork:fluxer_app/src/features/threads/components/SidebarThreadList.{tsx,module.css}`).
//!
//! What is open is the store's (`chat.threads.open_panel`); the panel's width, its message
//! view and the create pane are view state ([`State`]). A click on a sidebar row opens the
//! thread's [`full_view`] (`openThreadFullView`), a right click its [`menu`].
//!
//! Text chat 44 adds the full view: its [`crumb`] header, the [`welcome`] section, the
//! [`starter`] message and the composer [`notices`] (also in the panel), the thread
//! [`browser`], the [`menu`] with its confirms, the [`settings`] modal and the [`members`]
//! popout. Where the popouts open and which menu or modal is open are view state here; the
//! browser's content and the members' subscription are the store's.

pub mod browser;
pub mod chip;
pub mod create;
pub mod crumb;
pub mod full_view;
pub mod members;
pub mod menu;
pub mod notices;
pub mod panel;
pub mod settings;
pub mod starter;
pub mod welcome;

use flaxative_core::selectors::sidebar_threads;
use flaxative_core::{App, UserAction, mention_count, unread};
use fluxer_proto::{ChannelType, Snowflake};
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad};
use iced::advanced::widget::Tree;
use iced::advanced::{Renderer as _, Widget};
use iced::widget::{Column, button, container, row, stack};
use iced::{Center, Color, Element as IcedElement, Fill, Length, Padding, Point, Rectangle, Size};
use iced::{border, mouse};

use super::messages;
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::widgets::badge;
use crate::widgets::emoji::EmojiImages;
use crate::widgets::emoji_text;

/// `.threadRow { padding-inline-start: 1.75rem }`: how far a thread row is indented.
pub const SIDEBAR_ROW_INDENT: f32 = 28.0;
/// `--thread-spine-left: 1.5625rem`.
pub const SPINE_LEFT: f32 = 25.0;
/// `--thread-spine-width: 0.125rem`.
const SPINE_WIDTH: f32 = 2.0;
/// `--thread-spine-reach: 0.375rem`.
const SPINE_REACH: f32 = 6.0;
/// `--thread-spine-radius: 0.375rem`.
const SPINE_RADIUS: f32 = 6.0;
/// `.spine { bottom: calc(1rem - var(--thread-spine-width) / 2) }`.
const SPINE_BOTTOM: f32 = 16.0 - SPINE_WIDTH / 2.0;
/// `.threadRow { padding-top: 0.0625rem }`.
const ROW_TOP: f32 = 1.0;
/// `.channelItemCore { margin-inline-start: 0.5rem }`, as the sidebar's channel rows.
const ROW_MARGIN: f32 = 8.0;
/// `.channelItemCore { padding: 0.375rem 0.5rem }`, with `.threadItem
/// { padding-inline-start: 0.375rem }`.
const ROW_PADDING: Padding = Padding {
    top: 6.0,
    right: 8.0,
    bottom: 6.0,
    left: 6.0,
};
/// `.channelItemCore { border-radius: 0.375rem }`.
const ROW_RADIUS: f32 = 6.0;
/// `.threadName { font-size: 0.875rem }`, on the channel label's 1.25rem line.
const NAME_SIZE: f32 = 14.0;
const NAME_LINE: f32 = 20.0;
/// The unread pill at the sidebar's edge, as the channel rows'.
const UNREAD_PILL_HEIGHT: f32 = 8.0;
const UNREAD_PILL_WIDTH: f32 = 4.0;

/// The threads' view state.
#[derive(Clone, Debug, Default)]
pub struct State {
    /// The side panel: its width and its thread's message view.
    pub panel: panel::State,
    /// The create pane, while a thread is being started.
    pub create: Option<create::State>,
    /// The thread the store had open at the last sync.
    last_open: Option<Snowflake>,
    /// The open thread menu or bell dropdown.
    pub menu: Option<menu::State>,
    /// The settings modal, while it is open.
    pub settings: Option<settings::Form>,
    /// Where the button that opened the thread browser is (window coordinates); `None`
    /// when "See all threads" opened it.
    pub browser_anchor: Option<Rectangle>,
    /// Where the button that opened the members popout is.
    pub members_anchor: Option<Rectangle>,
}

impl State {
    /// The account leaves the screen: the panel's list comes back where it is now when the
    /// account is shown again.
    pub(crate) fn park_scroll(&self) {
        self.panel.chat.park_scroll();
    }

    /// Brings the state up to date with a new snapshot: the panel's message view follows the
    /// open thread (with the clock and time zone of the channel's, `main`), and a thread the
    /// store opens (the one just created, say) replaces the create pane.
    pub fn sync(&mut self, app: &App, main: &messages::State) {
        let open = app.chat.threads.open_panel;
        if open != self.last_open {
            if open.is_some() {
                self.create = None;
            }
            // A thread just opened in the panel: its composer is the one in use.
            self.panel.composer_active = open.is_some();
            self.last_open = open;
        }
        self.panel.chat.now_unix = main.now_unix;
        self.panel.chat.sync_to(app, open);
        // A thread that went away takes its menu and modal with it.
        let known = |thread: &Snowflake| app.chat.threads.by_id.contains_key(thread);
        if self.menu.as_ref().is_some_and(|menu| !known(&menu.thread)) {
            self.menu = None;
        }
        if self
            .settings
            .as_ref()
            .is_some_and(|form| !known(&form.thread))
        {
            self.settings = None;
        }
    }
}

/// What the user did about threads.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The parent channel header's "Threads" button.
    OpenBrowser(Snowflake),
    /// A thread row of the sidebar was clicked.
    OpenFromSidebar {
        parent: Snowflake,
        thread: Snowflake,
    },
    /// A thread row of the sidebar was right-clicked at `position` (window coordinates).
    SidebarMenu { thread: Snowflake, position: Point },
    /// The pointer entered (`hovered`) or left a thread row of the sidebar: a rest of
    /// 220 ms loads the thread, as a channel row's does (#1323). The sidebar hands it on as
    /// [`super::Message::ChannelRowHover`].
    SidebarHover { thread: Snowflake, hovered: bool },
    /// "Create thread" on a message (`Some`) or in the channel: the create pane.
    StartCreate {
        channel_id: Snowflake,
        message_id: Option<Snowflake>,
    },
    /// Something happened in the side panel.
    Panel(panel::Message),
    /// Something happened in the create pane.
    Create(create::Message),
    /// Something happened in the full view's header.
    Header(crumb::Message),
    /// Something happened in the thread browser.
    Browser(browser::Message),
    /// Something happened in the members popout.
    Members(members::Message),
    /// Something happened in the thread menu or a thread confirm.
    Menu(menu::Message),
    /// Something happened in the settings modal.
    Settings(settings::Message),
}

/// Opens the menu `kind` of `thread` at `position`.
fn open_menu(state: &mut State, thread: Snowflake, kind: menu::Kind, position: Point) {
    state.menu = Some(menu::State {
        thread,
        kind,
        position,
        submenu: None,
    });
}

/// Toggles the members popout of `thread`, opened from `anchor`.
fn toggle_members(
    state: &mut State,
    app: &App,
    thread: Snowflake,
    anchor: Rectangle,
) -> Vec<UserAction> {
    if app.chat.threads.members_open == Some(thread) {
        state.members_anchor = None;
        vec![UserAction::ThreadMembers(None)]
    } else {
        state.members_anchor = Some(anchor);
        vec![UserAction::ThreadMembers(Some(thread))]
    }
}

/// The current visible text or announcement channel whose community enables threads.
/// The header and its action share this gate; an old button cannot open another channel.
pub(super) fn selected_browser_parent(app: &App) -> Option<Snowflake> {
    let channel = app.channels.by_id.get(&app.ui.selected_channel?)?;
    (matches!(
        channel.r#type,
        ChannelType::GuildText | ChannelType::GuildAnnouncement
    ) && channel
        .guild_id
        .is_some_and(|guild| app.chat.threads.enabled.contains(&guild))
        && flaxative_core::selectors::sidebar::can_view(app, channel))
    .then_some(channel.id)
}

/// Applies `message` to the view state and says what the store has to be told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    match message {
        Message::OpenBrowser(parent) => {
            if selected_browser_parent(app) != Some(parent) {
                return Vec::new();
            }
            state.browser_anchor = None;
            if app
                .chat
                .thread_admin
                .browser
                .as_ref()
                .is_some_and(|browser| browser.parent == parent)
            {
                vec![UserAction::CloseThreadBrowser]
            } else {
                vec![UserAction::OpenThreadBrowser(parent)]
            }
        }
        // `SidebarThreadList.tsx`: `openThreadFullView`.
        Message::OpenFromSidebar { thread, .. } => {
            state.create = None;
            vec![UserAction::OpenThreadFull(thread)]
        }
        Message::SidebarMenu { thread, position } => {
            open_menu(state, thread, menu::Kind::Thread, position);
            Vec::new()
        }
        Message::SidebarHover { thread, hovered } => vec![UserAction::HoverChannelRow {
            channel_id: thread,
            hovered,
        }],
        Message::Header(crumb::Message::Parent(parent)) => vec![UserAction::SelectChannel(parent)],
        Message::Header(crumb::Message::Menu(position)) => {
            if let Some(thread) = app.ui.selected_channel {
                open_menu(state, thread, menu::Kind::Thread, position);
            }
            Vec::new()
        }
        Message::Header(crumb::Message::Notifications(anchor)) => {
            if let Some(thread) = app.ui.selected_channel {
                let position = Point::new(anchor.x, anchor.y + anchor.height);
                open_menu(state, thread, menu::Kind::Notifications, position);
            }
            Vec::new()
        }
        Message::Header(crumb::Message::Browser(anchor)) => {
            if app.chat.thread_admin.browser.is_some() {
                state.browser_anchor = None;
                return vec![UserAction::CloseThreadBrowser];
            }
            let parent = app
                .ui
                .selected_channel
                .and_then(|thread| app.chat.threads.by_id.get(&thread))
                .and_then(|thread| thread.parent_id);
            state.browser_anchor = Some(anchor);
            parent
                .map(UserAction::OpenThreadBrowser)
                .into_iter()
                .collect()
        }
        Message::Header(crumb::Message::Members(anchor)) => match app.ui.selected_channel {
            Some(thread) => toggle_members(state, app, thread, anchor),
            None => Vec::new(),
        },
        Message::Browser(browser::Message::Create(parent)) => {
            state.browser_anchor = None;
            state.create = Some(create::State::new(parent, None));
            let mut actions = vec![UserAction::CloseThreadBrowser];
            if app.ui.selected_channel != Some(parent) {
                actions.push(UserAction::SelectChannel(parent));
            }
            actions
        }
        Message::Browser(message) => browser::update(message, app),
        Message::Members(message) => {
            if message == members::Message::Close {
                state.members_anchor = None;
            }
            members::update(message)
        }
        Message::Menu(message) => {
            let outcome = menu::update(&mut state.menu, message, app);
            if let Some(thread) = outcome.edit {
                state.settings = settings::Form::open(app, thread);
            }
            outcome.actions
        }
        Message::Settings(message) => settings::update(&mut state.settings, message),
        Message::Panel(panel::Message::OpenFullView) => match app.chat.threads.open_panel {
            Some(thread) => vec![UserAction::OpenThreadFull(thread)],
            None => Vec::new(),
        },
        Message::Panel(panel::Message::Members(anchor)) => match app.chat.threads.open_panel {
            Some(thread) => toggle_members(state, app, thread, anchor),
            None => Vec::new(),
        },
        Message::Panel(panel::Message::More(anchor)) => {
            if let Some(thread) = app.chat.threads.open_panel {
                let position = Point::new(anchor.x, anchor.y + anchor.height);
                open_menu(state, thread, menu::Kind::Thread, position);
            }
            Vec::new()
        }
        Message::StartCreate {
            channel_id,
            message_id,
        } => {
            state.create = Some(create::State::new(channel_id, message_id));
            Vec::new()
        }
        // The X over the create pane closes the pane, not the thread.
        Message::Panel(panel::Message::Close) if panel::create_open(app, state) => {
            state.create = None;
            Vec::new()
        }
        Message::Panel(message) => panel::update(&mut state.panel, message, app),
        Message::Create(message) => create::update(&mut state.create, message, app),
    }
}

/// A thread row of the sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarThreadRow {
    pub id: Snowflake,
    /// The channel it is listed under.
    pub parent: Snowflake,
    pub name: String,
    /// It is open (in the panel, or as the selected channel).
    pub selected: bool,
    /// The user is in it and it has messages they have not read.
    pub unread: bool,
    pub mentions: u32,
    /// The last row under the parent: its spine stops at the row.
    pub last: bool,
}

/// The thread rows under `parent` ([`sidebar_threads`]: the joined active threads and the
/// open one, oldest first).
#[must_use]
pub fn sidebar_rows(app: &App, parent: Snowflake) -> Vec<SidebarThreadRow> {
    let threads = sidebar_threads(app, parent);
    let count = threads.len();
    threads
        .into_iter()
        .enumerate()
        .map(|(index, thread)| SidebarThreadRow {
            id: thread.id,
            parent,
            name: thread.name.clone().unwrap_or_default(),
            selected: app.chat.threads.open_panel == Some(thread.id)
                || app.ui.selected_channel == Some(thread.id),
            unread: thread.member.is_some() && unread(app, thread.id),
            mentions: mention_count(app, thread.id),
            last: index + 1 == count,
        })
        .collect()
}

/// The thread rows under a channel of the sidebar; `None` when it has none.
#[must_use]
pub fn sidebar_view<'a>(
    rows: &[SidebarThreadRow],
    names: Option<&EmojiImages<'_>>,
) -> Option<Element<'a, Message>> {
    if rows.is_empty() {
        return None;
    }
    // `.threadList { padding-top: 0.0625rem }`.
    let list = rows.iter().fold(
        Column::new().padding(Padding {
            top: ROW_TOP,
            ..Padding::ZERO
        }),
        |list, row| list.push(sidebar_row(row, names)),
    );
    Some(list.into())
}

fn sidebar_row<'a>(
    model: &SidebarThreadRow,
    names: Option<&EmojiImages<'_>>,
) -> Element<'a, Message> {
    let selected = model.selected;
    let bright = selected || model.unread || model.mentions > 0;
    let label = container(
        emoji_text::name(&model.name, names)
            .size(NAME_SIZE)
            .line_height(NAME_LINE)
            .font(FONT_SANS_MEDIUM),
    )
    .width(Fill)
    .clip(true);
    let content = row![label]
        .push((model.mentions > 0).then(|| badge::mention(model.mentions)))
        .spacing(6)
        .align_y(Center);
    let thread = model.id;
    let core = button(content)
        .width(Fill)
        .padding(ROW_PADDING)
        .on_press(Message::OpenFromSidebar {
            parent: model.parent,
            thread: model.id,
        })
        .style(move |theme: &Theme, status| {
            let colors = theme.colors();
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: if selected {
                    Some(colors.background_modifier_selected.into())
                } else if hovered {
                    Some(colors.background_modifier_hover.into())
                } else {
                    None
                },
                text_color: if bright || hovered {
                    colors.text_primary
                } else {
                    colors.text_tertiary_muted
                },
                border: border::rounded(ROW_RADIUS),
                ..button::Style::default()
            }
        });
    let pill = (model.unread && !selected).then(|| {
        container(
            container(iced::widget::space())
                .width(UNREAD_PILL_WIDTH)
                .height(UNREAD_PILL_HEIGHT)
                .style(|theme: &Theme| container::Style {
                    background: Some(theme.colors().text_primary.into()),
                    border: border::rounded(border::right(UNREAD_PILL_WIDTH)),
                    ..container::Style::default()
                }),
        )
        .center_y(Fill)
    });
    let core = super::message_actions::row_input(
        core.into(),
        move |position| Message::SidebarMenu { thread, position },
        None,
    );
    // A rest of 220 ms on the row loads the thread, as on a channel row
    // (`useChannelHoverPreload`, #1323).
    let core = iced::widget::mouse_area(core)
        .on_enter(Message::SidebarHover {
            thread,
            hovered: true,
        })
        .on_exit(Message::SidebarHover {
            thread,
            hovered: false,
        });
    let row = container(core)
        .padding(Padding {
            top: ROW_TOP,
            right: ROW_MARGIN,
            bottom: 0.0,
            left: SIDEBAR_ROW_INDENT + ROW_MARGIN,
        })
        .width(Fill);
    stack![row, Spine { last: model.last }]
        .push(pill)
        .width(Fill)
        .into()
}

/// `.spine` and `.spineContinuation`: from the top of the row down to its middle, then
/// right towards the name with a rounded corner; a row that is not the last also continues
/// the line to its bottom, for the rows under it.
struct Spine {
    last: bool,
}

impl<Message> Widget<Message, Theme, iced::Renderer> for Spine {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let color = theme.colors().interactive_muted;
        let x = bounds.x + SPINE_LEFT;
        if !self.last {
            renderer.fill_quad(
                Quad {
                    bounds: Rectangle {
                        x,
                        y: bounds.y,
                        width: SPINE_WIDTH,
                        height: bounds.height,
                    },
                    ..Quad::default()
                },
                color,
            );
        }
        let clip = Rectangle {
            x,
            y: bounds.y,
            width: SPINE_REACH + SPINE_WIDTH,
            height: (bounds.height - SPINE_BOTTOM).max(0.0),
        };
        // A bordered box bigger than the clip: only its left and bottom borders show.
        let overflow = SPINE_RADIUS * 2.0;
        renderer.with_layer(clip, |renderer| {
            renderer.fill_quad(
                Quad {
                    bounds: Rectangle {
                        x: clip.x,
                        y: clip.y - overflow,
                        width: clip.width + overflow,
                        height: clip.height + overflow,
                    },
                    border: iced::Border {
                        color,
                        width: SPINE_WIDTH,
                        radius: border::Radius::default().bottom_left(SPINE_RADIUS),
                    },
                    ..Quad::default()
                },
                Color::TRANSPARENT,
            );
        });
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        mouse::Interaction::default()
    }
}

impl<'a, Message: 'a> From<Spine> for IcedElement<'a, Message, Theme, iced::Renderer> {
    fn from(spine: Spine) -> Self {
        IcedElement::new(spine)
    }
}

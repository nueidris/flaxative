//! The thread side panel
//! (`fork:fluxer_app/src/features/threads/components/ThreadSidePanel.{tsx,module.css}`): to
//! the right of the channel the thread is in, over the whole height of the channel view
//! (header included; the member list is hidden meanwhile), 360–900 px wide (450 at first)
//! and resized by dragging its left edge. Its header has the `Chats` icon, the thread's
//! name, "Thread members", "Open in full view", "Thread settings" ("...") and "Close"; under
//! it is the thread's own message list and composer, or the [create pane](super::create).
//!
//! "Thread members" opens the [members popout](super::members), "Open in full view" the
//! thread as the selected channel, "..." the [thread menu](super::menu) (Text chat 44). The
//! messages have the thread's [welcome section](super::welcome), its
//! [starter message](super::starter) and the composer [notices](super::notices), as in the
//! full view. The width is the window's (the original keeps it across restarts).
//!
//! The composer is set up from the core's `composer_context` as the main view's (#602): a
//! forum post's `Send a message in "{name}"` (`ThreadComposerArea.tsx`), else the
//! channel's own placeholder, and "You can't send messages in this channel." while the
//! user may not write there; a composer barrier (the timeout bar with its M:SS countdown,
//! which the shell keeps ticking through [`countdown`]) takes its place.

use flaxative_core::selectors::thread_panel;
use flaxative_core::theme_css::Part;
use flaxative_core::{App, UserAction};
use fluxer_proto::{Snowflake, Timestamp};
use iced::widget::tooltip::Position;
use iced::widget::{button, column, container, row, svg};
use iced::{Center, Fill, Padding, Rectangle};

use super::create;
use crate::Element;
use crate::screens::main::composer::{self, ComposerOptions};
use crate::screens::main::header::{bar_style, framed};
use crate::screens::main::media;
use crate::screens::main::messages;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme, palette, view_theme};
use crate::widgets::emoji::EmojiImages;
use crate::widgets::emoji_text;
use crate::widgets::panel::panel;
use crate::widgets::tooltip::tooltip_for;

/// `THREAD_PANEL_MIN_WIDTH` (`state/ThreadPanelWidth.ts:7-9`).
pub const WIDTH_MIN: u16 = 360;
/// `THREAD_PANEL_MAX_WIDTH`.
pub const WIDTH_MAX: u16 = 900;
/// `THREAD_PANEL_DEFAULT_WIDTH`.
pub const WIDTH_DEFAULT: u16 = 450;
/// The widget id of the panel's text box (the channel's is `composer::EDITOR_ID`).
pub const EDITOR_ID: &str = "thread-composer";
/// `THREAD_MEMBERS_DESCRIPTOR`.
pub const THREAD_MEMBERS: &str = "Thread members";
/// `OPEN_FULL_VIEW_DESCRIPTOR`.
pub const OPEN_FULL_VIEW: &str = "Open in full view";
/// `THREAD_SETTINGS_DESCRIPTOR`, the label of the "..." button.
pub const THREAD_SETTINGS: &str = "Thread settings";
/// `CLOSE_DESCRIPTOR`.
pub const CLOSE: &str = "Close";

/// `--channel-header-icon-size`, the toolbar glyphs.
const ICON_SIZE: f32 = 20.0;
/// A toolbar button.
const TOOL_BUTTON: f32 = 32.0;
/// `.headerTitle { font-weight: 500; line-height: 1.5rem }`.
const TITLE_SIZE: f32 = 16.0;
const TITLE_LINE: f32 = 24.0;

/// `ThreadPanelWidth.setWidth`: rounded into the panel's range.
#[must_use]
pub fn clamp_width(width: u16) -> u16 {
    width.clamp(WIDTH_MIN, WIDTH_MAX)
}

/// Which header the panel has (`PanelHeader` of `ThreadSidePanel.tsx`): a thread's, or a
/// forum post's (the name, "..." and close only; its starter has the
/// [post actions](crate::screens::main::forum::post_actions) under it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelHeader {
    Thread,
    ForumPost,
}

/// What the panel shows for an open thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelModel {
    pub thread_id: Snowflake,
    pub header: PanelHeader,
    /// The thread's name.
    pub title: String,
}

/// The panel of the thread open in it ([`thread_panel`]), when that thread is in the
/// selected channel (`useThreadPanelState`): another channel hides it.
#[must_use]
pub fn model(app: &App) -> Option<PanelModel> {
    let panel = thread_panel(app)?;
    let selected = app.ui.selected_channel?;
    if panel.thread.parent_id != Some(selected) {
        return None;
    }
    let title = panel.thread.name.clone().unwrap_or_default();
    // A forum or media post: the name, "..." and close (Text chat 45).
    let header = if crate::screens::main::forum::forum_of(app, panel.thread.id).is_some() {
        PanelHeader::ForumPost
    } else {
        PanelHeader::Thread
    };
    Some(PanelModel {
        thread_id: panel.thread.id,
        header,
        title,
    })
}

/// The open thread's composer set-up, from the core's `composer_context` (#602).
#[must_use]
pub fn composer_options(app: &App, thread: Snowflake) -> ComposerOptions {
    composer::options(app, thread)
}

/// When the timeout shown over the open thread's composer ends, for the shell's countdown
/// timer; `None` without a panel or a timeout bar in it.
#[must_use]
pub fn countdown(app: &App) -> Option<Timestamp> {
    model(app).and_then(|panel| composer::barrier::countdown(app, panel.thread_id))
}

/// Whether the panel shows the create pane: one is open for the selected channel.
#[must_use]
pub fn create_open(app: &App, state: &super::State) -> bool {
    state
        .create
        .as_ref()
        .is_some_and(|pane| Some(pane.parent) == app.ui.selected_channel)
}

/// The panel's view state.
#[derive(Clone, Debug)]
pub struct State {
    /// The panel's width, in logical pixels.
    pub width: u16,
    /// The message view of the thread open in the panel.
    pub chat: messages::State,
    /// The panel's composer is the one in use: the thread was just opened, or the panel's
    /// composer was worked in after the channel's (`main::active_composer`).
    pub composer_active: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            width: WIDTH_DEFAULT,
            chat: messages::State::for_list(crate::widgets::text_selection::List::ThreadPanel),
            composer_active: false,
        }
    }
}

/// What the user did in the panel.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// Its left edge is being dragged to this width.
    Resized(u16),
    /// The X of the header.
    Close,
    /// "Open in full view": `UserAction::OpenThreadFull` (`threads::update` takes it).
    OpenFullView,
    /// "Thread members", at these bounds (window coordinates): the members popout.
    Members(Rectangle),
    /// "...", at these bounds: the thread menu.
    More(Rectangle),
    /// Something happened in the thread's message view.
    Chat(messages::Message),
}

/// Applies `message` to the panel and says what the store has to be told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    match message {
        Message::Resized(width) => {
            state.width = clamp_width(width);
            Vec::new()
        }
        Message::Close => vec![UserAction::CloseThread],
        // `threads::update` takes these before they get here.
        Message::OpenFullView | Message::Members(_) | Message::More(_) => Vec::new(),
        Message::Chat(message) => match app.chat.threads.open_panel {
            Some(thread) => messages::update_in(&mut state.chat, message, app, thread),
            None => Vec::new(),
        },
    }
}

/// The header: `--layout-header-height` high, with the 1 px divider under it. `kind` is
/// `None` over the create pane, which has no thread yet.
fn header<'a, M: Clone + 'a>(
    title: &str,
    kind: Option<PanelHeader>,
    names: Option<&EmojiImages<'_>>,
    on: impl Fn(Message) -> M + Copy + 'a,
) -> Element<'a, M> {
    let spacing = DARK.spacing;
    // The create pane's header (`kind` `None`) has the icon too; a forum post's does not.
    let icon = (kind != Some(PanelHeader::ForumPost)).then(|| {
        svg(icons::svg(IconName::Chats))
            .width(ICON_SIZE)
            .height(ICON_SIZE)
            .style(palette::svg::icon_muted)
    });
    let title = container(
        emoji_text::name(title, names)
            .size(TITLE_SIZE)
            .line_height(TITLE_LINE)
            .font(FONT_SANS_MEDIUM),
    )
    .width(Fill)
    .clip(true);
    let mut actions = row![].spacing(spacing.s2).align_y(Center);
    if kind == Some(PanelHeader::Thread) {
        actions = actions
            .push(super::crumb::tool_button(
                IconName::Users,
                false,
                move |bounds| on(Message::Members(bounds)),
                THREAD_MEMBERS,
            ))
            .push(tool_button(
                IconName::ArrowsOutSimple,
                on(Message::OpenFullView),
                OPEN_FULL_VIEW,
            ));
    }
    if kind.is_some() {
        actions = actions.push(super::crumb::tool_button(
            IconName::DotsThree,
            false,
            move |bounds| on(Message::More(bounds)),
            THREAD_SETTINGS,
        ));
    }
    actions = actions.push(tool_button(IconName::X, on(Message::Close), CLOSE));
    let bar = container(
        row![]
            .push(icon)
            .push(title)
            .push(actions)
            .spacing(spacing.s2)
            .align_y(Center),
    )
    .width(Fill)
    .height(DARK.layout.header_height - 1.0)
    .center_y(DARK.layout.header_height - 1.0)
    .padding(Padding {
        left: spacing.s4,
        right: spacing.s4,
        ..Padding::ZERO
    });
    framed(Part::ThreadHeader, bar)
}

/// A header button (`ChannelHeaderIcon`): muted, bright while hovered.
fn tool_button<'a, M: Clone + 'a>(icon: IconName, message: M, label: &str) -> Element<'a, M> {
    let button = button(
        container(
            svg(icons::svg(icon))
                .width(ICON_SIZE)
                .height(ICON_SIZE)
                .style(|theme: &Theme, status| svg::Style {
                    color: Some(if status == svg::Status::Hovered {
                        theme.colors().text_primary
                    } else {
                        theme.colors().text_primary_muted
                    }),
                }),
        )
        .center(Fill),
    )
    .width(TOOL_BUTTON)
    .height(TOOL_BUTTON)
    .padding(0)
    .on_press(message)
    .style(palette::button::ghost);
    tooltip_for(button, label, Position::Bottom).into()
}

/// The panel with its left border, or `None` when nothing is open in it for the selected
/// channel. `on` wraps what happens in the panel, `on_create` what happens in the pane.
pub fn view<'a, M: Clone + 'a>(
    app: &'a App,
    state: &'a super::State,
    media: Option<&'a media::State>,
    on: impl Fn(Message) -> M + Copy + 'a,
    on_create: impl Fn(create::Message) -> M + 'a,
) -> Option<Element<'a, M>> {
    let skin = view_theme().skin();
    let under_header = skin
        .as_ref()
        .and_then(|skin| skin.margin(Part::ThreadHeader)[2])
        .unwrap_or(0.0);
    let content: Element<'a, M> =
        if let Some(pane) = state.create.as_ref().filter(|_| create_open(app, state)) {
            column![
                header(create::NEW_THREAD, None, None, on),
                create::view_with(app, pane, media.map(|media| &media.previews)).map(on_create),
            ]
            .spacing(under_header)
            .into()
        } else {
            let panel = model(app)?;
            let chat = messages::view_channel(
                app,
                &state.panel.chat,
                media,
                panel.thread_id,
                &composer_options(app, panel.thread_id),
                EDITOR_ID,
            )
            .map(move |message| on(Message::Chat(message)));
            let names = media.and_then(|media| media::name_images(app, media));
            column![
                header(&panel.title, Some(panel.header), names.as_ref(), on),
                chat
            ]
            .spacing(under_header)
            .into()
        };
    // `.panel { border-inline-start: 0.0625rem solid var(--user-area-divider-color) }`.
    let outlined = skin.is_some_and(|skin| skin.outlines(Part::ThreadPanel));
    let border = (!outlined).then(|| {
        container(iced::widget::space())
            .width(1)
            .height(Fill)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().user_area_divider_color.into()),
                ..container::Style::default()
            })
    });
    Some(panel(
        Part::ThreadPanel,
        bar_style,
        container(row![].push(border).push(content))
            .width(Fill)
            .height(Fill),
    ))
}

//! The thread browser popout
//! (`fork:fluxer_app/src/features/threads/components/ThreadBrowser.{tsx,module.css}`), opened by
//! the full view's "Threads" button and by "See all threads": 30 rem × 36 rem (shrunk to the
//! window), on `--background-secondary` with a `--background-modifier-accent` border. Its
//! header has `Chats`, "Threads" and "Create thread"; then the tabs "Active", "Closed" and
//! (moderators of a text channel) "Closed private", the search box ("Search threads"), and
//! the list: "Joined" and "Other active threads" on the active tab, every row otherwise;
//! rows with the name (0.9375 rem / 600) and "{n} messages · {relative time}"; "Load more";
//! the empty, failed and indexing states. What the list holds is the store's
//! ([`thread_browser`]).

use flaxative_core::chat::BrowserTab;
use flaxative_core::chat::ThreadBrowserAction;
use flaxative_core::chat::thread_admin::{BrowserRow, BrowserState, ThreadBrowserModel};
use flaxative_core::selectors::thread_browser;
use flaxative_core::theme_css::Part;
use flaxative_core::{App, UserAction};
use fluxer_proto::Snowflake;
use iced::widget::{Column, button, column, container, row, scrollable, svg, text};
use iced::{Center, Fill, Padding, Pixels, border};

use crate::Element;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::skin::surface;
use crate::theme::{Theme, palette};
use crate::widgets::button as buttons;
use crate::widgets::emoji::EmojiImages;
use crate::widgets::emoji_text;
use crate::widgets::glass::OnGlass as _;

pub const THREADS: &str = "Threads";
pub const CREATE_THREAD: &str = "Create thread";
pub const ACTIVE: &str = "Active";
pub const ARCHIVED: &str = "Closed";
pub const ARCHIVED_PRIVATE: &str = "Closed private";
pub const SEARCH_THREADS: &str = "Search threads";
pub const JOINED: &str = "Joined";
pub const OTHER: &str = "Other active threads";
pub const LOAD_MORE: &str = "Load more";
pub const NO_THREADS: &str = "There are no threads";
pub const NO_THREADS_HINT: &str =
    "Stay focused on a conversation with a thread, a temporary text channel.";
pub const NO_MATCH: &str = "No threads match";
pub const NO_MATCH_HINT: &str = "Try a different name or check the other tab.";
pub const SEARCH_FAILED: &str = "Couldn't search threads. Try again later.";
pub const INDEXING: &str = "Search is getting ready for this community. Trying again shortly...";
pub const RETRY: &str = "Retry";

/// `.container { width: 30rem; height: 36rem }`.
pub const WIDTH: f32 = 480.0;
pub const HEIGHT: f32 = 576.0;
const RADIUS: f32 = 8.0;
/// `.header { min-height: 3rem; padding-inline: 1rem 0.75rem }`.
const HEADER_HEIGHT: f32 = 48.0;
const ICON: f32 = 20.0;
const TITLE_SIZE: f32 = 16.0;
const TITLE_LINE: f32 = 20.0;
/// `.itemName { font-size: 0.9375rem; line-height: 1.25rem }`.
const NAME_SIZE: f32 = 15.0;
const NAME_LINE: f32 = 20.0;
/// `.itemMeta { font-size: 0.8125rem; line-height: 1rem }`.
const META_SIZE: f32 = 13.0;
const META_LINE: f32 = 16.0;
/// `.sectionTitle { font-size: 0.75rem; padding: 0.75rem 0.5rem 0.25rem }`.
const SECTION_SIZE: f32 = 12.0;
const SECTION_PADDING: Padding = Padding {
    top: 12.0,
    right: 8.0,
    bottom: 4.0,
    left: 8.0,
};
const TAB_SIZE: f32 = 14.0;

/// The label of a tab.
#[must_use]
pub const fn tab_label(tab: BrowserTab) -> &'static str {
    match tab {
        BrowserTab::Active => ACTIVE,
        BrowserTab::Archived => ARCHIVED,
        BrowserTab::ArchivedPrivate => ARCHIVED_PRIVATE,
    }
}

/// `{count, plural, one {# message} other {# messages}}`.
#[must_use]
pub fn message_count(count: u32) -> String {
    if count == 1 {
        "1 message".to_owned()
    } else {
        format!("{count} messages")
    }
}

/// "3 days ago", with the web app's unit thresholds (`DateFormatter.ts`).
#[must_use]
pub fn relative(then_unix: i64, now_unix: i64) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    let ago = now_unix.saturating_sub(then_unix).max(0).unsigned_abs();
    let days = ago / DAY;
    let (count, unit) = if days >= 365 {
        (days / 365, "year")
    } else if days >= 30 {
        (days / 30, "month")
    } else if days >= 7 {
        (days / 7, "week")
    } else if days > 0 {
        (days, "day")
    } else if ago >= HOUR {
        (ago / HOUR, "hour")
    } else if ago >= MINUTE {
        (ago / MINUTE, "minute")
    } else {
        (ago, "second")
    };
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{plural} ago")
}

/// The meta line of a row: "3 messages · 2 days ago".
#[must_use]
pub fn meta(row: &BrowserRow, now_unix: i64) -> String {
    let then = row.last_activity.timestamp().unix_millis() / 1000;
    format!(
        "{} · {}",
        message_count(row.message_count),
        relative(then, now_unix)
    )
}

/// The open browser.
#[must_use]
pub fn model(app: &App) -> Option<ThreadBrowserModel> {
    thread_browser(app)
}

/// What the user did in the browser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    Tab(BrowserTab),
    Search(String),
    LoadMore,
    /// "Retry" after a failed search.
    Retry,
    /// A row: the thread in the side panel next to its parent.
    Open(Snowflake),
    /// "Create thread": the create pane of the parent.
    Create(Snowflake),
    Close,
}

/// What the store is told; "Create thread" is the caller's (it opens the create pane).
#[must_use]
pub fn update(message: Message, app: &App) -> Vec<UserAction> {
    match message {
        Message::Tab(tab) => vec![UserAction::ThreadBrowser(ThreadBrowserAction::Tab(tab))],
        Message::Search(query) => {
            vec![UserAction::ThreadBrowser(ThreadBrowserAction::Search(
                query,
            ))]
        }
        Message::Retry => {
            let query = app
                .chat
                .thread_admin
                .browser
                .as_ref()
                .map(|browser| browser.query.clone())
                .unwrap_or_default();
            vec![UserAction::ThreadBrowser(ThreadBrowserAction::Search(
                query,
            ))]
        }
        Message::LoadMore => vec![UserAction::ThreadBrowser(ThreadBrowserAction::LoadMore)],
        Message::Open(thread) => {
            let mut actions = vec![UserAction::CloseThreadBrowser];
            actions.extend(super::menu::open_in_panel(app, thread));
            actions
        }
        Message::Create(_) | Message::Close => vec![UserAction::CloseThreadBrowser],
    }
}

/// The popout's card, `size` at most.
pub fn view<'a>(
    model: &ThreadBrowserModel,
    now_unix: i64,
    size: (f32, f32),
    names: Option<&EmojiImages<'_>>,
) -> Element<'a, Message> {
    let header = container(
        row![
            svg(icons::svg(IconName::Chats))
                .width(ICON)
                .height(ICON)
                .style(palette::svg::icon_muted),
            text(THREADS)
                .size(TITLE_SIZE)
                .line_height(Pixels(TITLE_LINE))
                .font(FONT_SANS_SEMIBOLD)
                .width(Fill),
        ]
        .push(model.can_create.then(|| {
            buttons::primary(CREATE_THREAD)
                .width(iced::Shrink)
                .on_press(Message::Create(model.parent))
        }))
        .spacing(8)
        .align_y(Center),
    )
    .height(HEADER_HEIGHT)
    .center_y(HEADER_HEIGHT)
    .padding(Padding {
        top: 8.0,
        right: 12.0,
        bottom: 8.0,
        left: 16.0,
    });
    let tabs = model.tabs.iter().fold(row![].spacing(16), |tabs, tab| {
        let selected = *tab == model.tab;
        tabs.push(
            button(
                text(tab_label(*tab))
                    .size(TAB_SIZE)
                    .font(FONT_SANS_MEDIUM)
                    .line_height(Pixels(20.0)),
            )
            .padding([4, 0])
            .on_press(Message::Tab(*tab))
            .style(move |theme: &Theme, status| {
                let colors = theme.colors();
                let bright = selected || matches!(status, button::Status::Hovered);
                button::Style {
                    text_color: if bright {
                        colors.text_primary
                    } else {
                        colors.text_primary_muted
                    },
                    ..button::Style::default()
                }
            }),
        )
    });
    let search = crate::widgets::text_input::synced_plain(SEARCH_THREADS, &model.query)
        .on_input(Message::Search)
        .size(14)
        .padding([8, 12])
        .style(palette::text_input::default);
    let body: Element<'a, Message> = match model.state {
        BrowserState::Loading => centred(column![text("…").size(14)].into()),
        BrowserState::Empty => empty(NO_THREADS, NO_THREADS_HINT),
        BrowserState::EmptySearch => empty(NO_MATCH, NO_MATCH_HINT),
        BrowserState::Indexing => centred(muted(INDEXING)),
        BrowserState::Failed => centred(
            column![
                muted(SEARCH_FAILED),
                buttons::secondary(RETRY).on_press(Message::Retry)
            ]
            .spacing(8)
            .align_x(Center)
            .into(),
        ),
        BrowserState::Ready => {
            let mut list = Column::new();
            let searching = !model.query.trim().is_empty();
            if !model.joined.is_empty() {
                list = list.push(section(JOINED));
                list = model.joined.iter().fold(list, |list, item| {
                    list.push(row_view(item, now_unix, names))
                });
            }
            if !model.other.is_empty() {
                if model.tab == BrowserTab::Active && !searching {
                    list = list.push(section(OTHER));
                }
                list = model.other.iter().fold(list, |list, item| {
                    list.push(row_view(item, now_unix, names))
                });
            }
            if model.can_load_more {
                list = list.push(
                    container(buttons::secondary(LOAD_MORE).on_press(Message::LoadMore))
                        .width(Fill)
                        .center_x(Fill)
                        .padding(12),
                );
            }
            scrollable(container(list).padding(Padding {
                top: 0.0,
                right: 8.0,
                bottom: 12.0,
                left: 8.0,
            }))
            .height(Fill)
            .into()
        }
    };
    let card = column![
        header,
        divider(),
        container(tabs).padding(Padding {
            top: 12.0,
            right: 16.0,
            bottom: 0.0,
            left: 16.0,
        }),
        container(search).padding(Padding {
            top: 12.0,
            right: 16.0,
            bottom: 0.0,
            left: 16.0,
        }),
        body,
    ];
    container(card)
        .width(size.0)
        .height(size.1)
        .style(surface(Part::ThreadBrowser, |theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_secondary.into()),
                text_color: Some(colors.text_primary),
                border: border::rounded(RADIUS)
                    .width(1)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        }))
        .clip(true)
        .on_glass(Part::ThreadBrowser, RADIUS)
}

fn divider<'a>() -> Element<'a, Message> {
    container(iced::widget::space())
        .width(Fill)
        .height(1)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_modifier_accent.into()),
            ..container::Style::default()
        })
        .into()
}

fn muted<'a>(content: &str) -> Element<'a, Message> {
    text(content.to_owned())
        .size(14)
        .line_height(Pixels(20.0))
        .align_x(Center)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary_muted),
        })
        .into()
}

fn centred<'a>(content: Element<'a, Message>) -> Element<'a, Message> {
    container(content)
        .width(Fill)
        .height(Fill)
        .center(Fill)
        .padding(32)
        .into()
}

/// `EmptyState`: a 40 px `Chats`, the title and the hint.
fn empty<'a>(title: &str, hint: &str) -> Element<'a, Message> {
    centred(
        column![
            svg(icons::svg(IconName::Chats))
                .width(40)
                .height(40)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_tertiary),
                }),
            text(title.to_owned()).size(16).font(FONT_SANS_SEMIBOLD),
            muted(hint),
        ]
        .spacing(8)
        .align_x(Center)
        .into(),
    )
}

fn section<'a>(title: &str) -> Element<'a, Message> {
    container(
        text(title.to_owned())
            .size(SECTION_SIZE)
            .line_height(Pixels(16.0))
            .font(FONT_SANS_SEMIBOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    )
    .padding(SECTION_PADDING)
    .into()
}

fn row_view<'a>(
    item: &BrowserRow,
    now_unix: i64,
    names: Option<&EmojiImages<'_>>,
) -> Element<'a, Message> {
    let name = row![]
        .push(item.private.then(|| {
            svg(icons::svg(IconName::Lock))
                .width(14)
                .height(14)
                .style(palette::svg::icon_muted)
        }))
        .push(
            emoji_text::name(&item.name, names)
                .size(NAME_SIZE)
                .line_height(NAME_LINE)
                .font(FONT_SANS_SEMIBOLD),
        )
        .spacing(6)
        .align_y(Center);
    let meta = text(meta(item, now_unix))
        .size(META_SIZE)
        .line_height(Pixels(META_LINE))
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary_muted),
        });
    button(column![container(name).clip(true), meta].spacing(2))
        .width(Fill)
        .padding(8)
        .on_press(Message::Open(item.thread_id))
        .style(|theme: &Theme, status| {
            let colors = theme.colors();
            button::Style {
                background: matches!(status, button::Status::Hovered | button::Status::Pressed)
                    .then(|| colors.background_modifier_hover.into()),
                text_color: colors.text_primary,
                border: border::rounded(6),
                ..button::Style::default()
            }
        })
        .into()
}

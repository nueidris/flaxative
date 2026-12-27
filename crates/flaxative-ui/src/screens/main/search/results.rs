//! The search results panel (`ChannelSearchResults.{tsx,module.css}`,
//! `channel_search_results/{SearchResultsHeader,SearchResultsStateViews,
//! ChannelSearchResultsShared}.tsx`): 26.25 rem (420 px) on the right, in place of the member
//! list while a search is open. A 3.5 rem header with "{total} results" (or "Searching",
//! "Indexing"), the scope and sort buttons with their menus; then the results in runs of the
//! same channel, each run under its channel's name, each result a card with "Jump" on hover;
//! then the pagination bar (`ui/components/Pagination.{tsx,module.css}`, 7 slots). Indexing,
//! "No results" and error states. A result answers as its message does in its channel, a
//! right click opens its menu, and a click elsewhere on it jumps to it (#849).
//!
//! The message cards, the empty and end states are shared with the pins popout and the
//! inbox (`app/components/shared/MessagePreview.module.css`), so they live here too.

use std::collections::{BTreeSet, HashSet};
use std::sync::LazyLock;

use flaxative_core::chat::{SearchScope, SortBy, SortOrder};
use flaxative_core::selectors::{SearchResultsState, search_results};
use flaxative_core::theme_css::Part;
use flaxative_core::{App, MessageRecord, messages::MessageState};
use fluxer_proto::{ChannelType, Message as ProtoMessage, Snowflake};
use iced::widget::text::Wrapping;
use iced::widget::{
    Column, button, column, container, hover, mouse_area, row, scrollable, space, stack, svg, text,
};
use iced::{Border, Center, Fill, Padding, Pixels};

use super::{Menu, Message, PageJump, State};
use crate::Element;
use crate::screens::main::channel_name;
use crate::screens::main::{media, message_actions, messages};
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::skin::surface;
use crate::theme::{Theme, palette};
use crate::widgets::emoji::EmojiImages;
use crate::widgets::emoji_text;
use crate::widgets::message_row::{self, RowCtx};
use crate::widgets::panel::panel;
use crate::widgets::tooltip::tooltip_for;

/// `.container { width: 26.25rem }`.
pub const WIDTH: f32 = 420.0;
/// `.header { height: 3.5rem }`.
const HEADER_HEIGHT: f32 = 56.0;
/// `.header` padding-inline: 1rem.
const HEADER_PADDING: f32 = 16.0;
/// The header's square buttons (`Button square compact`) and their 18 px icons.
const HEADER_BUTTON: f32 = 32.0;
const HEADER_ICON: f32 = 18.0;
/// `DEFAULT_MAX_VISIBLE_PAGES`.
const MAX_VISIBLE_PAGES: u32 = 7;
/// `.pageButton`: 2 rem round, 0.875 rem text.
const PAGE_BUTTON: f32 = 32.0;
/// `.messageItem`: 0.375 rem corners, 0.5 rem apart and inside, top and bottom.
const RESULT_RADIUS: f32 = 6.0;
/// `.channelHeader` of `MessageContextPrefix.module.css`: 1.25 rem icon, 0.875 rem name.
const CHANNEL_ICON: f32 = 20.0;
const CHANNEL_NAME_SIZE: f32 = 14.0;
/// `.jumpButton`: 0.6875 rem semibold, 1.25 rem line, 0 0.5 rem padding.
const JUMP_SIZE: f32 = 11.0;
/// The menus' width (`ContextMenu.module.css` `min-width: 11.25rem`).
pub const MENU_WIDTH: f32 = 220.0;

/// The sort modes of the sort menu (`getSortModeOptions`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SortMode {
    Newest,
    Oldest,
    Relevant,
}

impl SortMode {
    pub const ALL: [Self; 3] = [Self::Newest, Self::Oldest, Self::Relevant];

    /// `applySortModeToParams`.
    #[must_use]
    pub fn params(self) -> (SortBy, SortOrder) {
        match self {
            Self::Newest => (SortBy::Timestamp, SortOrder::Desc),
            Self::Oldest => (SortBy::Timestamp, SortOrder::Asc),
            Self::Relevant => (SortBy::Relevance, SortOrder::Desc),
        }
    }

    /// The mode of the store's sort; relevance is always "Most relevant".
    #[must_use]
    pub fn of(by: SortBy, order: SortOrder) -> Self {
        match (by, order) {
            (SortBy::Relevance, _) => Self::Relevant,
            (SortBy::Timestamp, SortOrder::Asc) => Self::Oldest,
            (SortBy::Timestamp, SortOrder::Desc) => Self::Newest,
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Newest => "Newest",
            Self::Oldest => "Oldest",
            Self::Relevant => "Most relevant",
        }
    }

    /// `SORT_ICON_COMPONENTS`.
    fn icon(self) -> IconName {
        match self {
            Self::Newest => IconName::ClockClockwiseBold,
            Self::Oldest => IconName::ClockCounterClockwiseBold,
            Self::Relevant => IconName::SparkleBold,
        }
    }
}

/// `SCOPE_ICON_COMPONENTS`.
#[must_use]
pub fn scope_icon(scope: SearchScope) -> IconName {
    match scope {
        SearchScope::Current => IconName::Hash,
        SearchScope::AllDms => IconName::ChatCircleBold,
        SearchScope::OpenDms => IconName::ChatCenteredDotsBold,
        SearchScope::AllGuilds => IconName::GlobeBold,
        SearchScope::All | SearchScope::OpenDmsAndAllGuilds => IconName::UsersBold,
    }
}

/// The scope menu's options for the open channel, with their labels
/// (`getScopeOptionsForChannel`, `SearchScopeOptions.ts`).
#[must_use]
pub fn scope_options(app: &App) -> Vec<(SearchScope, &'static str)> {
    let dm = app
        .ui
        .selected_channel
        .and_then(|channel| app.channels.by_id.get(&channel))
        .is_some_and(|channel| {
            matches!(
                channel.r#type,
                ChannelType::Dm | ChannelType::GroupDm | ChannelType::DmPersonalNotes
            )
        });
    if dm {
        vec![
            (SearchScope::Current, "Current DM"),
            (SearchScope::AllDms, "All DMs"),
            (SearchScope::OpenDms, "Open DMs"),
            (SearchScope::All, "All DMs + communities"),
            (SearchScope::OpenDmsAndAllGuilds, "Open DMs + communities"),
        ]
    } else {
        vec![
            (SearchScope::Current, "Current community"),
            (SearchScope::AllGuilds, "All communities"),
            (SearchScope::AllDms, "All DMs only"),
            (SearchScope::OpenDms, "Open DMs only"),
            (SearchScope::All, "All DMs + communities"),
            (SearchScope::OpenDmsAndAllGuilds, "Open DMs + communities"),
        ]
    }
}

/// The pagination's page-number field, focused when it opens (#395).
pub const JUMP_ID: &str = "search-results-page-jump";

/// One slot of the pagination bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PageItem {
    Page(u32),
    /// "…" between the first or last page and the pages around the current one.
    Ellipsis,
}

/// The slots of the pagination bar for `current` of `total` pages (`getPaginationRange` of
/// `Pagination.tsx`, [`MAX_VISIBLE_PAGES`] slots): the first and last page always, the pages
/// around the current one, "…" for what is left out.
#[must_use]
pub fn page_items(current: u32, total: u32) -> Vec<PageItem> {
    if total == 0 {
        return Vec::new();
    }
    if total <= MAX_VISIBLE_PAGES {
        return (1..=total).map(PageItem::Page).collect();
    }
    let inner = MAX_VISIBLE_PAGES - 2;
    let current = current.clamp(1, total);
    let mut start = current.saturating_sub(inner / 2).max(2);
    let mut end = (current + inner.div_ceil(2) - 1).min(total - 1);
    while end + 1 - start < inner {
        if start > 2 {
            start -= 1;
        } else if end < total - 1 {
            end += 1;
        } else {
            break;
        }
    }
    let mut items = vec![PageItem::Page(1)];
    if start > 2 {
        items.push(PageItem::Ellipsis);
    }
    items.extend((start..=end).map(PageItem::Page));
    if end < total - 1 {
        items.push(PageItem::Ellipsis);
    }
    items.push(PageItem::Page(total));
    items
}

/// A run of results in one channel, under that channel's name.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupModel {
    pub channel_id: Snowflake,
    /// The channel's name (a DM's recipients).
    pub header: String,
    /// The community's name, for the scopes that span communities (`showGuildMeta`).
    pub guild: Option<String>,
    /// A DM channel: no `#`.
    pub dm: bool,
    pub messages: Vec<ProtoMessage>,
}

/// What the panel shows under its header.
#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    /// The search is on its way: nothing yet (the header says "Searching").
    Loading,
    Indexing {
        heading: &'static str,
        text: &'static str,
    },
    Empty {
        heading: &'static str,
        text: &'static str,
    },
    Error {
        heading: &'static str,
        text: String,
    },
    Results {
        groups: Vec<GroupModel>,
        /// The page shown.
        page: u32,
        pages: Vec<PageItem>,
    },
}

/// The panel's model.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelModel {
    /// "{total} results", "Searching", "Indexing" or "Search results".
    pub title: String,
    /// The scope and sort buttons show (not while searching or indexing).
    pub show_menus: bool,
    pub scope: SearchScope,
    pub scope_label: &'static str,
    pub sort: SortMode,
    pub sort_label: &'static str,
    pub body: Body,
}

/// The panel's model from the store's search.
#[must_use]
pub fn model(app: &App) -> PanelModel {
    let search = &app.chat.search;
    let results = search_results(app);
    let title = match results.state {
        SearchResultsState::Results | SearchResultsState::Empty => {
            if results.total == 1 {
                "1 result".to_owned()
            } else {
                format!("{} results", results.total)
            }
        }
        SearchResultsState::Indexing => "Indexing".to_owned(),
        SearchResultsState::Loading => "Searching".to_owned(),
        SearchResultsState::Idle | SearchResultsState::Error => "Search results".to_owned(),
    };
    let body = match results.state {
        SearchResultsState::Idle | SearchResultsState::Loading => Body::Loading,
        SearchResultsState::Indexing => Body::Indexing {
            heading: "Indexing channel",
            text: "We're indexing this channel for the first time. This may take a moment. \
                   Results will appear here when ready.",
        },
        SearchResultsState::Empty => Body::Empty {
            heading: "No results",
            text: "Try a different search query.",
        },
        SearchResultsState::Error => Body::Error {
            heading: "Error",
            text: search
                .error
                .clone()
                .filter(|error| !error.is_empty())
                .unwrap_or_else(|| "An error occurred while searching.".to_owned()),
        },
        SearchResultsState::Results => {
            let guild_meta = matches!(
                search.scope,
                SearchScope::AllGuilds | SearchScope::All | SearchScope::OpenDmsAndAllGuilds
            );
            let groups = results
                .groups
                .into_iter()
                // `getSearchResultChannelRenderData`: a channel nobody knows is not drawn.
                .filter_map(|group| {
                    let channel = group.channel?;
                    let guild = channel
                        .guild_id
                        .filter(|_| guild_meta)
                        .and_then(|guild| app.guilds.by_id.get(&guild))
                        .map(|record| record.guild.name.clone());
                    Some(GroupModel {
                        channel_id: group.channel_id,
                        header: channel_name(app, &channel),
                        guild,
                        dm: channel.guild_id.is_none(),
                        messages: group.messages,
                    })
                })
                .collect();
            Body::Results {
                groups,
                page: results.page,
                pages: page_items(results.page, results.pages),
            }
        }
    };
    let options = scope_options(app);
    let scope_label = options
        .iter()
        .find(|(scope, _)| *scope == search.scope)
        .or_else(|| options.first())
        .map_or("", |(_, label)| *label);
    let sort = SortMode::of(search.sort_by, search.sort_order);
    PanelModel {
        title,
        show_menus: !matches!(body, Body::Loading | Body::Indexing { .. }),
        scope: search.scope,
        scope_label,
        sort,
        sort_label: sort.label(),
        body,
    }
}

/// What a message card needs to draw its message.
#[derive(Clone, Copy)]
pub struct CardCtx<'a> {
    pub app: &'a App,
    pub media: Option<&'a media::State>,
    pub utc_offset: time::UtcOffset,
    pub now_unix: i64,
    /// The message views (the selected channel's, then the thread panel's): the spoilers a
    /// card's clicks revealed are kept in the view its clicks go to (#849).
    pub views: Option<(&'a messages::State, &'a messages::State)>,
}

impl<'a> CardCtx<'a> {
    /// What names draw their emoji from ([`media::name_images`]).
    #[must_use]
    pub fn names(&self) -> Option<EmojiImages<'a>> {
        self.media
            .and_then(|media| media::name_images(self.app, media))
    }
}

/// `message` as the original draws it in a list popout (`MessagePreviewContext.LIST_POPOUT`):
/// a full row (avatar, name, time, content). What happens in it (a link, a mention, a
/// picture clicked, a spoiler revealed) is told through `row`; the spoilers it shows
/// revealed are those of the message view its clicks go to (`main::update`): the thread
/// panel's for its thread, else the selected channel's.
pub(crate) fn message_preview<'a, M: 'a>(
    message: &ProtoMessage,
    ctx: CardCtx<'_>,
    row: impl Fn(message_row::Message) -> M + 'a,
) -> Element<'a, M> {
    static NO_SPOILERS: BTreeSet<usize> = BTreeSet::new();
    static NO_REVEALED: LazyLock<HashSet<Snowflake>> = LazyLock::new(HashSet::new);
    let view = ctx.views.map(|(channel, panel)| {
        let in_panel = panel.channel() == Some(message.channel_id)
            && channel.channel() != Some(message.channel_id);
        if in_panel { panel } else { channel }
    });
    let guild = ctx
        .app
        .channels
        .by_id
        .get(&message.channel_id)
        .and_then(|channel| channel.guild_id);
    let record = MessageRecord {
        message: message.clone(),
        state: MessageState::Sent,
    };
    let row_ctx = RowCtx {
        app: ctx.app,
        guild,
        utc_offset: ctx.utc_offset,
        now_unix: ctx.now_unix,
        media: ctx.media,
        nodes: None,
        revealed_spoilers: view
            .and_then(|view| view.revealed_spoilers(message.id))
            .unwrap_or(&NO_SPOILERS),
        revealed_attachments: view.map_or(&*NO_REVEALED, messages::State::revealed_attachments),
        selection: crate::widgets::text_selection::RowSelection::Off,
        poll: view.and_then(|view| view.poll(message.id)),
    };
    message_row::view(&record, false, &row_ctx).map(row)
}

/// A card around a message preview with `actions` at its top-right corner while the card
/// is hovered (`.previewCard` / `.messageItem` and `.actionButtons`). A `result` of the search
/// is filled.
pub(crate) fn card<'a, M: 'a>(
    preview: Element<'a, M>,
    actions: Element<'a, M>,
    result: bool,
    radius: f32,
) -> Element<'a, M> {
    let style = move |theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: result.then(|| colors.background_secondary_lighter.into()),
            border: Border {
                color: colors.background_header_secondary,
                width: 1.0,
                radius: radius.into(),
            },
            ..container::Style::default()
        }
    };
    let base = container(preview).width(Fill).padding(Padding {
        top: 8.0,
        bottom: 8.0,
        ..Padding::ZERO
    });
    let base = if result {
        panel(Part::SearchMessage, style, base)
    } else {
        base.style(style).into()
    };
    // `.actionButtons { top: 0.75rem; inset-inline-end: 0.75rem }`.
    let actions = container(actions)
        .width(Fill)
        .align_right(Fill)
        .padding(Padding {
            top: 12.0,
            right: 12.0,
            ..Padding::ZERO
        });
    container(hover(base, actions))
        .padding(Padding {
            bottom: 8.0,
            ..Padding::ZERO
        })
        .into()
}

/// "Jump" (`.jumpButton`, `.actionButton`): small semibold text on `--background-primary`.
pub(crate) fn jump_button<'a, M: Clone + 'a>(on_press: M) -> Element<'a, M> {
    button(
        text("Jump")
            .size(JUMP_SIZE)
            .line_height(Pixels(20.0))
            .font(FONT_SANS_SEMIBOLD),
    )
    .padding([0.0, 8.0])
    .on_press(on_press)
    .style(|theme: &Theme, status| {
        let colors = theme.colors();
        button::Style {
            background: Some(colors.background_primary.into()),
            text_color: if status == button::Status::Hovered {
                colors.text_primary
            } else {
                colors.text_primary_muted
            },
            border: Border {
                radius: 4.0.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    })
    .into()
}

/// A centred state: an icon of `icon_size`, a heading and a line under it
/// (`.emptyState`, `.endState`, `.loadingState` of the panels and popouts).
pub(crate) fn state_view<'a, M: 'a>(
    icon: IconName,
    icon_size: f32,
    heading: &str,
    detail: &str,
) -> Element<'a, M> {
    column![
        svg(icons::svg(icon))
            .width(icon_size)
            .height(icon_size)
            .style(palette::svg::icon_muted),
        text(heading.to_owned())
            .size(20.0)
            .line_height(Pixels(28.0))
            .font(FONT_SANS_SEMIBOLD)
            .align_x(Center),
        text(detail.to_owned())
            .size(14.0)
            .line_height(Pixels(20.0))
            .align_x(Center)
            .style(palette::text::muted),
    ]
    .spacing(4.0)
    .align_x(Center)
    .into()
}

/// The panel, with the open menu over it. `ctx` draws the result cards.
pub fn view<'a>(model: &PanelModel, state: &State, ctx: CardCtx<'_>) -> Element<'a, Message> {
    let mut header = row![
        text(model.title.clone())
            .size(16.0)
            .line_height(Pixels(20.0))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None),
        space().width(Fill),
    ]
    .spacing(8.0)
    .align_y(Center);
    if model.show_menus {
        header = header
            .push(header_button(
                scope_icon(model.scope),
                &format!("Search scope: {}", model.scope_label),
                Message::OpenMenu(Menu::Scope),
                state.menu == Some(Menu::Scope),
            ))
            .push(header_button(
                model.sort.icon(),
                &format!("Sort mode: {}", model.sort_label),
                Message::OpenMenu(Menu::Sort),
                state.menu == Some(Menu::Sort),
            ));
    }
    let header = container(header)
        .width(Fill)
        .height(HEADER_HEIGHT)
        .center_y(HEADER_HEIGHT)
        .padding([0.0, HEADER_PADDING]);

    let body: Element<'a, Message> = match &model.body {
        Body::Loading => space().width(Fill).height(Fill).into(),
        Body::Indexing { heading, text } => {
            centred(state_view(IconName::CircleNotch, 64.0, heading, text))
        }
        Body::Empty { heading, text } => centred(state_view(
            IconName::MagnifyingGlassFill,
            80.0,
            heading,
            text,
        )),
        Body::Error { heading, text } => centred(
            column![
                state_view(IconName::WarningCircle, 64.0, heading, text),
                crate::widgets::button::primary("Try again").on_press(Message::Submit),
            ]
            .spacing(16.0)
            .align_x(Center)
            .into(),
        ),
        Body::Results {
            groups,
            page,
            pages,
        } => results_list(groups, *page, pages, state.jump, ctx),
    };

    let content = column![header, hairline(), body].width(Fill).height(Fill);
    let content: Element<'a, Message> = match state
        .menu
        .filter(|menu| model.show_menus && *menu != Menu::BarScope)
    {
        Some(menu) => stack![
            content,
            mouse_area(space().width(Fill).height(Fill)).on_press(Message::CloseMenu),
            container(menu_view(menu, model.sort, model.scope, ctx.app))
                .width(Fill)
                .align_right(Fill)
                .padding(Padding {
                    top: HEADER_HEIGHT - 8.0,
                    right: HEADER_PADDING,
                    ..Padding::ZERO
                }),
        ]
        .into(),
        None => content.into(),
    };
    // `border-inline-start: 1px solid var(--background-modifier-hover)`.
    let skin = crate::theme::view_theme().skin();
    let outlined = skin
        .as_ref()
        .is_some_and(|skin| skin.outlines(Part::SearchPanel));
    let edge = (!outlined).then(|| {
        container(space().width(1.0).height(Fill)).style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_modifier_hover.into()),
            ..container::Style::default()
        })
    });
    let results = panel(
        Part::SearchPanel,
        |theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary.into()),
            text_color: Some(theme.colors().text_primary),
            ..container::Style::default()
        },
        container(content).width(Fill).height(Fill).style(surface(
            Part::SearchResults,
            palette::container::transparent,
        )),
    );
    row![]
        .push(edge)
        .push(results)
        .width(skin.map_or(WIDTH, |skin| skin.width(Part::SearchPanel, WIDTH)))
        .height(Fill)
        .into()
}

fn centred<'a>(content: Element<'a, Message>) -> Element<'a, Message> {
    container(content).center(Fill).padding(16.0).into()
}

/// A 1 px line in `--background-modifier-hover`.
fn hairline<'a>() -> Element<'a, Message> {
    container(space().width(Fill).height(1.0))
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_modifier_hover.into()),
            ..container::Style::default()
        })
        .into()
}

fn header_button<'a>(
    icon: IconName,
    label: &str,
    on_press: Message,
    open: bool,
) -> Element<'a, Message> {
    let button = button(
        container(
            svg(icons::svg(icon))
                .width(HEADER_ICON)
                .height(HEADER_ICON)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_primary),
                }),
        )
        .center(Fill),
    )
    .width(HEADER_BUTTON)
    .height(HEADER_BUTTON)
    .padding(0)
    .on_press(on_press)
    .style(move |theme: &Theme, status| {
        let status = if open {
            button::Status::Hovered
        } else {
            status
        };
        palette::button::secondary(theme, status)
    });
    tooltip_for(button, label, iced::widget::tooltip::Position::Bottom).into()
}

/// The results in their runs, then the pagination bar (`.resultsScroller`).
fn results_list<'a>(
    groups: &[GroupModel],
    page: u32,
    pages: &[PageItem],
    jump: Option<PageJump>,
    ctx: CardCtx<'_>,
) -> Element<'a, Message> {
    let mut list = Column::new().width(Fill);
    let names = ctx.names();
    for (index, group) in groups.iter().enumerate() {
        list = list.push(group_header(group, index == 0, names.as_ref()));
        for message in &group.messages {
            // A result answers as its message does in its channel (#849); a click on it
            // elsewhere than on a link, a button or a picture jumps to it
            // (`shouldSearchResultRowJump`).
            let (channel_id, message_id) = (message.channel_id, message.id);
            let preview = message_preview(message, ctx, move |event| Message::Row {
                channel_id,
                message_id,
                event,
            });
            let preview = message_actions::row_input(
                preview,
                move |position| Message::Menu {
                    channel_id,
                    message_id,
                    position,
                },
                None,
            );
            let jump = Message::Jump {
                channel_id,
                message_id,
            };
            let card = card(preview, jump_button(jump.clone()), true, RESULT_RADIUS);
            list = list.push(mouse_area(card).on_press(jump));
        }
    }
    // `.resultsSpacer`, then the pagination bar.
    list = list
        .push(space().height(8.0))
        .push(pagination(page, pages, jump));
    scrollable(container(list).padding(Padding {
        top: 8.0,
        right: 8.0,
        bottom: 12.0,
        left: 8.0,
    }))
    .height(Fill)
    .style(palette::scrollable::default)
    .into()
}

/// `MessageContextPrefix`: the channel's icon and name (and community) above its run.
fn group_header<'a>(
    group: &GroupModel,
    first: bool,
    names: Option<&EmojiImages<'_>>,
) -> Element<'a, Message> {
    let icon: Option<Element<'a, Message>> = (!group.dm).then(|| {
        svg(icons::svg(IconName::Hash))
            .width(CHANNEL_ICON)
            .height(CHANNEL_ICON)
            .style(palette::svg::icon_muted)
            .into()
    });
    let mut name = column![
        emoji_text::name(&group.header, names)
            .size(CHANNEL_NAME_SIZE)
            .line_height(CHANNEL_NAME_SIZE * 1.3)
            .font(FONT_SANS_SEMIBOLD)
    ]
    .spacing(2.0);
    if let Some(guild) = &group.guild {
        name = name.push(
            emoji_text::name(guild, names)
                .size(12.0)
                .line_height(12.0 * 1.3)
                .font(FONT_SANS_MEDIUM)
                .style(palette::text::muted),
        );
    }
    container(row![].push(icon).push(name).spacing(8.0).align_y(Center))
        .padding(Padding {
            top: if first { 0.0 } else { 16.0 },
            bottom: 8.0,
            left: 8.0,
            right: 8.0,
        })
        .into()
}

/// `Pagination`: round page buttons, the current one in the brand colour.
fn pagination<'a>(
    current: u32,
    pages: &[PageItem],
    jump: Option<PageJump>,
) -> Element<'a, Message> {
    let mut bar = row![].spacing(4.0).align_y(Center);
    let last = pages
        .iter()
        .rev()
        .find_map(|item| match item {
            PageItem::Page(page) => Some(*page),
            PageItem::Ellipsis => None,
        })
        .unwrap_or(1);
    // The field stays open only on the page and page count it opened on.
    let jump = jump.filter(|jump| jump.page == current && jump.pages == last);
    for (slot, item) in pages.iter().enumerate() {
        if jump.is_some_and(|jump| jump.slot == slot) {
            // The left "…" says the first page, the right one the last (`placeholder`).
            let placeholder = if slot == 1 {
                "1".to_owned()
            } else {
                last.to_string()
            };
            bar = bar.push(crate::screens::main::members_page::page_jump_field(
                JUMP_ID,
                placeholder,
                Message::JumpTo,
            ));
            continue;
        }
        let (label, on_press, active) = match *item {
            PageItem::Page(page) => (page.to_string(), Some(Message::Page(page)), page == current),
            // "Jump to page": the page-number field in its place (#395).
            PageItem::Ellipsis => ("…".to_owned(), Some(Message::OpenJump(slot)), false),
        };
        let button = button(
            text(label)
                .size(14.0)
                .font(FONT_SANS_MEDIUM)
                .align_x(Center)
                .align_y(Center)
                .width(Fill)
                .height(Fill),
        )
        .width(PAGE_BUTTON)
        .height(PAGE_BUTTON)
        .padding(0)
        .on_press_maybe(on_press)
        .style(move |theme: &Theme, status| {
            let colors = theme.colors();
            let (background, color) = if active {
                (colors.brand_primary, colors.brand_primary_fill)
            } else if status == button::Status::Hovered {
                (colors.background_modifier_hover, colors.text_primary)
            } else {
                (colors.background_tertiary, colors.text_primary)
            };
            button::Style {
                background: Some(background.into()),
                text_color: color,
                border: Border {
                    radius: (PAGE_BUTTON / 2.0).into(),
                    ..Border::default()
                },
                ..button::Style::default()
            }
        });
        bar = bar.push(button);
    }
    container(bar).center_x(Fill).padding([12.0, 0.0]).into()
}

/// The scope menu of the search bar's magnifying glass (#395), as the results panel's.
pub fn bar_scope_menu<'a>(app: &App) -> Element<'a, Message> {
    menu_view(Menu::BarScope, SortMode::ALL[0], app.chat.search.scope, app)
}

/// The sort or scope menu: one row per option, the chosen one checked.
fn menu_view<'a>(
    menu: Menu,
    sort: SortMode,
    scope_now: SearchScope,
    app: &App,
) -> Element<'a, Message> {
    let rows: Vec<(IconName, &'static str, bool, Message)> = match menu {
        Menu::Sort => SortMode::ALL
            .iter()
            .map(|mode| {
                (
                    mode.icon(),
                    mode.label(),
                    *mode == sort,
                    Message::Sort(*mode),
                )
            })
            .collect(),
        Menu::Scope | Menu::BarScope => scope_options(app)
            .into_iter()
            .map(|(scope, label)| {
                (
                    scope_icon(scope),
                    label,
                    scope == scope_now,
                    Message::Scope(scope),
                )
            })
            .collect(),
    };
    let mut list = Column::new().spacing(0.0);
    for (icon, label, selected, on_press) in rows {
        let check: Element<'a, Message> = if selected {
            svg(icons::svg(IconName::Check))
                .width(14.0)
                .height(14.0)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().brand_primary),
                })
                .into()
        } else {
            space().width(14.0).into()
        };
        list = list.push(
            button(
                row![
                    svg(icons::svg(icon))
                        .width(16.0)
                        .height(16.0)
                        .style(|theme: &Theme, _| svg::Style {
                            color: Some(theme.colors().text_primary),
                        }),
                    text(label).size(14.0).font(FONT_SANS_MEDIUM).width(Fill),
                    check,
                ]
                .spacing(8.0)
                .align_y(Center),
            )
            .width(Fill)
            .padding([6.0, 8.0])
            .on_press(on_press)
            .style(palette::button::ghost),
        );
    }
    container(list)
        .width(MENU_WIDTH)
        .padding(6.0)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_tertiary.into()),
                text_color: Some(colors.text_primary),
                border: Border {
                    color: colors.background_modifier_accent,
                    width: 1.0,
                    radius: 8.0.into(),
                },
                // `.contextMenu`'s shadow, lighter in the light theme
                // (`ContextMenu.module.css:32,41-43`).
                shadow: palette::popout_shadow(theme),
                ..container::Style::default()
            }
        })
        .into()
}

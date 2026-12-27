//! The forum and media channel view (Text chat spec §18.2.1, §18.2.2;
//! `fork:fluxer_app/src/features/forum/components/{ForumChannelView,ForumToolbar,ForumPostCard,
//! ForumPostActions,ForumPostContextMenu,ForumPostTagsModal}.tsx`, `Forum.module.css`).
//!
//! A selected forum or media channel shows this view in place of the message view: the
//! [`guidelines`] (the channel's topic), the search card and the filter row ([`toolbar`],
//! with the [`sort_popout`] and the tag pills of [`tags`]), and the [`post_list`] of
//! [`post_card`]s. A media channel ([`media`]) is always the gallery, and may hide the
//! download buttons of its posts' media. The header has no member list toggle (`showMembersToggle={false}`) and
//! the member list makes way. A click on a card opens the post in the thread side panel
//! (Shift+click: its full view); a right-click opens the post menu ("Pin post", "Edit tags"
//! and its [`tags_modal`]). In the panel a post has the post header and, under its starter
//! message, the [`post_actions`]. "New post" (or Shift+Enter in the search) puts the new-post
//! [`composer`] with its [`composer_tags`] in the search card's place.
//!
//! What the view shows is the store's (`flaxative_core::selectors::forum_view` and
//! `post_card`); what is open (the popout, the menu, the modal, the guidelines), the
//! scroll position and Shift are view state ([`State`]). The cards on screen are reported
//! to the store (`ForumAction::Visible`), which fetches their previews and unread counts.

pub mod composer;
pub mod composer_tags;
pub mod guidelines;
pub mod media;
pub mod post_actions;
pub mod post_card;
pub mod post_list;
pub mod sort_popout;
pub mod tags;
pub mod tags_modal;
pub mod toolbar;

use std::collections::HashSet;

use flaxative_core::chat::channel_kinds::{ChannelView, view_of};
use flaxative_core::chat::{ArchivedFilter, ForumAction};
use flaxative_core::selectors::{ForumViewModel, forum_view, post_card as card_model};
use flaxative_core::theme_css::Part;
use flaxative_core::{App, Auth, UserAction};
use fluxer_proto::{ChannelType, ForumLayout, Permissions, ReactionEmoji, Snowflake};
use iced::widget::{column, container, scrollable, text};

use iced::{Fill, Padding, Pixels, Point, Rectangle};
use url::Url;

use crate::Element;
use crate::screens::main::header::bar_style;
use crate::screens::main::media as main_media;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::IconName;
use crate::theme::{Theme, skin};
use crate::widgets::context_menu::{self, Item, Menu};
use crate::widgets::glass::OnGlass as _;
use crate::widgets::panel::panel;

/// `.content { max-width: 60rem }`.
pub const CONTENT_MAX_WIDTH: f32 = 960.0;
/// `.content { padding: 1rem }`.
pub const CONTENT_PADDING: f32 = 16.0;
/// `.content { gap: 0.75rem }`.
pub const CONTENT_GAP: f32 = 12.0;

/// `PIN_POST_DESCRIPTOR`.
pub const PIN_POST: &str = "Pin post";
/// `UNPIN_POST_DESCRIPTOR`.
pub const UNPIN_POST: &str = "Unpin post";
/// `EDIT_TAGS_DESCRIPTOR`.
pub const EDIT_TAGS: &str = "Edit tags";

/// The post list's scrollable.
pub const LIST_ID: &str = "forum-posts";

/// How long the forum's toast ("Post link copied") stays, in seconds.
const TOAST_SECONDS: i64 = 3;

/// Whether `channel` is shown as the forum view: a forum or a media channel.
#[must_use]
pub fn is_forum(app: &App, channel: Snowflake) -> bool {
    app.channels
        .by_id
        .get(&channel)
        .is_some_and(|channel| matches!(view_of(channel), ChannelView::Forum | ChannelView::Media))
}

/// The forum the selected channel is, when it is one.
#[must_use]
pub fn selected_forum(app: &App) -> Option<Snowflake> {
    app.ui
        .selected_channel
        .filter(|channel| is_forum(app, *channel))
}

/// The scroll position of the post list, as `scrollable::Viewport` reports it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    /// How far the content is scrolled.
    pub offset: f32,
    /// The visible height.
    pub height: f32,
    /// The visible width.
    pub width: f32,
}

impl Default for Viewport {
    /// Before the first scroll: the top of a list in the 1280 × 720 window.
    fn default() -> Self {
        Self {
            offset: 0.0,
            height: 720.0,
            width: CONTENT_MAX_WIDTH,
        }
    }
}

/// The post menu, open at `position` (window coordinates) for `post`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MenuState {
    pub post: Snowflake,
    pub position: Point,
}

/// The view state of the forum view.
#[derive(Clone, Debug, Default)]
pub struct State {
    /// The forums whose guidelines are expanded (`useState(false)`: collapsed at first).
    pub guidelines_open: HashSet<Snowflake>,
    /// The "Sort & view" popout, open beside the pill at these bounds.
    pub sort_open: Option<Rectangle>,
    /// The post menu, while it is open.
    pub menu: Option<MenuState>,
    /// The "Edit tags" modal, while it is open.
    pub tags_modal: Option<tags_modal::State>,
    /// Where the post list is scrolled.
    pub viewport: Viewport,
    /// Shift is held: a card click opens the full view, Enter in the search opens the
    /// composer.
    pub shift: bool,
    /// The forum and the posts last reported on screen.
    reported: Option<(Snowflake, Vec<Snowflake>)>,
    /// The toast shown, and when it appeared (Unix seconds).
    toast: Option<(String, i64)>,
    /// The new-post composer's view state (Text chat 46).
    pub composer: composer::State,
}

impl State {
    /// Brings the state up to date with a new snapshot at `now_unix`: a toast the store
    /// sets starts its clock, the menu and the modal of a post that is gone close. Returns
    /// the `ForumAction::Visible` to send when the cards on screen changed.
    pub fn sync(&mut self, app: &App, now_unix: i64) -> Option<UserAction> {
        match (&app.chat.forums.toast, &self.toast) {
            (Some(toast), Some((shown, _))) if toast == shown => {}
            (Some(toast), _) => self.toast = Some((toast.clone(), now_unix)),
            (None, _) => self.toast = None,
        }
        self.composer.sync(app);
        let Some(forum) = selected_forum(app) else {
            self.sort_open = None;
            self.menu = None;
            self.tags_modal = None;
            self.reported = None;
            return None;
        };
        if self
            .menu
            .is_some_and(|menu| !app.chat.threads.by_id.contains_key(&menu.post))
        {
            self.menu = None;
        }
        self.visible_action(app, forum)
    }

    /// `ForumAction::Visible` for the cards on screen now, when they differ from the last
    /// ones reported.
    fn visible_action(&mut self, app: &App, forum: Snowflake) -> Option<UserAction> {
        let model = forum_view(app, forum);
        let posts = visible_posts(
            app,
            &model,
            &self.viewport,
            self.guidelines_open.contains(&forum),
        );
        if posts.is_empty() || self.reported.as_ref() == Some(&(forum, posts.clone())) {
            return None;
        }
        self.reported = Some((forum, posts.clone()));
        Some(UserAction::Forum(ForumAction::Visible {
            forum_id: forum,
            post_ids: posts,
        }))
    }

    /// The toast's text while it shows at `now_unix`.
    #[must_use]
    pub fn toast(&self, now_unix: i64) -> Option<&str> {
        self.toast
            .as_ref()
            .filter(|(_, shown)| now_unix - shown < TOAST_SECONDS)
            .map(|(text, _)| text.as_str())
    }
}

/// What the user did in the forum view.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The "Post guidelines" toggle.
    ToggleGuidelines,
    /// A link in the guidelines.
    Link(String),
    /// A spoiler in the guidelines (they keep none revealed).
    Spoiler,
    /// Something happened in the search card or the filter row.
    Toolbar(toolbar::Message),
    /// Something happened in the "Sort & view" popout.
    Sort(sort_popout::Message),
    /// "Load older posts".
    LoadOlder,
    /// "Show archived posts" at the end of an "Active" list (#780): chooses "All".
    ShowArchived,
    /// "Retry" after a failed list.
    Retry,
    /// A card was clicked.
    Open(Snowflake),
    /// A card was right-clicked at `position` (window coordinates).
    OpenMenu { post: Snowflake, position: Point },
    /// A click outside the post menu.
    CloseMenu,
    /// "Pin post" (`true`) or "Unpin post" in the post menu.
    Pin(Snowflake, bool),
    /// "Edit tags" in the post menu.
    EditTags(Snowflake),
    /// Something happened in the "Edit tags" modal.
    TagsModal(tags_modal::Message),
    /// The default reaction of a card.
    React(Snowflake),
    /// One of a card's reaction pills (#620).
    ReactWith(Snowflake, ReactionEmoji),
    /// The post list was scrolled.
    Scrolled(Viewport),
    /// The new-post composer's X.
    CloseComposer,
    /// Something happened in the new-post composer (Text chat 46).
    Composer(composer::Message),
}

/// Applies `message` to the view state and says what the store has to be told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    let forum = |action: ForumAction| vec![UserAction::Forum(action)];
    match message {
        Message::ToggleGuidelines => {
            if let Some(id) = selected_forum(app)
                && !state.guidelines_open.remove(&id)
            {
                state.guidelines_open.insert(id);
            }
            Vec::new()
        }
        Message::Link(url) => Url::parse(&url)
            .map(|url| vec![UserAction::OpenUrl(url)])
            .unwrap_or_default(),
        Message::Spoiler => Vec::new(),
        Message::Toolbar(message) => toolbar::update(state, message, app),
        Message::Sort(message) => sort_popout::update(state, message),
        Message::LoadOlder => forum(ForumAction::LoadOlder),
        Message::ShowArchived => forum(ForumAction::SetArchivedFilter(ArchivedFilter::All)),
        Message::Retry => forum(ForumAction::Retry),
        // `openThreadFromEvent`: Shift opens the full view, else the side panel.
        Message::Open(post) => {
            state.menu = None;
            if state.shift {
                vec![UserAction::OpenThreadFull(post)]
            } else {
                vec![UserAction::OpenThread(post)]
            }
        }
        Message::OpenMenu { post, position } => {
            state.sort_open = None;
            state.menu =
                (!menu_items(app, post).is_empty()).then_some(MenuState { post, position });
            Vec::new()
        }
        Message::CloseMenu => {
            state.menu = None;
            Vec::new()
        }
        Message::Pin(post, pinned) => {
            state.menu = None;
            forum(ForumAction::PinPost(post, pinned))
        }
        Message::EditTags(post) => {
            state.menu = None;
            state.tags_modal = tags_modal::State::open(app, post);
            Vec::new()
        }
        Message::TagsModal(message) => tags_modal::update(&mut state.tags_modal, message),
        Message::React(post) => forum(ForumAction::ToggleDefaultReaction(post)),
        Message::ReactWith(post, emoji) => forum(ForumAction::ToggleReaction { post, emoji }),
        Message::Scrolled(viewport) => {
            state.viewport = viewport;
            selected_forum(app)
                .and_then(|forum| state.visible_action(app, forum))
                .into_iter()
                .collect()
        }
        Message::CloseComposer => forum(ForumAction::CloseComposer),
        // Without the screen's composer state: what happens in the body is the main
        // screen's to route (`main::update`).
        Message::Composer(message) => composer::update(
            &mut state.composer,
            None,
            message,
            app,
            std::time::Instant::now(),
        ),
    }
}

/// What the post menu has for `post`, in the original's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuEntry {
    /// "Pin post" (`false`: not pinned yet) or "Unpin post".
    Pin { pinned: bool },
    /// "Edit tags".
    EditTags,
}

/// `useForumPostMenuData`: "Pin post"/"Unpin post" for moderators (MANAGE_THREADS) of a
/// post that is not archived, "Edit tags" when the forum has tags and the user may change
/// the post's (its owner, or a moderator).
#[must_use]
pub fn menu_items(app: &App, post: Snowflake) -> Vec<MenuEntry> {
    let Some(thread) = app.chat.threads.by_id.get(&post) else {
        return Vec::new();
    };
    let Some(forum) = thread
        .parent_id
        .and_then(|parent| app.channels.by_id.get(&parent))
    else {
        return Vec::new();
    };
    let Some(me) = app.session.user().map(|user| user.id) else {
        return Vec::new();
    };
    let moderator = app
        .guilds
        .permissions_in(me, forum)
        .contains(Permissions::MANAGE_THREADS);
    let archived = thread
        .thread_metadata
        .as_ref()
        .is_some_and(|metadata| metadata.archived);
    let locked = thread
        .thread_metadata
        .as_ref()
        .is_some_and(|metadata| metadata.locked);
    let pinned = card_model(app, post).pinned;
    let mut items = Vec::new();
    if moderator && !archived {
        items.push(MenuEntry::Pin { pinned });
    }
    let owner = thread.owner_id == Some(me);
    if !forum.available_tags.is_empty() && (moderator || owner && !archived && !locked) {
        items.push(MenuEntry::EditTags);
    }
    items
}

/// Estimated heights for working out which cards are on screen.
mod estimate {
    /// The guidelines bar, the search card and the filter row with the gaps after them.
    pub const TOP: f32 = 44.0 + 12.0 + 50.0 + 12.0 + 34.0 + 12.0;
    /// The guidelines' body, when open.
    pub const GUIDELINES_BODY: f32 = 80.0;
    /// A list card.
    pub const LIST_CARD: f32 = 120.0;
    /// A gallery card's body under its 4:3 media.
    pub const GALLERY_BODY: f32 = 110.0;
    /// "Older posts".
    pub const SECTION_TITLE: f32 = 28.0;
}

/// The posts of `model` whose cards are inside the list's `viewport` (estimated from the
/// cards' sizes), in list order.
#[must_use]
pub fn visible_posts(
    _app: &App,
    model: &ForumViewModel,
    viewport: &Viewport,
    guidelines_open: bool,
) -> Vec<Snowflake> {
    let content_width = content_width(viewport.width);
    let grid = model.layout == ForumLayout::Grid;
    let columns = if grid {
        post_list::gallery_columns(content_width)
    } else {
        1
    };
    let card_height = if grid {
        post_list::gallery_card_width(content_width, columns) * 3.0 / 4.0 + estimate::GALLERY_BODY
    } else {
        estimate::LIST_CARD
    };
    let gap = if grid {
        post_list::GALLERY_GAP
    } else {
        post_list::LIST_GAP
    };
    let mut y = CONTENT_PADDING
        + estimate::TOP
        + if guidelines_open && model.guidelines.is_some() {
            estimate::GUIDELINES_BODY
        } else {
            0.0
        };
    let mut rows = Vec::new();
    for section in &model.sections {
        if section.title.is_some() {
            y += estimate::SECTION_TITLE;
        }
        for row in section.posts.chunks(columns) {
            rows.push((y, row));
            y += card_height + gap;
        }
        y += CONTENT_GAP - gap;
    }
    // The scrollable stops at its end: an offset past it (an estimate that is off) is the
    // end.
    let end = (y + CONTENT_PADDING - viewport.height).max(0.0);
    let top = viewport.offset.min(end);
    let bottom = top + viewport.height;
    rows.into_iter()
        .filter(|(y, _)| y + card_height >= top && *y <= bottom)
        .flat_map(|(_, row)| row.iter().copied())
        .collect()
}

/// The forum view of `forum`: its content column in a scrollable on the chat surface.
/// `clock` is the time now and the user's offset, for the cards' last activity; `text_box`
/// is the screen's composer state, the new post's body.
pub fn view<'a>(
    app: &'a App,
    state: &'a State,
    text_box: &'a crate::screens::main::composer::State,
    media: Option<&'a main_media::State>,
    forum: Snowflake,
    clock: (i64, time::UtcOffset),
) -> Element<'a, Message> {
    let list = iced::widget::responsive(move |size| {
        let width = content_width(size.width);
        let model = forum_view(app, forum);
        let mut content = column![].spacing(CONTENT_GAP).width(Fill);
        if let Some(topic) = &model.guidelines {
            content = content.push(guidelines::view(
                app,
                topic,
                state.guidelines_open.contains(&forum),
            ));
        }
        match &model.composer {
            Some(model) => {
                content = content.push(
                    composer::view(app, model, text_box, media, forum).map(Message::Composer),
                );
            }
            None => {
                content = content
                    .push(toolbar::search_card(&model).map(Message::Toolbar))
                    .push(toolbar::filter_row(app, &model, media).map(Message::Toolbar));
            }
        }
        content = content.push(post_list::view(app, &model, media, width, clock));
        let column = container(content)
            .max_width(CONTENT_MAX_WIDTH + 2.0 * CONTENT_PADDING)
            .padding(CONTENT_PADDING);
        scrollable(container(column).center_x(Fill))
            .id(LIST_ID)
            .on_scroll(|viewport| {
                Message::Scrolled(Viewport {
                    offset: viewport.absolute_offset().y,
                    height: viewport.bounds().height,
                    width: viewport.bounds().width,
                })
            })
            .width(Fill)
            .height(Fill)
            .into()
    });
    let list = panel(
        Part::ForumPosts,
        |_: &Theme| container::Style::default(),
        list,
    );
    container(list)
        .width(Fill)
        .height(Fill)
        .style(skin::surface(Part::Forum, bar_style))
        .into()
}

/// The width of the content column in a view `width` wide: at most 60 rem, inside its
/// 1 rem padding.
#[must_use]
pub fn content_width(width: f32) -> f32 {
    (width.min(CONTENT_MAX_WIDTH + 2.0 * CONTENT_PADDING) - 2.0 * CONTENT_PADDING).max(1.0)
}

/// `base` with what the forum view opens over the screen: the "Sort & view" popout, the
/// post menu, the "Edit tags" modal and the toast.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &'a App,
    state: &'a State,
    now_unix: i64,
    media: Option<&'a main_media::State>,
    on: impl Fn(Message) -> M + Copy + 'a,
) -> Element<'a, M> {
    use crate::widgets::covered::alone;
    // Five layers, each a stack whether it is open or not (#552).
    let forum = selected_forum(app);
    let mut screen = base;
    if let Some(forum) = forum
        && let Some(anchor) = state.composer.tags_open
        && let Some(model) = forum_view(app, forum).composer
    {
        let images = emoji_images(app, media);
        screen = crate::widgets::popout::view_at(
            screen,
            composer_tags::popout(&model, images, move |message| {
                on(Message::Composer(composer::Message::Tags(message)))
            }),
            anchor,
            crate::widgets::popout::Placement::TopStart,
            on(Message::Composer(composer::Message::CloseTags)),
        );
    } else {
        screen = alone(screen);
    }
    if let Some(forum) = forum
        && let Some(anchor) = state.sort_open
    {
        let model = forum_view(app, forum);
        screen = crate::widgets::popout::view_at(
            screen,
            sort_popout::view(&model).map(move |message| on(Message::Sort(message))),
            anchor,
            crate::widgets::popout::Placement::BottomStart,
            on(Message::Sort(sort_popout::Message::Close)),
        );
    } else {
        screen = alone(screen);
    }
    if let Some(menu) = state.menu.filter(|_| forum.is_some()) {
        let items = menu_items(app, menu.post)
            .into_iter()
            .map(|entry| match entry {
                MenuEntry::Pin { pinned } => Item::Action {
                    label: if pinned { UNPIN_POST } else { PIN_POST }.to_owned(),
                    on_press: on(Message::Pin(menu.post, !pinned)),
                    danger: false,
                    hint: None,
                    disabled: false,
                    icon: None,
                },
                MenuEntry::EditTags => Item::Action {
                    label: EDIT_TAGS.to_owned(),
                    on_press: on(Message::EditTags(menu.post)),
                    danger: false,
                    hint: None,
                    disabled: false,
                    icon: None,
                },
            })
            .collect();
        screen = context_menu::view(
            screen,
            Menu {
                items,
                anchor: menu.position,
                open_submenu: None,
                on_submenu: Box::new(move |_| on(Message::CloseMenu)),
                on_close: on(Message::CloseMenu),
            },
        );
    } else {
        screen = alone(screen);
    }
    if forum.is_some()
        && let Some(modal) = &state.tags_modal
        && let Some(model) = tags_modal::model(app, modal)
    {
        screen = tags_modal::over(screen, model, app, media, move |message| {
            on(Message::TagsModal(message))
        });
    } else {
        screen = alone(screen);
    }
    match state.toast(now_unix).filter(|_| forum.is_some()) {
        Some(toast) => toast_over(screen, toast),
        None => alone(screen),
    }
}

/// The toast at the bottom of the screen (`ToastCommands.createToast`).
pub(crate) fn toast_over<'a, M: 'a>(base: Element<'a, M>, toast: &str) -> Element<'a, M> {
    let card = container(
        text(toast.to_owned())
            .size(14)
            .line_height(Pixels(20.0))
            .font(FONT_SANS_SEMIBOLD),
    )
    .padding(Padding::from([10, 16]))
    .style(skin::surface(Part::Toast, |theme: &Theme| {
        container::Style {
            background: Some(theme.colors().background_tertiary.into()),
            text_color: Some(theme.colors().text_primary),
            border: iced::border::rounded(8)
                .width(1)
                .color(theme.colors().background_modifier_accent),
            ..container::Style::default()
        }
    }))
    .on_glass(Part::Toast, 8.0);
    iced::widget::stack![
        base,
        container(card)
            .center_x(Fill)
            .align_bottom(Fill)
            .padding(Padding {
                bottom: 24.0,
                ..Padding::ZERO
            })
    ]
    .into()
}

/// The images the forum view shows: the cards' thumbnails, their reaction pills' emoji and
/// the tags' and default reaction's emoji.
#[must_use]
pub fn wanted(app: &App) -> Vec<Url> {
    let Some(forum) = selected_forum(app) else {
        return Vec::new();
    };
    let model = forum_view(app, forum);
    let grid = model.layout == ForumLayout::Grid;
    let cards: Vec<_> = model
        .sections
        .iter()
        .flat_map(|section| section.posts.iter())
        .map(|post| card_model(app, *post))
        .collect();
    let mut urls: Vec<Url> = cards
        .iter()
        .filter_map(|card| post_card::media_url(card, grid))
        .collect();
    if let Auth::LoggedIn { endpoints, .. } = &app.session.auth {
        // The cards' reaction pills (#620), still, as the pills under messages ask for them.
        if crate::widgets::message_content::reactions::visible(app) {
            for pill in cards.iter().flat_map(|card| card.reactions.iter()) {
                let emoji =
                    crate::widgets::message_content::reactions::to_widget_emoji(&pill.emoji);
                if let Some(url) = crate::widgets::emoji::url(
                    &emoji,
                    endpoints,
                    crate::widgets::message_content::reactions::EMOJI_SIZE,
                    false,
                ) && !urls.contains(&url)
                {
                    urls.push(url);
                }
            }
        }
        let channel = app.channels.by_id.get(&forum);
        let emoji = channel
            .into_iter()
            .flat_map(|channel| channel.available_tags.iter().filter_map(|tag| tag.emoji()))
            .chain(
                channel
                    .and_then(|channel| channel.default_reaction_emoji.as_ref())
                    .and_then(fluxer_proto::models::DefaultReaction::as_reaction_emoji),
            );
        for emoji in emoji {
            let emoji = crate::widgets::message_content::reactions::to_widget_emoji(
                &crate::widgets::message_content::reactions::from_reaction(&emoji),
            );
            urls.extend(crate::widgets::emoji::url(
                &emoji,
                endpoints,
                post_card::REACTION_EMOJI,
                false,
            ));
        }
    }
    urls
}

/// The emoji images of the screen, when logged in.
pub(crate) fn emoji_images<'a>(
    app: &'a App,
    media: Option<&'a main_media::State>,
) -> Option<crate::widgets::emoji::EmojiImages<'a>> {
    let Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        return None;
    };
    let media = media?;
    Some(crate::widgets::emoji::EmojiImages {
        images: &media.images,
        endpoints,
        elapsed: media.elapsed,
    })
}

/// A small icon of the forum's buttons.
pub(crate) fn glyph<'a, M: 'a>(
    icon: IconName,
    size: f32,
    color: impl Fn(&Theme) -> iced::Color + 'a,
) -> Element<'a, M> {
    iced::widget::svg(crate::theme::icons::svg(icon))
        .width(size)
        .height(size)
        .style(move |theme: &Theme, _| iced::widget::svg::Style {
            color: Some(color(theme)),
        })
        .into()
}

/// The forum's `Button small fitContent`: 2.125 rem high, 0.375/0.625 rem padding, the
/// 0.8125 rem semibold label between its icons. `primary` is the brand button, else the
/// secondary one; `radius` is 1 rem for the filter pills. Without `on_press` it is drawn
/// as it is when enabled: a [`popout::trigger`](crate::widgets::popout::trigger) around it
/// takes the click.
pub(crate) fn small_button<'a, M: Clone + 'a>(
    left: Option<IconName>,
    label: &str,
    right: Option<IconName>,
    on_press: Option<M>,
    primary: bool,
    radius: f32,
) -> Element<'a, M> {
    let color = move |theme: &Theme| {
        if primary {
            theme.colors().text_on_brand_primary
        } else {
            theme.colors().text_primary
        }
    };
    let mut row = iced::widget::row![]
        .spacing(6)
        .align_y(iced::Center)
        .height(Fill);
    if let Some(icon) = left {
        row = row.push(glyph(icon, 16.0, color));
    }
    // An icon-only button (`square`) has no label.
    if !label.is_empty() {
        row = row.push(
            text(label.to_owned())
                .size(13)
                .line_height(Pixels(18.0))
                .font(FONT_SANS_SEMIBOLD),
        );
    }
    if let Some(icon) = right {
        row = row.push(glyph(icon, 12.0, color));
    }
    let inert = on_press.is_none();
    let button = iced::widget::button(row)
        .height(34)
        .padding(Padding::from([6, 10]))
        .style(move |theme: &Theme, status| {
            // Without an action of its own (a popout trigger takes the click), it looks
            // as an active button, not a disabled one.
            let status = if inert {
                iced::widget::button::Status::Active
            } else {
                status
            };
            let mut style = if primary {
                crate::theme::palette::button::primary(theme, status)
            } else {
                crate::theme::palette::button::secondary(theme, status)
            };
            style.border.radius = radius.into();
            style
        });
    match on_press {
        Some(message) => button.on_press(message).into(),
        None => button.into(),
    }
}

/// The forum or media channel `post` belongs to.
#[must_use]
pub fn forum_of(app: &App, post: Snowflake) -> Option<Snowflake> {
    let parent = app.chat.threads.by_id.get(&post)?.parent_id?;
    let channel = app.channels.by_id.get(&parent)?;
    matches!(
        channel.r#type,
        ChannelType::GuildForum | ChannelType::GuildMedia
    )
    .then_some(parent)
}

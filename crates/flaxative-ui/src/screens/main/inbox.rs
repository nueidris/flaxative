//! The inbox popout (`messaging/components/popouts/InboxPopout.{tsx,module.css}`,
//! `SavedMessagesContent.tsx`, `RecentMentionsContent.tsx`, `InboxMessageHeader.module.css`):
//! a 2.875 rem column of tabs on the left ("Bookmarks", "Mentions"; the original's "Unread"
//! tab is not built, spec §1), and the tab's messages as cards under a header naming their
//! channel (`ChannelSourcePreview`: the community's icon, a DM's avatar or a group's picture,
//! 32 px with 30 % corners, then the name; click it to jump), with "Jump" on hover and an X
//! that removes a bookmark ("Remove bookmark") or a mention ("Remove mention", #395). Each
//! list loads its next page once scrolled past 80 % while the last page was full (#395).
//! A bookmark the user lost access to is a warning line. Empty and end states as the original.
//! An entry's message answers as in its channel (links, author, pictures, embeds, spoilers;
//! `main::update` takes [`Message::Row`], #849); as in the original
//! (`readonlyBehaviorOverrides`) it has no message menu.
//!
//! The popout is 600 × 900 (min 440 × 400), opened under the header's inbox button
//! (`position="bottom-end"`), shrunk to the window.

pub(crate) mod favorites;
use flaxative_core::EffectId;
use flaxative_core::chat::{
    InboxTab,
    favorites::{Action, normalize, visible},
};
use flaxative_core::selectors::DmAvatar;
use flaxative_core::theme_css::Part;
use flaxative_core::{App, Avatar, MediaImage, UserAction};
use fluxer_proto::{ChannelType, Message as ProtoMessage, Snowflake};
use iced::widget::{Column, button, column, container, image, row, scrollable, space, svg, text};
use iced::{Border, Center, Fill, Length, Padding, Pixels};

use crate::Element;
use crate::screens::main::channel_name;
use crate::screens::main::search::results::{
    CardCtx, card, jump_button, message_preview, state_view,
};
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::skin::surface;
use crate::theme::{Theme, palette};
use crate::widgets::emoji_text;
use crate::widgets::glass::OnGlass as _;
use crate::widgets::tooltip::tooltip_for;

/// `INBOX_POPOUT_DEFAULT_SIZE`.
pub const WIDTH: f32 = 600.0;
pub const HEIGHT: f32 = 900.0;
/// `INBOX_POPOUT_MIN_SIZE`.
pub const MIN_WIDTH: f32 = 440.0;
pub const MIN_HEIGHT: f32 = 400.0;
/// `.sidebar`: 2.875 rem; `.sidebarTab`: 1.875 rem.
const SIDEBAR: f32 = 46.0;
const TAB: f32 = 30.0;
/// `RECENT_MENTIONS_RETENTION_DAYS`.
const MENTION_RETENTION_DAYS: u32 = 7;
/// `.previewCard`: 0.5 rem corners.
const CARD_RADIUS: f32 = 8.0;
/// `.headerIconButton`: 1.75 rem with a 1 rem icon.
const HEADER_BUTTON: f32 = 28.0;
/// `ChannelSourcePreview`'s avatar (`avatarSize = 32`), `border-radius: 30%`.
const SOURCE_AVATAR: f32 = 32.0;
/// `.root { gap: 0.625rem }`: between the avatar and the name.
const SOURCE_GAP: f32 = 10.0;
/// `scrollPercentage > 0.8`: where the next page is asked for.
const LOAD_MORE_AT: f32 = 0.8;

/// What the user did in the popout.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Favorites(Box<Action>),
    PickFavorites(EffectId),
    PickArchive(EffectId, super::FavoriteActor),
    PasteFavorites(EffectId),
    OpenFavorite(Snowflake),
    Close,
    Tab(InboxTab),
    Jump {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// The X of a bookmark: "Remove bookmark".
    RemoveBookmark {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// The X of a mention: "Remove mention" (#395).
    RemoveMention(Snowflake),
    /// The list was scrolled; `true` past 80 %: its next page (#395).
    Scrolled(bool),
    /// Something happened in an entry's message (a link, a mention, a picture): what
    /// happens in its row in the channel (`main::update` takes it, #849). The inbox has no
    /// message menu (`readonlyBehaviorOverrides`: `disableContextMenu`).
    Row {
        channel_id: Snowflake,
        message_id: Snowflake,
        event: crate::widgets::message_row::Message,
    },
}

/// A tab button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabModel {
    pub tab: InboxTab,
    pub label: &'static str,
    pub selected: bool,
}

/// One entry of the open tab.
#[derive(Clone, Debug, PartialEq)]
pub struct CardModel {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    /// `None`: a bookmark the user can no longer see.
    pub message: Option<ProtoMessage>,
    /// The channel's name, over the card.
    pub channel_label: String,
    /// The community's name under it (none in a DM).
    pub guild_label: Option<String>,
    /// The picture before the name (`renderChannelAvatar`).
    pub source: Source,
    /// The card has an X: a bookmark's or a mention's.
    pub removable: bool,
    /// The card is a recent mention (its X is "Remove mention").
    pub mention: bool,
}

/// The picture of a card's channel (`renderChannelAvatar` of `ChannelSourcePreview.tsx`).
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// The community's icon, else its acronym.
    Guild {
        icon: Option<MediaImage>,
        name: String,
    },
    /// The other user's avatar.
    User(Avatar),
    /// A group's icon.
    GroupIcon(MediaImage),
    /// A group without an icon: its accent colour with the people glyph.
    Group(Snowflake),
    /// A channel the client does not know: the `#` glyph.
    Unknown,
}

/// The source picture of `channel_id`.
fn source(app: &App, channel_id: Snowflake) -> Source {
    let Some(channel) = app.channels.by_id.get(&channel_id) else {
        return Source::Unknown;
    };
    if let Some(guild_id) = channel.guild_id {
        let Some(record) = app.guilds.by_id.get(&guild_id) else {
            return Source::Unknown;
        };
        let icon = super::status_popout::endpoints(app).and_then(|endpoints| {
            flaxative_core::guild_icon(endpoints, guild_id, record.guild.icon.as_deref())
        });
        return Source::Guild {
            icon,
            name: record.guild.name.clone(),
        };
    }
    match (
        channel.r#type,
        flaxative_core::selectors::dm_row(app, channel_id).map(|row| row.avatar),
    ) {
        (ChannelType::GroupDm, Some(DmAvatar::GroupIcon(icon))) => Source::GroupIcon(icon),
        (ChannelType::GroupDm, _) => Source::Group(channel_id),
        (_, Some(DmAvatar::User(avatar))) => Source::User(avatar),
        _ => Source::Unknown,
    }
}

/// The pictures the open inbox's cards want loaded.
#[must_use]
pub fn images(app: &App) -> Vec<MediaImage> {
    let Some(model) = model(app) else {
        return Vec::new();
    };
    let Body::Cards { cards, .. } = model.body else {
        return Vec::new();
    };
    let mut images: Vec<MediaImage> = Vec::new();
    for card in cards {
        let image = match card.source {
            Source::Guild { icon, .. } => icon,
            Source::User(Avatar::Remote(image)) | Source::GroupIcon(image) => Some(image),
            Source::User(_) | Source::Group(_) | Source::Unknown => None,
        };
        if let Some(image) = image
            && !images.contains(&image)
        {
            images.push(image);
        }
    }
    images
}

/// What the open tab shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Favorites(EffectId),
    Loading,
    Empty {
        heading: &'static str,
        text: String,
    },
    Cards {
        cards: Vec<CardModel>,
        /// The end state's heading and line, once the whole list is loaded.
        end: Option<(&'static str, &'static str)>,
        /// A next page is on its way: the spinner at the end.
        loading_more: bool,
    },
}

/// The popout's model.
#[derive(Clone, Debug, PartialEq)]
pub struct InboxModel {
    pub tabs: [TabModel; 2],
    pub body: Body,
}

/// The model of the open popout; `None` while it is closed.
#[must_use]
pub fn model(app: &App) -> Option<InboxModel> {
    let inbox = &app.chat.inbox;
    let open = inbox.open?;
    let tab = |tab, label| TabModel {
        tab,
        label,
        selected: open == tab && inbox.favorites.view.is_none(),
    };
    let tabs = [
        tab(InboxTab::Bookmarks, "Bookmarks"),
        tab(InboxTab::Mentions, "Mentions"),
    ];
    if let Some(view) = inbox.favorites.view {
        return Some(InboxModel {
            tabs,
            body: Body::Favorites(view),
        });
    }
    let labels = |channel_id: Snowflake| {
        let channel = app.channels.by_id.get(&channel_id);
        let name = channel.map_or_else(String::new, |channel| channel_name(app, channel));
        let guild = channel
            .and_then(|channel| channel.guild_id)
            .and_then(|guild| app.guilds.by_id.get(&guild))
            .map(|record| record.guild.name.clone());
        (name, guild)
    };
    let body = match open {
        InboxTab::Bookmarks if !inbox.bookmarks_loaded => Body::Loading,
        InboxTab::Mentions if !inbox.mentions_loaded => Body::Loading,
        InboxTab::Bookmarks if inbox.bookmarks.is_empty() => Body::Empty {
            heading: "No bookmarks",
            text: "Bookmark messages to save them for later.".to_owned(),
        },
        InboxTab::Mentions if inbox.mentions.is_empty() => Body::Empty {
            heading: "No mentions yet",
            text: format!("Mentions of you show up here for {MENTION_RETENTION_DAYS} days."),
        },
        InboxTab::Bookmarks => Body::Cards {
            cards: inbox
                .bookmarks
                .iter()
                .map(|entry| {
                    let (channel_label, guild_label) = labels(entry.channel_id);
                    CardModel {
                        channel_id: entry.channel_id,
                        message_id: entry.message_id,
                        message: entry.message.clone(),
                        channel_label,
                        guild_label,
                        source: source(app, entry.channel_id),
                        removable: true,
                        mention: false,
                    }
                })
                .collect(),
            end: (!inbox.bookmarks_more && !inbox.loading_more)
                .then_some(("You've reached the end", "That's all of them.")),
            loading_more: inbox.loading_more,
        },
        InboxTab::Mentions => Body::Cards {
            cards: inbox
                .mentions
                .iter()
                .map(|message| {
                    let (channel_label, guild_label) = labels(message.channel_id);
                    CardModel {
                        channel_id: message.channel_id,
                        message_id: message.id,
                        message: Some(message.clone()),
                        channel_label,
                        guild_label,
                        source: source(app, message.channel_id),
                        removable: true,
                        mention: true,
                    }
                })
                .collect(),
            end: (!inbox.mentions_more && !inbox.loading_more).then_some((
                "You've reached the end",
                "You've seen all your recent mentions. More will appear here soon.",
            )),
            loading_more: inbox.loading_more,
        },
    };
    Some(InboxModel { tabs, body })
}

/// What `message` tells the store.
#[must_use]
pub fn update(message: Message, app: &App) -> Vec<UserAction> {
    match message {
        Message::Favorites(action) => vec![UserAction::Favorites(action)],
        Message::PickFavorites(_) | Message::PickArchive(..) | Message::PasteFavorites(_) => {
            Vec::new()
        }
        Message::OpenFavorite(id) => app
            .chat
            .inbox
            .favorites
            .item(id)
            .filter(|item| {
                item.kind == "link" && visible(item) && item.status.as_deref() == Some("ready")
            })
            .and_then(|item| item.url.as_deref())
            .and_then(normalize)
            .map(|url| UserAction::OpenExternal { url })
            .into_iter()
            .collect(),
        Message::Close => vec![UserAction::CloseInbox],
        Message::Tab(tab) => {
            if app.chat.inbox.open == Some(tab) && app.chat.inbox.favorites.view.is_none() {
                Vec::new()
            } else {
                vec![UserAction::OpenInbox(tab)]
            }
        }
        Message::Jump {
            channel_id,
            message_id,
        } => {
            let mut actions = vec![UserAction::CloseInbox];
            actions.extend(crate::screens::main::search::jump(
                app, channel_id, message_id,
            ));
            actions
        }
        Message::RemoveBookmark {
            channel_id,
            message_id,
        } => vec![UserAction::ToggleBookmark {
            channel_id,
            message_id,
        }],
        Message::RemoveMention(message_id) => vec![UserAction::RemoveRecentMention(message_id)],
        Message::Scrolled(false) => Vec::new(),
        Message::Scrolled(true) => {
            let inbox = &app.chat.inbox;
            let more = match inbox.open {
                Some(InboxTab::Bookmarks) => inbox.bookmarks_more,
                Some(InboxTab::Mentions) => inbox.mentions_more,
                None => false,
            };
            if more && inbox.loading.is_none() {
                vec![UserAction::LoadMoreInbox]
            } else {
                Vec::new()
            }
        }
        // The message view's (`main::update` takes it first).
        Message::Row { .. } => Vec::new(),
    }
}

/// The popout card, `size` (width, height) shrunk to what the window leaves.
pub fn view<'a>(model: &InboxModel, ctx: CardCtx<'_>, size: (f32, f32)) -> Element<'a, Message> {
    let mut tabs = Column::new().spacing(8.0).align_x(Center).width(Fill);
    for tab in &model.tabs {
        tabs = tabs.push(tab_button(*tab));
    }
    let sidebar = container(tabs)
        .width(SIDEBAR)
        .height(Fill)
        .padding([8.0, 0.0]);
    let divider =
        container(space().width(1.0).height(Fill)).style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_modifier_accent.into()),
            ..container::Style::default()
        });

    let body: Element<'a, Message> = match &model.body {
        Body::Favorites(view) => favorites::view(ctx, *view),
        Body::Loading => container(
            svg(icons::svg(IconName::CircleNotch))
                .width(32.0)
                .height(32.0)
                .style(palette::svg::icon_muted),
        )
        .center(Fill)
        .into(),
        Body::Empty { heading, text } => {
            container(state_view(IconName::Sparkle, 80.0, heading, text))
                .center(Fill)
                .into()
        }
        Body::Cards {
            cards,
            end,
            loading_more,
        } => {
            let mut list = Column::new().width(Fill);
            for entry in cards {
                list = list.push(entry_view(entry, ctx));
            }
            if *loading_more {
                list = list.push(
                    container(
                        svg(icons::svg(IconName::CircleNotch))
                            .width(24.0)
                            .height(24.0)
                            .style(palette::svg::icon_muted),
                    )
                    .center_x(Fill)
                    .padding([16.0, 0.0]),
                );
            }
            if let Some((heading, line)) = end {
                list = list.push(
                    container(state_view(IconName::FlagCheckered, 48.0, heading, line))
                        .center_x(Fill)
                        .padding([24.0, 0.0]),
                );
            }
            scrollable(container(list).padding(Padding {
                top: 8.0,
                right: 12.0,
                bottom: 12.0,
                left: 12.0,
            }))
            .on_scroll(|viewport| Message::Scrolled(viewport.relative_offset().y > LOAD_MORE_AT))
            .height(Fill)
            .style(palette::scrollable::default)
            .into()
        }
    };

    let body: Element<'a, Message> = if !matches!(&model.body, Body::Favorites(_))
        && ctx.app.session.user().is_some_and(|user| !user.bot)
    {
        column![
            container(
                crate::widgets::button::secondary("Favorites")
                    .on_press(favorites::command(Action::Open))
            )
            .padding(8),
            body
        ]
        .width(Fill)
        .height(Fill)
        .into()
    } else {
        body
    };
    let (width, height) = size;
    container(row![sidebar, divider, body])
        .width(Length::Fixed(width.max(MIN_WIDTH)))
        .height(Length::Fixed(height.max(MIN_HEIGHT)))
        .clip(true)
        .style(surface(Part::Inbox, |theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_tertiary.into()),
                text_color: Some(colors.text_primary),
                border: Border {
                    color: colors.background_modifier_accent,
                    width: 1.0,
                    radius: 8.0.into(),
                },
                ..container::Style::default()
            }
        }))
        .on_glass(Part::Inbox, 8.0)
}

/// `.sidebarTab`: the tab's icon on `--background-modifier-selected` while selected.
fn tab_button<'a>(tab: TabModel) -> Element<'a, Message> {
    let icon = match tab.tab {
        InboxTab::Bookmarks => IconName::BookmarkSimple,
        InboxTab::Mentions => IconName::At,
    };
    let selected = tab.selected;
    let button = button(
        container(svg(icons::svg(icon)).width(16.0).height(16.0).style(
            move |theme: &Theme, status| svg::Style {
                color: Some(if selected || status == svg::Status::Hovered {
                    theme.colors().text_primary
                } else {
                    theme.colors().text_primary_muted
                }),
            },
        ))
        .center(Fill),
    )
    .width(TAB)
    .height(TAB)
    .padding(0)
    .on_press(Message::Tab(tab.tab))
    .style(move |theme: &Theme, status| {
        let colors = theme.colors();
        let background = if selected {
            Some(colors.background_modifier_selected.into())
        } else if status == button::Status::Hovered {
            Some(colors.background_modifier_hover.into())
        } else {
            None
        };
        button::Style {
            background,
            border: Border {
                radius: 6.0.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    });
    tooltip_for(button, tab.label, iced::widget::tooltip::Position::Right).into()
}

/// One entry: the channel header with its X, then the message card (`.messageCard`).
fn entry_view<'a>(entry: &CardModel, ctx: CardCtx<'_>) -> Element<'a, Message> {
    let jump = Message::Jump {
        channel_id: entry.channel_id,
        message_id: entry.message_id,
    };
    let Some(message) = &entry.message else {
        return lost_bookmark(entry);
    };
    let names = ctx.names();
    let mut source = column![
        emoji_text::name(&entry.channel_label, names.as_ref())
            .size(14.0)
            .line_height(18.0)
            .font(FONT_SANS_SEMIBOLD)
    ]
    .spacing(2.0);
    if let Some(guild) = &entry.guild_label {
        source = source.push(
            emoji_text::name(guild, names.as_ref())
                .size(12.0)
                .line_height(16.0)
                .style(palette::text::muted),
        );
    }
    let source = button(source)
        .padding(0)
        .on_press(jump.clone())
        .style(|theme: &Theme, _| button::Style {
            text_color: theme.colors().text_primary,
            ..button::Style::default()
        });
    let remove = entry.removable.then(|| {
        let (on_press, label) = if entry.mention {
            (Message::RemoveMention(entry.message_id), "Remove mention")
        } else {
            (
                Message::RemoveBookmark {
                    channel_id: entry.channel_id,
                    message_id: entry.message_id,
                },
                "Remove bookmark",
            )
        };
        tooltip_for(
            header_button(on_press),
            label,
            iced::widget::tooltip::Position::Top,
        )
    });
    // `.header`: 0.625 rem above and below, the actions at the end.
    let header = container(
        row![
            source_avatar(&entry.source, ctx.media),
            container(source).width(Fill).clip(true)
        ]
        .push(remove)
        .spacing(SOURCE_GAP)
        .align_y(Center),
    )
    .padding([10.0, 0.0]);
    let (channel_id, message_id) = (message.channel_id, message.id);
    let preview = message_preview(message, ctx, move |event| Message::Row {
        channel_id,
        message_id,
        event,
    });
    container(column![
        header,
        card(preview, jump_button(jump), false, CARD_RADIUS)
    ])
    .padding(Padding {
        bottom: 8.0,
        ..Padding::ZERO
    })
    .into()
}

/// `ChannelSourcePreview`'s avatar: 32 px with 30 % corners, on `--background-tertiary`.
fn source_avatar<'a>(source: &Source, media: Option<&super::media::State>) -> Element<'a, Message> {
    use super::media::Animate;
    let radius = SOURCE_AVATAR * 0.3;
    let picture = |handle: iced::widget::image::Handle| -> Element<'a, Message> {
        image(handle)
            .width(SOURCE_AVATAR)
            .height(SOURCE_AVATAR)
            .content_fit(iced::ContentFit::Cover)
            .border_radius(crate::theme::view_corner(radius))
            .into()
    };
    let glyph = |name: IconName| -> Element<'a, Message> {
        svg(icons::svg(name))
            .width(SOURCE_AVATAR * 0.5)
            .height(SOURCE_AVATAR * 0.5)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary),
            })
            .into()
    };
    let mut background = None;
    let content: Element<'a, Message> = match source {
        Source::Guild { icon, name } => {
            match icon
                .as_ref()
                .and_then(|icon| media.and_then(|media| media.image(icon, Animate::No)))
            {
                Some(handle) => return picture(handle),
                None => text(super::acronym(name))
                    .size(SOURCE_AVATAR * 0.4)
                    .font(FONT_SANS_SEMIBOLD)
                    .into(),
            }
        }
        Source::User(avatar) => {
            let handle = match media.map(|media| media.avatar(avatar, Animate::No)) {
                Some(crate::widgets::avatar::Source::Image(handle)) => Some(handle),
                Some(crate::widgets::avatar::Source::Default(index)) => {
                    Some(crate::widgets::avatar::default_avatar(index))
                }
                _ => None,
            };
            match handle {
                Some(handle) => return picture(handle),
                None => glyph(IconName::User),
            }
        }
        Source::GroupIcon(icon) => match media.and_then(|media| media.image(icon, Animate::No)) {
            Some(handle) => return picture(handle),
            None => glyph(IconName::Users),
        },
        Source::Group(channel_id) => {
            background = Some(palette::server_color(super::model::group_dm_color(
                *channel_id,
            )));
            glyph(IconName::Users)
        }
        Source::Unknown => glyph(IconName::Hash),
    };
    container(content)
        .center(SOURCE_AVATAR)
        .style(move |theme: &Theme| container::Style {
            background: Some(
                background
                    .unwrap_or(theme.colors().background_tertiary)
                    .into(),
            ),
            text_color: Some(theme.colors().text_primary),
            border: iced::border::rounded(radius),
            ..container::Style::default()
        })
        .into()
}

/// `.headerIconButton` with an X.
fn header_button<'a>(on_press: Message) -> iced::widget::Button<'a, Message, Theme> {
    button(
        container(svg(icons::svg(IconName::X)).width(16.0).height(16.0).style(
            |theme: &Theme, status| svg::Style {
                color: Some(if status == svg::Status::Hovered {
                    theme.colors().text_primary
                } else {
                    theme.colors().text_primary_muted
                }),
            },
        ))
        .center(Fill),
    )
    .width(HEADER_BUTTON)
    .height(HEADER_BUTTON)
    .padding(0)
    .on_press(on_press)
    .style(|theme: &Theme, status| {
        let colors = theme.colors();
        button::Style {
            background: Some(
                if status == button::Status::Hovered {
                    colors.background_modifier_hover
                } else {
                    colors.background_secondary
                }
                .into(),
            ),
            border: Border {
                radius: 6.0.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    })
}

/// `SavedMessageMissingCard`: the warning and "Remove".
fn lost_bookmark<'a>(entry: &CardModel) -> Element<'a, Message> {
    let warning = |theme: &Theme| text::Style {
        color: Some(theme.colors().text_warning),
    };
    container(
        row![
            svg(icons::svg(IconName::WarningCircle))
                .width(20.0)
                .height(20.0)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_warning),
                }),
            text("You lost access to this saved message. Remove?")
                .size(14.0)
                .line_height(Pixels(20.0))
                .width(Fill)
                .style(warning),
            crate::widgets::button::secondary("Remove").on_press(Message::RemoveBookmark {
                channel_id: entry.channel_id,
                message_id: entry.message_id,
            }),
        ]
        .spacing(10.0)
        .align_y(Center),
    )
    .padding(12.0)
    .style(|theme: &Theme| container::Style {
        border: Border {
            color: theme.colors().background_header_secondary,
            width: 1.0,
            radius: CARD_RADIUS.into(),
        },
        ..container::Style::default()
    })
    .into()
}

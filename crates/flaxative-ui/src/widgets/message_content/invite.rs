//! Invite cards under a message (Daily use spec §3.6;
//! `fork:fluxer_app/src/features/channel/components/InviteEmbed.{tsx,module.css}` on
//! `messaging/components/embeds/embed_card/EmbedCard.{tsx,module.css}`): one card per invite
//! code of the content, as [`flaxative_core::invites::cards`] lists them, under the text.
//!
//! ```text
//! +------------------------------------------+   22.5 rem wide at most, 12 px corners
//! | (FK)  Forked                             |   48 px icon in a 56 px slot
//! |       * 4 online  * 12 members           |   the online dot is --status-online
//! |------------------------------------------|
//! | [            Go to community           ] |   the card's button joins directly
//! +------------------------------------------+
//! ```
//!
//! The states are the original's: a loading skeleton, "Unknown invite" with "Try asking for
//! a new invite." and a disabled "Invite unavailable", a guild ("Join community" / "Go to
//! community" / "Invites disabled" with the paused or raid notice) and a group DM (the
//! inviter's 48 px avatar, "Join group" / "Already joined"). A guild with visits enabled
//! says "Join community" where the original says "Preview" and joins (spec §13, §17 Q11).
//!
//! The card's button sends [`InviteAction::Accept`]: it joins at once, with no modal. The
//! title opens the guild's channel or the group DM when the user is in it. A click on the
//! link text itself goes through `UserAction::OpenExternal`, which the store turns into the
//! accept modal ([`invite_accept`](crate::screens::main::modals::invite_accept)).
//!
//! Every card the message view can show is asked for once ([`unresolved`]); the store
//! fetches each code once. The guild's icon and the group's inviter's avatar are drawn once
//! loaded ([`Pictures`], [`wanted`]; the guild's acronym and the default avatar meanwhile,
//! #632). A guild card with an embed splash has it across its top (`EmbedCard`'s
//! `.splashWrapper`: at the splash's aspect ratio clamped to 16:9–32:9, else 3.75 rem high,
//! `--background-tertiary` until it loads), as tall as at the card's full 22.5 rem width.
//! A right press on a guild or group card opens the message's menu with the card's "Copy
//! community ID" and "Copy channel ID" after it ([`Message::Menu`], #632). The guild badge is
//! not drawn.

use flaxative_core::invites::{self, InviteButton, InviteCard, InviteCardModel};
use flaxative_core::{App, InviteAction, UserAction, media_urls};
use fluxer_proto::Snowflake;
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{Column, Row, button, column, container, row, space, svg, text};
use iced::{Background, Center, Color, Fill, Length, Padding, border};

use crate::Element;
use crate::screens::main::acronym;
use crate::screens::main::media;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::{avatar, button as buttons};

/// `.wrapper { max-width: 22.5rem; border-radius: 0.75rem }`.
pub const MAX_WIDTH: f32 = 360.0;
const RADIUS: f32 = 12.0;
/// `.grid { gap: 0.9rem; padding: 0.85rem }` (640 px and wider).
const GRID_GAP: f32 = 14.4;
const PADDING: f32 = 13.6;
/// `.iconSlot { width: 3.5rem }`; `.icon`, `.iconCircleDisabled`, `.skeletonCircle`
/// `3rem`.
const ICON_SLOT: f32 = 56.0;
pub const ICON: f32 = 48.0;
/// `.iconError { 1.75rem }`.
const ERROR_ICON: f32 = 28.0;
/// `.title { font-size: 1em; line-height: 1.25 }` on the message's 16 px.
const TITLE_SIZE: f32 = 16.0;
const TITLE_LINE: f32 = 20.0;
/// `.header { gap: 0.15rem }`, `.body { margin-top: 0.2rem }`.
const HELP_GAP: f32 = 2.4;
const BODY_TOP: f32 = 3.2;
/// `.statText { font-size: 0.82em; line-height: 1.2 }`; `.helpText { 0.8em }`.
const STAT_SIZE: f32 = 13.12;
const HELP_SIZE: f32 = 12.8;
/// `.statDot { width: 0.5rem; margin-inline-end: 0.3rem }`; `.stats { gap: 0.5rem 0.6rem }`.
const DOT: f32 = 8.0;
const DOT_GAP: f32 = 4.8;
const STATS_GAP: f32 = 9.6;
/// The gap between two cards of a message, and above the first.
pub const GAP: f32 = 8.0;
/// `--embed-splash-height: 3.75rem`: the splash's height without a known aspect ratio, and
/// its least.
pub const SPLASH_MIN_HEIGHT: f32 = 60.0;
/// `WIDE_ASSET_ASPECT_RATIO_RANGE` (`AssetImageGeometry.ts`): 16:9 at full height to 32:9
/// at half.
const SPLASH_RATIO_MIN: f32 = 16.0 / 9.0;
const SPLASH_RATIO_MAX: f32 = 32.0 / 9.0;

/// Where the cards' pictures come from: without them, guild icons are their acronym and
/// avatars the default ones.
#[derive(Clone, Copy, Default)]
pub struct Pictures<'c> {
    pub media: Option<&'c media::State>,
    pub endpoints: Option<&'c fluxer_proto::Endpoints>,
}

impl<'c> Pictures<'c> {
    /// The pictures of the logged-in account of `app`, from `media`.
    #[must_use]
    pub fn of(app: &'c App, media: Option<&'c media::State>) -> Self {
        Self {
            media,
            endpoints: app.session.endpoints.as_ref(),
        }
    }
}

/// `GuildIcon` of a guild `size` wide: its icon once loaded, else its acronym.
pub fn guild_picture<'a, M: 'a>(
    guild_id: Snowflake,
    name: &str,
    icon: Option<&str>,
    size: f32,
    pictures: Pictures<'_>,
) -> Element<'a, M> {
    let handle = pictures
        .endpoints
        .zip(pictures.media)
        .and_then(|(endpoints, media)| {
            let image = flaxative_core::guild_icon(endpoints, guild_id, icon)?;
            media.image(&image, media::Animate::No)
        });
    match handle {
        Some(handle) => avatar::icon(avatar::Source::Image(handle), size),
        None => guild_icon(name, size),
    }
}

/// The inviter's avatar as `avatar::Source`: theirs once loaded, else the default one.
#[must_use]
pub fn inviter_avatar(
    inviter: &fluxer_proto::UserPartial,
    pictures: Pictures<'_>,
) -> avatar::Source {
    match pictures.endpoints.zip(pictures.media) {
        Some((endpoints, media)) => media.avatar(
            &flaxative_core::user_avatar(endpoints, inviter, media_urls::AVATAR_SIZE_DEFAULT),
            media::Animate::No,
        ),
        None => avatar::Source::Default(media_urls::default_avatar_index(inviter.id)),
    }
}

/// The still pictures of the invite cards of the shown channels' messages and of the accept
/// modal: the guilds' icons and the inviters' avatars (#632).
#[must_use]
pub fn wanted(app: &App) -> Vec<url::Url> {
    let Some(endpoints) = app.session.endpoints.as_ref() else {
        return Vec::new();
    };
    let mut urls = Vec::new();
    let mut add_invite = |invite: &fluxer_proto::models::InviteResponse| {
        if let Some(guild) = &invite.guild
            && let Some(image) =
                flaxative_core::guild_icon(endpoints, guild.id, guild.icon.as_deref())
        {
            urls.push(image.still);
        }
        if let Some(guild) = &invite.guild
            && let Some(image) = flaxative_core::guild_embed_splash(
                endpoints,
                guild.id,
                guild.embed_splash.as_deref(),
            )
        {
            urls.push(image.still);
        }
        if invite.guild.is_none()
            && let Some(inviter) = &invite.inviter
            && let flaxative_core::Avatar::Remote(image) =
                flaxative_core::user_avatar(endpoints, inviter, media_urls::AVATAR_SIZE_DEFAULT)
        {
            urls.push(image.still);
        }
    };
    let resolved = |code: &str| match app.invites.cache.get(code) {
        Some(invites::InviteState::Resolved(invite)) => Some(invite.clone()),
        _ => None,
    };
    for channel in crate::screens::main::messages::shown_channels(app) {
        let Some(messages) = app.messages.by_channel.get(&channel) else {
            continue;
        };
        for record in messages.items.values() {
            for code in invites::invite_codes(&record.message.content, endpoints) {
                if let Some(invite) = resolved(&code) {
                    add_invite(&invite);
                }
            }
        }
    }
    if let Some(modal) = invites::invite_accept_modal(app).modal
        && let Some(invite) = resolved(&modal.code)
    {
        add_invite(&invite);
        // The modal's splash behind its card.
        if let Some(guild) = &invite.guild
            && let Some(image) =
                flaxative_core::guild_splash(endpoints, guild.id, guild.splash.as_deref())
        {
            urls.push(image.still);
        }
    }
    urls
}

/// What the user did on an invite card.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The card's button: accept the invite with this code.
    Accept(String),
    /// The guild's name on a guild card: its invite channel.
    OpenGuild {
        guild_id: Snowflake,
        channel_id: Snowflake,
    },
    /// The group's name on a group DM card.
    OpenGroup(Snowflake),
    /// A right press on a card that names a community or a channel, at `position` (window
    /// coordinates): the message menu with the card's copy rows (#632). The message view
    /// turns it into its own menu message; it tells the store nothing here.
    Menu {
        ids: crate::screens::main::message_actions::menu::InviteIds,
        position: iced::Point,
    },
}

/// What the store has to hear of `message`. The title opens only what the user is in
/// (`RouterUtils.transitionTo` of a route the client can show).
#[must_use]
pub fn update(app: &App, message: Message) -> Vec<UserAction> {
    match message {
        Message::Accept(code) => vec![UserAction::Invite(InviteAction::Accept(code))],
        Message::OpenGuild {
            guild_id,
            channel_id,
        } => {
            if !app.guilds.by_id.contains_key(&guild_id) {
                return Vec::new();
            }
            vec![
                UserAction::SelectGuild(Some(guild_id)),
                UserAction::SelectChannel(channel_id),
            ]
        }
        Message::OpenGroup(channel_id) => {
            if !app.channels.by_id.contains_key(&channel_id) {
                return Vec::new();
            }
            vec![
                UserAction::SelectGuild(None),
                UserAction::SelectChannel(channel_id),
            ]
        }
        Message::Menu { .. } => Vec::new(),
    }
}

/// What the menu of `card` can copy (`InviteEmbed.tsx` `handleContextMenu`): a guild card's
/// community and channel, a group card's channel; nothing while it loads or is unknown
/// (a right press there opens the message's own menu).
#[must_use]
pub fn menu_ids(card: &InviteCard) -> crate::screens::main::message_actions::menu::InviteIds {
    use crate::screens::main::message_actions::menu::InviteIds;
    match card {
        InviteCard::Guild(guild) => InviteIds {
            guild: Some(guild.guild_id),
            channel: Some(guild.channel_id),
        },
        InviteCard::Group(group) => InviteIds {
            guild: None,
            channel: Some(group.channel_id),
        },
        InviteCard::Loading | InviteCard::Unknown => InviteIds::default(),
    }
}

/// `card` with its context menu (#632) when it names something to copy.
fn with_menu<'a>(card: Element<'a, Message>, model: &InviteCardModel) -> Element<'a, Message> {
    let ids = menu_ids(&model.card);
    if ids.is_empty() {
        return card;
    }
    crate::screens::main::message_actions::row_input(
        card,
        move |position| Message::Menu { ids, position },
        None,
    )
}

/// [`InviteAction::Resolve`] for each invite code of the open channel's messages the store
/// has not asked for yet (`InviteEmbed`'s `fetchWithCoalescing` when a card mounts). Sent
/// after every snapshot; once asked, a code is in the store's cache and not sent again.
#[must_use]
pub fn unresolved(app: &App) -> Vec<UserAction> {
    let (Some(channel), Some(endpoints)) =
        (app.ui.selected_channel, app.session.endpoints.as_ref())
    else {
        return Vec::new();
    };
    let Some(messages) = app.messages.by_channel.get(&channel) else {
        return Vec::new();
    };
    let mut codes: Vec<String> = Vec::new();
    for record in messages.items.values() {
        for code in invites::invite_codes(&record.message.content, endpoints) {
            if !app.invites.cache.contains_key(&code) && !codes.contains(&code) {
                codes.push(code);
            }
        }
    }
    codes
        .into_iter()
        .map(|code| UserAction::Invite(InviteAction::Resolve(code)))
        .collect()
}

/// `INVITE_MASKED_DESCRIPTOR` (`channel/components/InviteEmbed.tsx:109-112`): the title of
/// a card while streaming privacy masks invite links.
pub const INVITE_MASKED: &str = "Invite masked";
/// `THIS_INVITE_IS_MASKED_WHILE_SHARING_DESCRIPTOR` (`InviteEmbed.tsx:113-116`).
pub const INVITE_MASKED_HELP: &str = "This invite is hidden while sharing is protected.";

/// The cards of a message as the store has them, or, while streaming privacy masks invite
/// links (Settings plan Task 22), one hidden card per invite (`InviteHiddenState`).
#[must_use]
pub fn view_in<'a>(
    app: &App,
    cards: &[InviteCardModel],
    pictures: Pictures<'_>,
) -> Option<Element<'a, Message>> {
    if !flaxative_core::settings::streamer::masks(app).invite_links {
        return view(cards, pictures);
    }
    if cards.is_empty() {
        return None;
    }
    Some(
        Column::with_children(cards.iter().map(|_| hidden_card()))
            .spacing(GAP)
            .padding(Padding {
                top: GAP,
                ..Padding::ZERO
            })
            .into(),
    )
}

/// `InviteHiddenState`: the question mark on its disc, "Invite masked" and the sentence; no
/// name, no counts, no button, nothing to click.
#[must_use]
pub fn hidden_card<'a>() -> Element<'a, Message> {
    let icon = container(
        svg(icons::svg(IconName::Question))
            .width(ERROR_ICON)
            .height(ERROR_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    )
    .center(ICON)
    .style(|theme: &Theme| disc(theme.colors().background_tertiary))
    .into();
    let header = text(INVITE_MASKED)
        .size(TITLE_SIZE)
        .line_height(LineHeight::Absolute(TITLE_LINE.into()))
        .font(FONT_SANS_SEMIBOLD)
        .wrapping(Wrapping::None)
        .style(palette::text::default)
        .into();
    let body = text(INVITE_MASKED_HELP)
        .size(STAT_SIZE)
        .line_height(LineHeight::Relative(1.2))
        .style(tertiary)
        .into();
    frame(None, icon, header, Some(body), None)
}

/// The cards of a message, one under the other; `None` without any.
#[must_use]
pub fn view<'a>(cards: &[InviteCardModel], pictures: Pictures<'_>) -> Option<Element<'a, Message>> {
    if cards.is_empty() {
        return None;
    }
    Some(
        Column::with_children(
            cards
                .iter()
                .map(|model| with_menu(card(model, pictures), model)),
        )
        .spacing(GAP)
        .padding(Padding {
            top: GAP,
            ..Padding::ZERO
        })
        .into(),
    )
}

/// One card.
#[must_use]
pub fn card<'a>(model: &InviteCardModel, pictures: Pictures<'_>) -> Element<'a, Message> {
    let mut splash_part = None;
    let (icon, header, body, footer): (
        Element<'a, Message>,
        Element<'a, Message>,
        Option<Element<'a, Message>>,
        Element<'a, Message>,
    ) = match &model.card {
        InviteCard::Loading => (
            skeleton(ICON, ICON, ICON / 2.0),
            row![skeleton(128.0, 20.0, 5.0), skeleton(16.0, 16.0, 4.0)]
                .spacing(6.0)
                .align_y(Center)
                .into(),
            Some(
                row![
                    row![skeleton(8.8, 8.8, 4.4), skeleton(52.0, 13.6, 5.0)]
                        .spacing(DOT_GAP)
                        .align_y(Center),
                    row![skeleton(8.8, 8.8, 4.4), skeleton(72.0, 13.6, 5.0)]
                        .spacing(DOT_GAP)
                        .align_y(Center),
                ]
                .spacing(STATS_GAP)
                .into(),
            ),
            container(skeleton(0.0, buttons::HEIGHT, 6.0))
                .width(Fill)
                .into(),
        ),
        InviteCard::Unknown => (
            container(
                svg(icons::svg(IconName::Question))
                    .width(ERROR_ICON)
                    .height(ERROR_ICON)
                    .style(|theme: &Theme, _| svg::Style {
                        color: Some(theme.colors().text_tertiary),
                    }),
            )
            .center(ICON)
            .style(|theme: &Theme| disc(theme.colors().background_tertiary))
            .into(),
            column![
                text(invites::UNKNOWN_INVITE_TITLE)
                    .size(TITLE_SIZE)
                    .line_height(LineHeight::Absolute(TITLE_LINE.into()))
                    .font(FONT_SANS_SEMIBOLD)
                    .wrapping(Wrapping::None)
                    .style(palette::text::danger),
                text(invites::UNKNOWN_INVITE_HELP)
                    .size(HELP_SIZE)
                    .line_height(LineHeight::Relative(1.2))
                    .style(tertiary),
            ]
            .spacing(HELP_GAP)
            .into(),
            None,
            action(
                &InviteButton {
                    label: invites::UNKNOWN_INVITE_BUTTON.to_owned(),
                    enabled: false,
                },
                &model.code,
            ),
        ),
        InviteCard::Guild(guild) => {
            let mut stats = Column::new().spacing(STATS_GAP).push(
                Row::new()
                    .push(stat(guild.online_text.clone(), true))
                    .push(stat(guild.members_text.clone(), false))
                    .spacing(STATS_GAP),
            );
            if let Some(notice) = &guild.notice {
                stats = stats.push(
                    text(notice.clone())
                        .size(STAT_SIZE)
                        .line_height(LineHeight::Relative(1.2))
                        .style(tertiary),
                );
            }
            splash_part = splash(guild, pictures);
            (
                guild_picture(
                    guild.guild_id,
                    &guild.name,
                    guild.icon.as_deref(),
                    ICON,
                    pictures,
                ),
                title(
                    guild.name.clone(),
                    Message::OpenGuild {
                        guild_id: guild.guild_id,
                        channel_id: guild.channel_id,
                    },
                ),
                Some(stats.into()),
                action(&guild.button, &model.code),
            )
        }
        InviteCard::Group(group) => {
            let icon: Element<'a, Message> = match &group.inviter {
                Some(inviter) => avatar::view(inviter_avatar(inviter, pictures), ICON, None),
                None => container(space())
                    .width(ICON)
                    .height(ICON)
                    .style(|theme: &Theme| disc(theme.colors().background_tertiary))
                    .into(),
            };
            (
                icon,
                title(group.title.clone(), Message::OpenGroup(group.channel_id)),
                Some(stat(group.members_text.clone(), false)),
                action(&group.button, &model.code),
            )
        }
    };
    frame(splash_part, icon, header, body, Some(footer))
}

/// The splash's height on a card of the full [`MAX_WIDTH`] (`aspect-ratio` of
/// `getGuildEmbedSplashAspectRatio`, clamped to the wide asset range; [`SPLASH_MIN_HEIGHT`]
/// without one).
#[must_use]
pub fn splash_height(size: Option<(u32, u32)>) -> f32 {
    // Picture sizes are far below 2^24.
    #[expect(clippy::cast_precision_loss, reason = "small integers")]
    let ratio = size.map(|(width, height)| width as f32 / height as f32);
    match ratio.filter(|ratio| ratio.is_finite() && *ratio > 0.0) {
        Some(ratio) => {
            (MAX_WIDTH / ratio.clamp(SPLASH_RATIO_MIN, SPLASH_RATIO_MAX)).max(SPLASH_MIN_HEIGHT)
        }
        None => SPLASH_MIN_HEIGHT,
    }
}

/// A guild card's embed splash (`EmbedCard`'s `.splash`: cover, centred), or its
/// `--background-tertiary` place while it loads; `None` without one.
fn splash<'a>(
    guild: &flaxative_core::invites::GuildInviteCard,
    pictures: Pictures<'_>,
) -> Option<Element<'a, Message>> {
    guild.embed_splash.as_ref()?;
    let height = splash_height(guild.embed_splash_size);
    let handle = pictures
        .endpoints
        .zip(pictures.media)
        .and_then(|(endpoints, media)| {
            let image = flaxative_core::guild_embed_splash(
                endpoints,
                guild.guild_id,
                guild.embed_splash.as_deref(),
            )?;
            media.image(&image, media::Animate::No)
        });
    Some(match handle {
        Some(handle) => iced::widget::image(handle)
            .width(Fill)
            .height(height)
            .content_fit(iced::ContentFit::Cover)
            .into(),
        None => container(space())
            .width(Fill)
            .height(height)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().background_tertiary.into()),
                ..container::Style::default()
            })
            .into(),
    })
}

/// The card around its parts: the splash across the top when there is one, the icon beside
/// the header and body, then, with a footer, the divider and the footer (`EmbedCard`; the
/// hidden state has no footer).
fn frame<'a>(
    splash: Option<Element<'a, Message>>,
    icon: Element<'a, Message>,
    header: Element<'a, Message>,
    body: Option<Element<'a, Message>>,
    footer: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut content = Column::new().width(Fill).push(header);
    if let Some(body) = body {
        content = content.push(container(body).padding(Padding {
            top: BODY_TOP,
            ..Padding::ZERO
        }));
    }
    let grid = row![container(icon).center_x(ICON_SLOT), content]
        .spacing(GRID_GAP)
        .align_y(Center)
        .padding(PADDING);
    let divider =
        container(space().width(Fill).height(1.0)).style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_modifier_accent.into()),
            ..container::Style::default()
        });
    let mut card = Column::new();
    if let Some(splash) = splash {
        card = card.push(splash);
    }
    let mut card = card.push(grid);
    if let Some(footer) = footer {
        card = card
            .push(divider)
            .push(container(footer).padding(PADDING).width(Fill));
    }
    container(card)
        .width(Fill)
        .max_width(MAX_WIDTH)
        .clip(true)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_secondary.into()),
                border: border::rounded(RADIUS)
                    .width(1.0)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        })
        .into()
}

/// A guild's icon as its acronym on a disc, `size` wide (`GuildIcon` without a picture).
pub fn guild_icon<'a, M: 'a>(name: &str, size: f32) -> Element<'a, M> {
    container(
        text(acronym(name))
            .size(size * 0.36)
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None)
            .style(palette::text::default),
    )
    .center(size)
    .style(|theme: &Theme| disc(theme.colors().background_modifier_accent))
    .into()
}

/// The name, a button that opens what it names (`.titleButton`, `--text-primary`).
fn title<'a>(name: String, open: Message) -> Element<'a, Message> {
    button(
        text(name)
            .size(TITLE_SIZE)
            .line_height(LineHeight::Absolute(TITLE_LINE.into()))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            }),
    )
    .padding(0)
    .style(|_: &Theme, _| button::Style::default())
    .on_press(open)
    .into()
}

/// "{n} online" with the green dot, or "{n} members" with the grey one.
fn stat<'a>(label: String, online: bool) -> Element<'a, Message> {
    let dot = container(space())
        .width(DOT)
        .height(DOT)
        .style(move |theme: &Theme| {
            let colors = theme.colors();
            disc(if online {
                colors.status_online
            } else {
                colors.text_tertiary_secondary
            })
        });
    row![
        dot,
        text(label)
            .size(STAT_SIZE)
            .line_height(LineHeight::Relative(1.2))
            .wrapping(Wrapping::None)
            .style(tertiary),
    ]
    .spacing(DOT_GAP)
    .align_y(Center)
    .into()
}

/// The card's primary button, the card's width (`fitContainer`).
fn action<'a>(model: &InviteButton, code: &str) -> Element<'a, Message> {
    let button = buttons::primary(&model.label).width(Fill);
    if model.enabled {
        button.on_press(Message::Accept(code.to_owned())).into()
    } else {
        button.into()
    }
}

/// A skeleton block; a `width` of 0 fills.
fn skeleton<'a, M: 'a>(width: f32, height: f32, radius: f32) -> Element<'a, M> {
    let width = if width > 0.0 {
        Length::Fixed(width)
    } else {
        Fill
    };
    container(space())
        .width(width)
        .height(height)
        .style(move |theme: &Theme| container::Style {
            background: Some(palette::embed_skeleton(theme).into()),
            border: border::rounded(radius),
            ..container::Style::default()
        })
        .into()
}

fn disc(color: Color) -> container::Style {
    container::Style {
        background: Some(Background::Color(color)),
        border: border::rounded(f32::MAX),
        ..container::Style::default()
    }
}

fn tertiary(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_tertiary),
    }
}

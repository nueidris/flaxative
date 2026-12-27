//! One message of the list (`fork:fluxer_app/src/features/theme/styles/Message.module.css`).
//!
//! A message that starts a group shows the author's avatar, their name in the colour of
//! their highest coloured role, and the time; a grouped one shows only its content, and its
//! time in the gutter while the pointer is over it. A message being sent is drawn at half
//! opacity; one that failed gets "Failed to send — Retry".
//!
//! [`model`] is the testable half (iced exposes no way to inspect an element tree);
//! [`view`] draws it together with the content, which is the Markdown AST drawn by
//! [`rich_text`](crate::widgets::rich_text), and the parts of
//! [`message_content`](crate::widgets::message_content): the reply line above a reply, a
//! forward's snapshot, the reactions row, the [thread chip](crate::screens::main::threads::chip)
//! under a message that started a thread. A system message is drawn by
//! [`system`](crate::widgets::message_content::system) instead. A message that mentions the
//! user has the yellow mention background with its bar; the message jumped to, the blue one.
//!
//! A crossposted copy of an announcement (Text chat 48,
//! [`crosspost_card`](crate::screens::main::announcements::crosspost_card)) has the
//! "Community" badge after its author, no reply line, "[Original message deleted]" for its
//! text once the source is gone, and its author opens the community card, not a profile.
//!
//! With [`RowCtx::selection`] on, the text can be selected with the mouse (#946): the
//! content is drawn by [`rich_text_selectable`](crate::widgets::rich_text::rich_text_selectable)
//! and [`selectable_blocks`] gives the text of its blocks.

use std::collections::{BTreeSet, HashSet};
use std::time::Duration;

use flaxative_core::chat::poll_model;
use flaxative_core::media_urls::default_avatar_index;
use flaxative_core::selectors::members::display_name;
use flaxative_core::selectors::settings_pages::{self, MessageDisplay};
use flaxative_core::theme_css::{Part, States};
use flaxative_core::time::format;
use flaxative_core::{App, Auth, Avatar, MessageRecord, MessageState};
use fluxer_markdown_parser::Node;
use fluxer_proto::Permissions;
use fluxer_proto::{Message as ProtoMessage, MessageType, Snowflake, UserPartial};
use iced::widget::text::LineHeight;
use iced::widget::tooltip::Position;
use iced::widget::{Column, button, container, hover, row, stack, text};
use iced::{Color, Fill, Padding, Pixels, Right};
use time::UtcOffset;

use crate::Element;
use crate::screens::main::announcements::crosspost_card;
use crate::screens::main::media::{self, Animate};
use crate::screens::main::threads::chip;
use crate::theme::fonts::{FONT_SANS_ITALIC, FONT_SANS_MEDIUM};
use crate::theme::tokens::DARK;
use crate::theme::user_fonts::sans_explicit_regular;
use crate::theme::{Theme, palette, skin, user_fonts, view_message_line};
use crate::widgets::emoji::EmojiImages;
use crate::widgets::inline_flow::measure_text;
use crate::widgets::message_content::{
    MediaPolicy, attachments, embed, forward, poll, reactions, reply_preview, sticker, system,
};
use crate::widgets::rich_text::{self, RenderCtx, TextDisplay, parse_message};
use crate::widgets::tag_chip::{self, ChipSize};
use crate::widgets::text_selection::{BlockText, RowSelection};
use crate::widgets::tooltip::tooltip_for;
use crate::widgets::{avatar, popout, user_tag};

type ClockReader = fn(Option<&str>) -> Option<format::Clock>;
static CLOCK_READER: std::sync::OnceLock<ClockReader> = std::sync::OnceLock::new();

/// Set at startup by the desktop client. Headless fixtures keep their fixed clock.
pub fn set_clock_reader(reader: ClockReader) {
    let _ = CLOCK_READER.set(reader);
}

fn chat_time_settings(app: &App) -> format::TimeSettings {
    thread_local! {
        static LAST: std::cell::RefCell<Option<(Option<String>, format::Clock)>> = const { std::cell::RefCell::new(None) };
    }
    let settings = settings_pages::time_settings(app);
    let Some(read) = CLOCK_READER.get() else {
        return settings;
    };
    let region = app
        .user_settings
        .queue
        .settings()
        .and_then(|s| s.regional_format());
    let clock = LAST.with_borrow_mut(|last| {
        if let Some((saved, clock)) = last
            && saved.as_deref() == region
        {
            return *clock;
        }
        let clock = read(region).unwrap_or_default();
        *last = Some((region.map(str::to_owned), clock));
        clock
    });
    settings.with_auto_clock(clock)
}

/// The label of a message that could not be sent.
pub const FAILED_TEXT: &str = "Failed to send";
/// The button next to it; it sends the message again.
pub const RETRY_TEXT: &str = "Retry";
/// Shown under a message that was edited.
pub const EDITED_TEXT: &str = "(edited)";
/// `--message-sending-opacity`.
pub const SENDING_OPACITY: f32 = 0.5;
/// The "(edited)" tooltip (`TimestampWithTooltip`) opens after this long.
pub const EDITED_TOOLTIP_DELAY: Duration = Duration::from_millis(750);
/// `--message-mention-color`: the bar of a message that mentions the user.
pub const MENTION_BAR: Color = palette::MESSAGE_MENTION;
/// `--message-mention-bg`: `rgb(234 197 50 / 0.1)`.
pub const MENTION_BACKGROUND: Color = palette::MESSAGE_MENTION_BG;
/// `--message-reply-bg`: `rgb(59 130 246 / 0.1)`, the message jumped to (its bar is
/// `--brand-primary-light`).
pub const HIGHLIGHT_BACKGROUND: Color = palette::MESSAGE_REPLY_BG;
/// `--message-highlight-bar-width`: 0.125rem.
const HIGHLIGHT_BAR: f32 = 2.0;

/// `--chat-horizontal-padding-default`: 1rem.
const PADDING_X: f32 = 16.0;
/// `--message-action-bar-offset`: 3rem kept free on the right.
const ACTION_BAR_OFFSET: f32 = 48.0;
/// `--message-spacing-y`: 0.125rem above and below every message.
const SPACING_Y: f32 = 2.0;
// The reply line needs room within the row's highlighted surface, independently of
// the group margin above it. Keep the ordinary row density unchanged.
const REPLY_TOP_PAD: f32 = 3.0;
const REPLY_BOTTOM_PAD: f32 = 5.0;
/// `--message-group-spacing` at its Comfy default: 1rem above the first message of a group
/// (the account's "Space between message groups" replaces it, [`MessageDisplay`]).
const GROUP_SPACING: f32 = 16.0;
/// `.messageAuthorInfo`: font-size 1rem.
const NAME_SIZE: f32 = 16.0;
/// `--message-timestamp-font-size`: 0.75rem.
const TIME_SIZE: f32 = 12.0;
/// `.messageTimestamp`: the timestamp colour at 60 %.
const TIME_OPACITY: f32 = 0.6;
/// Space between the name and the time (`margin-inline-start: 0.15rem` plus a space).
const NAME_GAP: f32 = 6.0;
/// `--message-timestamp-compact-font-size`: 0.6875rem, for the time in the gutter.
const GUTTER_TIME_SIZE: f32 = 11.0;
/// `--message-edited-label-font-size`: 0.625rem.
const EDITED_SIZE: f32 = 10.0;
const EDITED_LINE: f32 = 14.0;
/// `--message-failed-indicator-font-size`: 0.75rem; `--message-failed-indicator-gap`.
const FAILED_SIZE: f32 = 12.0;
const FAILED_LINE: f32 = 18.0;
const FAILED_GAP: f32 = 6.0;
/// `.messageAttachments`: 0.25 rem above the attachments and stickers.
const ATTACHMENTS_TOP: f32 = 4.0;
/// `.messageAttachments`-like spacing: 0.25 rem above the embeds, 0.5 rem between them.
const EMBED_TOP: f32 = 4.0;
const EMBED_GAP: f32 = 8.0;
/// Where a message's content starts, from the row's left edge: the padding, the avatar
/// column and the gutter.
pub const CONTENT_INSET: f32 = PADDING_X + DARK.layout.message_avatar + DARK.layout.message_gutter;
/// Width of an average character of message text, for height estimates only.
const ESTIMATED_CHAR_WIDTH: f32 = 7.5;
/// The default chat font size the sizes above are given for.
const DEFAULT_FONT_SIZE: f32 = 16.0;

// Dense (`message_display_compact`): `MessageLayoutSpec.ts:104-118` (`dense`) and the rules
// of `.messageCompact` in `Message.module.css:146-182, 616-656, 1258-1320`.
/// `--message-compact-horizontal-padding`: `min(--chat-horizontal-padding, 1rem)`.
const DENSE_PADDING_X: f32 = 16.0;
/// `dense.avatarSize`: 1rem, when "Hide user avatars" is off.
const DENSE_AVATAR: f32 = 16.0;
/// `dense.gap` (`--message-compact-gap`): after the time and after the avatar.
const DENSE_GAP: f32 = 4.0;
/// `dense.usernameGap` (`--message-compact-username-gap`): after the name.
const DENSE_NAME_GAP: f32 = 7.2;
/// `--message-compact-text-indent-from-username`: what comes under the first line
/// (attachments, embeds, reactions) starts this far after the time column.
const DENSE_INDENT: f32 = 32.0;
/// `dense.timestampFontSize` (`--message-timestamp-compact-font-size`): 0.6875rem.
const DENSE_TIME_SIZE: f32 = 11.0;
/// The Comfy layout at the account's defaults: what a row is drawn with when nothing says
/// otherwise.
pub const COMFY: MessageDisplay = MessageDisplay {
    compact: false,
    group_spacing: GROUP_SPACING,
    font_size: DEFAULT_FONT_SIZE,
    show_avatars: true,
};

/// What a row shows besides the message's content.
#[derive(Clone, Debug, PartialEq)]
pub struct RowModel {
    pub id: Snowflake,
    /// The author's name: nickname in the guild, else display name, else username.
    pub author: String,
    /// The colour of the author's highest role that has one.
    pub author_color: Option<Color>,
    /// The author's avatar: their own for the guild, else theirs, else a default one
    /// (`MessageAvatar.tsx:70-79`, `getGuildMemberDisplayAvatarURL`, 160 px).
    pub avatar: Avatar,
    /// When it was sent, in the user's time zone and the account's time format
    /// (`flaxative_core::time::format::time`): `9:01 AM`.
    pub time: String,
    /// The same with the date, for the tooltip: "10 November 2026 9:01 AM".
    pub full_date: String,
    /// Shown without avatar and name, under the previous message.
    pub grouped: bool,
    pub state: MessageState,
    /// The message was edited after it was sent.
    pub edited: bool,
    /// When, for the "(edited)" tooltip: "10 November 2026 9:05 AM".
    pub edited_date: Option<String>,
    /// It mentions the user: directly, by one of their roles, or `@everyone` outside DMs
    /// (`MessageUtils.isMentioned`).
    pub mentioned: bool,
    /// It is the message just jumped to (`--message-reply-bg` until the jump's timer ends).
    pub highlighted: bool,
    /// What `UserAction::RetrySend` wants for a message that failed: its provisional id.
    pub nonce: String,
    /// The badge after the author's name ([`user_tag`]): "Community" on a crossposted copy
    /// (`UserMessage.tsx:527-531`), "BOT" on a bot's message.
    pub tag: Option<&'static str>,
    /// The community tag the author wears (#1530), drawn after their name; not on a
    /// crossposted copy or a system message.
    pub guild_tag: Option<flaxative_core::guild_tags::TagChip>,
    /// The reply line above a reply is drawn (not on a crossposted copy).
    pub reply_line: bool,
    /// A crossposted copy whose source was deleted: its text is "[Original message
    /// deleted]".
    pub source_deleted: bool,
    /// The icon of the author's highest role with one, after their name (`RoleIcon`, 20 px,
    /// #210).
    pub role_icon: Option<flaxative_core::selectors::members::RoleIconModel>,
}

/// `RoleIcon size={20}` after a name in a message (`.messageRoleIcon { margin-inline-start:
/// 0.25rem }`): a 20 px box with the uploaded icon, or an emoji at 18 px.
pub const ROLE_ICON_SIZE: f32 = 20.0;
const ROLE_ICON_EMOJI_SIZE: f32 = 18.0;
const ROLE_ICON_GAP: f32 = 4.0;

/// A role icon's loaded picture and its tooltip, ready to draw ([`RoleIconArt::view`]).
#[derive(Clone, Debug)]
pub struct RoleIconArt {
    picture: RoleIconPicture,
    /// The picture's edge in its box (smaller for an emoji).
    drawn: f32,
    /// The role's name.
    name: String,
}

#[derive(Clone, Debug)]
enum RoleIconPicture {
    Svg(iced::widget::svg::Handle),
    Image(iced::widget::image::Handle),
}

impl RoleIconArt {
    /// The picture of `icon` (`RoleIcon.tsx`: an uploaded icon at `size`, an emoji at
    /// `emoji_size`); `None` while it is not loaded.
    #[must_use]
    pub fn of(
        icon: &flaxative_core::selectors::members::RoleIconModel,
        media: Option<&media::State>,
        size: f32,
        emoji_size: f32,
    ) -> Option<Self> {
        use flaxative_core::selectors::members::RoleIconImage;
        let (url, drawn) = match &icon.image {
            RoleIconImage::Uploaded(url) => (url, size),
            RoleIconImage::Emoji(url) => (url, emoji_size),
        };
        let images = &media?.images;
        let picture = match images.svg(url) {
            Some(svg) => RoleIconPicture::Svg(svg.clone()),
            None => RoleIconPicture::Image(images.get(url)?.clone()),
        };
        Some(Self {
            picture,
            drawn,
            name: icon.name.clone(),
        })
    }

    /// The icon in a `size` box, with the role's name as its tooltip when `tooltip`.
    #[must_use]
    pub fn view<'a, M: 'a>(&self, size: f32, tooltip: bool) -> Element<'a, M> {
        let drawn = self.drawn;
        let picture: Element<'a, M> = match &self.picture {
            RoleIconPicture::Svg(svg) => iced::widget::svg(svg.clone())
                .width(drawn)
                .height(drawn)
                .into(),
            RoleIconPicture::Image(handle) => iced::widget::image(handle.clone())
                .width(drawn)
                .height(drawn)
                .content_fit(iced::ContentFit::Contain)
                .into(),
        };
        let boxed: Element<'a, M> = iced::widget::center(picture)
            .width(size)
            .height(size)
            .into();
        if tooltip {
            tooltip_for(boxed, &self.name, Position::Top).into()
        } else {
            boxed
        }
    }
}

/// The loaded role icon of the row's author ([`RowModel::role_icon`]).
fn row_role_icon(model: &RowModel, ctx: &RowCtx<'_>) -> Option<RoleIconArt> {
    RoleIconArt::of(
        model.role_icon.as_ref()?,
        ctx.media,
        ROLE_ICON_SIZE,
        ROLE_ICON_EMOJI_SIZE,
    )
}

/// `art` after a name, `gap` from it.
fn role_icon_after<'a>(art: &RoleIconArt, gap: f32) -> Element<'a, Message> {
    container(art.view(ROLE_ICON_SIZE, true))
        .padding(Padding {
            left: gap,
            ..Padding::ZERO
        })
        .into()
}

impl RowModel {
    /// How opaque the row is drawn: a message being sent is dimmed.
    #[must_use]
    pub fn opacity(&self) -> f32 {
        match self.state {
            MessageState::Pending => SENDING_OPACITY,
            MessageState::Sent | MessageState::Failed => 1.0,
        }
    }
}

/// What a row needs besides its message.
#[derive(Clone, Copy)]
pub struct RowCtx<'a> {
    pub app: &'a App,
    /// The guild of the channel, for nicknames, roles and role colours.
    pub guild: Option<Snowflake>,
    /// The user's UTC offset.
    pub utc_offset: UtcOffset,
    /// The current time in Unix seconds, for relative `<t:…>` timestamps.
    pub now_unix: i64,
    /// Loaded images and what is hovered; without them every author gets a bundled
    /// default avatar.
    pub media: Option<&'a media::State>,
    /// The message's parsed content, when the caller has it; parsed here otherwise.
    pub nodes: Option<&'a [Node]>,
    /// The spoilers of this message the user has revealed.
    pub revealed_spoilers: &'a BTreeSet<usize>,
    /// The spoilered attachments of the channel the user has revealed.
    pub revealed_attachments: &'a HashSet<Snowflake>,
    /// What the user has picked on the message's poll, if anything.
    pub poll: Option<&'a poll::Local>,
    /// Whether the text can be selected, and the row's selection (#946).
    pub selection: RowSelection,
}

/// What the user did in a row.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The author's avatar or name was clicked: their profile, next to `bounds` (window
    /// coordinates; `MessageAvatar.tsx:57-68`, `MessageUsername.tsx:84-98`).
    OpenProfile {
        user_id: Snowflake,
        bounds: iced::Rectangle,
    },
    /// The pointer entered (`hovered`) or left the author's avatar or name: resting there
    /// fetches their profile (`useUserProfileHoverPreload.ts`, #218).
    HoverAuthor { user_id: Snowflake, hovered: bool },
    /// The author's avatar or name was right-pressed at `position` (window coordinates):
    /// their user menu, about this message (`PreloadableUserPopout.tsx:107-135`, Daily use
    /// 31).
    OpenUserMenu {
        user_id: Snowflake,
        position: iced::Point,
    },
    /// "Retry" of a failed message was clicked.
    Retry { nonce: String },
    /// "Cancel upload" of a message sent with files.
    CancelUpload { nonce: String },
    /// A link or a spoiler of the content was clicked.
    RichText(rich_text::Message),
    /// Something happened on the message's poll or on the card of a poll's result.
    Poll(poll::Message),
    /// Something of an attachment was clicked: a picture, a spoiler, a download, an audio
    /// card.
    Attachment(attachments::Message),
    /// Something of an embed was clicked: a link, a video, the suppress X.
    Embed(embed::Message),
    /// Something of an invite card was clicked (Daily use 34a).
    Invite(crate::widgets::message_content::invite::Message),
    /// The pointer entered (`true`) or left the row: its author's avatar plays meanwhile
    /// (`MessageAvatar.tsx:74`, `forceAnimate={isHovering}`).
    Hovered(bool),
    /// Something happened on the reply line.
    Reply(reply_preview::Message),
    /// Something happened in the forwarded snapshot.
    Forward(forward::Message),
    /// Something happened in a system message.
    System(system::Message),
    /// Something happened in the reactions row.
    Reactions(reactions::Message),
    /// The thread chip under the message was clicked: open the thread in the side panel.
    OpenThread(Snowflake),
    /// In the inline edit box drawn in place of the text ([`view_tight`]).
    Editor(crate::widgets::composer::Message),
    /// The author's community tag chip was clicked (#1530): its tag card, next to `bounds`.
    OpenTagCard {
        guild_id: Snowflake,
        bounds: iced::Rectangle,
    },
    /// The author of a crossposted copy was clicked: its community card, next to `bounds`.
    OpenCrosspostCard {
        message_id: Snowflake,
        bounds: iced::Rectangle,
    },
}

/// The colour of the highest role of `user` in `guild` that has a colour.
pub(crate) fn author_color(app: &App, guild: Option<Snowflake>, user: Snowflake) -> Option<Color> {
    flaxative_core::chat::system_text::author_color(app, guild, user).map(rgb)
}

/// A `0xRRGGBB` colour.
fn rgb(color: u32) -> Color {
    palette::server_color(color)
}

/// The name of `author`: their nickname in `guild`, else their name as the store or the
/// message has it.
pub(crate) fn author_name(app: &App, guild: Option<Snowflake>, author: &UserPartial) -> String {
    flaxative_core::chat::system_text::author_name(app, guild, author)
}

/// The model of the row of `record`.
#[must_use]
pub fn model(record: &MessageRecord, grouped: bool, ctx: &RowCtx<'_>) -> RowModel {
    let message = &record.message;
    let settings = chat_time_settings(ctx.app);
    let at = message.timestamp.as_offset_date_time();
    let time = format::time(at, ctx.utc_offset, settings);
    // The tooltips: the day separator's date, then the time.
    let dated = |at: time::OffsetDateTime| {
        format!(
            "{} {}",
            format::day_label(at, ctx.utc_offset),
            format::time(at, ctx.utc_offset, settings)
        )
    };
    let avatar = author_avatar(ctx.app, ctx.guild, &message.author);
    let edited_date = message
        .edited_timestamp
        .map(|edited| dated(edited.as_offset_date_time()));
    let highlighted =
        ctx.app.chat.nav.jump.is_some_and(|jump| {
            jump.channel_id == message.channel_id && jump.message_id == message.id
        });
    RowModel {
        id: message.id,
        author: author_name(ctx.app, ctx.guild, &message.author),
        author_color: author_color(ctx.app, ctx.guild, message.author.id),
        avatar,
        full_date: dated(at),
        time,
        grouped,
        state: record.state,
        edited: message.edited_timestamp.is_some(),
        edited_date,
        mentioned: mentions_me(ctx.app, message),
        highlighted,
        nonce: message.id.to_string(),
        tag: if crosspost_card::is_copy(message) {
            Some(crosspost_card::COMMUNITY_TAG)
        } else {
            message.author.bot.then_some(user_tag::BOT)
        },
        guild_tag: (!crosspost_card::is_copy(message))
            .then(|| {
                flaxative_core::guild_tags::tag_chip(
                    ctx.app,
                    message.author.id,
                    Some(&message.author),
                    ctx.guild,
                )
            })
            .flatten(),
        reply_line: is_reply(message),
        role_icon: ctx.guild.and_then(|guild| {
            // The original's `cssSize × max(2, devicePixelRatio)`.
            flaxative_core::selectors::members::member_role_icon(
                ctx.app,
                guild,
                message.author.id,
                2 * 20,
            )
        }),
        source_deleted: crosspost_card::source_deleted(message),
    }
}

/// A reply whose line is drawn: a crossposted copy refers to its source, which is not one
/// (`UserMessage.tsx:575`).
fn is_reply(message: &ProtoMessage) -> bool {
    message
        .message_reference
        .as_ref()
        .is_some_and(|reference| reference.r#type == 0)
        && !crosspost_card::is_copy(message)
}

/// The text a row draws: the message's, or "[Original message deleted]" for a crossposted
/// copy whose source is gone (`getDisplayedContent`, `UserMessage.tsx:74`).
#[must_use]
pub fn displayed_content(message: &ProtoMessage) -> &str {
    if crosspost_card::source_deleted(message) {
        crosspost_card::SOURCE_DELETED
    } else {
        &message.content
    }
}

/// What a click on the author's avatar or name at `bounds` does: their profile, or the
/// community card of a crossposted copy (`MessageAvatar.tsx`, `MessageUsername.tsx`).
#[must_use]
pub fn author_click(record: &MessageRecord, bounds: iced::Rectangle) -> Message {
    click_of(click_target(&record.message), bounds)
}

/// What a right press on the author's avatar or name at `position` does: their user menu;
/// nothing on a crossposted copy, whose author is a community card's
/// (`MessageAvatar.tsx`, `MessageUsername.tsx`).
#[must_use]
pub fn author_menu(record: &MessageRecord, position: iced::Point) -> Option<Message> {
    menu_of(click_target(&record.message), position)
}

const fn menu_of(
    (_, user_id, copy): (Snowflake, Snowflake, bool),
    position: iced::Point,
) -> Option<Message> {
    if copy {
        None
    } else {
        Some(Message::OpenUserMenu { user_id, position })
    }
}

/// `content` (the author's avatar or name) that opens the author's menu on a right press.
fn author_input<'a>(
    content: Element<'a, Message>,
    target: (Snowflake, Snowflake, bool),
) -> Element<'a, Message> {
    if target.2 {
        return content;
    }
    let user_id = target.1;
    // Resting on the author fetches their profile (`useUserProfileHoverPreload`, #218).
    let content = iced::widget::mouse_area(content)
        .on_enter(Message::HoverAuthor {
            user_id,
            hovered: true,
        })
        .on_exit(Message::HoverAuthor {
            user_id,
            hovered: false,
        });
    crate::screens::main::message_actions::row_input(
        content.into(),
        move |position| menu_of(target, position).unwrap_or(Message::Hovered(true)),
        None,
    )
}

/// Who an author click is about: the message, its author, whether it is a copy.
const fn click_target(message: &ProtoMessage) -> (Snowflake, Snowflake, bool) {
    (
        message.id,
        message.author.id,
        crosspost_card::is_copy(message),
    )
}

const fn click_of(
    (message_id, user_id, copy): (Snowflake, Snowflake, bool),
    bounds: iced::Rectangle,
) -> Message {
    if copy {
        Message::OpenCrosspostCard { message_id, bounds }
    } else {
        Message::OpenProfile { user_id, bounds }
    }
}

/// `MessageUtils.isMentioned`: `@everyone` outside DMs, the user among `mentions`, or one of
/// the user's roles in the guild among `mention_roles`. (The guild's "suppress @everyone"
/// and "suppress role mentions" settings are not modelled yet.)
#[must_use]
pub fn mentions_me(app: &App, message: &ProtoMessage) -> bool {
    let Some(me) = app.session.user().map(|user| user.id) else {
        return false;
    };
    let guild = app
        .channels
        .by_id
        .get(&message.channel_id)
        .and_then(|channel| channel.guild_id);
    if message.mention_everyone && guild.is_some() {
        return true;
    }
    if message.mentions.iter().any(|user| user.id == me) {
        return true;
    }
    let Some(roles) = guild
        .and_then(|guild| app.guilds.by_id.get(&guild))
        .and_then(|record| record.members.get(&me))
        .map(|member| &member.roles)
    else {
        return false;
    };
    message
        .mention_roles
        .iter()
        .any(|role| roles.contains(role))
}

/// Whether the user may add a new reaction in the message's channel: always in a DM,
/// with ADD_REACTIONS in a guild.
fn can_add_reactions(app: &App, message: &ProtoMessage) -> bool {
    let Some(channel) = app.channels.by_id.get(&message.channel_id) else {
        return false;
    };
    if channel.guild_id.is_none() {
        return true;
    }
    app.session.user().is_some_and(|me| {
        app.guilds
            .permissions_in(me.id, channel)
            .contains(Permissions::ADD_REACTIONS)
    })
}

/// The author's avatar: the member's own for the guild, else the user's, else a default.
///
/// `author` is the copy the message brought; the user store follows `USER_UPDATE` and
/// `GUILD_MEMBER_UPDATE`, so its copy wins (#1103), as in [`author_name`].
#[must_use]
pub fn author_avatar(app: &App, guild: Option<Snowflake>, author: &UserPartial) -> Avatar {
    let Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        return Avatar::Default(default_avatar_index(author.id));
    };
    let author = app.users.get(author.id).unwrap_or(author);
    let size = flaxative_core::media_urls::AVATAR_SIZE_DEFAULT;
    match guild {
        Some(guild) => {
            let member_hash = app
                .guilds
                .by_id
                .get(&guild)
                .and_then(|record| record.members.get(&author.id))
                .and_then(|member| member.avatar.as_deref());
            flaxative_core::member_avatar(endpoints, guild, author, member_hash, size)
        }
        None => flaxative_core::user_avatar(endpoints, author, size),
    }
}

/// The avatar to draw: the loaded image (playing while the row is hovered), or a bundled
/// default one when there are no images at all.
fn avatar_source(model: &RowModel, author: Snowflake, ctx: &RowCtx<'_>) -> avatar::Source {
    match (&model.avatar, ctx.media) {
        (Avatar::Default(index), _) => avatar::Source::Default(*index),
        (avatar, Some(media)) => {
            let hovered = media.is_hovered(media::Hovered::Message(model.id));
            media.avatar(avatar, Animate::hovered_if(hovered))
        }
        (Avatar::Remote(_), None) => avatar::Source::Default(default_avatar_index(author)),
    }
}

/// What stands in for content this client does not draw yet, so that a message is never an
/// empty row. Attachments and stickers (Text chat 22) and embeds (Text chat 23) are drawn.
fn placeholder(message: &ProtoMessage) -> Option<String> {
    if !message.content.is_empty()
        || !message.attachments.is_empty()
        || !message.sticker_items.is_empty()
    {
        return None;
    }
    if matches!(message.r#type, MessageType::Default | MessageType::Reply) {
        return None;
    }
    Some("[system message]".to_owned())
}

/// An estimate of the row's height at `width` in the Comfy layout at the defaults
/// ([`estimate_height_in`] with [`COMFY`]).
#[must_use]
pub fn estimate_height(record: &MessageRecord, grouped: bool, width: f32) -> f32 {
    estimate_height_in(record, grouped, width, &COMFY)
}

/// An estimate of the row's height at `width` as `display` draws it, for rows that have not
/// been laid out. The message list replaces it with the real height once the row has been.
#[must_use]
pub fn estimate_height_in(
    record: &MessageRecord,
    grouped: bool,
    width: f32,
    display: &MessageDisplay,
) -> f32 {
    let scale = display.font_size / DEFAULT_FONT_SIZE;
    let line = view_message_line() * scale;
    let message = &record.message;
    // Dense: the time and the name before the text, on its first line.
    let lead = if display.compact {
        DENSE_PADDING_X + 2.0 * DENSE_INDENT + DENSE_GAP
    } else {
        PADDING_X + DARK.layout.message_avatar + DARK.layout.message_gutter
    };
    let char_width = ESTIMATED_CHAR_WIDTH * scale;
    let text_width = (width - lead - PADDING_X - ACTION_BAR_OFFSET).max(char_width);
    let per_line = (text_width / char_width).floor().max(1.0);
    let lines_of = |content: &str| -> f32 {
        content
            .split('\n')
            .map(|paragraph| {
                // Counts of characters in a message are far below 2^24.
                #[expect(clippy::cast_precision_loss, reason = "an estimate")]
                let chars = paragraph.chars().count() as f32;
                (chars / per_line).ceil().max(1.0)
            })
            .sum()
    };
    let system = !matches!(
        message.r#type,
        MessageType::Default | MessageType::Reply | MessageType::ThreadStarterMessage
    );
    let mut height = if system {
        line + 2.0 * SPACING_Y
    } else {
        lines_of(&message.content) * line + 2.0 * SPACING_Y
    };
    if !grouped {
        height += display.group_spacing;
        if !system && !display.compact {
            height += line;
        }
    }
    let is_reply = is_reply(message) && !system;
    if is_reply {
        height += reply_preview::HEIGHT + reply_preview::SPACING + REPLY_TOP_PAD + REPLY_BOTTOM_PAD;
    }
    if let Some(snapshot) = message.message_snapshots.first() {
        // The header, the text, the source button.
        height += 24.0 + lines_of(&snapshot.content) * line + 36.0;
    }
    if !system && message.content.is_empty() && !display.compact {
        height -= line;
    }
    height += poll::estimate_height(message);
    height += attachments_estimate(message);
    // A system message draws no embeds: a poll's result carries its numbers in one.
    if !system {
        let display = embed::Display {
            render_embeds: true,
            inline_media: true,
            suppress: false,
            now_unix: 0,
            // A height estimate: the footer's time takes the same lines in any time zone.
            utc_offset: UtcOffset::UTC,
            time: flaxative_core::time::TimeSettings::default(),
        };
        height += embed::estimate_height(&embed::models(&message.embeds, &display));
    }
    if !message.reactions.is_empty() {
        height += reactions::ROW_HEIGHT;
    }
    if message.thread.is_some() {
        height += chip::ESTIMATED_HEIGHT;
    }
    if message.edited_timestamp.is_some() {
        height += EDITED_LINE;
    }
    if record.state == MessageState::Failed {
        height += FAILED_LINE;
    }
    height
}

/// The height of a message's attachments and stickers as they are drawn with the default
/// settings, nothing revealed.
fn attachments_estimate(message: &ProtoMessage) -> f32 {
    if message.attachments.is_empty() && message.sticker_items.is_empty() {
        return 0.0;
    }
    let mut height = ATTACHMENTS_TOP;
    if !message.attachments.is_empty() {
        let none = HashSet::new();
        let ctx = attachments::Ctx {
            revealed: &none,
            now_unix: 0,
            policy: MediaPolicy::default(),
        };
        height += attachments::estimate_height(&attachments::model_with(
            &attachments::Display::default(),
            message,
            &ctx,
        ));
    }
    if !message.sticker_items.is_empty() {
        height += sticker::SIZE;
    }
    height
}

/// The padding of a row, the same above and below its content.
const ROW_PADDING: Padding = Padding {
    top: SPACING_Y,
    right: PADDING_X + ACTION_BAR_OFFSET,
    bottom: SPACING_Y,
    left: PADDING_X,
};

/// `row` under the group spacing when it starts a group. The spacing is a margin
/// (`--message-group-spacing`): what is drawn behind the row (the mention's tint, the hover's)
/// does not reach into it.
pub(crate) fn spaced<'a, M: 'a>(app: &App, row: Element<'a, M>, grouped: bool) -> Element<'a, M> {
    let spacing = if grouped {
        0.0
    } else {
        settings_pages::message_display(app).group_spacing
    };
    container(row)
        .padding(Padding::ZERO.top(spacing))
        .width(Fill)
        .into()
}

/// The reactions row of `message`, when there is one to show.
fn reactions_row<'a>(message: &ProtoMessage, ctx: &RowCtx<'_>) -> Option<Element<'a, Message>> {
    if !reactions::visible(ctx.app) {
        return None;
    }
    let models =
        flaxative_core::chat::reactions::reactions(ctx.app, message.channel_id, message.id);
    if models.is_empty() {
        return None;
    }
    // Animated emoji play with "Play animated emoji", else while their pill is hovered.
    let draw = reactions::Draw {
        images: emoji_images(ctx),
        animate: media::animate_emoji(ctx.app),
        hovered: ctx
            .media
            .and_then(|media| media.hovered_reaction(message.id)),
    };
    Some(
        reactions::view(&models, can_add_reactions(ctx.app, message), draw).map(Message::Reactions),
    )
}

/// Draws the row of `record`, under the group spacing when it starts a group.
pub fn view<'a>(record: &MessageRecord, grouped: bool, ctx: &RowCtx<'_>) -> Element<'a, Message> {
    spaced(ctx.app, view_tight(record, grouped, ctx, None), grouped)
}

/// Draws the row of `record` without the group spacing over it ([`spaced`]). While it is
/// edited inline, `editor` (the composer's edit box, Text chat 25) is in place of its text;
/// attachments, embeds and the rest stay below it.
pub(crate) fn view_tight<'a>(
    record: &MessageRecord,
    grouped: bool,
    ctx: &RowCtx<'_>,
    editor: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let model = model(record, grouped, ctx);
    let display = settings_pages::message_display(ctx.app);
    let message = &record.message;
    if let Some(system) = system::model(ctx.app, message, ctx.guild) {
        return highlighted(system_row(&system, &model, message, ctx), &model, ctx);
    }
    let line = view_message_line() * display.font_size / DEFAULT_FONT_SIZE;

    // The text (or what stands in for it), then the rest under it.
    let mut text_part: Option<Element<'a, Message>> = None;
    let mut rest: Vec<Element<'a, Message>> = Vec::new();
    let forward = forward::model(ctx.app, message);
    let editing = editor.is_some();
    if let Some(placeholder) = placeholder(message).filter(|_| !editing) {
        text_part = Some(
            text(placeholder)
                .size(NAME_SIZE)
                .line_height(LineHeight::Absolute(Pixels(line)))
                .font(FONT_SANS_ITALIC)
                .style(palette::text::muted)
                .into(),
        );
    } else {
        let embed_display = embed::display(ctx.app, message, ctx.now_unix, ctx.utc_offset);
        let embeds = embed::models(&message.embeds, &embed_display);
        let parsed;
        let content = displayed_content(message);
        let nodes = match ctx.nodes.filter(|_| !model.source_deleted) {
            Some(nodes) => nodes,
            None => {
                parsed = parse_message(content);
                &parsed
            }
        };
        // Streaming privacy's invite links (Settings plan Task 22).
        let masked = rich_text::mask_invite_links(ctx.app, nodes);
        let nodes = masked.as_deref().unwrap_or(nodes);
        with_render_ctx(ctx, |render| {
            if let Some(editor) = editor {
                text_part = Some(editor);
            } else if !content.is_empty()
                && !embed::hides_content(nodes, &message.embeds, &embed_display)
            {
                let rich: iced::Element<'a, rich_text::Message, Theme> = match ctx.selection {
                    RowSelection::On(marks) => {
                        rich_text::rich_text_selectable(nodes, render, marks)
                    }
                    RowSelection::Off => rich_text::rich_text(nodes, render),
                };
                text_part = Some(rich.map(Message::RichText));
            }
            if let Some(model) = poll_model(ctx.app, message) {
                let untouched = poll::Local::default();
                let local = ctx.poll.unwrap_or(&untouched);
                rest.push(poll::view(&model, local, ctx).map(Message::Poll));
            }
            if let Some(attachments) = attachments_part(message, ctx, model.id) {
                rest.push(attachments);
            }
            if !embeds.is_empty() {
                let hovered = ctx
                    .media
                    .is_some_and(|media| media.is_hovered(media::Hovered::Message(model.id)));
                let spoilered = embed::spoilered(content, &message.embeds);
                let setting = ctx
                    .app
                    .session
                    .user_settings
                    .as_ref()
                    .map(fluxer_proto::UserSettings::render_spoilers)
                    .unwrap_or_default();
                let view_ctx = embed::ViewCtx {
                    images: ctx.media.map(|media| &media.images),
                    elapsed: ctx.media.map(|media| media.elapsed).unwrap_or_default(),
                    autoplay: embed::autoplay(ctx.app),
                    render: *render,
                    suppress: embed_display.suppress && hovered,
                    suppress_available: embed_display.suppress,
                    videos: videos(ctx, model.id),
                    spoilers: embed::Spoilers {
                        embeds: &spoilered,
                        setting,
                        moderator: !spoilered.is_empty()
                            && attachments::is_moderator(ctx.app, message.channel_id),
                    },
                };
                let column = Column::with_children(
                    embeds
                        .iter()
                        .map(|model| embed::view(model, &view_ctx).map(Message::Embed)),
                )
                .spacing(EMBED_GAP)
                .padding(Padding {
                    top: EMBED_TOP,
                    ..Padding::ZERO
                });
                rest.push(column.into());
            }
            if let Some(stickers) = stickers_part(message, ctx, model.id) {
                rest.push(stickers);
            }
        });
        // The invite cards of the content (Daily use 34a).
        let invites = flaxative_core::invites::cards(ctx.app, message.channel_id, message.id);
        if let Some(cards) = crate::widgets::message_content::invite::view_in(
            ctx.app,
            &invites,
            crate::widgets::message_content::invite::Pictures::of(ctx.app, ctx.media),
        ) {
            rest.push(cards.map(Message::Invite));
        }
    }
    if model.edited && !editing {
        let label = text(EDITED_TEXT)
            .size(EDITED_SIZE)
            .line_height(LineHeight::Absolute(Pixels(EDITED_LINE)))
            .style(palette::text::muted);
        let date = model.edited_date.clone().unwrap_or_default();
        rest.push(
            tooltip_for(label, &date, Position::Top)
                .delay(EDITED_TOOLTIP_DELAY)
                .into(),
        );
    }
    if let Some(forward) = &forward
        && let Some(snapshot) = message.message_snapshots.first()
    {
        let nodes = parse_message(&snapshot.content);
        let nodes = rich_text::mask_invite_links(ctx.app, &nodes).unwrap_or(nodes);
        rest.push(forward::view(forward, &nodes, ctx).map(Message::Forward));
    }
    if let Some(reactions) = reactions_row(message, ctx) {
        rest.push(reactions);
    }
    // `MessageAttachments.tsx:726-728`: the chip comes after the reactions.
    if let Some(thread) = chip::model(ctx.app, message) {
        rest.push(chip::view(
            &thread,
            emoji_images(ctx).as_ref(),
            Message::OpenThread(thread.thread_id),
        ));
    }
    // A message sent with files: their progress cards (Text chat 26).
    let uploads = crate::screens::main::composer::attachments::progress_rows(ctx.app, &model.nonce);
    if !uploads.is_empty() {
        rest.push(crate::screens::main::composer::attachments::progress_view(
            &uploads,
            &Message::CancelUpload {
                nonce: model.nonce.clone(),
            },
        ));
    }
    if model.state == MessageState::Failed {
        rest.push(failed_footer(&model));
    }

    let row = if display.compact {
        dense_row(record, &model, ctx, &display, (text_part, rest))
    } else {
        let mut body = Column::new().width(Fill);
        if !grouped {
            body = body.push(author_line(&model, record, ctx));
        }
        body = body.extend(text_part).extend(rest);
        comfy_row(record, &model, ctx, body)
    };

    let row = if model.opacity() < 1.0 {
        // iced has no opacity for a subtree: a veil in the colour of the chat surface over
        // the row gives the same picture.
        let veil = container(iced::widget::space())
            .width(Fill)
            .height(Fill)
            .style(|theme: &Theme| container::Style {
                background: Some(
                    theme
                        .colors()
                        .background_secondary_lighter
                        .scale_alpha(1.0 - SENDING_OPACITY)
                        .into(),
                ),
                ..container::Style::default()
            });
        stack![row, veil].width(Fill).into()
    } else {
        row
    };
    highlighted(row, &model, ctx)
}

/// The Comfy row (`.message`): the avatar column (the time in it on hover for a grouped
/// row), then `body`; a reply's line above both.
fn comfy_row<'a>(
    record: &MessageRecord,
    model: &RowModel,
    ctx: &RowCtx<'_>,
    body: Column<'a, Message, Theme>,
) -> Element<'a, Message> {
    let message = &record.message;
    let line = view_message_line();
    let gutter = DARK.layout.message_avatar;
    let padding = ROW_PADDING;
    if model.grouped {
        let base = row![iced::widget::space().width(gutter), body]
            .spacing(DARK.layout.message_gutter)
            .padding(padding)
            .width(Fill);
        // `.messageTimestampHover`: the time, right-aligned in the avatar's column.
        let time = container(
            text(model.time.clone())
                .size(GUTTER_TIME_SIZE)
                .line_height(LineHeight::Absolute(Pixels(line)))
                .font(FONT_SANS_MEDIUM)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
        )
        .width(gutter)
        .align_x(Right);
        // The pointer over a grouped row counts too: its hover bar shows, its GIFs play.
        return iced::widget::mouse_area(hover(base, container(time).padding(padding)))
            .on_enter(Message::Hovered(true))
            .on_exit(Message::Hovered(false))
            .into();
    }
    let picture = author_picture(record, model, ctx, gutter);
    let first = row![
        // `--message-avatar-align-offset`: `(2 * line height - avatar) / 2`.
        container(picture).padding(Padding::ZERO.top((line - gutter / 2.0).max(0.0))),
        body
    ]
    .spacing(DARK.layout.message_gutter)
    .width(Fill);
    with_reply_line(message, model, ctx, first.into(), padding)
}

/// The most of a compact row's first line a name with a community tag and its chip take
/// (#1530): the message text keeps the rest. **[our call]**: the original has no chip; a name
/// without one is drawn whole, as before.
const DENSE_TAGGED_SHARE: f32 = 0.5;

/// The Dense row (`.messageCompact`, `CompactMessageLayout.tsx`): the time, then the
/// author (their 16 px avatar unless "Hide user avatars", their name) and the text on the
/// first line; what comes under the text (attachments, embeds, reactions, …) starts
/// [`DENSE_INDENT`] after the time. Every row has its name; a grouped row shows its time
/// only while the pointer is over it, and only a group's first row has the group spacing.
///
/// Divergence: a text that wraps continues under the text's own start, not 2rem after the
/// time as the original's hanging indent does (iced lays a paragraph out in one box).
fn dense_row<'a>(
    record: &MessageRecord,
    model: &RowModel,
    ctx: &RowCtx<'_>,
    display: &MessageDisplay,
    (text_part, rest): (Option<Element<'a, Message>>, Vec<Element<'a, Message>>),
) -> Element<'a, Message> {
    let line = view_message_line() * display.font_size / DEFAULT_FONT_SIZE;
    let padding = Padding {
        left: DENSE_PADDING_X,
        right: DENSE_PADDING_X + ACTION_BAR_OFFSET,
        ..ROW_PADDING
    };
    let time = |shown: bool| {
        text(model.time.clone())
            .size(DENSE_TIME_SIZE)
            .line_height(LineHeight::Absolute(Pixels(line)))
            .font(FONT_SANS_MEDIUM)
            .wrapping(text::Wrapping::None)
            .style(move |theme: &Theme| text::Style {
                color: Some(if shown {
                    theme.colors().text_primary_muted
                } else {
                    Color::TRANSPARENT
                }),
            })
    };
    // `.compactAuthorPrefix`: the avatar, the name.
    let mut prefix = row![].align_y(iced::Center).height(line);
    if display.show_avatars {
        prefix = prefix.push(
            container(author_picture(record, model, ctx, DENSE_AVATAR)).padding(Padding {
                right: DENSE_GAP,
                ..Padding::ZERO
            }),
        );
    }
    // The author's community tag (#1530), after the name; the text follows it. The name and
    // the chip take at most [`DENSE_TAGGED_SHARE`] of the line: the name is cut first, then
    // the chip dropped ([`tag_chip::fit`]).
    prefix = match &model.guild_tag {
        Some(chip) => {
            let art = tag_chip::art(chip, ChipSize::Dense, emoji_images(ctx).as_ref());
            let color = model.author_color;
            let click = click_target(&record.message);
            let size = display.font_size;
            prefix.push(tag_chip::name_line_within(
                |room| room * DENSE_TAGGED_SHARE,
                model.author.clone(),
                FONT_SANS_MEDIUM,
                size,
                line,
                Some(art),
                ChipSize::Dense,
                |theme: &Theme| theme.colors().background_secondary_lighter,
                |guild_id, bounds| Message::OpenTagCard { guild_id, bounds },
                move |shown, _| name_text(shown, color, click, size, line),
            ))
        }
        None => prefix.push(name_part(model, record, display.font_size, line)),
    };
    if let Some(art) = row_role_icon(model, ctx) {
        prefix = prefix.push(role_icon_after(&art, ROLE_ICON_GAP));
    }
    if let Some(tag) = model.tag {
        prefix = prefix.push(tag_after(tag, line));
    }
    let first_line = row![container(prefix).padding(Padding {
        right: DENSE_NAME_GAP,
        ..Padding::ZERO
    })]
    .extend(text_part)
    .width(Fill);
    let body = Column::new()
        .push(first_line)
        .push(Column::with_children(rest).width(Fill).padding(Padding {
            left: DENSE_INDENT,
            ..Padding::ZERO
        }))
        .width(Fill);
    let content = row![time(!model.grouped), body]
        .spacing(DENSE_GAP)
        .width(Fill);
    if model.grouped {
        // `.messageTimestampCompactHover`: the time shows while the pointer is over the row.
        let base = container(content).padding(padding).width(Fill);
        let shown = container(time(true)).padding(padding);
        return iced::widget::mouse_area(hover(base, shown))
            .on_enter(Message::Hovered(true))
            .on_exit(Message::Hovered(false))
            .into();
    }
    with_reply_line(&record.message, model, ctx, content.into(), padding)
}

/// The author's avatar at `size`: it opens their profile, a right press their menu.
fn author_picture<'a>(
    record: &MessageRecord,
    model: &RowModel,
    ctx: &RowCtx<'_>,
    size: f32,
) -> Element<'a, Message> {
    let author = record.message.author.id;
    let click = click_target(&record.message);
    author_input(
        popout::profile_trigger(
            (!click.2).then_some(click.1),
            avatar::view_on(
                avatar_source(model, author, ctx),
                size,
                None,
                crate::theme::view_color(|colors| colors.background_secondary_lighter),
            ),
            move |bounds| click_of(click, bounds),
        ),
        click,
    )
}

/// `first` (a row's avatar or time and its content) under the reply's line when the
/// message is a reply (`grid-area: reply`), with the row's `padding`.
fn with_reply_line<'a>(
    message: &ProtoMessage,
    model: &RowModel,
    ctx: &RowCtx<'_>,
    first: Element<'a, Message>,
    padding: Padding,
) -> Element<'a, Message> {
    let reply = reply_preview::model(ctx.app, message, ctx.guild).filter(|_| model.reply_line);
    let first: Element<'a, Message> = match reply {
        Some(reply) => Column::new()
            .push(reply_preview::view(&reply, ctx).map(Message::Reply))
            .push(first)
            .padding(Padding {
                top: padding.top + REPLY_TOP_PAD,
                bottom: padding.bottom + REPLY_BOTTOM_PAD,
                ..padding
            })
            .width(Fill)
            .into(),
        None => container(first).padding(padding).width(Fill).into(),
    };
    iced::widget::mouse_area(first)
        .on_enter(Message::Hovered(true))
        .on_exit(Message::Hovered(false))
        .into()
}

/// The displayed text of the blocks of `record`'s text, as [`view`] draws them with the
/// selection on: what selection positions count in and copying copies from. Empty for a
/// system message, a placeholder, or text hidden behind its embed.
#[must_use]
pub fn selectable_blocks(record: &MessageRecord, ctx: &RowCtx<'_>) -> Vec<BlockText> {
    let message = &record.message;
    if system::model(ctx.app, message, ctx.guild).is_some() || placeholder(message).is_some() {
        return Vec::new();
    }
    let content = displayed_content(message);
    if content.is_empty() {
        return Vec::new();
    }
    let parsed;
    let nodes = match ctx
        .nodes
        .filter(|_| !crosspost_card::source_deleted(message))
    {
        Some(nodes) => nodes,
        None => {
            parsed = parse_message(content);
            &parsed
        }
    };
    let masked = rich_text::mask_invite_links(ctx.app, nodes);
    let nodes = masked.as_deref().unwrap_or(nodes);
    let display = embed::display(ctx.app, message, ctx.now_unix, ctx.utc_offset);
    if embed::hides_content(nodes, &message.embeds, &display) {
        return Vec::new();
    }
    with_render_ctx(ctx, |render| rich_text::selectable_blocks(nodes, render))
}

/// `row` on the mention background with its bar (`.messageMentioned`), or on the jump's
/// (`.messageHighlight`); as it is otherwise.
fn highlighted<'a>(
    row: Element<'a, Message>,
    model: &RowModel,
    ctx: &RowCtx<'_>,
) -> Element<'a, Message> {
    let hovered = model.mentioned && row_hovered(ctx, model.id) && !media::reduced_motion(ctx.app);
    let (background, bar): (Color, fn(&Theme) -> Color) = if model.mentioned {
        (
            if hovered {
                Color {
                    a: 0.14,
                    ..MENTION_BACKGROUND
                }
            } else {
                MENTION_BACKGROUND
            },
            |_| MENTION_BAR,
        )
    } else if model.highlighted {
        (HIGHLIGHT_BACKGROUND, |theme| {
            theme.colors().brand_primary_light
        })
    } else {
        return row;
    };
    let bar = container(iced::widget::space())
        .width(HIGHLIGHT_BAR)
        .height(Fill)
        .style(move |theme: &Theme| container::Style {
            background: Some(bar(theme).into()),
            ..container::Style::default()
        });
    let mentioned = model.mentioned;
    stack![
        container(row).width(Fill).style(move |theme: &Theme| {
            let native = container::Style {
                background: Some(background.into()),
                ..container::Style::default()
            };
            if mentioned {
                let states = if hovered { States::HOVER } else { States::NONE };
                let mut dressed = skin::dressed(theme, Part::MentionedMessage, states, native);
                // A transparent glass reset must not erase the semantic tint.
                match dressed.background {
                    None => dressed.background = Some(background.into()),
                    Some(iced::Background::Color(color)) if color.a < background.a => {
                        dressed.background = Some(skin::over(background, color).into());
                    }
                    _ => {}
                }
                dressed
            } else {
                native
            }
        }),
        bar
    ]
    .width(Fill)
    .into()
}

/// A system message: its icon in the avatar column, the sentence and the time, the
/// reactions under them (`SystemMessage.tsx`, cozy layout).
fn system_row<'a>(
    system: &system::SystemModel,
    model: &RowModel,
    message: &ProtoMessage,
    ctx: &RowCtx<'_>,
) -> Element<'a, Message> {
    let mut body = Column::new()
        .width(Fill)
        .push(system::content(system, &model.time, &model.full_date).map(Message::System))
        .push(poll::result_view(message, ctx).map(|card| card.map(Message::Poll)));
    if let Some(reactions) = reactions_row(message, ctx) {
        body = body.push(reactions);
    }
    let row = row![system::icon(system).map(Message::System), body]
        .spacing(DARK.layout.message_gutter)
        .padding(ROW_PADDING)
        .width(Fill);
    iced::widget::mouse_area(row)
        .on_enter(Message::Hovered(true))
        .on_exit(Message::Hovered(false))
        .into()
}

/// The author's name in the colour of their highest coloured role, at `size` on a `line`
/// high line: it opens their profile, a right press their menu.
fn name_part<'a>(
    model: &RowModel,
    record: &MessageRecord,
    size: f32,
    line: f32,
) -> Element<'a, Message> {
    name_text(
        model.author.clone(),
        model.author_color,
        click_target(&record.message),
        size,
        line,
    )
}

/// [`name_part`] showing `shown` (the name, or the name cut to make room for its chip).
fn name_text<'a>(
    shown: String,
    color: Option<Color>,
    click: (Snowflake, Snowflake, bool),
    size: f32,
    line: f32,
) -> Element<'a, Message> {
    let name = text(shown)
        .size(size)
        .line_height(LineHeight::Absolute(Pixels(line)))
        .font(FONT_SANS_MEDIUM)
        .wrapping(text::Wrapping::None)
        .style(move |theme: &Theme| text::Style {
            color: Some(color.unwrap_or(theme.colors().text_primary)),
        });
    author_input(
        popout::profile_trigger((!click.2).then_some(click.1), name, move |bounds| {
            click_of(click, bounds)
        }),
        click,
    )
}

/// `.messageAuthorInfo` with the author's community tag (#1530): the name, the chip, the
/// "Community" badge of a copy and the time, sharing the line's width; the name is cut first,
/// then the chip dropped ([`tag_chip::fit`]).
fn author_line_with_chip<'a>(
    model: &RowModel,
    record: &MessageRecord,
    chip: tag_chip::ChipArt,
    role_icon: Option<RoleIconArt>,
    time_text: String,
) -> Element<'a, Message> {
    let line = view_message_line();
    let author = crate::widgets::emoji_text::one_line(&model.author).into_owned();
    let color = model.author_color;
    let click = click_target(&record.message);
    let full_date = model.full_date.clone();
    let tag = model.tag;
    let short_time = model.time.clone();
    let line_row = iced::widget::responsive(move |bounds| {
        let timestamp_font = sans_explicit_regular();
        let measure_time = |time: &str| measure_text(time, timestamp_font, TIME_SIZE).ceil();
        let tag_width = tag.map_or(0.0, |tag| user_tag::GAP + user_tag::width(tag));
        let icon_width = role_icon
            .as_ref()
            .map_or(0.0, |_| ROLE_ICON_GAP + ROLE_ICON_SIZE);
        let available = bounds.width - NAME_GAP - tag_width - icon_width;
        let time_width = measure_time(&time_text);
        // Preserve space for the author on narrow tagged headers.
        let (time_text, room) = if available - time_width < tag_chip::MIN_NAME_ROOM {
            (&short_time, available - measure_time(&short_time))
        } else {
            (&time_text, available - time_width)
        };
        let name_width = measure_text(&author, FONT_SANS_MEDIUM, NAME_SIZE).ceil();
        let fit = tag_chip::fit(name_width, tag_chip::width(&chip, ChipSize::Cozy), room);
        let shown = if fit.name_room + 0.5 >= name_width {
            author.clone()
        } else {
            crate::screens::main::status_popout::ellipsize_in(
                &author,
                fit.name_room,
                NAME_SIZE,
                FONT_SANS_MEDIUM,
            )
        };
        let mut line_row = row![
            container(name_text(shown, color, click, NAME_SIZE, line))
                .width(fit.name_room.max(0.0))
                .height(line)
                .clip(true)
        ]
        .align_y(iced::Center);
        if let Some(art) = &role_icon {
            line_row = line_row.push(role_icon_after(art, ROLE_ICON_GAP));
        }
        if fit.chip {
            line_row = line_row.push(
                container(tag_chip::view(
                    &chip,
                    ChipSize::Cozy,
                    |theme: &Theme| theme.colors().background_secondary_lighter,
                    Some(|guild_id, bounds| Message::OpenTagCard { guild_id, bounds }),
                ))
                .padding(Padding {
                    left: tag_chip::NAME_GAP,
                    ..Padding::ZERO
                }),
            );
        }
        if let Some(tag) = tag {
            line_row = line_row.push(tag_after(tag, line));
        }
        let time = text(time_text.clone())
            .font(timestamp_font)
            .size(TIME_SIZE)
            .line_height(LineHeight::Absolute(Pixels(line)))
            .wrapping(text::Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted.scale_alpha(TIME_OPACITY)),
            });
        line_row
            .push(
                container(tooltip_for(time, &full_date, Position::Top)).padding(Padding {
                    left: NAME_GAP,
                    ..Padding::ZERO
                }),
            )
            .height(line)
            .into()
    });
    container(line_row).width(Fill).height(line).into()
}

/// The badge `tag` ([`RowModel::tag`]) after the author's name, on a line `line` high.
fn tag_after<'a>(tag: &str, line: f32) -> Element<'a, Message> {
    container(user_tag::view(tag, line, 1.0))
        .padding(Padding::ZERO.left(user_tag::GAP))
        .into()
}

/// `.messageAuthorInfo`: the name, then the time.
fn author_line<'a>(
    model: &RowModel,
    record: &MessageRecord,
    ctx: &RowCtx<'_>,
) -> Element<'a, Message> {
    // Only the cozy header has room for a day. Gutter times stay compact.
    let time_text = match time::OffsetDateTime::from_unix_timestamp(ctx.now_unix) {
        Ok(now) if ctx.now_unix != 0 => format::relative_date(
            record.message.timestamp.as_offset_date_time(),
            now,
            ctx.utc_offset,
            chat_time_settings(ctx.app),
        ),
        _ => model.time.clone(),
    };
    if let Some(chip) = &model.guild_tag {
        let art = tag_chip::art(chip, ChipSize::Cozy, emoji_images(ctx).as_ref());
        return author_line_with_chip(model, record, art, row_role_icon(model, ctx), time_text);
    }
    let line = view_message_line();
    let time = text(time_text)
        .font(sans_explicit_regular())
        .wrapping(text::Wrapping::None)
        .size(TIME_SIZE)
        .line_height(LineHeight::Absolute(Pixels(line)))
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary_muted.scale_alpha(TIME_OPACITY)),
        });
    let mut line_row = row![name_part(model, record, NAME_SIZE, line)].align_y(iced::Center);
    // In the row's spacing (`NAME_GAP`, the icon's 0.25 rem).
    if let Some(art) = row_role_icon(model, ctx) {
        line_row = line_row.push(role_icon_after(&art, 0.0));
    }
    if let Some(tag) = model.tag {
        line_row = line_row.push(user_tag::view(tag, line, 1.0));
    }
    line_row
        .push(tooltip_for(time, &model.full_date, Position::Top))
        .spacing(NAME_GAP)
        .height(line)
        .into()
}

/// What a row's height depends on besides its message and the width: the display settings,
/// the time formats (Settings spec §7.1), the fonts and the theme's line height. The message
/// list measures its rows again when it changes
/// ([`crate::widgets::message_list::MessageList::metrics`]).
#[must_use]
pub fn layout_metrics(app: &App) -> u64 {
    use std::hash::{Hash, Hasher};
    let display = settings_pages::message_display(app);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (
        display.compact,
        display.group_spacing.to_bits(),
        display.font_size.to_bits(),
        display.show_avatars,
        chat_time_settings(app),
        user_fonts::generation(),
        view_message_line().to_bits(),
    )
        .hash(&mut hasher);
    hasher.finish()
}

/// Runs `f` with the rendering context of the row: names of users, channels and roles, the
/// user's revealed spoilers, the clock and the emoji images.
pub(crate) fn with_render_ctx<R>(ctx: &RowCtx<'_>, f: impl FnOnce(&RenderCtx<'_>) -> R) -> R {
    let app = ctx.app;
    let guild = ctx.guild;
    let roles = guild
        .and_then(|guild| app.guilds.by_id.get(&guild))
        .map(|record| &record.roles);
    let resolve_user = |id: Snowflake| display_name(app, id, guild);
    let resolve_channel = |id: Snowflake| {
        app.channels.by_id.get(&id).map_or_else(
            || "unknown-channel".to_owned(),
            flaxative_core::channels::name_or_type_label,
        )
    };
    let resolve_role = |id: Snowflake| {
        roles
            .and_then(|roles| roles.get(&id))
            .map_or_else(|| "unknown-role".to_owned(), |role| role.name.clone())
    };
    let resolve_role_color = |id: Snowflake| {
        roles
            .and_then(|roles| roles.get(&id))
            .filter(|role| role.color != 0)
            .map(|role| rgb(role.color))
    };
    let render = RenderCtx {
        resolve_user: &resolve_user,
        resolve_channel: &resolve_channel,
        resolve_role: &resolve_role,
        resolve_role_color: &resolve_role_color,
        revealed_spoilers: ctx.revealed_spoilers,
        utc_offset: ctx.utc_offset,
        now_unix: ctx.now_unix,
        emoji: emoji_images(ctx),
        animate_emoji: media::animate_emoji(app),
        display: TextDisplay::of(app),
    };
    f(&render)
}

/// The video players of message `id`, when the row has the media state (Text chat 67).
fn videos<'c>(ctx: &RowCtx<'c>, id: Snowflake) -> Option<crate::widgets::video_player::Videos<'c>> {
    let media = ctx.media?;
    Some(crate::widgets::video_player::Videos {
        app: ctx.app,
        frames: &media.frames,
        players: &media.videos,
        message_id: id,
    })
}

/// Whether the pointer is over the row of message `id`: GIFs and stickers play meanwhile.
fn row_hovered(ctx: &RowCtx<'_>, id: Snowflake) -> bool {
    ctx.media
        .is_some_and(|media| media.is_hovered(media::Hovered::Message(id)))
}

/// The attachments of `message`, under its text and above its embeds; `None` without any.
fn attachments_part<'a>(
    message: &ProtoMessage,
    ctx: &RowCtx<'_>,
    id: Snowflake,
) -> Option<Element<'a, Message>> {
    let model = attachments::model(
        ctx.app,
        message,
        &attachments::Ctx {
            revealed: ctx.revealed_attachments,
            now_unix: ctx.now_unix,
            policy: MediaPolicy::default(),
        },
    );
    if model.is_empty() {
        return None;
    }
    let view_ctx = attachments::ViewCtx {
        images: ctx.media.map(|media| &media.images),
        elapsed: ctx.media.map(|media| media.elapsed).unwrap_or_default(),
        play: attachments::gifs_play(ctx.app, row_hovered(ctx, id)),
        videos: videos(ctx, id),
        audio: ctx.media.map(|media| &media.audio),
    };
    let view = attachments::view(&model, &view_ctx).map(Message::Attachment);
    Some(
        Column::new()
            .push(view)
            .padding(Padding {
                top: ATTACHMENTS_TOP,
                ..Padding::ZERO
            })
            .into(),
    )
}

/// The stickers of `message`, under its embeds; `None` without any.
fn stickers_part<'a>(
    message: &ProtoMessage,
    ctx: &RowCtx<'_>,
    id: Snowflake,
) -> Option<Element<'a, Message>> {
    let stickers = sticker::models(ctx.app, message);
    if stickers.is_empty() {
        return None;
    }
    let view = sticker::view(
        &stickers,
        ctx.media.map(|media| &media.images),
        ctx.media.map(|media| media.elapsed).unwrap_or_default(),
        sticker::animates(ctx.app, row_hovered(ctx, id)),
    );
    Some(
        Column::new()
            .push(view)
            .padding(Padding {
                top: ATTACHMENTS_TOP,
                ..Padding::ZERO
            })
            .into(),
    )
}

/// The loaded emoji images, when the row has the media state and the user is logged in.
pub(crate) fn emoji_images<'c>(ctx: &RowCtx<'c>) -> Option<EmojiImages<'c>> {
    let media = ctx.media?;
    let Auth::LoggedIn { endpoints, .. } = &ctx.app.session.auth else {
        return None;
    };
    Some(EmojiImages {
        images: &media.images,
        endpoints,
        elapsed: media.elapsed,
    })
}
/// `.failedFooter`: "Failed to send — Retry", in `--status-danger`.
fn failed_footer<'a>(model: &RowModel) -> Element<'a, Message> {
    let label = |content: &'static str| {
        text(content)
            .size(FAILED_SIZE)
            .line_height(LineHeight::Absolute(Pixels(FAILED_LINE)))
            .font(FONT_SANS_MEDIUM)
            .style(palette::text::danger)
    };
    let retry = button(
        text(RETRY_TEXT)
            .size(FAILED_SIZE)
            .line_height(LineHeight::Absolute(Pixels(FAILED_LINE)))
            .font(FONT_SANS_MEDIUM),
    )
    .padding(0)
    .style(|theme: &Theme, status| button::Style {
        background: None,
        text_color: match status {
            button::Status::Hovered | button::Status::Pressed => theme.colors().text_primary,
            button::Status::Active | button::Status::Disabled => theme.colors().text_link,
        },
        ..button::Style::default()
    })
    .on_press(Message::Retry {
        nonce: model.nonce.clone(),
    });
    row![label(FAILED_TEXT), label("—"), retry]
        .spacing(FAILED_GAP)
        .height(FAILED_LINE)
        .into()
}

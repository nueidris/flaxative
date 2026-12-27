//! Embeds under a message (Text chat spec §3.5, §9.3): link previews, bots' rich embeds,
//! images, GIFs, videos, audio, YouTube and Bluesky posts.
//!
//! Cloned from `fork:fluxer_app/src/features/channel/components/embeds/`: `ChannelEmbed.tsx`
//! (which embeds show, media-only vs card, the suppress X), `channel_embed/RichEmbed.tsx`,
//! `BlueskyEmbed.tsx`, `EmbedParts.tsx` (provider, author, title, description, fields,
//! footer), `ChannelEmbedShared.ts` and `EmbedRenderUtils.ts` (deduplication, galleries,
//! widths); dimensions from `ChannelEmbed.module.css`.
//!
//! [`models`] is the testable half: a pure function of the embeds and the [`Display`]
//! settings. [`view`] draws a model; it emits [`Message`]s and does no I/O (links go out as
//! [`Message::OpenUrl`], which the screen turns into `UserAction::OpenExternal`: the store
//! opens a trusted host and shows the external-link warning for the others, Text chat 43;
//! opening them is the store's and the shell's). [`wanted`] lists the images a message's embeds draw.

use flaxative_core::App;
use flaxative_core::theme_css::{Part, States};
use flaxative_core::time::TimeSettings;
use flaxative_core::time::format;
use fluxer_markdown_parser::{MarkdownParser, Node, ParserFlags};
use fluxer_proto::models::{Embed, EmbedField, EmbedMedia};
use fluxer_proto::{EmbedType, Message as ProtoMessage, MessageFlags, Permissions, Timestamp};
use iced::widget::text::LineHeight;
use iced::widget::{Column, Row, button, column, container, image, mouse_area, row, svg, text};
use iced::{Background, Border, Color, Fill, Length, Padding, Pixels, Shrink, border};
use time::UtcOffset;
use url::Url;

use super::embed_media::{self, MediaKind, MediaModel, Pictures};
use super::mosaic::{self, Placement};
use crate::Element;
use crate::images::Images;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{TEXT_WRAPPING, Theme};
use crate::theme::{palette, skin};
use crate::widgets::rich_text::{self, RenderCtx};
use crate::widgets::{emoji, emoji_text};

/// `EMBED_MEDIA_MAX_WIDTH`: a card with large media.
pub const EMBED_MEDIA_MAX_WIDTH: f32 = 432.0;
/// `EMBED_TEXT_OUTER_WIDTH`: a card of text (and at most an 80 px thumbnail).
pub const EMBED_TEXT_OUTER_WIDTH: f32 = 516.0;
/// `THUMBNAIL_SIZE`: the thumbnail beside a card's text.
pub const THUMBNAIL_SIZE: f32 = 80.0;
/// `MAX_INLINE_PER_ROW`.
pub const MAX_INLINE_PER_ROW: usize = 3;
/// `MAX_GALLERY_MEDIA`.
pub const MAX_GALLERY_MEDIA: usize = flaxative_core::chat::media::MAX_GALLERY_MEDIA;
/// The field grid's columns (`grid-template-columns: repeat(12, …)`).
pub const GRID_COLUMNS: usize = 12;
/// `EMBED_MEDIA_CHROME_WIDTH`: padding 2 × 12, left border 4, right border 1.
const CHROME_WIDTH: f32 = 29.0;
/// `BLUESKY_EMBED_MIN_CONTENT_WIDTH`.
const BLUESKY_MIN_CONTENT_WIDTH: f32 = 320.0;
/// "Suppress embeds" (`SUPPRESS_EMBEDS_DESCRIPTOR`).
pub const SUPPRESS_EMBEDS: &str = "Suppress embeds";

/// `.embed`: radius 0.5 rem; the bar is the 4 px left border.
const RADIUS: f32 = 8.0;
const BAR: f32 = 4.0;
/// `.grid`: padding 0.75 0.75 0.875 0.75 rem.
const PADDING: Padding = Padding {
    top: 12.0,
    right: 12.0,
    bottom: 14.0,
    left: 12.0,
};
/// `.embedContent`: gap 0.5 rem; the first child 0.25 rem lower.
const GAP: f32 = 8.0;
const FIRST_OFFSET: f32 = 4.0;
/// `.embedThumbnail`: margin-inline-start 1 rem, margin-top 0.5 rem.
const THUMBNAIL_GAP: f32 = 16.0;
const THUMBNAIL_TOP: f32 = 8.0;
/// `.embedAuthorIcon`: 1.5 rem; `.embedFooterIcon`: 1.25 rem; both 0.5 rem from the text.
const AUTHOR_ICON: f32 = 24.0;
const FOOTER_ICON: f32 = 20.0;
const ICON_GAP: f32 = 8.0;
/// The gallery's width: the card's media width (`AttachmentMosaic` in `.embedMedia`, #319).
const GALLERY_WIDTH: f32 = EMBED_MEDIA_MAX_WIDTH;
/// The most a gallery of one picture is high (the mosaic's single picture, 550 × 350).
const GALLERY_SINGLE_HEIGHT: u32 = 350;
/// `.suppressButton`: 1.5 rem, 0.375 rem from the embed, 0.25 rem down.
const SUPPRESS_SIZE: f32 = 24.0;
const SUPPRESS_GAP: f32 = 6.0;
/// The message text size the embed's `em`s are relative to.
const EM: f32 = 16.0;

/// The parser flags of `RESTRICTED_EMBED_DESCRIPTION` (`MarkdownParserFlags.ts:47`, everything
/// but tables), less what this client's renderer has no layout for yet (headings, lists,
/// alerts), which stay literal text as in a message.
const DESCRIPTION_FLAGS: u32 = ParserFlags::ALL
    & !(ParserFlags::ALLOW_TABLES
        | ParserFlags::ALLOW_HEADINGS
        | ParserFlags::ALLOW_LISTS
        | ParserFlags::ALLOW_ALERTS);

/// The parser flags of `RESTRICTED_INLINE_REPLY` (`MarkdownParserFlags.ts:25-33`): those of
/// the description without block quotes, the flags of a rich embed's title and of every
/// field name.
const INLINE_FLAGS: u32 = DESCRIPTION_FLAGS
    & !(ParserFlags::ALLOW_BLOCKQUOTES | ParserFlags::ALLOW_MULTILINE_BLOCKQUOTES);

/// What the user did on an embed.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// A link, a title, a video or a YouTube button: open this URL (after the store's
    /// checks: only web links leave the client).
    OpenUrl(String),
    /// The suppress-embeds X: the store asks "Suppress embeds" first.
    Suppress,
    /// A spoiler of an embed was clicked: toggle this key ([`spoiler_key`]) in the message's
    /// revealed spoilers. Each piece of each embed's text has its own spoilers, apart from
    /// the message's text (#381), and the cover of a spoilered link's embed its own.
    Spoiler(usize),
    /// Something on a video embed's player or poster (Text chat 67).
    Video(crate::widgets::video_player::Message),
    /// A right press on the picture, GIF or video of the message's `index`th embed, at
    /// `position` in the window: the media menu (#1211).
    Menu { index: usize, position: iced::Point },
    /// A click on a picture, GIF or GIFV of the message's `embed`th embed: the lightbox on
    /// its `index`th item (`flaxative_core::chat::media::embed_items`: the gallery's, else the
    /// embed's own one; `EmbedImage.tsx`, `EmbedGifv.tsx`, #319, #475).
    OpenMedia { embed: usize, index: usize },
}

/// Where embeds keep their spoilers in the message's revealed set: past any index of the
/// message's own text.
const SPOILER_KEYS: usize = 1 << 40;
/// Room for each embed's pieces of text, and each piece's spoilers.
const SPOILER_PARTS: usize = 1 << 12;
const SPOILERS_PER_PART: usize = 1 << 12;
/// The pieces of a card's text with spoilers of their own: the cover of the whole embed (a
/// link spoilered in the message, `||https://…||`), the title, the description, then each
/// field's name and value; a quoted Bluesky post's start at [`NESTED_PART`].
pub const PART_COVER: usize = 0;
pub const PART_TITLE: usize = 1;
pub const PART_DESCRIPTION: usize = 2;
const NESTED_PART: usize = SPOILER_PARTS / 2;

/// The part of field `index`'s name ([`spoiler_key`]); its value is the next one.
#[must_use]
pub const fn field_part(index: usize) -> usize {
    3 + 2 * index
}

/// The key of spoiler `index` of piece `part` of the message's embed `embed` in the
/// message's revealed spoilers ([`Message::Spoiler`]).
#[must_use]
pub const fn spoiler_key(embed: usize, part: usize, index: usize) -> usize {
    SPOILER_KEYS
        + embed * SPOILER_PARTS * SPOILERS_PER_PART
        + (part % SPOILER_PARTS) * SPOILERS_PER_PART
        + index % SPOILERS_PER_PART
}

/// `canonicalizeMediaUrl` (`SpoilerUtils.ts`): a YouTube video as `youtube:<id>`, any other
/// URL as it parses, without its attachment signature (`ex`, `is`, `hm`, `uc`) and a trailing
/// slash; `None` for what does not parse.
#[must_use]
pub fn canonical_media_url(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    if let Some(id) = youtube_id(&parsed) {
        return Some(format!("youtube:{id}"));
    }
    let mut href = parsed.to_string();
    if let Some(query) = parsed.query() {
        let kept: Vec<&str> = query
            .split('&')
            .filter(|field| {
                let name = field.split('=').next().unwrap_or("");
                !field.is_empty() && *field != "=" && !matches!(name, "ex" | "is" | "hm" | "uc")
            })
            .collect();
        let start = href.find('?').unwrap_or(href.len());
        let fragment = parsed
            .fragment()
            .map(|f| format!("#{f}"))
            .unwrap_or_default();
        href = if kept.is_empty() {
            format!("{}{fragment}", &href[..start])
        } else {
            format!("{}?{}{fragment}", &href[..start], kept.join("&"))
        };
    }
    Some(
        href.strip_suffix('/')
            .map_or_else(|| href.clone(), str::to_owned),
    )
}

/// `extractYouTubeVideoId`.
fn youtube_id(url: &Url) -> Option<String> {
    let host = url.host_str()?;
    if !matches!(
        host,
        "www.youtube.com" | "youtube.com" | "m.youtube.com" | "music.youtube.com" | "youtu.be"
    ) {
        return None;
    }
    let path = url.path();
    let first = |rest: &str| {
        rest.split('/')
            .next()
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
    };
    if host == "youtu.be" {
        return first(&path[1..]);
    }
    for prefix in ["/shorts/", "/v/", "/embed/"] {
        if let Some(rest) = path.strip_prefix(prefix) {
            return first(rest);
        }
    }
    if path == "/watch" {
        return url
            .query_pairs()
            .find(|(key, _)| key == "v")
            .map(|(_, value)| value.into_owned());
    }
    None
}

/// `extractSpoileredUrls`: the canonical URLs of the links inside `||…||` of a message's
/// content.
#[must_use]
pub fn spoilered_urls(content: &str) -> Vec<String> {
    let mut urls = Vec::new();
    let mut rest = content;
    while let Some(start) = rest.find("||") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("||") else {
            break;
        };
        let body = &after[..end];
        rest = &after[end + 2..];
        let mut scan = body;
        while let Some(at) = ["https://", "http://"]
            .iter()
            .filter_map(|scheme| scan.find(scheme))
            .min()
        {
            let link = &scan[at..];
            let len = link
                .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''))
                .unwrap_or(link.len());
            if let Some(url) = canonical_media_url(&link[..len])
                && !urls.contains(&url)
            {
                urls.push(url);
            }
            scan = &link[len..];
        }
    }
    urls
}

/// `isSpoilerEmbed`: one of the embed's URLs (its own, its provider's, its media's) is
/// spoilered in the message ([`spoilered_urls`]).
#[must_use]
pub fn is_spoilered(embed: &Embed, spoilered: &[String]) -> bool {
    if spoilered.is_empty() {
        return false;
    }
    let media = [&embed.image, &embed.thumbnail, &embed.video, &embed.audio];
    [embed.url.as_deref()]
        .into_iter()
        .chain([embed.provider.as_ref().and_then(|p| p.url.as_deref())])
        .chain(media.iter().flat_map(|media| {
            media
                .as_ref()
                .map(|media| [Some(media.url.as_str()), media.proxy_url.as_deref()])
                .unwrap_or_default()
        }))
        .flatten()
        .filter_map(canonical_media_url)
        .any(|url| spoilered.contains(&url))
}

/// The indices of `embeds` that show a link spoilered in `content` ([`is_spoilered`]).
#[must_use]
pub fn spoilered(content: &str, embeds: &[Embed]) -> Vec<usize> {
    let urls = spoilered_urls(content);
    if urls.is_empty() {
        return Vec::new();
    }
    embeds
        .iter()
        .enumerate()
        .filter(|(_, embed)| is_spoilered(embed, &urls))
        .map(|(index, _)| index)
        .collect()
}

/// `content` (an embed's picture, GIF or video) that opens the media menu of the embed
/// `index` on a right press.
fn media_menu<'a>(content: Element<'a, Message>, index: usize) -> Element<'a, Message> {
    crate::screens::main::message_actions::row_input(
        content,
        move |position| Message::Menu { index, position },
        None,
    )
}

/// `content` (an embed's picture, GIF or GIFV) that opens the lightbox on a click.
fn opens<'a>(content: Element<'a, Message>, embed: usize, index: usize) -> Element<'a, Message> {
    iced::widget::button(content)
        .padding(0)
        .style(|_theme: &Theme, _| iced::widget::button::Style::default())
        .on_press(Message::OpenMedia { embed, index })
        .into()
}

/// The display settings embeds depend on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Display {
    /// `render_embeds` ("Show embeds and preview website links"), and the message does not
    /// have `SUPPRESS_EMBEDS`.
    pub render_embeds: bool,
    /// `inline_embed_media` ("When posted as links in chat"): media of link previews show.
    pub inline_media: bool,
    /// The suppress X shows ([`can_suppress`]).
    pub suppress: bool,
    /// Now, for the footer's "Today at …".
    pub now_unix: i64,
    pub utc_offset: UtcOffset,
    /// The account's time and date formats, for the footer's time.
    pub time: TimeSettings,
}

/// One field's place in the 12-column grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldCell {
    /// The field's index in the embed.
    pub index: usize,
    /// First column, from 0.
    pub column: usize,
    /// Columns spanned.
    pub span: usize,
}

/// What an embed shows.
#[derive(Clone, Debug, PartialEq)]
pub enum EmbedModel<'e> {
    /// An embed of only media: the media, without a card.
    Media { index: usize, media: MediaModel<'e> },
    /// The card: a rich embed, a link preview, an article, a Bluesky post.
    Card(CardModel<'e>),
    /// A media-only embed while inline media is off: its link.
    Link { index: usize, url: String },
}

/// A card (`RichEmbed`, `BlueskyEmbed`).
#[derive(Clone, Debug, PartialEq)]
pub struct CardModel<'e> {
    /// The embed's index in the message.
    pub index: usize,
    pub embed: &'e Embed,
    /// Drawn as a Bluesky post: the engagement row, no field grid.
    pub bluesky: bool,
    /// A quoted post inside a Bluesky card: no bar, no title, no footer.
    pub nested: bool,
    /// The bar's colour, `0xRRGGBB`; `None` is `--brand-primary-foreground`.
    pub bar: Option<u32>,
    /// The card's maximum outer width.
    pub max_width: f32,
    /// The title and description are Markdown (`embedAllowsMarkdown`); field names and
    /// values always are (`EmbedParts.tsx:171-183`).
    pub markdown: bool,
    /// The description shows (not on YouTube cards).
    pub description: bool,
    /// The field grid's rows.
    pub fields: Vec<Vec<FieldCell>>,
    /// The 80 px thumbnail beside the text.
    pub thumbnail: Option<&'e EmbedMedia>,
    /// The large media under the text.
    pub media: Option<MediaModel<'e>>,
    /// The images of the embeds that share this one's URL, when more than one.
    pub gallery: Vec<&'e EmbedMedia>,
    /// "Today at 09:30" of the embed's timestamp.
    pub footer_time: Option<String>,
    /// Bluesky's "Likes: 12" row.
    pub engagement: Vec<(&'static str, String)>,
    /// The quoted Bluesky post.
    pub child: Option<Box<CardModel<'e>>>,
}

/// `normalizeUrl`: the URL as `new URL(url).href` writes it, without a trailing slash; `None`
/// for anything that does not parse.
#[must_use]
pub fn normalize_url(url: &str) -> Option<String> {
    flaxative_core::chat::media::normalize_url(url)
}

/// `isDuplicateEmbedAtIndex`: an earlier embed has the same normalized URL.
#[must_use]
pub fn is_duplicate(index: usize, embeds: &[Embed]) -> bool {
    let Some(url) = embeds
        .get(index)
        .and_then(|embed| embed.url.as_deref())
        .and_then(normalize_url)
    else {
        return false;
    };
    embeds[..index]
        .iter()
        .filter_map(|embed| embed.url.as_deref().and_then(normalize_url))
        .any(|earlier| earlier == url)
}

/// `hasRichEmbedContent`: anything to draw besides media.
#[must_use]
pub fn has_rich_content(embed: &Embed) -> bool {
    embed.title.is_some()
        || embed.description.as_deref().is_some_and(|d| !d.is_empty())
        || embed.author.is_some()
        || embed.footer.is_some()
        || !embed.fields.is_empty()
        || (embed.provider.is_some() && embed.r#type != EmbedType::Gifv)
}

/// `embedAllowsMarkdown`: only rich (bot) embeds and Bluesky posts are Markdown.
#[must_use]
pub fn allows_markdown(embed: &Embed) -> bool {
    matches!(embed.r#type, EmbedType::Rich | EmbedType::Bluesky)
}

/// `isMediaOnlyEmbed`.
#[must_use]
pub fn is_media_only(embed: &Embed) -> bool {
    !has_rich_content(embed)
        && (embed.image.is_some()
            || embed.thumbnail.is_some()
            || embed.video.is_some()
            || embed.audio.is_some())
}

/// The message's text is hidden when it is only the link its media-only embeds show
/// (`ChannelMessage.tsx:609-615`, `shouldHideContent`).
#[must_use]
pub fn hides_content(nodes: &[Node], embeds: &[Embed], display: &Display) -> bool {
    display.render_embeds
        && display.inline_media
        && !embeds.is_empty()
        && embeds.iter().all(is_media_only)
        && matches!(nodes, [Node::Link { .. }])
}

/// `groupFields`: up to three inline fields share a row; a field that is not inline has
/// its own. Each field of a row of `n` spans `12 / n` columns.
#[must_use]
pub fn field_rows(fields: &[EmbedField]) -> Vec<Vec<FieldCell>> {
    let mut rows: Vec<Vec<usize>> = Vec::new();
    let mut current: Vec<usize> = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        if field.inline {
            current.push(index);
            if current.len() == MAX_INLINE_PER_ROW {
                rows.push(std::mem::take(&mut current));
            }
        } else {
            if !current.is_empty() {
                rows.push(std::mem::take(&mut current));
            }
            rows.push(vec![index]);
        }
    }
    if !current.is_empty() {
        rows.push(current);
    }
    rows.into_iter()
        .map(|group| {
            let span = GRID_COLUMNS / group.len();
            group
                .into_iter()
                .enumerate()
                .map(|(n, index)| FieldCell {
                    index,
                    column: n * span,
                    span,
                })
                .collect()
        })
        .collect()
}

/// Whether the suppress X shows: the author always, anybody with `MANAGE_MESSAGES` outside
/// DMs, and only while "Show suppress embeds button" is on (`ChannelEmbed.tsx:80-107`).
#[must_use]
pub fn may_suppress(
    is_author: bool,
    private: bool,
    permissions: Permissions,
    setting: bool,
) -> bool {
    setting && (is_author || (!private && permissions.contains(Permissions::MANAGE_MESSAGES)))
}

/// [`may_suppress`] for `message` and the logged-in user.
#[must_use]
pub fn can_suppress(app: &App, message: &ProtoMessage) -> bool {
    let Some(user) = app.session.user() else {
        return false;
    };
    let channel = app.channels.by_id.get(&message.channel_id);
    let private = channel.is_none_or(|channel| channel.guild_id.is_none());
    let permissions = channel.map_or(Permissions::empty(), |channel| {
        app.guilds.permissions_in(user.id, channel)
    });
    may_suppress(
        message.author.id == user.id,
        private,
        permissions,
        app.chat.settings.show_suppress_embeds_button,
    )
}

/// The display settings for `message`'s embeds.
#[must_use]
pub fn display(app: &App, message: &ProtoMessage, now_unix: i64, utc_offset: UtcOffset) -> Display {
    let settings = app.session.user_settings.as_ref();
    let suppressed =
        MessageFlags::from_bits_retain(message.flags).contains(MessageFlags::SUPPRESS_EMBEDS);
    Display {
        render_embeds: settings.is_none_or(fluxer_proto::models::UserSettings::render_embeds)
            && !suppressed,
        inline_media: settings.is_none_or(fluxer_proto::models::UserSettings::inline_embed_media),
        suppress: can_suppress(app, message),
        now_unix,
        utc_offset,
        time: flaxative_core::selectors::settings_pages::time_settings(app),
    }
}

/// The models of the embeds that show, in order.
#[must_use]
pub fn models<'e>(embeds: &'e [Embed], display: &Display) -> Vec<EmbedModel<'e>> {
    if !display.render_embeds {
        return Vec::new();
    }
    (0..embeds.len())
        .filter_map(|index| model(embeds, index, display))
        .collect()
}

/// The model of `embeds[index]`; `None` when it does not show (a duplicate, nothing to draw).
#[must_use]
pub fn model<'e>(embeds: &'e [Embed], index: usize, display: &Display) -> Option<EmbedModel<'e>> {
    let embed = embeds.get(index)?;
    if is_duplicate(index, embeds) {
        return None;
    }
    if !has_rich_content(embed) {
        let media = embed_media::media_only(embed)?;
        if !display.inline_media {
            let url = embed
                .url
                .clone()
                .or_else(|| media.picture.map(|picture| picture.url.clone()))
                .or_else(|| media.open.clone())?;
            return Some(EmbedModel::Link { index, url });
        }
        return Some(EmbedModel::Media { index, media });
    }
    Some(EmbedModel::Card(card(embeds, index, display, false)))
}

/// `collectGalleryImages`: the image (else thumbnail) of every embed with `embeds[index]`'s
/// normalized URL, without repeats, at most [`MAX_GALLERY_MEDIA`]
/// (`flaxative_core::chat::media::embed_gallery`, which the lightbox steps through).
fn gallery(embeds: &[Embed], index: usize) -> Vec<&EmbedMedia> {
    flaxative_core::chat::media::embed_gallery(embeds, index)
        .into_iter()
        .map(|(_, media)| media)
        .collect()
}

fn card<'e>(embeds: &'e [Embed], index: usize, display: &Display, nested: bool) -> CardModel<'e> {
    let embed = &embeds[index];
    let bluesky = embed.r#type == EmbedType::Bluesky;
    let has_video = embed_media::valid(embed.video.as_ref()).is_some();
    let has_image = embed_media::valid(embed.image.as_ref()).is_some();
    let thumbnail = embed_media::valid(embed.thumbnail.as_ref());
    let any_media = has_video || has_image || thumbnail.is_some();
    let images = gallery(embeds, index);
    let show_gallery = images.len() > 1 || (!any_media && !images.is_empty());
    let promotes = matches!(embed.r#type, EmbedType::Article | EmbedType::Image);
    let inline_thumbnail =
        !bluesky && !has_video && !has_image && !promotes && !show_gallery && thumbnail.is_some();

    let (media, gallery) = if !display.inline_media || inline_thumbnail {
        (None, Vec::new())
    } else if show_gallery {
        (None, images)
    } else {
        (embed_media::card_media(embed), Vec::new())
    };
    let large_media = media.is_some() || !gallery.is_empty();
    let max_width = if bluesky {
        let media_width = media
            .as_ref()
            .filter(|_| !nested)
            .map(|media| media.width as f32);
        match media_width {
            Some(width) => width.max(BLUESKY_MIN_CONTENT_WIDTH) + CHROME_WIDTH,
            None if large_media => EMBED_MEDIA_MAX_WIDTH,
            None => EMBED_TEXT_OUTER_WIDTH,
        }
    } else if large_media {
        EMBED_MEDIA_MAX_WIDTH
    } else {
        EMBED_TEXT_OUTER_WIDTH
    };
    let child = (bluesky && !nested)
        .then(|| embed.children.first())
        .flatten()
        .filter(|child| child.r#type == EmbedType::Bluesky)
        .map(|child| Box::new(card(std::slice::from_ref(child), 0, display, true)));

    CardModel {
        index,
        embed,
        bluesky,
        nested,
        bar: embed.color.filter(|color| *color != 0),
        max_width,
        markdown: allows_markdown(embed),
        description: bluesky || !crate::widgets::message_content::youtube::is_youtube(embed),
        fields: if bluesky {
            Vec::new()
        } else {
            field_rows(&embed.fields)
        },
        thumbnail: thumbnail.filter(|_| inline_thumbnail),
        media,
        gallery,
        footer_time: embed
            .timestamp
            .as_ref()
            .filter(|_| !nested)
            .map(|timestamp| {
                footer_time(
                    timestamp,
                    display.now_unix,
                    display.utc_offset,
                    display.time,
                )
            }),
        engagement: if bluesky && !nested {
            engagement(&embed.fields)
        } else {
            Vec::new()
        },
        child,
    }
}

/// `BlueskyEngagementRow`: the counts that are set and not zero.
fn engagement(fields: &[EmbedField]) -> Vec<(&'static str, String)> {
    let value = |name: &str| {
        fields
            .iter()
            .rev()
            .find(|field| field.name == name)
            .map(|field| field.value.trim().to_owned())
    };
    let shown = |count: &str| {
        !count.is_empty()
            && !(count.starts_with('0')
                && (count.len() == 1
                    || (count[1..].starts_with('.')
                        && count.len() > 2
                        && count[2..].bytes().all(|b| b == b'0'))))
    };
    [
        ("Reposts", value("repostCount")),
        ("Quotes", value("quoteCount")),
        ("Likes", value("likeCount")),
        (
            "Saves",
            value("bookmarkCount").or_else(|| value("saveCount")),
        ),
    ]
    .into_iter()
    .filter_map(|(label, count)| {
        count
            .filter(|count| shown(count))
            .map(|count| (label, count))
    })
    .collect()
}

/// `getRelativeDateString`: "Today at 9:30 AM", "Yesterday at 9:30 AM", else "11/3/2026,
/// 7:00 AM", in the user's time zone and the account's time and date formats
/// (`flaxative_core::time::format::relative_date`, Settings spec §7.4).
#[must_use]
pub fn footer_time(
    timestamp: &Timestamp,
    now_unix: i64,
    utc_offset: UtcOffset,
    settings: TimeSettings,
) -> String {
    let at = timestamp.as_offset_date_time();
    // A clock the system cannot read counts as the Unix epoch: never "Today".
    let now = time::OffsetDateTime::from_unix_timestamp(now_unix)
        .unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
    format::relative_date(at, now, utc_offset, settings)
}

/// The images `message`'s embeds draw now: still ones, and the animated variants of GIFs
/// when they play (`gif_auto_play`).
#[must_use]
pub fn wanted(app: &App, message: &ProtoMessage) -> (Vec<Url>, Vec<Url>) {
    let mut still = Vec::new();
    let mut animated = Vec::new();
    let display = display(app, message, 0, app.utc_offset());
    let autoplay = autoplay(app);
    let mut add_media = |media: &MediaModel<'_>, still: &mut Vec<Url>| {
        let (picture, moving) = embed_media::wanted(media);
        still.extend(picture);
        if autoplay {
            animated.extend(moving);
        }
    };
    for model in models(&message.embeds, &display) {
        match &model {
            EmbedModel::Media { media, .. } => add_media(media, &mut still),
            EmbedModel::Card(card) => {
                let mut next = Some(card);
                while let Some(card) = next {
                    if let Some(media) = &card.media {
                        add_media(media, &mut still);
                    }
                    for (media, (width, height)) in
                        card.gallery.iter().zip(gallery_sizes(&card.gallery))
                    {
                        still.extend(embed_media::picture_url(media, width, height, false));
                    }
                    if let Some(thumbnail) = card.thumbnail {
                        let (width, height) = thumbnail_size(thumbnail);
                        still.extend(embed_media::picture_url(thumbnail, width, height, false));
                    }
                    let embed = card.embed;
                    for icon in [
                        embed
                            .author
                            .as_ref()
                            .and_then(|a| a.proxy_icon_url.as_deref()),
                        embed
                            .footer
                            .as_ref()
                            .and_then(|f| f.proxy_icon_url.as_deref()),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        still.extend(embed_media::icon_url(icon, icon_size(embed, icon)));
                    }
                    next = card.child.as_deref();
                }
            }
            EmbedModel::Link { .. } => {}
        }
    }
    (still, animated)
}

/// The size an icon of `embed` is drawn at: the author's 24 px, the footer's 20 px.
fn icon_size(embed: &Embed, icon: &str) -> u32 {
    let is_author = embed
        .author
        .as_ref()
        .and_then(|author| author.proxy_icon_url.as_deref())
        == Some(icon);
    if is_author { 24 } else { 20 }
}

/// GIFs play: "Automatically play GIFs" under reduced motion while playback is allowed
/// (`screens::main::media::gif_auto_play`, the one source).
#[must_use]
pub fn autoplay(app: &App) -> bool {
    crate::screens::main::media::gif_auto_play(app)
}

/// The thumbnail's size: its picture contained in 80 × 80.
fn thumbnail_size(media: &EmbedMedia) -> (u32, u32) {
    embed_media::fit(
        media.width.unwrap_or(0),
        media.height.unwrap_or(0),
        THUMBNAIL_SIZE as u32,
        THUMBNAIL_SIZE as u32,
    )
}

/// Where a gallery's pictures go: the attachment mosaic's grid (`mosaic::layout`, as the
/// original's `AttachmentMosaic` lays out `buildGalleryAttachments`, #319) across
/// [`GALLERY_WIDTH`]; one picture at its own size fitted to the width and 350 px.
#[must_use]
pub fn gallery_placement(media: &[&EmbedMedia]) -> Placement {
    if let [single] = media {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "432"
        )]
        let (width, height) = embed_media::fit(
            single.width.unwrap_or(0),
            single.height.unwrap_or(0),
            GALLERY_WIDTH as u32,
            GALLERY_SINGLE_HEIGHT,
        );
        #[expect(clippy::cast_precision_loss, reason = "at most 432 × 350")]
        let rect = iced::Rectangle {
            x: 0.0,
            y: 0.0,
            width: width.max(1) as f32,
            height: height.max(1) as f32,
        };
        return Placement {
            height: rect.height,
            rects: vec![rect],
        };
    }
    mosaic::place(&mosaic::layout(media.len()), GALLERY_WIDTH)
}

/// The pixel size each gallery picture is asked for at: its tile's.
fn gallery_sizes(media: &[&EmbedMedia]) -> Vec<(u32, u32)> {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "small sizes"
    )]
    let size = |value: f32| (value.round().max(1.0)) as u32;
    gallery_placement(media)
        .rects
        .iter()
        .map(|rect| (size(rect.width), size(rect.height)))
        .collect()
}

/// What [`view`] needs besides the model.
#[derive(Clone, Copy)]
pub struct ViewCtx<'c> {
    /// Loaded images; without them media shows its placeholder.
    pub images: Option<&'c Images>,
    /// The animation clock.
    pub elapsed: std::time::Duration,
    /// GIFs play ([`autoplay`]).
    pub autoplay: bool,
    /// How Markdown is drawn (mentions, emoji, spoilers).
    pub render: RenderCtx<'c>,
    /// The suppress X shows (the row is hovered and [`Display::suppress`]).
    pub suppress: bool,
    /// Suppressing is permitted and enabled, even before hover. Raw URL fallbacks reserve
    /// their adjacent action slot only when this is true.
    pub suppress_available: bool,
    /// The video players: video and GIFV embeds play in the client; without them a video's
    /// poster opens the browser.
    pub videos: Option<crate::widgets::video_player::Videos<'c>>,
    /// The links the message spoilers, and whether their embeds start covered.
    pub spoilers: Spoilers<'c>,
}

/// The embeds of spoilered links (`||https://…||`, `ChannelEmbed.tsx:123-158`).
#[derive(Clone, Copy, Debug, Default)]
pub struct Spoilers<'c> {
    /// The message's embeds that show a spoilered link, by index ([`spoilered`]).
    pub embeds: &'c [usize],
    /// `render_spoilers`.
    pub setting: fluxer_proto::models::RenderSpoilers,
    /// The user may see spoilers as a moderator in the message's channel.
    pub moderator: bool,
}

impl ViewCtx<'_> {
    fn pictures(&self) -> Pictures<'_> {
        Pictures {
            images: self.images,
            elapsed: self.elapsed,
            autoplay: self.autoplay,
        }
    }
}

/// Draws an embed, with the suppress X beside it when [`ViewCtx::suppress`].
pub fn view<'a>(model: &EmbedModel<'_>, ctx: &ViewCtx<'_>) -> Element<'a, Message> {
    let body: Element<'a, Message> = match model {
        EmbedModel::Media { index, media } => match (media.kind, ctx.videos) {
            (MediaKind::Video | MediaKind::Gifv, Some(videos)) => {
                let target = flaxative_core::chat::video::VideoTarget::Embed {
                    message_id: videos.message_id,
                    embed_index: *index,
                };
                let inline = videos.inline(target, media.kind == MediaKind::Gifv);
                let player = embed_media::video_view(media, &ctx.pictures(), &inline);
                // A GIFV opens the lightbox on a click (`EmbedGifv.tsx`, #475).
                let player = if media.kind == MediaKind::Gifv {
                    opens(player, *index, 0)
                } else {
                    player
                };
                media_menu(player, *index)
            }
            // An audio card has the original's audio menu, which is not built; a YouTube
            // poster opens in the browser.
            (MediaKind::Audio | MediaKind::YouTube, _) => embed_media::view(media, &ctx.pictures()),
            // A video's poster plays it in the browser.
            (MediaKind::Video, None) => {
                media_menu(embed_media::view(media, &ctx.pictures()), *index)
            }
            _ => media_menu(
                opens(embed_media::view(media, &ctx.pictures()), *index, 0),
                *index,
            ),
        },
        EmbedModel::Card(card) => card_view(card, ctx, card.index),
        EmbedModel::Link { url, .. } => {
            let scale = ctx.render.display.scale();
            link(url.clone(), url.clone(), EM * scale, 22.0 * scale, false)
        }
    };
    // A spoilered link's embed: covered until revealed (`SpoilerOverlay`).
    let index = match model {
        EmbedModel::Media { index, .. } | EmbedModel::Link { index, .. } => *index,
        EmbedModel::Card(card) => card.index,
    };
    let key = spoiler_key(index, PART_COVER, 0);
    let body = if !matches!(model, EmbedModel::Link { .. })
        && ctx.spoilers.embeds.contains(&index)
        && super::spoiler::hidden(
            ctx.spoilers.setting,
            ctx.spoilers.moderator,
            true,
            ctx.render.revealed_spoilers.contains(&key),
        ) {
        iced::widget::stack![
            super::spoiler::invisible(body),
            super::spoiler::cover(Fill, Fill, Message::Spoiler(key))
        ]
        .into()
    } else {
        body
    };
    // The suppress control must never change the media's flex constraints.
    // Keep the body as the first stack child on both sides of a hover.
    if !matches!(model, EmbedModel::Link { .. }) {
        let base = iced::widget::stack![body];
        return if ctx.suppress {
            base.push(container(suppress_button()).align_right(Fill))
                .into()
        } else {
            base.into()
        };
    }
    if !ctx.suppress_available {
        return body;
    }
    let slot = if ctx.suppress {
        suppress_button()
    } else {
        suppress_slot(
            iced::widget::space()
                .width(SUPPRESS_SIZE)
                .height(SUPPRESS_SIZE)
                .into(),
        )
    };
    row![body, slot].spacing(SUPPRESS_GAP).into()
}

/// The X (`.suppressButton`): `--text-tertiary`, `--status-danger` when hovered.
fn suppress_button<'a>() -> Element<'a, Message> {
    let x =
        crate::widgets::tooltip::tooltip_for(
            button(svg(icons::svg(IconName::X)).width(16).height(16).style(
                |theme: &Theme, status| svg::Style {
                    color: Some(match status {
                        svg::Status::Hovered => theme.colors().status_danger,
                        svg::Status::Idle => theme.colors().text_tertiary,
                    }),
                },
            ))
            .padding(4)
            .width(SUPPRESS_SIZE)
            .height(SUPPRESS_SIZE)
            .style(|_: &Theme, _| button::Style::default())
            .on_press(Message::Suppress),
            SUPPRESS_EMBEDS,
            iced::widget::tooltip::Position::Top,
        );
    suppress_slot(x.into())
}

/// The same bounds for the visible X and its inert raw-link placeholder.
fn suppress_slot<'a>(content: Element<'a, Message>) -> Element<'a, Message> {
    container(content)
        .padding(Padding {
            top: FIRST_OFFSET,
            ..Padding::ZERO
        })
        .into()
}

/// Text that opens `url` when clicked, in `--text-link` (or `color` when `plain`).
fn link<'a>(label: String, url: String, size: f32, line: f32, plain: bool) -> Element<'a, Message> {
    let label = text(label)
        .size(size)
        .line_height(LineHeight::Absolute(Pixels(line)))
        .wrapping(TEXT_WRAPPING)
        .style(move |theme: &Theme| text::Style {
            color: Some(if plain {
                theme.colors().text_tertiary
            } else {
                theme.colors().text_link
            }),
        });
    mouse_area(label)
        .interaction(iced::mouse::Interaction::Pointer)
        .on_press(Message::OpenUrl(url))
        .into()
}

fn parse(content: &str, flags: u32) -> Vec<Node> {
    MarkdownParser::new(flags, emoji::parser_context(content))
        .parse(content)
        .unwrap_or_else(|_| {
            vec![Node::Text {
                content: content.to_owned(),
            }]
        })
}

/// How a piece of an embed's text is drawn.
#[derive(Clone, Copy)]
struct TextStyle {
    /// The parser flags when it is Markdown; `None` draws it as plain text.
    flags: Option<u32>,
    size: f32,
    line: f32,
    /// `font-weight: 600` (a title, a field name), else normal.
    semibold: bool,
    /// The key of the text's first spoiler ([`spoiler_key`]): its spoilers are its own.
    spoilers: usize,
}

/// An embed's text in `style`, in the enclosing container's text colour.
fn body_text<'a>(content: &str, style: TextStyle, ctx: &ViewCtx<'_>) -> Element<'a, Message> {
    let TextStyle {
        flags,
        size,
        line,
        semibold,
        spoilers,
    } = style;
    if let Some(flags) = flags {
        let nodes = parse(content, flags);
        // This text's revealed spoilers, from their keys in the message's set.
        let revealed: std::collections::BTreeSet<usize> = ctx
            .render
            .revealed_spoilers
            .range(spoilers..spoilers + SPOILERS_PER_PART)
            .map(|key| key - spoilers)
            .collect();
        let render = RenderCtx {
            revealed_spoilers: &revealed,
            ..ctx.render
        };
        let weight = if semibold {
            iced::font::Weight::Semibold
        } else {
            iced::font::Weight::Normal
        };
        let rich: iced::Element<'a, rich_text::Message, Theme> =
            rich_text::rich_text_weighted(&nodes, &render, size, line, weight);
        rich.map(move |event| match event {
            rich_text::Message::LinkClicked(url) => Message::OpenUrl(url),
            rich_text::Message::SpoilerToggled(index) => {
                Message::Spoiler(spoilers + index % SPOILERS_PER_PART)
            }
            // Not sent: an embed's text is drawn without mention menus (`rich_text_sized`).
            rich_text::Message::UserMenu { .. }
            | rich_text::Message::UserPopout { .. }
            | rich_text::Message::Select(_) => Message::Spoiler(usize::MAX),
        })
    } else {
        let label = text(content.to_owned())
            .size(size)
            .line_height(LineHeight::Absolute(Pixels(line)))
            .wrapping(TEXT_WRAPPING);
        if semibold {
            label.font(FONT_SANS_SEMIBOLD).into()
        } else {
            label.into()
        }
    }
}

/// A 0xRRGGBB colour (any higher bits ignored).
fn rgb(color: u32) -> Color {
    palette::server_color(color)
}

/// An icon image `size` square and round, when loaded.
fn round_icon<'a>(
    pictures: &Pictures<'_>,
    proxy_url: Option<&str>,
    size: f32,
) -> Option<Element<'a, Message>> {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "24 or 20"
    )]
    let handle = pictures.icon(proxy_url?, size as u32)?;
    Some(
        image(handle)
            .width(size)
            .height(size)
            .content_fit(iced::ContentFit::Cover)
            .border_radius(crate::theme::view_corner(size / 2.0))
            .into(),
    )
}

#[expect(
    clippy::too_many_lines,
    reason = "one card, top to bottom as the original"
)]
fn card_view<'a>(card: &CardModel<'_>, ctx: &ViewCtx<'_>, index: usize) -> Element<'a, Message> {
    let embed = card.embed;
    // The key of the first spoiler of the card's piece `part`.
    let nested = if card.nested { NESTED_PART } else { 0 };
    let spoilers = move |part: usize| spoiler_key(index, nested + part, 0);
    let pictures = ctx.pictures();
    let mut content = Column::new().spacing(GAP).width(Shrink);
    // The text sizes are `em`s of the chat font size (Settings spec §7.1).
    let em = EM * ctx.render.display.scale();
    let px = |size: f32| size * em / EM;

    // `.embedProvider`: 0.75 em, weight 500, `--text-tertiary`.
    if let Some(provider) = &embed.provider {
        let size = 0.75 * em;
        let line = size * 1.333_333;
        content = content.push(match &provider.url {
            Some(url) => link(provider.name.clone(), url.clone(), size, line, true),
            None => text(provider.name.clone())
                .size(size)
                .line_height(LineHeight::Absolute(Pixels(line)))
                .wrapping(TEXT_WRAPPING)
                .font(FONT_SANS_MEDIUM)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_tertiary),
                })
                .into(),
        });
    }
    // `.embedAuthor`: the 24 px round icon, the name at 0.875 em, weight 600, on one line
    // cut with an ellipsis (`white-space: nowrap; text-overflow: ellipsis`).
    if let Some(author) = &embed.author {
        let name = emoji_text::name(&author.name, ctx.render.emoji.as_ref())
            .size(0.875 * em)
            .line_height(px(18.0))
            .font(FONT_SANS_SEMIBOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            });
        let name: Element<'a, Message> = match &author.url {
            Some(url) => mouse_area(name)
                .interaction(iced::mouse::Interaction::Pointer)
                .on_press(Message::OpenUrl(url.clone()))
                .into(),
            None => name.into(),
        };
        let mut line = Row::new().spacing(ICON_GAP).align_y(iced::Center);
        if let Some(icon) = round_icon(&pictures, author.proxy_icon_url.as_deref(), AUTHOR_ICON) {
            line = line.push(icon);
        }
        content = content.push(line.push(name));
    }
    // `.embedTitle`: 1 em, weight 600; a link in `--text-link` when the embed has a URL.
    if !card.nested
        && let Some(title) = embed.title.as_deref().filter(|title| !title.is_empty())
    {
        // `RESTRICTED_INLINE_REPLY` Markdown in rich and Bluesky embeds (`EmbedTitle`).
        let label = body_text(
            title,
            TextStyle {
                flags: card.markdown.then_some(INLINE_FLAGS),
                size: em,
                line: px(22.0),
                semibold: true,
                spoilers: spoilers(PART_TITLE),
            },
            ctx,
        );
        let title: Element<'a, Message> = match &embed.url {
            Some(url) => mouse_area(container(label).style(|theme: &Theme| container::Style {
                text_color: Some(theme.colors().text_link),
                ..container::Style::default()
            }))
            .interaction(iced::mouse::Interaction::Pointer)
            .on_press(Message::OpenUrl(url.clone()))
            .into(),
            None => container(label)
                .style(|theme: &Theme| container::Style {
                    text_color: Some(theme.colors().text_primary),
                    ..container::Style::default()
                })
                .into(),
        };
        content = content.push(title);
    }
    // `.embedDescription`: 0.875 em, line height 1.285714.
    if card.description
        && let Some(description) = embed.description.as_deref().filter(|d| !d.is_empty())
    {
        content = content.push(body_text(
            description,
            TextStyle {
                flags: card.markdown.then_some(DESCRIPTION_FLAGS),
                size: px(14.0),
                line: px(18.0),
                semibold: false,
                spoilers: spoilers(PART_DESCRIPTION),
            },
            ctx,
        ));
    }
    // `.embedFields`: the 12-column grid, 0.5 rem gaps, 0.5 rem above.
    if !card.fields.is_empty() {
        let mut grid = Column::new().spacing(GAP).width(Fill);
        for cells in &card.fields {
            let mut line = Row::new().spacing(GAP).width(Fill);
            let mut used = 0;
            for cell in cells {
                let Some(field) = embed.fields.get(cell.index) else {
                    continue;
                };
                // Names are `RESTRICTED_INLINE_REPLY` Markdown and values
                // `RESTRICTED_EMBED_DESCRIPTION` Markdown, whatever the embed's type.
                let name = body_text(
                    &field.name,
                    TextStyle {
                        flags: Some(INLINE_FLAGS),
                        size: px(14.0),
                        line: px(18.0),
                        semibold: true,
                        spoilers: spoilers(field_part(cell.index)),
                    },
                    ctx,
                );
                let value = body_text(
                    &field.value,
                    TextStyle {
                        flags: Some(DESCRIPTION_FLAGS),
                        size: px(14.0),
                        line: px(18.0),
                        semibold: false,
                        spoilers: spoilers(field_part(cell.index) + 1),
                    },
                    ctx,
                );
                #[expect(clippy::cast_possible_truncation, reason = "at most 12")]
                let portion = cell.span as u16;
                line = line.push(
                    column![name, value]
                        .spacing(2)
                        .width(Length::FillPortion(portion)),
                );
                used += cell.span;
            }
            if used < GRID_COLUMNS {
                #[expect(clippy::cast_possible_truncation, reason = "at most 12")]
                let rest = (GRID_COLUMNS - used) as u16;
                line = line.push(iced::widget::space().width(Length::FillPortion(rest)));
            }
            grid = grid.push(line);
        }
        content = content.push(container(grid).padding(Padding {
            top: GAP,
            ..Padding::ZERO
        }));
    }
    // `.embedMedia`: radius 0.25 rem, 0.25 rem above.
    if let Some(media) = &card.media {
        content = content.push(
            container(
                if card.nested || matches!(media.kind, MediaKind::Audio | MediaKind::YouTube) {
                    embed_media::view(media, &pictures)
                } else if matches!(media.kind, MediaKind::Image | MediaKind::Gif) {
                    // A picture opens the lightbox (`EmbedImage.tsx`, #319).
                    media_menu(
                        opens(embed_media::view(media, &pictures), card.index, 0),
                        card.index,
                    )
                } else {
                    media_menu(embed_media::view(media, &pictures), card.index)
                },
            )
            .padding(Padding {
                top: FIRST_OFFSET,
                ..Padding::ZERO
            }),
        );
    } else if !card.gallery.is_empty() {
        content = content.push(gallery_view(
            &card.gallery,
            &pictures,
            (!card.nested).then_some(card.index),
        ));
    }
    if let Some(child) = &card.child {
        content = content.push(card_view(child, ctx, index));
    }
    // `.embedFooter`: the 20 px icon, the text, a dot, the time; 0.75 em, weight 600.
    let footer_text = embed
        .footer
        .as_ref()
        .map(|footer| footer.text.clone())
        .filter(|t| !t.is_empty());
    if !card.nested && (footer_text.is_some() || card.footer_time.is_some()) {
        let label = [footer_text, card.footer_time.clone()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" • ");
        let mut line = Row::new().spacing(ICON_GAP).align_y(iced::Center);
        if let Some(icon) = round_icon(
            &pictures,
            embed
                .footer
                .as_ref()
                .and_then(|f| f.proxy_icon_url.as_deref()),
            FOOTER_ICON,
        ) {
            line = line.push(icon);
        }
        content = content.push(
            line.push(
                text(label)
                    .size(0.75 * em)
                    .line_height(LineHeight::Absolute(Pixels(px(16.0))))
                    .wrapping(TEXT_WRAPPING)
                    .font(FONT_SANS_SEMIBOLD)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.colors().text_chat),
                    }),
            ),
        );
    }
    // Bluesky's engagement row: a 1 px rule above, 0.75 rem gap; "Likes: 12".
    if !card.engagement.is_empty() {
        let items = card.engagement.iter().map(|(label, count)| {
            row![
                text(format!("{label}:"))
                    .size(px(14.0))
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.colors().text_tertiary),
                    }),
                text(count.clone())
                    .size(px(14.0))
                    .font(FONT_SANS_SEMIBOLD)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.colors().text_primary),
                    }),
            ]
            .spacing(4)
            .into()
        });
        let rule = container(iced::widget::space())
            .width(Fill)
            .height(1)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().background_modifier_hover.into()),
                ..container::Style::default()
            });
        content = content.push(column![rule, Row::with_children(items).spacing(16)].spacing(12));
    }

    let content = container(content).padding(Padding {
        top: FIRST_OFFSET,
        ..Padding::ZERO
    });
    let grid: Element<'a, Message> = match card.thumbnail {
        Some(thumbnail) => {
            let (width, height) = thumbnail_size(thumbnail);
            #[expect(clippy::cast_precision_loss, reason = "at most 80")]
            let picture = embed_media::frame(
                pictures.handle(thumbnail, width, height, false),
                width as f32,
                height as f32,
            );
            let picture = if card.nested {
                picture
            } else {
                media_menu(opens(picture, card.index, 0), card.index)
            };
            row![
                content,
                container(picture).padding(Padding {
                    top: THUMBNAIL_TOP,
                    left: THUMBNAIL_GAP,
                    ..Padding::ZERO
                })
            ]
            .into()
        }
        None => content.into(),
    };

    if card.nested {
        // `.blueskyNestedEmbed`: a 1 px accent border, radius 0.375 rem, no bar.
        return container(grid)
            .padding(PADDING)
            .width(Fill)
            .style(|theme: &Theme| container::Style {
                text_color: Some(theme.colors().text_primary),
                border: Border {
                    color: theme.colors().background_modifier_accent,
                    width: 1.0,
                    radius: 6.0.into(),
                },
                ..container::Style::default()
            })
            .into();
    }

    let bar = card.bar.map(rgb);
    let inner = container(grid).padding(PADDING).style(|theme: &Theme| {
        let mut style = card_style(theme);
        style.border.radius = border::Radius {
            top_left: 0.0,
            bottom_left: 0.0,
            ..style.border.radius
        };
        style
    });
    let bar_style = move |theme: &Theme| container::Style {
        background: Some(
            bar.unwrap_or(theme.colors().brand_primary_foreground)
                .into(),
        ),
        border: border::rounded(card_style(theme).border.radius),
        ..container::Style::default()
    };
    let opaque = matches!(
        card_style(&crate::theme::view_theme()).background,
        Some(Background::Color(color)) if color.a >= 1.0
    );
    // The bar is what the card leaves of a box under it, which would show through the
    // translucent card of a theme.
    let framed = if opaque {
        container(inner)
            .padding(Padding {
                left: BAR,
                ..Padding::ZERO
            })
            .style(bar_style)
    } else {
        let bar = container(iced::widget::space())
            .width(BAR)
            .height(Fill)
            .style(move |theme: &Theme| {
                let mut style = bar_style(theme);
                style.border.radius = border::Radius {
                    top_right: 0.0,
                    bottom_right: 0.0,
                    ..style.border.radius
                };
                style
            });
        container(row![bar, inner].height(Shrink))
    };
    framed.max_width(card.max_width).into()
}

/// The box of a card, without its bar.
fn card_style(theme: &Theme) -> container::Style {
    let native = container::Style {
        text_color: Some(theme.colors().text_primary),
        background: Some(theme.colors().background_primary.into()),
        border: Border {
            color: theme.colors().background_modifier_accent,
            width: 1.0,
            radius: RADIUS.into(),
        },
        ..container::Style::default()
    };
    skin::dressed(theme, Part::Embed, States::NONE, native)
}

/// The gallery of a card: the attachment mosaic's tiles ([`gallery_placement`]); with
/// `embed` (the card's index in the message, not a quoted post's), a tile opens the lightbox
/// on the gallery from it (`AttachmentMosaic`, #319).
fn gallery_view<'a>(
    media: &[&EmbedMedia],
    pictures: &Pictures<'_>,
    embed: Option<usize>,
) -> Element<'a, Message> {
    let placement = gallery_placement(media);
    let mut layers: Vec<Element<'a, Message>> = vec![
        iced::widget::space()
            .width(
                GALLERY_WIDTH.min(
                    placement
                        .rects
                        .iter()
                        .map(|rect| rect.x + rect.width)
                        .fold(0.0, f32::max),
                ),
            )
            .height(placement.height)
            .into(),
    ];
    for (at, (media, (rect, (width, height)))) in media
        .iter()
        .zip(placement.rects.iter().zip(gallery_sizes(media)))
        .enumerate()
    {
        let tile = embed_media::frame(
            pictures.handle(media, width, height, false),
            rect.width,
            rect.height,
        );
        let tile = match embed {
            Some(embed) => opens(tile, embed, at),
            None => tile,
        };
        layers.push(
            container(tile)
                .padding(Padding {
                    top: rect.y,
                    left: rect.x,
                    ..Padding::ZERO
                })
                .into(),
        );
    }
    iced::widget::Stack::with_children(layers).into()
}

/// A rough height of `message`'s embeds, for rows that have not been laid out yet.
#[must_use]
pub fn estimate_height(models: &[EmbedModel<'_>]) -> f32 {
    models
        .iter()
        .map(|model| {
            GAP + match model {
                #[expect(clippy::cast_precision_loss, reason = "at most 450")]
                EmbedModel::Media { media, .. } => match media.kind {
                    MediaKind::Audio => 66.0,
                    _ => media.height as f32,
                },
                EmbedModel::Card(card) => {
                    #[expect(clippy::cast_precision_loss, reason = "at most 450")]
                    let media = card
                        .media
                        .as_ref()
                        .map(|media| media.height as f32)
                        .or_else(|| {
                            (!card.gallery.is_empty())
                                .then(|| gallery_placement(&card.gallery).height)
                        })
                        .map_or(0.0, |height| height + GAP);
                    let fields = card.fields.len() as f32 * 44.0;
                    96.0 + media + fields
                }
                EmbedModel::Link { .. } => 22.0,
            }
        })
        .sum()
}

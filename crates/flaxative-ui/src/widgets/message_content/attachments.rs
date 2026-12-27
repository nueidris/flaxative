//! A message's attachments (spec §3.5, §9.3), cloned from
//! `fork:fluxer_app/src/features/channel/components/MessageAttachments.tsx`,
//! `embeds/attachments/{Attachment,AttachmentMosaic,AttachmentLayoutGrid,AttachmentGridItem}.tsx`
//! and `feat/messaging/utils/MediaDimensionConfig.ts`.
//!
//! Pictures and videos with a size (`isMediaAttachment`) go into the mosaic: one is fitted to
//! 550 × 350, 2 to 10 take the fixed grids of [`mosaic`](super::mosaic). Everything else
//! follows in message order: audio as the [`audio`](super::audio) card, other files (and
//! pictures while "Show images and videos inline" is off, or too small to be useful) as a
//! [`file_card`](super::file_card). An expired attachment leaves the mosaic and is drawn alone,
//! dimmed under "This attachment has expired".
//!
//! A picture shows its ThumbHash placeholder until it loads; clicking it opens the lightbox on
//! it. A video is its poster with "Play video", then the inline player
//! ([`video_player`](crate::widgets::video_player), Text chat 67); an MP4 GIF (a video
//! flagged animated) plays as a GIFV and opens the lightbox like a picture. Where no player
//! can be drawn (search results), a video's poster opens it in the browser. Spoilers are
//! covered
//! ([`spoiler`](super::spoiler)); a picture with alt text has the "ALT" badge. The hover
//! toolbar (`MediaContainer.tsx`, Daily use 37a) has, in order, "Delete" (the author's
//! attachments, "Show the delete button"), the download button and the star ("Add to
//! favorites" / "Remove from favorites", "Show the favourite button"); see [`hover_tools`].
//!
//! [`model`] is the testable half; [`view`] draws it; [`wanted`] lists the pictures to load.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use flaxative_core::chat::media::is_visual;
use flaxative_core::{App, Auth};
use fluxer_proto::models::RenderSpoilers;
use fluxer_proto::{Attachment, Message as ProtoMessage, Permissions, Snowflake};
use iced::widget::image::Handle;
use iced::widget::text::LineHeight;
use iced::widget::tooltip::Position;
use iced::widget::{Column, button, center, container, hover, image, stack, svg, text};
use iced::{Alignment, Color, ContentFit, Length, Padding, Pixels, Size, border};
use url::Url;

use super::mosaic::{self, Placement};
use super::{MediaPolicy, audio, file_card, spoiler};
use crate::Element;
use crate::images::{Images, placeholder_from_thumbhash};
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::palette;
use crate::widgets::tooltip::tooltip_for;
use crate::widgets::video_player::{self, Inline, Videos};

/// `ATTACHMENT_MAX_WIDTH`.
pub const MAX_WIDTH: u32 = 550;
/// `ATTACHMENT_MAX_HEIGHT`.
pub const MAX_HEIGHT: u32 = 350;
/// `THIS_ATTACHMENT_HAS_EXPIRED_DESCRIPTOR`.
pub const EXPIRED_TEXT: &str = "This attachment has expired";
/// The badge of a picture with alt text (`AltTextBadge.tsx`).
pub const ALT_TEXT: &str = "ALT";
/// `MIN_USEFUL_MEDIA_SIZE`: a picture fitted smaller than this either way is a file card.
const MIN_USEFUL_SIZE: u32 = 40;
/// `.attachmentWrapper`: 0.25 rem between attachments.
const GAP: f32 = 4.0;
/// Media corners (`--radius-sm`... the mosaic's `--radius-md`).
const RADIUS: f32 = 8.0;
/// Pictures are asked for at twice their layout size, for high-density screens.
const PIXEL_RATIO: u32 = 2;
/// How far a decoded picture's aspect ratio may be from its box's and still cover it: the
/// rounding of a box a few dozen pixels on its short side.
const ASPECT_SLACK: f64 = 0.03;
/// The hover toolbar (`MediaContainer.module.css`, `ActionToolbar.module.css`): 1.75 rem
/// items with 18 px icons, 0.125 rem gaps, 0.1875 rem padding, 0.5 rem corners, 0.5 rem from
/// the top right corner.
const TOOLBAR_BUTTON: f32 = 28.0;
const TOOLBAR_ICON: f32 = 18.0;
const TOOLBAR_GAP: f32 = 2.0;
const TOOLBAR_PADDING: f32 = 3.0;
const TOOLBAR_RADIUS: f32 = 8.0;
const TOOLBAR_ITEM_RADIUS: f32 = 6.0;
const TOOLBAR_INSET: f32 = 8.0;
/// The video poster's play button.
const PLAY_BUTTON: f32 = 56.0;
/// How many decoded placeholders are kept.
const PLACEHOLDER_CACHE: usize = 256;

/// What the user did on an attachment.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// A picture was clicked: open the lightbox on the message's `n`th media item.
    Open(usize),
    /// A video's poster or play button was clicked where no player is drawn: open it in the
    /// browser.
    OpenUrl(String),
    /// Something on a video's player or poster.
    Video(video_player::Message),
    /// A spoiler's cover was clicked.
    RevealSpoiler(Snowflake),
    /// "Download": the save dialog, then the download.
    Download { url: String, filename: String },
    /// Something on an audio card.
    Audio(audio::Message),
    /// "Delete" on this attachment's hover toolbar: the store asks first unless Shift is
    /// held (`useDeleteAttachment.tsx`).
    Delete(Snowflake),
    /// The star on this attachment: removes it from saved media, or opens "Add to saved
    /// media" (`useMediaFavorite.tsx`).
    Favorite(Snowflake),
    /// A right press on this picture, GIF or video, at `position` in the window: the media
    /// menu (#1211). Not on a spoiler's cover nor an expired item.
    Menu {
        attachment_id: Snowflake,
        position: iced::Point,
    },
    /// The expand button of a text file's preview (#377).
    ToggleTextPreview(Snowflake),
    /// The copy button of a text file's preview: its text to the clipboard (#377).
    CopyTextPreview(Snowflake),
    /// "More options" of a text file's preview, whose bottom-right corner is at `position`
    /// in the window: its menu (`main::update` takes it).
    TextPreviewMenu {
        attachment_id: Snowflake,
        position: iced::Point,
    },
}

/// A button of a picture's hover toolbar, in the original's order (`MediaContainer.tsx`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoverTool {
    /// "Delete" (`DELETE_DESCRIPTOR`), the danger colour.
    Delete,
    /// "Download media".
    Download,
    /// The star: filled while the item is saved.
    Favorite { saved: bool },
}

impl HoverTool {
    /// The tooltip.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            HoverTool::Delete => DELETE_TEXT,
            HoverTool::Download => file_card::DOWNLOAD_TEXT,
            HoverTool::Favorite { saved: false } => audio::ADD_TO_FAVORITES,
            HoverTool::Favorite { saved: true } => audio::REMOVE_FROM_FAVORITES,
        }
    }
}

/// The hover toolbar's "Delete" (`DELETE_DESCRIPTOR` of `MediaContainer.tsx`).
pub const DELETE_TEXT: &str = "Delete";

/// The buttons of `media`'s hover toolbar, in order.
#[must_use]
pub fn hover_tools(media: &Media) -> Vec<HoverTool> {
    let mut tools = Vec::new();
    if media.delete {
        tools.push(HoverTool::Delete);
    }
    if media.download.is_some() {
        tools.push(HoverTool::Download);
    }
    if let Some(saved) = media.favorite {
        tools.push(HoverTool::Favorite { saved });
    }
    tools
}

/// What "Download" saves. The URL is signed: it is never written to a log, so `Debug` leaves
/// it out.
#[derive(Clone, PartialEq, Eq)]
pub struct Download {
    pub url: String,
    pub filename: String,
}

impl std::fmt::Debug for Download {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Download")
            .field("filename", &self.filename)
            .finish_non_exhaustive()
    }
}

/// How a media attachment is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    /// A GIF or an animated picture: it plays while GIFs play.
    Gif,
    /// A video: the poster and a play button, then the player.
    Video,
    /// An MP4 GIF (a video flagged animated): it plays muted and looping while in view.
    Gifv,
}

/// A picture or a video.
#[derive(Clone, PartialEq)]
pub struct Media {
    /// The message it belongs to.
    pub message_id: Snowflake,
    pub attachment_id: Snowflake,
    /// Its place among the message's media items, for the lightbox
    /// (`flaxative_core::chat::media::is_visual`).
    pub index: usize,
    pub kind: MediaKind,
    /// The box it is drawn in, in logical pixels: the single picture's fitted size, or its
    /// mosaic tile.
    pub width: u32,
    pub height: u32,
    /// What a click on a video opens: the file's URL (signed).
    pub url: String,
    pub filename: String,
    /// The alt text: the "ALT" badge.
    pub alt: Option<String>,
    pub hidden: bool,
    pub expired: bool,
    /// Its hover toolbar's download button.
    pub download: Option<Download>,
    /// Its hover toolbar's "Delete": the user wrote the message and shows the button.
    pub delete: bool,
    /// Its hover toolbar's star: `Some(saved)` when the button shows.
    pub favorite: Option<bool>,
    /// The attachment, for its picture's URL and placeholder.
    pub attachment: Attachment,
}

/// Leaves out the signed URL.
impl std::fmt::Debug for Media {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Media")
            .field("message_id", &self.message_id)
            .field("attachment_id", &self.attachment_id)
            .field("index", &self.index)
            .field("kind", &self.kind)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("filename", &self.filename)
            .field("hidden", &self.hidden)
            .field("expired", &self.expired)
            .finish_non_exhaustive()
    }
}

/// An attachment drawn on its own, under the mosaic.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// An expired picture or video.
    Media(Box<Media>),
    File(file_card::Model),
    Audio(audio::Model),
    /// A text or code file's inline preview (#377).
    Text(super::text_preview::Model),
}

/// What a message's attachments show.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Model {
    /// The pictures and videos of the mosaic, in message order.
    pub mosaic: Vec<Media>,
    /// The rest, in message order.
    pub items: Vec<Item>,
}

impl Model {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.mosaic.is_empty() && self.items.is_empty()
    }
}

/// What the model depends on besides the store.
#[derive(Clone, Copy, Debug)]
pub struct Ctx<'a> {
    /// The spoilered attachments the user has revealed, by id.
    pub revealed: &'a HashSet<Snowflake>,
    /// The time, for `expires_at`.
    pub now_unix: i64,
    pub policy: MediaPolicy,
}

/// `fitMediaWithinBounds` (`DimensionUtils.ts:43-61`) after `normalizeDimensions`: scales
/// `width` × `height` down to `max_width`, then to `max_height`, never up; a zero size counts
/// as 1. The result is at least 1 × 1.
#[must_use]
pub fn fit(width: u32, height: u32, max_width: u32, max_height: u32) -> (u32, u32) {
    let (width, height) = (f64::from(width.max(1)), f64::from(height.max(1)));
    let (max_width, max_height) = (f64::from(max_width.max(1)), f64::from(max_height.max(1)));
    let width_ratio = if width > max_width {
        max_width / width
    } else {
        1.0
    };
    let fitted_width = (width * width_ratio).round();
    let fitted_height = (height * width_ratio).round();
    let height_ratio = if fitted_height > max_height {
        max_height / fitted_height
    } else {
        1.0
    };
    (
        to_u32((fitted_width * height_ratio).round()).max(1),
        to_u32((fitted_height * height_ratio).round()).max(1),
    )
}

/// A non-negative finite `f64` as a `u32`, clamped.
fn to_u32(value: f64) -> u32 {
    if value.is_finite() && value > 0.0 {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped to u32's range"
        )]
        let value = value.min(f64::from(u32::MAX)) as u32;
        value
    } else {
        0
    }
}

fn content_type(attachment: &Attachment) -> String {
    attachment
        .content_type
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// `isMediaAttachment`: an image or a video with both dimensions.
fn is_media(attachment: &Attachment) -> bool {
    let kind = content_type(attachment);
    attachment.width.is_some_and(|width| width > 0)
        && attachment.height.is_some_and(|height| height > 0)
        && (kind.starts_with("image/") || kind.starts_with("video/"))
}

fn media_kind(attachment: &Attachment) -> MediaKind {
    let kind = content_type(attachment);
    if video_player::is_gif_video(attachment) {
        MediaKind::Gifv
    } else if kind.starts_with("video/") {
        MediaKind::Video
    } else if kind == "image/gif" || attachment.is_animated() {
        MediaKind::Gif
    } else {
        MediaKind::Image
    }
}

/// The file's own URL, else its proxy's.
fn file_url(attachment: &Attachment) -> &str {
    if attachment.url.is_empty() {
        &attachment.proxy_url
    } else {
        &attachment.url
    }
}

/// `expired`, or `expires_at` in the past (`mapAttachmentsWithExpiry`).
fn is_expired(attachment: &Attachment, now_unix: i64) -> bool {
    attachment.expired
        || attachment
            .expires_at
            .is_some_and(|at| at.as_offset_date_time().unix_timestamp() <= now_unix)
}

/// Whether the user may see spoilers uncovered as a moderator (`MANAGE_MESSAGES` in the
/// channel of a guild).
pub(crate) fn is_moderator(app: &App, channel_id: Snowflake) -> bool {
    let Auth::LoggedIn { user, .. } = &app.session.auth else {
        return false;
    };
    app.channels
        .by_id
        .get(&channel_id)
        .filter(|channel| channel.guild_id.is_some())
        .is_some_and(|channel| {
            app.guilds
                .permissions_in(user.id, channel)
                .contains(Permissions::MANAGE_MESSAGES)
        })
}

/// The settings and store state the model depends on.
#[derive(Clone, Debug, PartialEq)]
pub struct Display {
    /// `render_spoilers`.
    pub render_spoilers: RenderSpoilers,
    /// The user may see spoilers as a moderator in the message's channel.
    pub moderator: bool,
    /// `inline_attachment_media`: "Show images and videos inline".
    pub inline: bool,
    /// "Show the download button" on media (`showMediaDownloadButton`).
    pub download_button: bool,
    /// The attachment the store plays or loads.
    pub playback: Option<flaxative_core::chat::media::PlaybackModel>,
    /// "Delete" shows on the attachments: the user wrote the message
    /// (`canDeleteAttachmentUtil`) and "Show the delete button" is on
    /// (`showMediaDeleteButton`).
    pub delete_button: bool,
    /// The star shows: "Show the favourite button" (`showMediaFavoriteButton`) on a sent
    /// message.
    pub favorite_button: bool,
    /// The attachments of the message that are among the saved media.
    pub favorited: Vec<Snowflake>,
    /// The audio players of the message's audio attachments
    /// (`flaxative_core::selectors::audio_player`).
    pub audio: Vec<(Snowflake, flaxative_core::chat::media::AudioPlayerModel)>,
    /// The texts of the message's previewed text files as the store has them, and whether
    /// each preview is expanded (#377).
    pub texts: Vec<(
        Snowflake,
        Option<flaxative_core::chat::text_previews::TextPreview>,
        bool,
    )>,
    /// The text previews' long lines wrap ("Wrap text", #377).
    pub wrap_text: bool,
}

impl Default for Display {
    /// The original's defaults.
    fn default() -> Self {
        Self {
            render_spoilers: RenderSpoilers::default(),
            moderator: false,
            inline: true,
            download_button: true,
            playback: None,
            delete_button: false,
            favorite_button: false,
            favorited: Vec::new(),
            audio: Vec::new(),
            texts: Vec::new(),
            wrap_text: false,
        }
    }
}

/// The display settings for `message` from the store.
#[must_use]
pub fn display(app: &App, message: &ProtoMessage) -> Display {
    let settings = app.session.user_settings.as_ref();
    let chat_settings = app
        .machine
        .settings
        .as_ref()
        .map(|settings| &settings.chat.settings);
    let render_spoilers = settings.map_or(RenderSpoilers::default(), |settings| {
        settings.render_spoilers()
    });
    Display {
        render_spoilers,
        moderator: render_spoilers == RenderSpoilers::IfModerator
            && is_moderator(app, message.channel_id),
        inline: settings.is_none_or(fluxer_proto::UserSettings::inline_attachment_media),
        download_button: app
            .machine
            .settings
            .as_ref()
            .is_none_or(|settings| settings.chat.settings.show_media_download_button),
        playback: flaxative_core::selectors::media_playback(app),
        delete_button: chat_settings.is_none_or(|chat| chat.show_media_delete_button)
            && flaxative_core::chat::attachment_actions::can_delete_attachment(
                app,
                message.channel_id,
                message.id,
            ),
        favorite_button: chat_settings.is_none_or(|chat| chat.show_media_favorite_button)
            && sent(app, message),
        favorited: message
            .attachments
            .iter()
            .filter(|attachment| {
                flaxative_core::chat::attachment_actions::is_favorited(
                    app,
                    message.channel_id,
                    message.id,
                    flaxative_core::MediaItem::Attachment(attachment.id),
                )
            })
            .map(|attachment| attachment.id)
            .collect(),
        audio: message
            .attachments
            .iter()
            .filter(|attachment| content_type(attachment).starts_with("audio/"))
            .map(|attachment| {
                (
                    attachment.id,
                    flaxative_core::selectors::audio_player(app, message.id, attachment.id),
                )
            })
            .collect(),
        texts: message
            .attachments
            .iter()
            .filter(|attachment| flaxative_core::chat::text_previews::should_preview(attachment))
            .map(|attachment| {
                let previews = &app.chat.text_previews;
                (
                    attachment.id,
                    previews.get(attachment.id).cloned(),
                    previews.is_expanded(attachment.id),
                )
            })
            .collect(),
        wrap_text: app.chat.text_previews.wrap,
    }
}

/// Whether `message` is a sent message the store has (the saved media and delete requests
/// name it).
fn sent(app: &App, message: &ProtoMessage) -> bool {
    app.messages
        .by_channel
        .get(&message.channel_id)
        .and_then(|channel| channel.items.get(&message.id))
        .is_some_and(|record| record.state == flaxative_core::messages::MessageState::Sent)
}

/// The model of `message`'s attachments.
///
/// The channel's own policy applies on top of `ctx.policy`: in the posts of a media channel
/// with `HIDE_MEDIA_DOWNLOAD_OPTIONS` the pictures and videos lose their download button,
/// other files keep theirs (`isMediaDownloadHidden`, `HIDEABLE_MEDIA_TYPES`; spec §18.2.2).
#[must_use]
pub fn model(app: &App, message: &ProtoMessage, ctx: &Ctx<'_>) -> Model {
    let mut model = model_with(&display(app, message), message, ctx);
    if !crate::screens::main::forum::media::policy(app, message.channel_id).downloads {
        hide_media_downloads(&mut model);
    }
    model
}

/// Takes the download button off every picture and video of `model`.
fn hide_media_downloads(model: &mut Model) {
    for media in &mut model.mosaic {
        media.download = None;
    }
    for item in &mut model.items {
        if let Item::Media(media) = item {
            media.download = None;
        }
    }
}

/// [`model`] with the display settings given.
#[must_use]
pub fn model_with(display: &Display, message: &ProtoMessage, ctx: &Ctx<'_>) -> Model {
    let Display {
        render_spoilers,
        moderator,
        inline,
        download_button,
        playback,
        delete_button,
        favorite_button,
        ref favorited,
        ref audio,
        ref texts,
        wrap_text,
    } = *display;

    let mut model = Model::default();
    let mut visual = 0;
    for attachment in &message.attachments {
        let index = if is_visual(attachment) {
            visual += 1;
            visual - 1
        } else {
            0
        };
        let expired = is_expired(attachment, ctx.now_unix);
        let hidden = spoiler::hidden(
            render_spoilers,
            moderator,
            attachment.is_spoiler(),
            ctx.revealed.contains(&attachment.id),
        );
        let url = file_url(attachment);
        let download = (ctx.policy.downloads && download_button && !expired && !url.is_empty())
            .then(|| Download {
                url: url.to_owned(),
                filename: attachment.filename.clone(),
            });
        let natural = (
            attachment.width.unwrap_or(0),
            attachment.height.unwrap_or(0),
        );
        let favorite = favorite_button.then(|| favorited.contains(&attachment.id));
        let delete = delete_button && !expired;
        let (width, height) = fit(natural.0, natural.1, MAX_WIDTH, MAX_HEIGHT);
        let useful = width >= MIN_USEFUL_SIZE && height >= MIN_USEFUL_SIZE;
        if is_media(attachment) && inline && useful {
            let media = Media {
                message_id: message.id,
                attachment_id: attachment.id,
                index,
                kind: media_kind(attachment),
                width,
                height,
                url: url.to_owned(),
                filename: attachment.filename.clone(),
                alt: attachment
                    .description
                    .clone()
                    .filter(|alt| !alt.trim().is_empty()),
                hidden,
                expired,
                download,
                delete,
                favorite,
                attachment: attachment.clone(),
            };
            if expired {
                model.items.push(Item::Media(Box::new(media)));
            } else {
                model.mosaic.push(media);
            }
            continue;
        }
        let title = attachment
            .title
            .as_deref()
            .filter(|title| !title.is_empty())
            .unwrap_or(&attachment.filename);
        let (name, extension) = file_card::split_name(title);
        if content_type(attachment).starts_with("audio/") {
            let playback = playback.filter(|playback| {
                playback.message_id == message.id && playback.attachment_id == attachment.id
            });
            let card = audio::Model {
                message_id: message.id,
                attachment_id: attachment.id,
                name: name.to_owned(),
                extension: extension.to_owned(),
                size: file_card::format_size(attachment.size),
                duration: audio::format_duration(attachment.duration),
                active: playback.is_some(),
                // Opening or playing, not paused (#576).
                playing: playback.is_some_and(|playback| playback.playing),
                hidden,
                expired,
                download,
                position: Duration::ZERO,
                length: attachment
                    .duration
                    .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
                    .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok()),
                rate: 1.0,
                volume: 1.0,
                muted: false,
                favorite: favorite.filter(|_| !expired),
                // A voice message plays with its waveform's bars (#635).
                voice: flaxative_core::chat::media::is_voice_message(message, attachment).then(
                    || {
                        super::voice_message::resample(
                            &super::voice_message::decode_waveform(
                                attachment.waveform.as_deref().unwrap_or_default(),
                            ),
                            super::voice_message::BAR_COUNT,
                        )
                    },
                ),
            };
            let card = match audio.iter().find(|(id, _)| *id == attachment.id) {
                Some((_, player)) => card.with_player(player),
                None => card,
            };
            model.items.push(Item::Audio(card));
        } else {
            if !expired && flaxative_core::chat::text_previews::should_preview(attachment) {
                let (text, expanded) = texts
                    .iter()
                    .find(|(id, _, _)| *id == attachment.id)
                    .map_or((None, false), |(_, text, expanded)| {
                        (text.clone(), *expanded)
                    });
                model.items.push(Item::Text(super::text_preview::Model {
                    attachment_id: attachment.id,
                    filename: title.to_owned(),
                    size: file_card::format_size(attachment.size),
                    text,
                    language: flaxative_core::chat::text_previews::language_of(attachment),
                    expanded,
                    hidden,
                    wrap: wrap_text,
                    csv: flaxative_core::chat::text_previews::is_csv(attachment),
                }));
                continue;
            }
            model.items.push(Item::File(file_card::Model {
                attachment_id: attachment.id,
                name: name.to_owned(),
                extension: extension.to_owned(),
                size: file_card::format_size(attachment.size),
                icon: file_card::icon(title),
                expired,
                hidden,
                download,
            }));
        }
    }
    // Tiles of a mosaic of several are drawn at their tile's size.
    if model.mosaic.len() > 1 {
        let Placement { rects, .. } =
            mosaic::place(&mosaic::layout(model.mosaic.len()), mosaic::MAX_WIDTH);
        for (media, rect) in model.mosaic.iter_mut().zip(rects) {
            media.width = to_u32(f64::from(rect.width).round()).max(1);
            media.height = to_u32(f64::from(rect.height).round()).max(1);
        }
    }
    model
}

/// The proxy URL of a media item's picture at its box (at [`PIXEL_RATIO`], for high
/// density), animated or not. A video's is its poster.
///
/// The request keeps an aspect ratio (`resolveProxyRequestSize`), since the proxy crops to the
/// box it is given: a single picture's own (its box is fitted to it), a tile's
/// `AttachmentGridItem` cover box (the tile's height and at least its width at the picture's
/// aspect), which the tile then crops (#1563).
#[must_use]
pub fn picture_url(media: &Media, animated: bool) -> Option<Url> {
    let (width, height) = request_box(media);
    flaxative_core::media_urls::attachment_picture(
        &media.attachment,
        width,
        height,
        f64::from(PIXEL_RATIO),
        animated && media.kind == MediaKind::Gif,
    )
}

/// The layout box a picture is asked for at: `coverWidth` × the box's height, where
/// `coverWidth` is the box's width or more, at the picture's own aspect when it is known.
#[must_use]
pub fn request_box(media: &Media) -> (f64, f64) {
    let (width, height) = (f64::from(media.width), f64::from(media.height));
    let cover_width = match media.attachment.width.zip(media.attachment.height) {
        Some((natural_width, natural_height)) if natural_width > 0 && natural_height > 0 => {
            width.max(height * f64::from(natural_width) / f64::from(natural_height))
        }
        _ => width,
    };
    (cover_width, height)
}

/// How a picture drawn whole fills its box: `Cover` when the decoded picture has the box's
/// aspect ratio (within [`ASPECT_SLACK`], the rounding of the box and of the proxy's sizes),
/// else `Contain`, so a picture whose payload size disagrees with what was decoded is shown
/// whole, never cropped (#1563). Mosaic tiles always cover.
#[must_use]
pub fn whole_fit(width: f32, height: f32, decoded: Option<(u32, u32)>) -> ContentFit {
    let Some((decoded_width, decoded_height)) = decoded.filter(|&(w, h)| w > 0 && h > 0) else {
        return ContentFit::Cover;
    };
    if !(width > 0.0 && height > 0.0) {
        return ContentFit::Contain;
    }
    let boxed = f64::from(width) / f64::from(height);
    let drawn = f64::from(decoded_width) / f64::from(decoded_height);
    if (drawn / boxed - 1.0).abs() <= ASPECT_SLACK {
        ContentFit::Cover
    } else {
        ContentFit::Contain
    }
}

/// The size of a decoded picture's pixels; `None` for other handles.
#[must_use]
pub fn decoded_size(handle: &Handle) -> Option<(u32, u32)> {
    match handle {
        Handle::Rgba { width, height, .. } => Some((*width, *height)),
        _ => None,
    }
}

/// Whether GIFs play: "Automatically play GIFs" under reduced motion while playback is
/// allowed (`screens::main::media::gif_auto_play`, the one source), else while the message
/// is hovered.
#[must_use]
pub fn gifs_play(app: &App, hovered: bool) -> bool {
    hovered || crate::screens::main::media::gif_auto_play(app)
}

/// The pictures `model` shows now: the stills of what is not covered or expired, and the
/// animated variants of the GIFs while they play.
#[must_use]
pub fn wanted(model: &Model, play: bool) -> (Vec<Url>, Vec<Url>) {
    let shown = model
        .mosaic
        .iter()
        .filter(|media| !media.hidden && !media.expired);
    let mut still = Vec::new();
    let mut animated = Vec::new();
    for media in shown {
        still.extend(picture_url(media, false));
        if play && media.kind == MediaKind::Gif {
            animated.extend(picture_url(media, true));
        }
    }
    (still, animated)
}

/// What the view needs besides the model.
#[derive(Clone, Copy, Debug, Default)]
pub struct ViewCtx<'a> {
    /// The loaded pictures; without them, placeholders.
    pub images: Option<&'a Images>,
    /// The animation clock.
    pub elapsed: Duration,
    /// GIFs play ([`gifs_play`]).
    pub play: bool,
    /// The video players; without them a video's poster opens the browser.
    pub videos: Option<Videos<'a>>,
    /// The audio cards' view state; without it, no drag shows and no volume slider.
    pub audio: Option<&'a audio::Local>,
}

/// What a click on `media` does: a video plays inline (`players`: the view draws players),
/// else opens in the browser; a picture, a GIF and an MP4 GIF open the lightbox.
#[must_use]
pub fn click(media: &Media, players: bool) -> Message {
    match media.kind {
        MediaKind::Video if players => Message::Video(video_player::Message::Play(media.target())),
        MediaKind::Video => Message::OpenUrl(media.url.clone()),
        MediaKind::Image | MediaKind::Gif | MediaKind::Gifv => Message::Open(media.index),
    }
}

impl Media {
    /// The player target of this attachment.
    #[must_use]
    pub fn target(&self) -> flaxative_core::chat::video::VideoTarget {
        flaxative_core::chat::video::VideoTarget::Attachment {
            message_id: self.message_id,
            attachment_id: self.attachment_id,
        }
    }
}

/// The video or GIFV of `media` as the players have it, when the view draws players.
fn inline(media: &Media, ctx: &ViewCtx<'_>) -> Option<Inline> {
    let videos = ctx.videos?;
    match media.kind {
        MediaKind::Video => Some(videos.inline(media.target(), false)),
        MediaKind::Gifv => Some(videos.inline(media.target(), true)),
        MediaKind::Image | MediaKind::Gif => None,
    }
}

/// The attachments: the mosaic, then the rest.
pub fn view<'a>(model: &Model, ctx: &ViewCtx<'_>) -> Element<'a, Message> {
    let mut column = Column::new().spacing(GAP);
    if !model.mosaic.is_empty() {
        // `max-width: min(100%, 34.375rem)`: the mosaic is laid out at the width it gets.
        let tiles: Vec<Tile> = model
            .mosaic
            .iter()
            .map(|media| {
                let (handle, decoded) = picture_with_size(media, ctx);
                (media.clone(), handle, inline(media, ctx), decoded)
            })
            .collect();
        column = column.push(
            iced::widget::responsive(move |size| mosaic_view(&tiles, size.width))
                .height(Length::Shrink),
        );
    }
    for item in &model.items {
        column = column.push(match item {
            Item::Media(media) => {
                let (handle, decoded) = picture_with_size(media, ctx);
                let (width, height) = (px(media.width), px(media.height));
                media_view(
                    media,
                    handle,
                    width,
                    height,
                    whole_fit(width, height, decoded),
                    None,
                )
            }
            Item::File(card) => file_card::view(card),
            Item::Audio(card) => audio::view(card, ctx.audio),
            Item::Text(preview) => super::text_preview::view(preview),
        });
    }
    column.into()
}

/// A layout size as `f32`.
fn px(value: u32) -> f32 {
    f32::from(u16::try_from(value).unwrap_or(u16::MAX))
}

/// A media item of the mosaic: the item, its picture, its player and the size of its loaded
/// picture (none while the placeholder shows).
type Tile = (Media, Option<Handle>, Option<Inline>, Option<(u32, u32)>);

/// The mosaic at `available` width (at most 550 px): one picture scaled down to fit it, or
/// the grid's tiles placed on it.
fn mosaic_view<'a>(tiles: &[Tile], available: f32) -> Element<'a, Message> {
    let width = available.clamp(1.0, mosaic::MAX_WIDTH);
    match tiles {
        [] => iced::widget::space().into(),
        [(single, handle, inline, decoded)] => {
            let scale = (width / px(single.width)).min(1.0);
            let (width, height) = (
                (px(single.width) * scale).max(1.0),
                (px(single.height) * scale).max(1.0),
            );
            media_view(
                single,
                handle.clone(),
                width,
                height,
                whole_fit(width, height, *decoded),
                inline.as_ref(),
            )
        }
        several => {
            let placement = mosaic::place(&mosaic::layout(several.len()), width);
            let mut layers = vec![
                iced::widget::space()
                    .width(width)
                    .height(placement.height)
                    .into(),
            ];
            for ((media, handle, inline, _), rect) in several.iter().zip(&placement.rects) {
                layers.push(
                    container(media_view(
                        media,
                        handle.clone(),
                        rect.width,
                        rect.height,
                        ContentFit::Cover,
                        inline.as_ref(),
                    ))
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
    }
}

/// An estimate of the height of `model`, for rows that have not been laid out.
#[must_use]
pub fn estimate_height(model: &Model) -> f32 {
    let mosaic = match model.mosaic.as_slice() {
        [] => 0.0,
        [single] => px(single.height),
        several => mosaic::place(&mosaic::layout(several.len()), mosaic::MAX_WIDTH).height,
    };
    let items: f32 = model
        .items
        .iter()
        .map(|item| match item {
            Item::Media(media) => px(media.height),
            Item::File(_) => file_card::HEIGHT,
            Item::Audio(_) => audio::HEIGHT,
            Item::Text(_) => super::text_preview::COLLAPSED_HEIGHT,
        })
        .sum();
    let parts = usize::from(!model.mosaic.is_empty()) + model.items.len();
    // At most ten attachments.
    #[expect(clippy::cast_precision_loss, reason = "a handful of parts")]
    let gaps = parts.saturating_sub(1) as f32 * GAP;
    mosaic + items + gaps
}

thread_local! {
    /// Decoded ThumbHash placeholders by their text.
    static PLACEHOLDERS: RefCell<HashMap<String, Option<Handle>>> = RefCell::new(HashMap::new());
}

/// The ThumbHash placeholder of `attachment` as an image, decoded once.
fn placeholder(attachment: &Attachment) -> Option<Handle> {
    let hash = attachment.placeholder.as_deref()?;
    PLACEHOLDERS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(handle) = cache.get(hash) {
            return handle.clone();
        }
        if cache.len() >= PLACEHOLDER_CACHE {
            cache.clear();
        }
        let handle = placeholder_from_thumbhash(hash).map(|image| {
            let (width, height) = image.dimensions();
            Handle::from_rgba(width, height, image.into_raw())
        });
        cache.insert(hash.to_owned(), handle.clone());
        handle
    })
}

/// The handle to draw for `media` (the playing GIF's frame, the still, or the placeholder),
/// with the size of the loaded picture (none for the placeholder).
fn picture_with_size(media: &Media, ctx: &ViewCtx<'_>) -> (Option<Handle>, Option<(u32, u32)>) {
    match loaded(media, ctx) {
        Some(handle) => {
            let size = decoded_size(&handle);
            (Some(handle), size)
        }
        None => (placeholder(&media.attachment), None),
    }
}

/// The loaded picture of `media`: the playing GIF's frame, else the still.
fn loaded(media: &Media, ctx: &ViewCtx<'_>) -> Option<Handle> {
    ctx.images.and_then(|images| {
        let playing = picture_url(media, true)
            .filter(|_| ctx.play && media.kind == MediaKind::Gif)
            .and_then(|url| {
                images
                    .picture(&url)
                    .map(|p| p.frame_at(ctx.elapsed).clone())
            });
        playing.or_else(|| picture_url(media, false).and_then(|url| images.get(&url).cloned()))
    })
}

fn glyph<'a>(name: IconName, size: f32, color: Color) -> Element<'a, Message> {
    svg(icons::svg(name))
        .width(size)
        .height(size)
        .style(move |_theme: &Theme, _| svg::Style { color: Some(color) })
        .into()
}

/// One picture or video in its box, filling it as `fit` says, with what goes over it;
/// `inline` is its player.
fn media_view<'a>(
    media: &Media,
    handle: Option<Handle>,
    width: f32,
    height: f32,
    fit: ContentFit,
    inline: Option<&Inline>,
) -> Element<'a, Message> {
    if media.hidden {
        return spoiler::cover(width, height, Message::RevealSpoiler(media.attachment_id));
    }
    let poster = handle.clone();
    let surface: Element<'a, Message> = match handle {
        Some(handle) => image(handle)
            .width(width)
            .height(height)
            .content_fit(fit)
            .border_radius(crate::theme::view_corner(RADIUS))
            .opacity(if media.expired { 0.5_f32 } else { 1.0 })
            .into(),
        None => container(iced::widget::space())
            .width(width)
            .height(height)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().background_modifier_accent.into()),
                border: border::rounded(RADIUS),
                ..container::Style::default()
            })
            .into(),
    };
    if media.expired {
        return expired_over(surface);
    }
    let size = Size::new(width, height);
    let click = click(media, inline.is_some());
    let mut layers: Vec<Element<'a, Message>> = vec![match (media.kind, inline) {
        // The poster with "Play video", then the player.
        (MediaKind::Video, Some(inline)) => {
            video_player::inline_view(inline, poster.as_ref(), size, Some(media.url.clone()))
                .map(Message::Video)
        }
        // The GIFV over its poster; a click opens the lightbox.
        (MediaKind::Gifv, Some(inline)) => button(
            video_player::inline_view(inline, poster.as_ref(), size, None).map(Message::Video),
        )
        .padding(0)
        .style(|_theme: &Theme, _| button::Style::default())
        .on_press(click.clone())
        .into(),
        _ => button(surface)
            .padding(0)
            .style(|_theme: &Theme, _| button::Style::default())
            .on_press(click.clone())
            .into(),
    }];
    if media.kind == MediaKind::Video && inline.is_none() {
        let play = button(center(glyph(IconName::Play, 24.0, Color::WHITE)))
            .width(PLAY_BUTTON)
            .height(PLAY_BUTTON)
            .padding(0)
            .style(|_theme: &Theme, status| button::Style {
                background: Some(
                    palette::scrim(match status {
                        button::Status::Hovered | button::Status::Pressed => 0.85,
                        button::Status::Active | button::Status::Disabled => 0.6,
                    })
                    .into(),
                ),
                border: border::rounded(PLAY_BUTTON / 2.0),
                ..button::Style::default()
            })
            .on_press(click);
        layers.push(center(play).width(width).height(height).into());
    }
    if let Some(alt) = &media.alt {
        let badge = container(
            text(ALT_TEXT)
                .size(9)
                .line_height(LineHeight::Absolute(Pixels(12.0)))
                .font(FONT_SANS_SEMIBOLD)
                .color(Color::WHITE),
        )
        .padding([1.0, 3.0])
        .style(|_theme: &Theme| container::Style {
            background: Some(palette::scrim(0.95).into()),
            border: border::rounded(3),
            ..container::Style::default()
        });
        layers.push(
            container(tooltip_for(badge, alt, Position::Top))
                .width(width)
                .height(height)
                .padding(6)
                .align_x(Alignment::End)
                .align_y(Alignment::End)
                .into(),
        );
    }
    let base: Element<'a, Message> = stack(layers).width(width).height(height).into();
    let attachment_id = media.attachment_id;
    let base = crate::screens::main::message_actions::row_input(
        base,
        move |position| Message::Menu {
            attachment_id,
            position,
        },
        None,
    );
    match hover_toolbar(media) {
        Some(toolbar) => {
            let toolbar = container(toolbar)
                .width(width)
                .padding(TOOLBAR_INSET)
                .align_x(Alignment::End);
            hover(base, toolbar)
        }
        None => base,
    }
}

/// `.mediaHoverAction`: the action toolbar (`ActionToolbar.module.css`: the form surface, a
/// `--background-modifier-accent` border, 0.5 rem corners, 0.1875 rem padding, 0.125 rem
/// gaps) with 1.75 rem items and 18 px bold icons in `--text-tertiary`; Delete in the danger
/// colour, a saved star on the selected background. `None` without a button.
fn hover_toolbar<'a>(media: &Media) -> Option<Element<'a, Message>> {
    let tools = hover_tools(media);
    if tools.is_empty() {
        return None;
    }
    let mut bar = iced::widget::Row::new()
        .spacing(TOOLBAR_GAP)
        .align_y(Alignment::Center);
    for tool in tools {
        let (icon, on_press) = match tool {
            HoverTool::Delete => (IconName::TrashBold, Message::Delete(media.attachment_id)),
            HoverTool::Download => {
                let download = media.download.as_ref()?;
                (
                    IconName::DownloadSimple,
                    Message::Download {
                        url: download.url.clone(),
                        filename: download.filename.clone(),
                    },
                )
            }
            HoverTool::Favorite { saved } => (
                if saved {
                    IconName::StarFill
                } else {
                    IconName::StarBold
                },
                Message::Favorite(media.attachment_id),
            ),
        };
        let danger = tool == HoverTool::Delete;
        let saved = tool == (HoverTool::Favorite { saved: true });
        let glyph = svg(icons::svg(icon))
            .width(TOOLBAR_ICON)
            .height(TOOLBAR_ICON)
            .style(move |theme: &Theme, status| {
                let colors = theme.colors();
                svg::Style {
                    color: Some(if danger {
                        crate::theme::palette::mix(colors.status_danger, colors.text_primary, 22.0)
                    } else if saved || status == svg::Status::Hovered {
                        colors.text_primary
                    } else {
                        colors.text_tertiary
                    }),
                }
            });
        let item = button(center(glyph))
            .width(TOOLBAR_BUTTON)
            .height(TOOLBAR_BUTTON)
            .padding(0)
            .style(move |theme: &Theme, status| {
                let colors = theme.colors();
                let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
                let background = if saved {
                    Some(colors.background_modifier_selected)
                } else if !hovered {
                    None
                } else if danger {
                    Some(crate::theme::palette::mix(
                        colors.background_modifier_hover,
                        colors.status_danger,
                        6.0,
                    ))
                } else {
                    Some(colors.background_modifier_hover)
                };
                button::Style {
                    background: background.map(Into::into),
                    border: border::rounded(TOOLBAR_ITEM_RADIUS),
                    ..button::Style::default()
                }
            })
            .on_press(on_press);
        bar = bar.push(tooltip_for(item, tool.label(), Position::Top));
    }
    Some(
        container(bar)
            .padding(TOOLBAR_PADDING)
            .style(|theme: &Theme| {
                let colors = theme.colors();
                container::Style {
                    background: Some(colors.background_tertiary.into()),
                    border: border::rounded(TOOLBAR_RADIUS)
                        .width(1)
                        .color(colors.background_modifier_accent),
                    ..container::Style::default()
                }
            })
            .into(),
    )
}

/// `content` dimmed under "This attachment has expired" (`.expiredOverlay`: 70 %
/// `--background-primary`, `--text-secondary` at 0.9 rem).
pub fn expired_over<'a>(content: Element<'a, Message>) -> Element<'a, Message> {
    let overlay = container(
        text(EXPIRED_TEXT)
            .size(14.4)
            .align_x(Alignment::Center)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_secondary),
            }),
    )
    .center(Length::Fill)
    .padding(12)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_primary.scale_alpha(0.7).into()),
        border: border::rounded(RADIUS),
        ..container::Style::default()
    });
    stack![content, overlay].into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_never_grows_and_keeps_the_ratio() {
        assert_eq!(fit(100, 50, 550, 350), (100, 50));
        assert_eq!(fit(1100, 100, 550, 350), (550, 50));
        assert_eq!(fit(100, 1000, 550, 350), (35, 350));
        assert_eq!(fit(u32::MAX, 1, 550, 350), (550, 1));
    }

    #[test]
    fn single_pictures_fit_the_550_by_350_box_whole() {
        // #1563's tall picture, a wide one, a square one.
        assert_eq!(fit(700, 1001, MAX_WIDTH, MAX_HEIGHT), (245, 350));
        assert_eq!(fit(1920, 640, MAX_WIDTH, MAX_HEIGHT), (550, 183));
        assert_eq!(fit(800, 800, MAX_WIDTH, MAX_HEIGHT), (350, 350));
        // Missing dimensions count as 1 × 1 (such an attachment is a file card).
        assert_eq!(fit(0, 0, MAX_WIDTH, MAX_HEIGHT), (1, 1));
    }

    /// A media item of `natural` size laid out in `layout`.
    fn media(natural: Option<(u32, u32)>, layout: (u32, u32)) -> Media {
        let mut json = serde_json::json!({
            "id": "2",
            "filename": "picture.png",
            "content_type": "image/png",
            "proxy_url": "https://media.example/attachments/1/2/picture.png",
        });
        if let Some((width, height)) = natural {
            json["width"] = width.into();
            json["height"] = height.into();
        }
        let attachment: Attachment = serde_json::from_value(json).expect("attachment");
        Media {
            message_id: Snowflake(1),
            attachment_id: attachment.id,
            index: 0,
            kind: MediaKind::Image,
            width: layout.0,
            height: layout.1,
            url: String::new(),
            filename: attachment.filename.clone(),
            alt: None,
            hidden: false,
            expired: false,
            download: None,
            delete: false,
            favorite: None,
            attachment,
        }
    }

    fn size_of(url: &Url) -> Option<(u32, u32)> {
        let get = |name: &str| {
            url.query_pairs()
                .find(|(key, _)| key == name)
                .and_then(|(_, value)| value.parse::<u32>().ok())
        };
        get("width").zip(get("height"))
    }

    #[test]
    fn a_single_picture_is_asked_for_at_its_own_aspect() {
        // The tall picture of #1563 used to be asked for at 512 × 1024 (a 0.5 aspect), which
        // the proxy cropped at the sides; the box then cropped the top and the bottom.
        let tall = media(Some((700, 1001)), (245, 350));
        assert_eq!(request_box(&tall), (245.0, 350.0));
        let url = picture_url(&tall, false).expect("url");
        assert_eq!(size_of(&url), Some((448, 640)), "{url}");
        let wide = media(Some((3000, 1000)), (550, 183));
        let (width, height) = size_of(&picture_url(&wide, false).expect("url")).expect("sized");
        assert!(
            (f64::from(width) / f64::from(height) - 3.0).abs() < 0.03,
            "{width} × {height}"
        );
        // A small picture is asked for as it is.
        let small = media(Some((300, 200)), (300, 200));
        assert_eq!(size_of(&picture_url(&small, false).expect("url")), None);
    }

    #[test]
    fn a_tile_is_asked_for_at_its_cover_box() {
        // A wide picture in a square tile: the tile's height at the picture's aspect.
        let wide = media(Some((2000, 1000)), (273, 273));
        assert_eq!(request_box(&wide), (546.0, 273.0));
        let (width, height) = size_of(&picture_url(&wide, false).expect("url")).expect("sized");
        assert_eq!(width, 2 * height);
        // A tall one: the tile itself (the proxy crops it to the tile, which the tile shows).
        let tall = media(Some((1000, 2000)), (273, 273));
        assert_eq!(request_box(&tall), (273.0, 273.0));
        // Without dimensions: the tile.
        assert_eq!(request_box(&media(None, (273, 273))), (273.0, 273.0));
    }

    #[test]
    fn a_single_picture_is_never_cropped() {
        // The decoded picture has the box's aspect (to the rounding): it covers the box.
        assert_eq!(whole_fit(245.0, 350.0, Some((448, 640))), ContentFit::Cover);
        assert_eq!(
            whole_fit(245.0, 350.0, Some((700, 1001))),
            ContentFit::Cover
        );
        assert_eq!(
            whole_fit(550.0, 183.0, Some((3000, 1000))),
            ContentFit::Cover
        );
        // A payload size that disagrees with the decoded picture: shown whole.
        assert_eq!(
            whole_fit(245.0, 350.0, Some((512, 1024))),
            ContentFit::Contain
        );
        assert_eq!(
            whole_fit(350.0, 350.0, Some((700, 1001))),
            ContentFit::Contain
        );
        assert_eq!(
            whole_fit(550.0, 183.0, Some((1000, 1000))),
            ContentFit::Contain
        );
        // Nothing decoded yet (the placeholder): it covers.
        assert_eq!(whole_fit(245.0, 350.0, None), ContentFit::Cover);
        assert_eq!(whole_fit(245.0, 350.0, Some((0, 0))), ContentFit::Cover);
    }

    #[test]
    fn decoded_sizes_come_from_rgba_handles() {
        let handle = Handle::from_rgba(3, 5, vec![0; 3 * 5 * 4]);
        assert_eq!(decoded_size(&handle), Some((3, 5)));
        assert_eq!(decoded_size(&Handle::from_path("picture.png")), None);
    }
}

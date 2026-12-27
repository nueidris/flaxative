//! The media of an embed: which picture an embed shows, at what size, and how it is drawn
//! (`fork:fluxer_app/src/features/channel/components/embeds/ChannelEmbed.tsx` for media-only
//! embeds, `channel_embed/EmbedMediaRenderer.tsx` for the media of a card, `media/Embed*.tsx`).
//!
//! Sizes follow `MediaDimensionConfig.ts`: embed media fits 400 × 300, a tall video 400 × 450
//! ([`fit`] is `fitMediaWithinBounds`). Videos and GIFVs play in the client
//! ([`video_view`], Text chat 67): a video is its poster with "Play video", then the player;
//! a GIFV its poster, then its muted looping player while in view. Without the players (and
//! for YouTube) a video's poster opens the embed in the browser. Divergence (spec §15): audio
//! is a card that opens the clip in the browser.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Duration;

use flaxative_core::media_urls::embed_proxy;
use fluxer_proto::EmbedType;
use fluxer_proto::models::{AttachmentFlags, Embed, EmbedMedia};
use iced::widget::image::Handle;
use iced::widget::text::LineHeight;
use iced::widget::{button, center, column, container, image, row, space, stack, svg, text};
use iced::{Background, Border, Color, ContentFit, Fill, Length, Pixels, border};
use url::Url;

use super::embed::Message;
use super::youtube;
use crate::Element;
use crate::images::{Images, placeholder_from_thumbhash};
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::palette;

/// `EMBED_MAX_WIDTH`.
pub const EMBED_MAX_WIDTH: u32 = 400;
/// `EMBED_MAX_HEIGHT`.
pub const EMBED_MAX_HEIGHT: u32 = 300;
/// `EMBED_TALL_MAX_HEIGHT`: a video taller than wide.
pub const EMBED_TALL_MAX_HEIGHT: u32 = 450;
/// The audio card's width (`EmbedAudio.module.css`: the media frame's 25 rem cap).
const AUDIO_WIDTH: f32 = 400.0;
/// `--radius-sm`: media corners.
const MEDIA_RADIUS: f32 = 4.0;
/// Images are asked for at twice their layout size, for high-density screens.
const PIXEL_RATIO: u32 = 2;
/// How many decoded placeholders are kept.
const PLACEHOLDER_CACHE: usize = 256;

/// How an embed's media is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    /// An animated image (GIF, or a proxy-flagged animated image).
    Gif,
    /// A short looping video (Tenor, Giphy): its animated thumbnail.
    Gifv,
    /// A video: the poster and a play button.
    Video,
    /// An audio clip: a card.
    Audio,
    /// A YouTube video: the poster with "Play" and "Open in new tab".
    YouTube,
}

/// The media an embed shows.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaModel<'e> {
    pub kind: MediaKind,
    /// The picture drawn (the image, the poster); `None` for audio and a video without a
    /// usable thumbnail.
    pub picture: Option<&'e EmbedMedia>,
    /// The layout size in logical pixels.
    pub width: u32,
    pub height: u32,
    /// The picture is animated: the proxy's animated variant is drawn when GIFs play.
    pub animated: bool,
    /// What a click on a video, YouTube poster or audio card opens.
    pub open: Option<String>,
    /// The embed's title (audio card, poster alt text).
    pub title: Option<String>,
    /// Seconds, for the audio card.
    pub duration: Option<f64>,
}

/// `fitMediaWithinBounds` (`DimensionUtils.ts:43-61`) after `normalizeDimensions`: scales
/// `width` × `height` down to `max_width`, then to `max_height`, never up; a zero size counts
/// as 1. The result is at least 1 × 1.
#[must_use]
pub fn fit(width: u32, height: u32, max_width: u32, max_height: u32) -> (u32, u32) {
    let (width, height) = (f64::from(width.max(1)), f64::from(height.max(1)));
    let (max_width, max_height) = (f64::from(max_width.max(1)), f64::from(max_height.max(1)));
    if width == max_width && height == max_height {
        return (to_u32(width), to_u32(height));
    }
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

/// A non-negative finite `f64` of at most `u32::MAX` as a `u32`.
fn to_u32(value: f64) -> u32 {
    if value.is_finite() && value > 0.0 {
        // Clamped to the range of u32 first.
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

/// `isValidMedia`: a proxy URL and both dimensions.
#[must_use]
pub fn valid(media: Option<&EmbedMedia>) -> Option<&EmbedMedia> {
    flaxative_core::chat::media::valid_embed_media(media)
}

fn has_flag(media: &EmbedMedia, flag: AttachmentFlags) -> bool {
    AttachmentFlags::from_bits_retain(media.flags).contains(flag)
}

/// `isAnimatedEmbedMedia`: a GIF or a proxy-flagged animated image.
fn is_animated(media: &EmbedMedia) -> bool {
    media.content_type.as_deref() == Some("image/gif")
        || has_flag(media, AttachmentFlags::IS_ANIMATED)
}

/// The original's `isGif`: a GIF by type or by file name.
fn is_gif(media: &EmbedMedia) -> bool {
    media.content_type.as_deref() == Some("image/gif")
        || media.url.to_ascii_lowercase().ends_with(".gif")
}

/// `isMediaMatureContent`: flagged explicit by the proxy.
#[must_use]
pub fn is_mature(media: &EmbedMedia) -> bool {
    has_flag(media, AttachmentFlags::CONTAINS_EXPLICIT_MEDIA)
}

/// The fitted size of `media` in the embed bounds; tall bounds for a video taller than wide.
fn size(media: &EmbedMedia, video: bool) -> (u32, u32) {
    let (width, height) = (media.width.unwrap_or(0), media.height.unwrap_or(0));
    let max_height = if video && height > width {
        EMBED_TALL_MAX_HEIGHT
    } else {
        EMBED_MAX_HEIGHT
    };
    fit(width, height, EMBED_MAX_WIDTH, max_height)
}

fn picture<'e>(kind: MediaKind, media: &'e EmbedMedia, animated: bool) -> MediaModel<'e> {
    let (width, height) = size(media, false);
    MediaModel {
        kind,
        picture: Some(media),
        width,
        height,
        animated,
        open: None,
        title: None,
        duration: None,
    }
}

/// An image or a GIF, as `EmbedMediaRenderer` and the media-only path choose between them.
fn image_or_gif(media: &EmbedMedia) -> MediaModel<'_> {
    if is_gif(media) {
        picture(MediaKind::Gif, media, true)
    } else {
        picture(MediaKind::Image, media, is_animated(media))
    }
}

/// A video: its size, with the thumbnail (when usable) as the poster.
fn video<'e>(embed: &'e Embed, video: &'e EmbedMedia, kind: MediaKind) -> MediaModel<'e> {
    let (width, height) = size(video, true);
    MediaModel {
        kind,
        picture: valid(embed.thumbnail.as_ref()),
        width,
        height,
        animated: false,
        open: embed.url.clone().or_else(|| Some(video.url.clone())),
        title: embed.title.clone(),
        duration: video.duration,
    }
}

/// The media of an embed without rich content (`ChannelEmbed.tsx:190-349`); `None` when it
/// has none the original would draw.
#[must_use]
pub fn media_only(embed: &Embed) -> Option<MediaModel<'_>> {
    if embed.r#type == EmbedType::Audio
        && let Some(audio) = embed
            .audio
            .as_ref()
            .filter(|audio| audio.proxy_url.is_some())
    {
        return Some(MediaModel {
            kind: MediaKind::Audio,
            picture: None,
            width: 0,
            height: 0,
            animated: false,
            open: embed.url.clone().or_else(|| Some(audio.url.clone())),
            title: embed.title.clone(),
            duration: audio.duration,
        });
    }
    if embed.r#type == EmbedType::Video
        && let Some(clip) = valid(embed.video.as_ref())
    {
        let kind = if youtube::is_youtube(embed) {
            MediaKind::YouTube
        } else {
            MediaKind::Video
        };
        return Some(video(embed, clip, kind));
    }
    let thumbnail = valid(embed.thumbnail.as_ref());
    if embed.r#type == EmbedType::Image
        && let Some(thumbnail) =
            thumbnail.filter(|media| has_flag(media, AttachmentFlags::IS_ANIMATED))
    {
        return Some(picture(MediaKind::Gif, thumbnail, true));
    }
    if embed.r#type == EmbedType::Gifv
        && let (Some(clip), Some(thumbnail), Some(_)) =
            (valid(embed.video.as_ref()), thumbnail, embed.url.as_ref())
    {
        let (width, height) = size(clip, false);
        return Some(MediaModel {
            kind: MediaKind::Gifv,
            picture: Some(thumbnail),
            width,
            height,
            animated: true,
            open: embed.url.clone(),
            title: None,
            duration: None,
        });
    }
    thumbnail.map(image_or_gif)
}

/// The large media of a card (`EmbedMediaRenderer.tsx`): YouTube, a video, the image, else
/// the thumbnail.
#[must_use]
pub fn card_media(embed: &Embed) -> Option<MediaModel<'_>> {
    if let Some(clip) = valid(embed.video.as_ref()) {
        let kind = if youtube::is_youtube(embed) {
            MediaKind::YouTube
        } else {
            MediaKind::Video
        };
        return Some(video(embed, clip, kind));
    }
    valid(embed.image.as_ref())
        .or_else(|| valid(embed.thumbnail.as_ref()))
        .map(image_or_gif)
}

/// The proxy URL of `media` drawn at `width` × `height`, still or animated.
#[must_use]
pub fn picture_url(media: &EmbedMedia, width: u32, height: u32, animated: bool) -> Option<Url> {
    embed_proxy(
        media,
        width.saturating_mul(PIXEL_RATIO),
        height.saturating_mul(PIXEL_RATIO),
        animated,
    )
}

/// The URLs a media model draws: the still picture, and the animated variant when it has one.
#[must_use]
pub fn wanted(model: &MediaModel<'_>) -> (Option<Url>, Option<Url>) {
    let Some(media) = model.picture else {
        return (None, None);
    };
    let still = picture_url(media, model.width, model.height, false);
    let animated = model
        .animated
        .then(|| picture_url(media, model.width, model.height, true))
        .flatten();
    (still, animated)
}

/// The decoded placeholder of a thumbhash, kept so that its handle (and texture) is made once.
fn placeholder(hash: &str) -> Option<Handle> {
    thread_local! {
        static CACHE: RefCell<HashMap<String, Option<Handle>>> = RefCell::new(HashMap::new());
    }
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(handle) = cache.get(hash) {
            return handle.clone();
        }
        if cache.len() >= PLACEHOLDER_CACHE {
            cache.clear();
        }
        let handle = placeholder_from_thumbhash(hash)
            .map(|image| Handle::from_rgba(image.width(), image.height(), image.into_raw()));
        cache.insert(hash.to_owned(), handle.clone());
        handle
    })
}

/// What [`view`] draws images with.
#[derive(Clone, Copy)]
pub struct Pictures<'c> {
    pub images: Option<&'c Images>,
    /// The animation clock.
    pub elapsed: Duration,
    /// GIFs play ("Automatically play GIFs").
    pub autoplay: bool,
}

impl Pictures<'_> {
    /// The handle to draw for a picture at a size: the animated variant when it plays and has
    /// loaded, else the still one, else the thumbhash placeholder.
    pub(super) fn handle(
        &self,
        media: &EmbedMedia,
        width: u32,
        height: u32,
        animated: bool,
    ) -> Option<Handle> {
        let loaded = |animate: bool| {
            let url = picture_url(media, width, height, animate)?;
            let picture = self.images?.picture(&url)?;
            Some(picture.frame_at(self.elapsed).clone())
        };
        (if animated && self.autoplay {
            loaded(true)
        } else {
            None
        })
        .or_else(|| loaded(false))
        .or_else(|| media.placeholder.as_deref().and_then(placeholder))
    }

    /// An icon (author, footer) from its proxy URL, `size` logical pixels square.
    pub(super) fn icon(&self, proxy_url: &str, size: u32) -> Option<Handle> {
        let url = icon_url(proxy_url, size)?;
        Some(self.images?.picture(&url)?.first().clone())
    }
}

/// An author or footer icon's URL: the proxy's still WebP at `size` (`resolveEmbedIconSrc`).
#[must_use]
pub fn icon_url(proxy_url: &str, size: u32) -> Option<Url> {
    let media = EmbedMedia {
        url: proxy_url.to_owned(),
        proxy_url: Some(proxy_url.to_owned()),
        ..EmbedMedia::default()
    };
    picture_url(&media, size, size, false)
}

/// A picture `width` × `height` with rounded corners, or the empty media box while nothing
/// has loaded.
pub(super) fn frame<'a>(handle: Option<Handle>, width: f32, height: f32) -> Element<'a, Message> {
    match handle {
        Some(handle) => image(handle)
            .width(width)
            .height(height)
            .content_fit(ContentFit::Cover)
            .border_radius(crate::theme::view_corner(MEDIA_RADIUS))
            .into(),
        None => container(space())
            .width(width)
            .height(height)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().background_secondary.into()),
                border: border::rounded(MEDIA_RADIUS),
                ..container::Style::default()
            })
            .into(),
    }
}

/// Draws the media.
pub fn view<'a>(model: &MediaModel<'_>, pictures: &Pictures<'_>) -> Element<'a, Message> {
    let (width, height) = (model.width, model.height);
    let handle = model
        .picture
        .and_then(|media| pictures.handle(media, width, height, model.animated));
    #[expect(clippy::cast_precision_loss, reason = "sizes are far below 2^24")]
    let (w, h) = (width as f32, height as f32);
    match model.kind {
        MediaKind::Image | MediaKind::Gif | MediaKind::Gifv => frame(handle, w, h),
        MediaKind::YouTube => youtube::view(handle, w, h, model.open.clone()),
        MediaKind::Video => {
            let play = model.open.clone().map(Message::OpenUrl);
            stack![
                frame(handle, w, h),
                center(overlay_button(IconName::Play, play))
            ]
            .width(w)
            .height(h)
            .into()
        }
        MediaKind::Audio => audio(model),
    }
}

/// A video or GIFV embed with its player (`inline`): the poster until it plays.
pub fn video_view<'a>(
    model: &MediaModel<'_>,
    pictures: &Pictures<'_>,
    inline: &crate::widgets::video_player::Inline,
) -> Element<'a, Message> {
    let (width, height) = (model.width, model.height);
    let poster = model
        .picture
        .and_then(|media| pictures.handle(media, width, height, false));
    #[expect(clippy::cast_precision_loss, reason = "sizes are far below 2^24")]
    let size = iced::Size::new(width as f32, height as f32);
    crate::widgets::video_player::inline_view(inline, poster.as_ref(), size, model.open.clone())
        .map(Message::Video)
}

/// The round dark play button over a poster (`MediaButtons.tsx`, `OverlayPlayButton`).
pub(super) fn overlay_button<'a>(
    icon: IconName,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let glyph = svg(icons::svg(icon))
        .width(18)
        .height(18)
        .style(|_: &Theme, _| svg::Style {
            color: Some(palette::on_dark(0.9)),
        });
    button(center(glyph).width(32).height(32))
        .padding(0)
        .style(|_: &Theme, status| button::Style {
            background: Some(Background::Color(match status {
                button::Status::Hovered | button::Status::Pressed => palette::on_dark(0.12),
                button::Status::Active | button::Status::Disabled => Color::TRANSPARENT,
            })),
            border: border::rounded(10),
            ..button::Style::default()
        })
        .on_press_maybe(on_press)
        .into()
}

/// The group the overlay buttons sit in (`EmbedYouTube.module.css`, `.buttonGroup`).
pub(super) fn button_group<'a>(buttons: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    container(row(buttons).spacing(1))
        .padding(3)
        .style(|_: &Theme| container::Style {
            background: Some(palette::VIDEO_BUTTON_GROUP.into()),
            border: Border {
                color: palette::on_dark(0.12),
                width: 1.0,
                radius: 14.0.into(),
            },
            ..container::Style::default()
        })
        .into()
}

/// "m:ss" of a duration in seconds; nothing for one that is not a finite positive number.
#[must_use]
pub fn duration_label(seconds: Option<f64>) -> Option<String> {
    let seconds = seconds.filter(|s| s.is_finite() && *s > 0.0)?;
    let total = to_u32(seconds.round());
    Some(format!("{}:{:02}", total / 60, total % 60))
}

/// The audio card: a music icon, the title and the duration; a click opens the clip.
fn audio<'a>(model: &MediaModel<'_>) -> Element<'a, Message> {
    let glyph = svg(icons::svg(IconName::MusicNotes))
        .width(24)
        .height(24)
        .style(|theme: &Theme, _| svg::Style {
            color: Some(theme.colors().text_tertiary),
        });
    let title = text(model.title.clone().unwrap_or_else(|| "Audio".to_owned()))
        .size(14)
        .line_height(LineHeight::Absolute(Pixels(18.0)))
        .font(FONT_SANS_SEMIBOLD)
        .wrapping(text::Wrapping::None)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_link),
        });
    let mut details = column![title].spacing(2);
    if let Some(duration) = duration_label(model.duration) {
        details = details.push(
            text(duration)
                .size(12)
                .line_height(LineHeight::Absolute(Pixels(16.0)))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_tertiary),
                }),
        );
    }
    let card = container(
        row![glyph, details]
            .spacing(12)
            .align_y(iced::Center)
            .width(Fill),
    )
    .padding(12)
    .width(Length::Fixed(AUDIO_WIDTH))
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_primary.into()),
        border: Border {
            color: theme.colors().background_modifier_accent,
            width: 1.0,
            radius: 8.0.into(),
        },
        ..container::Style::default()
    });
    button(card)
        .padding(0)
        .style(|_: &Theme, _| button::Style::default())
        .on_press_maybe(model.open.clone().map(Message::OpenUrl))
        .into()
}

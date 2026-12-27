//! A post card (`ForumPostCard.tsx`; `Forum.module.css` `.card`, `.cardGrid`, `.cardHeader`,
//! `.cardTitle`, `.cardPreview`, `.cardFooter`, `.cardThumb`, `.cardMedia`, `.reaction`,
//! `.newBadge`): the pin, "New" and up to three tag pills then "+N"; the title (brighter when
//! unread); "**author:** preview" on two lines; the default reaction, the message count, the
//! unread label and the last activity. Gallery cards have the starter's picture in a 4:3 area
//! on top (`ChatCircle` without one), list cards a 6 rem thumbnail on the right; `Play` over
//! videos. A click opens the post, a right click its menu.
//!
//! Beyond the original (#620): the starter's other reactions as the message's reaction pills
//! (`reactions::pill_button`) on one line above the footer, "+N" for those that do not fit; a
//! click on one toggles the user's reaction as it does under the message.
//!
//! Also beyond the original (#780): an archived post's card says so, with `Archive` and
//! "Archived" at the end of its footer in `--text-tertiary`, and its title one step quieter
//! (`--text-primary-muted`, [`title_color_of`]), in the list and the gallery alike.

use flaxative_core::App;
use flaxative_core::chat::forums::{PostPreview, UnreadLabel};
use flaxative_core::selectors::PostCardModel;
use flaxative_core::theme_css::{Part, States};
use fluxer_proto::Snowflake;
use iced::widget::text::Wrapping;
use iced::widget::{Row, button, column, container, image, row, stack, text};
use iced::{Center, Color, ContentFit, Fill, Padding, Pixels, border};
use time::UtcOffset;
use url::Url;

use super::{Message, glyph, tags};
use crate::Element;
use crate::screens::main::media;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_BOLD, FONT_SANS_SEMIBOLD};
use crate::theme::icons::IconName;
use crate::theme::{palette, skin};
use crate::widgets::message_content::reactions::{
    self, PILL_HEIGHT, PILL_SPACING, Surface, from_reaction, pill_width, to_widget_emoji,
};
use crate::widgets::panel::moving;
use crate::widgets::{emoji, emoji_text};

/// `NEW_BADGE_DESCRIPTOR`.
pub const NEW_BADGE: &str = "New";
/// `ORIGINAL_MESSAGE_DELETED_DESCRIPTOR`.
pub const DELETED: &str = "Original message was deleted";
/// `HAS_UNREAD_MESSAGES_DESCRIPTOR`.
pub const NEW_MESSAGES: &str = "New messages";
/// The footer's mark of an archived post (#780).
pub const ARCHIVED: &str = "Archived";

/// `LIST_THUMBNAIL_SIZE`: the box a list card's thumbnail is fitted in.
pub const LIST_THUMBNAIL: u32 = 96;
/// `GRID_THUMBNAIL_SIZE`: a gallery card's.
pub const GRID_THUMBNAIL: u32 = 480;
/// `.reaction .emoji { width: 1.25rem }`.
pub const REACTION_EMOJI: f32 = 20.0;

/// `.card { padding: 0.75rem; gap: 0.75rem; border-radius: 0.5rem }`.
const PADDING: f32 = 12.0;
const GAP: f32 = 12.0;
const RADIUS: f32 = 8.0;
/// `.cardBody { gap: 0.375rem }`, `.cardHeader { gap: 0.375rem }`.
const BODY_GAP: f32 = 6.0;
/// `.cardFooter { gap: 0.5rem; font-size: 0.8125rem }`.
const FOOTER_GAP: f32 = 8.0;
const FOOTER_SIZE: f32 = 13.0;
const FOOTER_LINE: f32 = 18.0;
/// `.cardThumb { width: 6rem; height: 6rem; border-radius: 0.375rem }`.
const THUMB: f32 = 96.0;
const THUMB_RADIUS: f32 = 6.0;
/// `.cardPreview { font-size: 0.875rem }`, two lines, cut with an ellipsis.
const PREVIEW_SIZE: f32 = 14.0;
const PREVIEW_LINE: f32 = 20.0;

/// "+N" after the third tag pill.
#[must_use]
pub fn extra_label(extra: usize) -> Option<String> {
    (extra > 0).then(|| format!("+{extra}"))
}

/// `MESSAGE_COUNT_DESCRIPTOR`: "1 message", "{n} messages".
#[must_use]
pub fn count_label(count: u32) -> String {
    if count == 1 {
        "1 message".to_owned()
    } else {
        format!("{count} messages")
    }
}

/// `UNREAD_MESSAGES_DESCRIPTOR` / `HAS_UNREAD_MESSAGES_DESCRIPTOR`.
#[must_use]
pub fn unread_text(label: UnreadLabel) -> String {
    match label {
        UnreadLabel::Count(1) => "1 new message".to_owned(),
        UnreadLabel::Count(count) => format!("{count} new messages"),
        UnreadLabel::Some => NEW_MESSAGES.to_owned(),
    }
}

/// `.cardTitle`: `--text-secondary`, `--text-primary` on an unread card.
#[must_use]
pub fn title_color(theme: &Theme, unread: bool) -> Color {
    if unread {
        theme.colors().text_primary
    } else {
        theme.colors().text_secondary
    }
}

/// The title's colour on a card (#780): an archived post's is `--text-primary-muted`, one
/// step under the others' ([`title_color`]).
#[must_use]
pub fn title_color_of(theme: &Theme, unread: bool, archived: bool) -> Color {
    if archived {
        theme.colors().text_primary_muted
    } else {
        title_color(theme, unread)
    }
}

/// The preview line: the author's "name: " (when the starter is there) and the text;
/// `None` while the starter is not known.
#[must_use]
pub fn preview_parts(model: &PostCardModel) -> Option<(Option<String>, String)> {
    match &model.preview {
        PostPreview::Loading => None,
        PostPreview::Deleted => Some((None, DELETED.to_owned())),
        PostPreview::Text(text) => Some((
            model.author.as_ref().map(|author| format!("{author}: ")),
            text.clone(),
        )),
    }
}

/// The picture of the card's media through the proxy: fitted inside 96 px for a list card,
/// 480 px for a gallery card (`buildFitInsideMediaProxyURL`); a video's poster.
#[must_use]
pub fn media_url(model: &PostCardModel, grid: bool) -> Option<Url> {
    let media = model.media.as_ref()?;
    let size = if grid { GRID_THUMBNAIL } else { LIST_THUMBNAIL };
    flaxative_core::media_urls::attachment_proxy(&media.attachment, size, size, false)
}

/// `Play` over a gallery card's video (`<PlayIcon size={20} weight="fill">`).
pub const GALLERY_PLAY: f32 = 20.0;
/// `Play` over a list card's video thumbnail (`<PlayIcon size={16} weight="fill">`).
pub const LIST_PLAY: f32 = 16.0;

/// The size of the `Play` icon over the card's media when it is a video (`.cardMediaPlay`):
/// [`GALLERY_PLAY`] on a gallery card, [`LIST_PLAY`] on a list card's thumbnail; `None`
/// for a picture or no media.
#[must_use]
pub fn play_icon(model: &PostCardModel, grid: bool) -> Option<f32> {
    model
        .media
        .as_ref()
        .filter(|media| media.video)
        .map(|_| if grid { GALLERY_PLAY } else { LIST_PLAY })
}

/// Whether a gallery card shows the `ChatCircle` placeholder in its media area
/// (`.cardMediaPlaceholder`): its starter has no picture or video to show.
#[must_use]
pub fn media_placeholder(model: &PostCardModel) -> bool {
    model.media.is_none()
}

/// "+N" after the reaction pills that fit.
#[must_use]
pub fn more_reactions_label(hidden: usize) -> Option<String> {
    (hidden > 0).then(|| format!("+{hidden}"))
}

/// The width of the "+N" chip of `hidden` reactions: the border, its padding and 14 px
/// semibold characters (at most 9 px wide).
#[must_use]
pub fn more_reactions_width(hidden: usize) -> f32 {
    let chars = more_reactions_label(hidden).map_or(0, |label| label.chars().count());
    2.0 + 2.0 * MORE_PADDING + 9.0 * u16::try_from(chars).map_or(20.0, f32::from)
}

/// The "+N" chip's side padding.
const MORE_PADDING: f32 = 6.0;

/// How many of the reaction pills of `counts` fit on one line `available` wide, with the
/// "+N" chip after them when some do not.
#[must_use]
pub fn fitting_reactions(counts: &[u32], available: f32) -> usize {
    let widths: Vec<f32> = counts
        .iter()
        .map(|count| pill_width(*count) + PILL_SPACING)
        .collect();
    if widths.iter().sum::<f32>() <= available {
        return counts.len();
    }
    let mut used = 0.0;
    let mut shown = 0;
    for width in &widths {
        if used + width + more_reactions_width(counts.len() - shown - 1) > available {
            break;
        }
        used += width;
        shown += 1;
    }
    shown
}

/// The width the body of a card has for its lines: a gallery card's `width` without its
/// padding; a list card's also without the thumbnail when it has media.
#[must_use]
pub fn body_width(model: &PostCardModel, width: f32, grid: bool) -> f32 {
    let thumb = if !grid && model.media.is_some() {
        THUMB + GAP
    } else {
        0.0
    };
    (width - 2.0 * PADDING - thumb).max(0.0)
}

/// The relative time of the card's last activity (`getRelativeDateString`), in the
/// account's time and date formats.
#[must_use]
pub fn time_label(
    model: &PostCardModel,
    now_unix: i64,
    utc_offset: UtcOffset,
    settings: flaxative_core::time::TimeSettings,
) -> String {
    crate::widgets::message_content::embed::footer_time(
        &model.last_activity.timestamp(),
        now_unix,
        utc_offset,
        settings,
    )
}

/// The card of `post`, `width` wide; `grid` is the gallery card's width, `None` for a list
/// card. `clock` is the time now and the user's offset, for the last activity.
pub fn view<'a>(
    app: &'a App,
    post: Snowflake,
    model: &PostCardModel,
    (grid, width): (Option<f32>, f32),
    media: Option<&'a media::State>,
    clock: (i64, UtcOffset),
) -> Element<'a, Message> {
    let unread = model.unread.is_some();
    let archived = model.archived;
    let lines = body_width(model, grid.unwrap_or(width), grid.is_some());
    let body = body(app, post, model, media, clock, (unread, archived, lines));
    let picture = |grid: bool| {
        media_url(model, grid).and_then(|url| media.and_then(|media| media.images.get(&url)))
    };
    let content: Element<'a, Message> = match grid {
        Some(width) => {
            let height = width * 3.0 / 4.0;
            let area: Element<'a, Message> = match picture(true) {
                Some(handle) => image(handle.clone())
                    .width(Fill)
                    .height(Fill)
                    .content_fit(ContentFit::Cover)
                    .into(),
                None => container(glyph(IconName::ChatCircle, 32.0, |theme: &Theme| {
                    theme.colors().text_tertiary
                }))
                .center(Fill)
                .into(),
            };
            let area = media_box(area, play_icon(model, true), width, height, 0.0);
            column![area, container(body).padding(PADDING).width(Fill)].into()
        }
        None => {
            let mut line = Row::new().spacing(GAP).push(container(body).width(Fill));
            if let Some(handle) = picture(false) {
                let thumb = image(handle.clone())
                    .width(Fill)
                    .height(Fill)
                    .content_fit(ContentFit::Cover);
                line = line.push(media_box(
                    thumb.into(),
                    play_icon(model, false),
                    THUMB,
                    THUMB,
                    THUMB_RADIUS,
                ));
            }
            container(line).padding(PADDING).width(Fill).into()
        }
    };
    let open = model.open;
    let card = button(content)
        .padding(0)
        .width(Fill)
        .on_press(Message::Open(post))
        .style(move |theme: &Theme, status| {
            let colors = theme.colors();
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let background = if open {
                colors.background_modifier_selected
            } else if hovered {
                colors.background_modifier_hover
            } else {
                colors.background_secondary
            };
            let native = button::Style {
                background: Some(background.into()),
                text_color: colors.text_primary,
                border: border::rounded(RADIUS).width(1).color(if open {
                    colors.background_modifier_accent_focus
                } else {
                    Color::TRANSPARENT
                }),
                ..button::Style::default()
            };
            skin::dressed_button(
                theme,
                Part::ForumPost,
                skin::row_states(false, hovered),
                native,
            )
        });
    let card = container(moving(Part::ForumPost, States::NONE, card)).clip(true);
    crate::screens::main::message_actions::row_input(
        card.into(),
        move |position| Message::OpenMenu { post, position },
        None,
    )
}

/// `.cardMedia` / `.cardThumb`: the picture over `--background-tertiary`, `Play` over a
/// video.
fn media_box<'a>(
    content: Element<'a, Message>,
    play: Option<f32>,
    width: f32,
    height: f32,
    radius: f32,
) -> Element<'a, Message> {
    let mut layers = stack![content];
    if let Some(play) = play {
        // `.cardMediaPlay`: 0.5 rem padding on a 60 % black circle.
        layers = layers.push(
            container(
                container(glyph(IconName::Play, play, |theme: &Theme| {
                    theme.colors().text_on_dark
                }))
                .padding(8)
                .style(move |_: &Theme| container::Style {
                    background: Some(palette::scrim(0.6).into()),
                    border: border::rounded(play),
                    ..container::Style::default()
                }),
            )
            .center(Fill),
        );
    }
    container(layers)
        .width(width)
        .height(height)
        .clip(true)
        .style(move |theme: &Theme| container::Style {
            background: Some(theme.colors().background_tertiary.into()),
            border: border::rounded(radius),
            ..container::Style::default()
        })
        .into()
}

/// `.cardBody`: header row, title, preview, footer.
fn body<'a>(
    app: &'a App,
    post: Snowflake,
    model: &PostCardModel,
    media: Option<&'a media::State>,
    clock: (i64, UtcOffset),
    (unread, archived, lines): (bool, bool, f32),
) -> Element<'a, Message> {
    let mut body = column![].spacing(BODY_GAP).width(Fill);
    let images = super::emoji_images(app, media);
    let mut header = Row::new().spacing(BODY_GAP).align_y(Center);
    let mut header_empty = true;
    if model.pinned {
        header = header.push(glyph(IconName::PushPinSimple, 16.0, |theme: &Theme| {
            theme.colors().text_tertiary
        }));
        header_empty = false;
    }
    if model.new {
        header = header.push(new_badge());
        header_empty = false;
    }
    for tag in &model.tags {
        header = header.push(tags::pill::<Message>(tag, false, None, images));
        header_empty = false;
    }
    if let Some(extra) = extra_label(model.extra_tags) {
        header = header.push(
            container(
                text(extra)
                    .size(12)
                    .line_height(Pixels(20.0))
                    .font(FONT_SANS_SEMIBOLD),
            )
            .padding(Padding::from([1, 7]))
            .style(|theme: &Theme| {
                let colors = tags::pill_colors(theme, false, false);
                container::Style {
                    background: Some(colors.background.into()),
                    text_color: Some(colors.text),
                    border: border::rounded(16).width(1).color(colors.border),
                    ..container::Style::default()
                }
            }),
        );
    }
    if !header_empty || model.extra_tags > 0 {
        body = body.push(header.wrap().vertical_spacing(BODY_GAP));
    }
    body = body.push(
        container(
            emoji_text::name(&model.name, images.as_ref())
                .size(16.0)
                .line_height(22.0)
                .font(FONT_SANS_SEMIBOLD)
                .style(move |theme: &Theme| text::Style {
                    color: Some(title_color_of(theme, unread, archived)),
                }),
        )
        .width(Fill)
        .clip(true),
    );
    if let Some((author, preview)) = preview_parts(model) {
        // `.cardAuthor`: semibold `--text-primary` (of the view's theme, as the spans take a
        // colour and not a style).
        // `-webkit-line-clamp: 2`: the text cut with an ellipsis on the second line (#666).
        let preview = preview.replace('\n', " ");
        let preview = crate::widgets::inline_flow::clamp_lines(
            &[
                (author.as_deref().unwrap_or(""), FONT_SANS_SEMIBOLD),
                (&preview, crate::theme::fonts::FONT_SANS),
            ],
            PREVIEW_SIZE,
            PREVIEW_LINE,
            lines,
            2,
        );
        let spans: Vec<iced::widget::text::Span<'a, (), iced::Font>> = author
            .map(|author| {
                iced::widget::span(author)
                    .font(FONT_SANS_SEMIBOLD)
                    .color(crate::theme::view_color(|colors| colors.text_primary))
            })
            .into_iter()
            .chain([iced::widget::span(preview)])
            .collect();
        body = body.push(
            container(
                iced::widget::rich_text(spans)
                    .wrapping(crate::theme::TEXT_WRAPPING)
                    .size(PREVIEW_SIZE)
                    .line_height(Pixels(PREVIEW_LINE)),
            )
            .max_height(2.0 * PREVIEW_LINE)
            .clip(true)
            .style(|theme: &Theme| container::Style {
                text_color: Some(theme.colors().text_secondary),
                ..container::Style::default()
            }),
        );
    }
    if reactions::visible(app)
        && let Some(pills) = reaction_pills(post, model, images, lines)
    {
        body = body.push(pills);
    }
    let time = flaxative_core::selectors::settings_pages::time_settings(app);
    body.push(footer(post, model, images, clock, time)).into()
}

/// The starter's reactions (#620): the message's pills, on one line, then "+N".
fn reaction_pills<'a>(
    post: Snowflake,
    model: &PostCardModel,
    images: Option<emoji::EmojiImages<'a>>,
    available: f32,
) -> Option<Element<'a, Message>> {
    if model.reactions.is_empty() {
        return None;
    }
    let counts: Vec<u32> = model.reactions.iter().map(|pill| pill.count).collect();
    let shown = fitting_reactions(&counts, available);
    let draw = reactions::Draw {
        images,
        animate: false,
        hovered: None,
    };
    let mut line = Row::new().align_y(Center);
    for pill in model.reactions.iter().take(shown) {
        let press = model
            .reactions_enabled
            .then(|| Message::ReactWith(post, pill.emoji.reaction_emoji()));
        line = line.push(
            container(reactions::pill_button(pill, draw, Surface::Card, press)).padding(Padding {
                right: PILL_SPACING,
                ..Padding::ZERO
            }),
        );
    }
    if let Some(more) = more_reactions_label(model.reactions.len() - shown) {
        line = line.push(
            container(
                text(more)
                    .size(14)
                    .line_height(Pixels(16.0))
                    .font(FONT_SANS_SEMIBOLD),
            )
            .center_y(PILL_HEIGHT)
            .padding(Padding::from([0.0, MORE_PADDING + 1.0]))
            .style(|theme: &Theme| {
                let colors = theme.colors();
                container::Style {
                    background: Some(colors.background_tertiary.into()),
                    text_color: Some(colors.text_tertiary),
                    border: border::rounded(8),
                    ..container::Style::default()
                }
            }),
        );
    }
    Some(container(line).width(Fill).clip(true).into())
}

/// `.newBadge`: `--status-danger`, 0.6875 rem bold uppercase, radius 0.25 rem.
fn new_badge<'a>() -> Element<'a, Message> {
    container(
        text(NEW_BADGE.to_uppercase())
            .size(11)
            .line_height(Pixels(18.0))
            .font(FONT_SANS_BOLD),
    )
    .padding(Padding::from([0, 6]))
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().status_danger.into()),
        text_color: Some(theme.colors().text_on_dark),
        border: border::rounded(4),
        ..container::Style::default()
    })
    .into()
}

/// `.cardFooter`: the default reaction, the count, the unread label, the dot and the time.
fn footer<'a>(
    post: Snowflake,
    model: &PostCardModel,
    images: Option<emoji::EmojiImages<'a>>,
    (now_unix, utc_offset): (i64, UtcOffset),
    time: flaxative_core::time::TimeSettings,
) -> Element<'a, Message> {
    let meta = |theme: &Theme| text::Style {
        color: Some(theme.colors().text_primary_muted),
    };
    let mut footer = Row::new().spacing(FOOTER_GAP).align_y(Center);
    if let Some(reaction) = &model.reaction {
        let emoji = to_widget_emoji(&from_reaction(&reaction.emoji));
        let glyph: Element<'a, Message> = match images {
            Some(images) => emoji::view(&emoji, REACTION_EMOJI, &images, false),
            None => match emoji {
                emoji::EmojiRef::Unicode(glyph) => text(glyph).size(REACTION_EMOJI * 0.8).into(),
                emoji::EmojiRef::Custom { .. } => iced::widget::space()
                    .width(REACTION_EMOJI)
                    .height(REACTION_EMOJI)
                    .into(),
            },
        };
        let mut content = row![container(glyph).padding(Padding::from([2, 0]))]
            .spacing(6)
            .align_y(Center);
        if reaction.count > 0 {
            content = content.push(
                text(reaction.count.to_string())
                    .size(14)
                    .line_height(Pixels(16.0))
                    .font(FONT_SANS_SEMIBOLD),
            );
        }
        let me = reaction.me;
        let mut pill =
            button(content)
                .padding(Padding::from([1, 5]))
                .style(move |theme: &Theme, status| {
                    let colors = theme.colors();
                    let hovered =
                        matches!(status, button::Status::Hovered | button::Status::Pressed);
                    let (background, border_color, text_color) = if me {
                        (
                            if hovered {
                                colors.brand_tint_hover
                            } else {
                                colors.brand_tint
                            },
                            colors.brand_tint_border,
                            colors.text_on_brand_tint,
                        )
                    } else if hovered {
                        (
                            colors.background_modifier_hover,
                            colors.background_modifier_accent,
                            colors.text_primary_muted,
                        )
                    } else {
                        (
                            colors.background_tertiary,
                            Color::TRANSPARENT,
                            colors.text_primary_muted,
                        )
                    };
                    button::Style {
                        background: Some(background.into()),
                        text_color,
                        border: border::rounded(8).width(1).color(border_color),
                        ..button::Style::default()
                    }
                });
        if reaction.enabled {
            pill = pill.on_press(Message::React(post));
        }
        footer = footer.push(pill);
    }
    footer = footer.push(
        row![
            glyph(IconName::ChatCircle, 14.0, |theme: &Theme| theme
                .colors()
                .text_primary_muted),
            text(count_label(model.message_count))
                .size(FOOTER_SIZE)
                .line_height(Pixels(FOOTER_LINE))
                .style(meta),
        ]
        .spacing(4)
        .align_y(Center),
    );
    if let Some(label) = model.unread {
        footer = footer.push(
            text(unread_text(label))
                .size(FOOTER_SIZE)
                .line_height(Pixels(FOOTER_LINE))
                .font(FONT_SANS_SEMIBOLD)
                .style(|theme: &Theme| text::Style {
                    color: Some(crate::theme::palette::brand_accent(theme)),
                }),
        );
    }
    footer = footer.push(
        row![
            container(iced::widget::space())
                .width(4)
                .height(4)
                .style(|theme: &Theme| container::Style {
                    background: Some(theme.colors().text_tertiary.into()),
                    border: border::rounded(2),
                    ..container::Style::default()
                }),
            text(time_label(model, now_unix, utc_offset, time))
                .size(FOOTER_SIZE)
                .line_height(Pixels(FOOTER_LINE))
                .wrapping(Wrapping::None)
                .style(meta),
        ]
        .spacing(4)
        .align_y(Center),
    );
    if model.archived {
        let tertiary = |theme: &Theme| theme.colors().text_tertiary;
        footer = footer.push(
            row![
                glyph(IconName::Archive, 14.0, tertiary),
                text(ARCHIVED)
                    .size(FOOTER_SIZE)
                    .line_height(Pixels(FOOTER_LINE))
                    .wrapping(Wrapping::None)
                    .style(move |theme: &Theme| text::Style {
                        color: Some(tertiary(theme)),
                    }),
            ]
            .spacing(4)
            .align_y(Center),
        );
    }
    footer.wrap().vertical_spacing(4).into()
}

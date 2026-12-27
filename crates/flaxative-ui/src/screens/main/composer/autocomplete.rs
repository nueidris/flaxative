//! The autocomplete popup over the composer (`Autocomplete.{tsx,module.css}`,
//! `AutocompleteItem.module.css`, `AutocompleteMention.tsx`, `AutocompleteEmoji.tsx`): the
//! sections of `selectors::composer`'s `AutocompleteModel` with their headings and dividers,
//! one row per result (a 24 px avatar for members, #211; a 1.5 rem emoji; a 2 rem sticker),
//! the selected row highlighted, at most 30.625 rem high.

use flaxative_core::chat::autocomplete::{
    AutocompleteItem, AutocompleteModel, AutocompleteSection, SectionKind,
};
use flaxative_core::theme_css::Part;
use flaxative_core::{App, Auth};
use fluxer_proto::Snowflake;
use iced::widget::{Column, button, container, image, row, scrollable, space, svg, text};
use iced::{Center, Color, Fill, Padding, Pixels, Shadow, Vector, border};
use url::Url;

use crate::Element;
use crate::screens::main::media;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::palette;
use crate::theme::skin::surface;
use crate::widgets::avatar;
use crate::widgets::emoji::{self, EmojiImages, EmojiRef};
use crate::widgets::glass::OnGlass as _;

/// `.scroller { max-height: 30.625rem }`.
pub const MAX_HEIGHT: f32 = 490.0;
/// `.scroller { padding: 0.5rem 0; gap: 0.25rem }`.
const SCROLLER_PADDING: f32 = 8.0;
const SCROLLER_GAP: f32 = 4.0;
/// `.button { padding: 0 0.375rem }`, `.container { padding: 0.5rem; border-radius: 0.5rem }`.
const ROW_INSET: f32 = 6.0;
const ROW_PADDING: f32 = 8.0;
const ROW_RADIUS: f32 = 8.0;
/// `.icon { margin-inline-end: 0.5rem }`.
const ICON_GAP: f32 = 8.0;
/// `StatusAwareAvatar size={24}` (#211).
pub const AVATAR_SIZE: f32 = 24.0;
/// `.emojiIcon`: 1.5 rem.
pub const EMOJI_SIZE: f32 = 24.0;
/// `.stickerIconWrapper`: 2 rem, radius 0.25 rem.
pub const STICKER_SIZE: f32 = 32.0;
/// `.name { font-size: 1rem; line-height: 1.25 }`.
const NAME_SIZE: f32 = 16.0;
/// `.description { font-size: 0.75rem; line-height: 1.33 }`.
const DESCRIPTION_SIZE: f32 = 12.0;
/// `.sectionHeading { padding: 0.25rem 0.75rem; font-size: 0.75rem }`.
const HEADING_SIZE: f32 = 12.0;
/// `.divider { margin: 0.25rem 0; height: 0.0625rem }`.
const DIVIDER_MARGIN: f32 = 4.0;

/// `AutocompleteMention.tsx:28-36`.
pub const EVERYONE_DESCRIPTION: &str = "Notify everyone who has permission to view this channel.";
pub const HERE_DESCRIPTION: &str =
    "Notify everyone online who has permission to view this channel.";
pub const ROLE_DESCRIPTION: &str =
    "Notify users with this role who have permission to view this channel.";
/// `AutocompleteEmoji.tsx:28`.
pub const DEFAULT_EMOJI_DESCRIPTION: &str = "Default emoji";

/// The heading over `section`, given the sections before it (`resolveAutocompleteHeading`):
/// the mention kinds share one heading (Members, else Roles, else Mentions).
#[must_use]
pub fn heading(sections: &[AutocompleteSection], index: usize) -> Option<&'static str> {
    let section = sections.get(index)?;
    let mention = |kind: SectionKind| {
        matches!(
            kind,
            SectionKind::Members | SectionKind::Roles | SectionKind::Special
        )
    };
    match section.kind {
        kind if mention(kind) => {
            if index > 0 && mention(sections[index - 1].kind) {
                return None;
            }
            let kinds: Vec<SectionKind> = sections[index..]
                .iter()
                .take_while(|section| mention(section.kind))
                .map(|section| section.kind)
                .collect();
            Some(if kinds.contains(&SectionKind::Members) {
                "Members"
            } else if kinds.contains(&SectionKind::Roles) {
                "Roles"
            } else {
                "Mentions"
            })
        }
        SectionKind::Channels => Some("Channels"),
        SectionKind::Emoji => Some("Emojis"),
        SectionKind::Stickers => Some("Stickers"),
        SectionKind::Memes => Some("Media"),
        SectionKind::Commands => Some("Commands"),
        _ => None,
    }
}

/// The name and description a row shows.
#[must_use]
pub fn row_text(app: &App, item: &AutocompleteItem) -> (String, String) {
    match item {
        AutocompleteItem::Member { name, username, .. } => (name.clone(), username.clone()),
        AutocompleteItem::Role { name, .. } => (format!("@{name}"), ROLE_DESCRIPTION.to_owned()),
        AutocompleteItem::Everyone => ("@everyone".to_owned(), EVERYONE_DESCRIPTION.to_owned()),
        AutocompleteItem::Here => ("@here".to_owned(), HERE_DESCRIPTION.to_owned()),
        AutocompleteItem::Channel { name, .. } => (name.clone(), String::new()),
        AutocompleteItem::Emoji { emoji, name } => (
            format!(":{name}:"),
            match emoji {
                flaxative_core::chat::EmojiRef::Unicode(_) => DEFAULT_EMOJI_DESCRIPTION.to_owned(),
                flaxative_core::chat::EmojiRef::Custom { id, .. } => {
                    emoji_guild(app, *id).unwrap_or_default()
                }
            },
        ),
        AutocompleteItem::Sticker { name, .. } | AutocompleteItem::Meme { name, .. } => {
            (name.clone(), String::new())
        }
        AutocompleteItem::Command { name, content } => {
            ((*name).to_owned(), content.unwrap_or_default().to_owned())
        }
    }
}

/// The name of the guild a custom emoji belongs to.
fn emoji_guild(app: &App, emoji: Snowflake) -> Option<String> {
    app.chat
        .expressions
        .guild_emojis
        .iter()
        .find(|(_, emojis)| emojis.iter().any(|candidate| candidate.id == emoji))
        .and_then(|(guild, _)| app.guilds.by_id.get(guild))
        .map(|record| record.guild.name.clone())
}

fn to_emoji_ref(emoji: &flaxative_core::chat::EmojiRef) -> EmojiRef {
    match emoji {
        flaxative_core::chat::EmojiRef::Unicode(surrogates) => {
            EmojiRef::Unicode(surrogates.clone())
        }
        flaxative_core::chat::EmojiRef::Custom { id, name, animated } => EmojiRef::Custom {
            id: *id,
            name: name.clone(),
            animated: *animated,
        },
    }
}

/// The images the popup shows: emoji, stickers and the members' avatars.
#[must_use]
pub fn wanted(app: &App, model: &AutocompleteModel, guild: Option<Snowflake>) -> Vec<Url> {
    let Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        return Vec::new();
    };
    let mut urls = Vec::new();
    for item in model.sections.iter().flat_map(|section| &section.items) {
        match item {
            AutocompleteItem::Emoji { emoji: picked, .. } => {
                urls.extend(emoji::wanted(
                    &to_emoji_ref(picked),
                    endpoints,
                    EMOJI_SIZE,
                    false,
                ));
            }
            AutocompleteItem::Sticker { id, animated, .. } => {
                urls.extend(flaxative_core::media_urls::sticker(
                    endpoints, *id, *animated, 320,
                ));
            }
            AutocompleteItem::Member { user_id, .. } => {
                if let flaxative_core::Avatar::Remote(image) =
                    media::user_avatar(app, *user_id, guild)
                {
                    urls.push(image.still);
                }
            }
            _ => {}
        }
    }
    urls
}

/// The animated emoji the popup plays while "Animate emoji" is on (`AutocompleteEmoji.tsx`:
/// `useShouldAnimate({kind: 'emoji'})`).
#[must_use]
pub fn wanted_animated(app: &App, model: &AutocompleteModel) -> Vec<Url> {
    let Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        return Vec::new();
    };
    if !media::animate_emoji(app) {
        return Vec::new();
    }
    model
        .sections
        .iter()
        .flat_map(|section| &section.items)
        .filter_map(|item| match item {
            AutocompleteItem::Emoji { emoji: picked, .. } => {
                let emoji = to_emoji_ref(picked);
                matches!(emoji, EmojiRef::Custom { animated: true, .. })
                    .then(|| emoji::url(&emoji, endpoints, EMOJI_SIZE, true))
                    .flatten()
            }
            _ => None,
        })
        .collect()
}

/// The popup of `model`, `on_select(index)` for a click on a row.
pub fn view<'a, Message: Clone + 'a>(
    app: &'a App,
    model: &AutocompleteModel,
    guild: Option<Snowflake>,
    media: Option<&'a media::State>,
    on_select: impl Fn(usize) -> Message,
) -> Element<'a, Message> {
    let mut list = Column::new()
        .spacing(SCROLLER_GAP)
        .padding([SCROLLER_PADDING, 0.0]);
    let mut index = 0;
    for (at, section) in model.sections.iter().enumerate() {
        if at > 0 {
            list = list.push(divider());
        }
        if let Some(title) = heading(&model.sections, at) {
            list = list.push(section_heading(title));
        }
        for item in &section.items {
            let selected = index == model.selected;
            list = list.push(item_row(
                app,
                item,
                guild,
                media,
                selected,
                on_select(index),
            ));
            index += 1;
        }
    }
    container(scrollable(list).height(iced::Length::Shrink))
        .max_height(MAX_HEIGHT)
        .width(Fill)
        .style(surface(Part::Autocomplete, |theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_primary.into()),
                border: border::rounded(8.0)
                    .width(1.0)
                    .color(colors.background_modifier_accent),
                shadow: Shadow {
                    color: Color::BLACK.scale_alpha(0.24),
                    offset: Vector::new(0.0, 8.0),
                    blur_radius: 16.0,
                },
                ..container::Style::default()
            }
        }))
        .on_glass(Part::Autocomplete, 8.0)
}

fn section_heading<'a, Message: 'a>(title: &str) -> Element<'a, Message> {
    container(
        text(title.to_uppercase())
            .size(HEADING_SIZE)
            .font(FONT_SANS_SEMIBOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    )
    .padding([4.0, 12.0])
    .into()
}

fn divider<'a, Message: 'a>() -> Element<'a, Message> {
    container(
        container(space())
            .width(Fill)
            .height(1.0)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().background_modifier_hover.into()),
                ..container::Style::default()
            }),
    )
    .padding([DIVIDER_MARGIN, 0.0])
    .into()
}

fn item_row<'a, Message: Clone + 'a>(
    app: &'a App,
    item: &AutocompleteItem,
    guild: Option<Snowflake>,
    media: Option<&'a media::State>,
    selected: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let (name, description) = row_text(app, item);
    let role_color = match item {
        AutocompleteItem::Role { color, .. } if *color != 0 => Some(palette::server_color(*color)),
        _ => None,
    };
    let mut content = row![].align_y(Center).spacing(ICON_GAP);
    if let Some(icon) = item_icon(app, item, guild, media) {
        content = content.push(icon);
    }
    content = content.push(
        container(
            text(name)
                .size(NAME_SIZE)
                .line_height(Pixels(20.0))
                .font(FONT_SANS)
                .wrapping(text::Wrapping::None)
                .style(move |theme: &Theme| text::Style {
                    color: Some(role_color.unwrap_or(theme.colors().text_primary)),
                }),
        )
        .clip(true),
    );
    if !description.is_empty() {
        content = content.push(
            container(
                text(description)
                    .size(DESCRIPTION_SIZE)
                    .wrapping(text::Wrapping::None)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.colors().text_primary_muted),
                    }),
            )
            .width(Fill)
            .align_right(Fill)
            .clip(true),
        );
    }
    let body = container(content)
        .width(Fill)
        .padding(ROW_PADDING)
        .style(move |theme: &Theme| container::Style {
            background: selected.then(|| theme.colors().background_modifier_hover.into()),
            border: border::rounded(ROW_RADIUS),
            ..container::Style::default()
        });
    button(body)
        .width(Fill)
        .padding(Padding {
            top: 0.0,
            right: ROW_INSET,
            bottom: 0.0,
            left: ROW_INSET,
        })
        .on_press(on_press)
        .style(|theme: &Theme, status| button::Style {
            background: matches!(status, button::Status::Hovered).then(|| {
                theme
                    .colors()
                    .background_modifier_hover
                    .scale_alpha(0.5)
                    .into()
            }),
            border: border::rounded(ROW_RADIUS),
            ..button::Style::default()
        })
        .into()
}

fn item_icon<'a, Message: 'a>(
    app: &'a App,
    item: &AutocompleteItem,
    guild: Option<Snowflake>,
    media: Option<&'a media::State>,
) -> Option<Element<'a, Message>> {
    let Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        return None;
    };
    match item {
        AutocompleteItem::Member { user_id, .. } => {
            let avatar = media::user_avatar(app, *user_id, guild);
            let source = match media {
                Some(media) => media.avatar(&avatar, media::Animate::No),
                None => match avatar {
                    flaxative_core::Avatar::Default(index) => avatar::Source::Default(index),
                    flaxative_core::Avatar::Remote(_) => avatar::Source::Placeholder,
                },
            };
            Some(avatar::view_on(
                source,
                AVATAR_SIZE,
                None,
                crate::theme::view_color(|colors| colors.background_primary),
            ))
        }
        AutocompleteItem::Emoji { emoji: picked, .. } => {
            let media = media?;
            let images = EmojiImages {
                images: &media.images,
                endpoints,
                elapsed: media.elapsed,
            };
            Some(emoji::view(
                &to_emoji_ref(picked),
                EMOJI_SIZE,
                &images,
                crate::screens::main::media::animate_emoji(app),
            ))
        }
        AutocompleteItem::Sticker { id, animated, .. } => {
            let handle = flaxative_core::media_urls::sticker(endpoints, *id, *animated, 320)
                .and_then(|url| media?.images.get(&url).cloned());
            let picture: Element<'a, Message> = match handle {
                Some(handle) => image(handle)
                    .width(STICKER_SIZE)
                    .height(STICKER_SIZE)
                    .into(),
                None => space().width(STICKER_SIZE).height(STICKER_SIZE).into(),
            };
            Some(
                container(picture)
                    .width(STICKER_SIZE)
                    .height(STICKER_SIZE)
                    .clip(true)
                    .style(|_: &Theme| container::Style {
                        border: border::rounded(4.0),
                        ..container::Style::default()
                    })
                    .into(),
            )
        }
        AutocompleteItem::Channel { .. } => Some(
            svg(icons::svg(IconName::Hash))
                .width(16.0)
                .height(16.0)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_primary_muted),
                })
                .into(),
        ),
        _ => None,
    }
}

/// The popup's rows in order, as `(name, description)`: what a test reads.
#[must_use]
pub fn rows(app: &App, model: &AutocompleteModel) -> Vec<(String, String)> {
    model
        .sections
        .iter()
        .flat_map(|section| &section.items)
        .map(|item| row_text(app, item))
        .collect()
}

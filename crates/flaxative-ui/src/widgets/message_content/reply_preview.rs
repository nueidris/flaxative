//! The line above a reply (`fork:fluxer_app/src/features/channel/components/ReplyPreview.tsx`,
//! `.repliedMessage` and friends in `features/theme/styles/Message.module.css`): a spine from
//! the avatar's centre, the replied-to author's 16 px avatar (#211) and name ("@" when the
//! reply pings them) at 64 % of their role colour, and one line of their message. A click on
//! the line jumps to it. A target that is gone reads "Original message was deleted"; one the
//! client does not have and the server did not send, "Original message failed to load".

use flaxative_core::chat::poll_summary;
use flaxative_core::{App, Avatar};
use fluxer_proto::{Message as ProtoMessage, Snowflake};
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad};
use iced::advanced::widget::Tree;
use iced::advanced::{Renderer as _, Widget};
use iced::widget::text::LineHeight;
use iced::widget::{button, container, row, svg, text};
use iced::{
    Color, Element as IcedElement, Length, Padding, Pixels, Rectangle, Size, border, mouse,
};

use crate::Element;
use crate::theme::fonts::{FONT_SANS_ITALIC, FONT_SANS_MEDIUM};
use crate::theme::icons::{self, IconName};
use crate::theme::tokens::DARK;
use crate::theme::{Theme, palette};
use crate::widgets::message_row::{self, RowCtx};
use crate::widgets::rich_text::{self, parse_message};
use crate::widgets::{avatar, popout};

/// `ORIGINAL_MESSAGE_WAS_DELETED_DESCRIPTOR`.
pub const DELETED_TEXT: &str = "Original message was deleted";
/// `ORIGINAL_MESSAGE_FAILED_TO_LOAD_DESCRIPTOR`.
pub const FAILED_TEXT: &str = "Original message failed to load";
/// `MESSAGE_CONTAINS_ATTACHED_MEDIA_DESCRIPTOR`.
pub const MEDIA_TEXT: &str = "Message contains attached media";
/// `<Avatar size={16}>` (#211).
pub const AVATAR_SIZE: f32 = 16.0;
/// `--message-reply-height`: 1.125rem.
pub const HEIGHT: f32 = 18.0;
/// `--message-reply-spacing`: 0.25rem under the line.
pub const SPACING: f32 = 4.0;
/// `--message-reply-font-size`: 0.875rem.
const FONT_SIZE: f32 = 14.0;
/// `--message-reply-spine-width`: 0.125rem.
const SPINE_WIDTH: f32 = 2.0;
/// `--reply-spine-radius`: 0.625rem.
const SPINE_RADIUS: f32 = 10.0;
/// `--reply-spine-terminal-gap`: 0.1875rem between the spine's ends and what they point at.
const SPINE_GAP: f32 = 3.0;
/// `--message-container-gap`: 0.25rem after the avatar or the icon.
const AVATAR_GAP: f32 = 4.0;
/// `.repliedUsername { margin-inline-end: calc(var(--message-compact-username-gap) - 0.125rem) }`.
const NAME_GAP: f32 = 5.2;
/// `--message-replied-username-opacity`.
const NAME_OPACITY: f32 = 0.64;
/// `.repliedIconContainer`: `--message-icon-size-md`, 1rem.
const ICON_BOX: f32 = 16.0;
/// `.repliedIcon { height: 0.45rem; width: 0.675rem }`.
const ICON_WIDTH: f32 = 10.8;
const ICON_HEIGHT: f32 = 7.2;
/// `--reply-spine-color`: `color-mix(in srgb, var(--text-chat-muted) 82%, black)`.
fn spine_color() -> Color {
    palette::mix(
        Color::BLACK,
        crate::theme::view_color(|colors| colors.text_chat_muted),
        82.0,
    )
}

/// What the line above a reply shows.
#[derive(Clone, Debug, PartialEq)]
pub enum ReplyPreview {
    /// The message replied to.
    Loaded(Box<LoadedReply>),
    /// The server says it is gone (`referenced_message: null`).
    Deleted,
    /// The client does not have it; a click tries to jump to it anyway.
    Failed {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
}

/// A reply's target, as the line shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadedReply {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    pub author_id: Snowflake,
    /// The author's name in the guild, with "@" when the reply mentions them.
    pub name: String,
    /// The reply pings the author (they are in its `mentions`).
    pub mention: bool,
    /// The colour of the author's highest coloured role.
    pub color: Option<Color>,
    pub avatar: Avatar,
    /// The target's text, "Poll: {question}" of a poll; `None` when it has none ("Message
    /// contains attached media").
    pub content: Option<String>,
}

impl ReplyPreview {
    /// The text of the line after the name: the target's content, or the state's string.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Self::Loaded(reply) => reply
                .content
                .clone()
                .unwrap_or_else(|| MEDIA_TEXT.to_owned()),
            Self::Deleted => DELETED_TEXT.to_owned(),
            Self::Failed { .. } => FAILED_TEXT.to_owned(),
        }
    }
}

/// The reply line of `message`: `None` unless it has a reply reference (`type` 0; a forward's
/// is 1).
#[must_use]
pub fn model(app: &App, message: &ProtoMessage, guild: Option<Snowflake>) -> Option<ReplyPreview> {
    let reference = message.message_reference.as_ref()?;
    if reference.r#type != 0 {
        return None;
    }
    // The pin and thread system messages carry a reference too; they are not replies.
    if !matches!(
        message.r#type,
        fluxer_proto::MessageType::Default | fluxer_proto::MessageType::Reply
    ) {
        return None;
    }
    let message_id = reference.message_id?;
    // The client's copy is the freshest (edits); the server's embedded one otherwise.
    let stored = app
        .messages
        .by_channel
        .get(&reference.channel_id)
        .and_then(|messages| messages.items.get(&message_id))
        .map(|record| &record.message);
    let target = match (stored, &message.referenced_message) {
        (Some(target), _) => target,
        (None, Some(Some(target))) => target.as_ref(),
        (None, Some(None)) => return Some(ReplyPreview::Deleted),
        (None, None) => {
            return Some(ReplyPreview::Failed {
                channel_id: reference.channel_id,
                message_id,
            });
        }
    };
    let author = &target.author;
    let mention = message
        .mentions
        .iter()
        .any(|mentioned| mentioned.id == author.id);
    let name = message_row::author_name(app, guild, author);
    Some(ReplyPreview::Loaded(Box::new(LoadedReply {
        channel_id: reference.channel_id,
        message_id,
        author_id: author.id,
        name: if mention { format!("@{name}") } else { name },
        mention,
        color: message_row::author_color(app, guild, author.id),
        avatar: message_row::author_avatar(app, guild, author),
        content: if target.content.is_empty() {
            poll_summary(target)
        } else {
            Some(target.content.clone())
        },
    })))
}

/// What the user did on the line.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The line was clicked: go to the message replied to.
    Jump {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// The avatar or the name was clicked at `bounds`.
    OpenProfile {
        user_id: Snowflake,
        bounds: Rectangle,
    },
    /// The pointer entered (`hovered`) or left the avatar or the name: resting there
    /// fetches the profile (`useUserProfileHoverPreload`, #218).
    HoverProfile { user_id: Snowflake, hovered: bool },
}

/// `content` that tells when the pointer enters and leaves it (#218).
fn preloading<'a>(content: Element<'a, Message>, user_id: Snowflake) -> Element<'a, Message> {
    iced::widget::mouse_area(content)
        .on_enter(Message::HoverProfile {
            user_id,
            hovered: true,
        })
        .on_exit(Message::HoverProfile {
            user_id,
            hovered: false,
        })
        .into()
}

/// The line, as wide as the message row's content column plus the avatar column it starts
/// in: the spine fills the avatar column and the gutter.
pub fn view<'a>(model: &ReplyPreview, ctx: &RowCtx<'_>) -> Element<'a, Message> {
    let spine = Spine {
        width: DARK.layout.message_avatar + DARK.layout.message_gutter,
    };
    let content: Element<'a, Message> = match model {
        ReplyPreview::Loaded(reply) => loaded(reply, ctx),
        ReplyPreview::Deleted => row![icon(), italic(DELETED_TEXT)]
            .spacing(AVATAR_GAP)
            .align_y(iced::Center)
            .into(),
        ReplyPreview::Failed {
            channel_id,
            message_id,
        } => row![
            icon(),
            button(italic(FAILED_TEXT))
                .padding(0)
                .style(link_style)
                .on_press(Message::Jump {
                    channel_id: *channel_id,
                    message_id: *message_id,
                })
        ]
        .spacing(AVATAR_GAP)
        .align_y(iced::Center)
        .into(),
    };
    container(row![IcedElement::new(spine), content].height(HEIGHT))
        .padding(Padding {
            bottom: SPACING,
            ..Padding::ZERO
        })
        .into()
}

fn loaded<'a>(reply: &LoadedReply, ctx: &RowCtx<'_>) -> Element<'a, Message> {
    let author = reply.author_id;
    let picture = match (&reply.avatar, ctx.media) {
        (Avatar::Default(index), _) => avatar::Source::Default(*index),
        (picture, Some(media)) => media.avatar(picture, crate::screens::main::media::Animate::No),
        (Avatar::Remote(_), None) => {
            avatar::Source::Default(flaxative_core::media_urls::default_avatar_index(author))
        }
    };
    let picture = popout::profile_trigger(
        Some(author),
        avatar::view_on(
            picture,
            AVATAR_SIZE,
            None,
            crate::theme::view_color(|colors| colors.background_secondary_lighter),
        ),
        move |bounds| Message::OpenProfile {
            user_id: author,
            bounds,
        },
    );
    let picture = preloading(picture, author);
    let color = reply.color;
    let name = text(reply.name.clone())
        .size(FONT_SIZE)
        .line_height(LineHeight::Absolute(Pixels(HEIGHT)))
        .font(FONT_SANS_MEDIUM)
        .wrapping(text::Wrapping::None)
        .style(move |theme: &Theme| text::Style {
            color: Some(
                color
                    .unwrap_or(theme.colors().text_primary)
                    .scale_alpha(NAME_OPACITY),
            ),
        });
    let name = popout::profile_trigger(Some(author), name, move |bounds| Message::OpenProfile {
        user_id: author,
        bounds,
    });
    let name = preloading(name, author);
    let jump = Message::Jump {
        channel_id: reply.channel_id,
        message_id: reply.message_id,
    };
    let preview: Element<'a, Message> = match &reply.content {
        // `RESTRICTED_INLINE_REPLY`: one line, interactions off (a click anywhere jumps).
        Some(content) => {
            let one_line = content.replace(['\n', '\r'], " ");
            let nodes = parse_message(&one_line);
            // Streaming privacy's invite links (Settings plan Task 22).
            let nodes = rich_text::mask_invite_links(ctx.app, &nodes).unwrap_or(nodes);
            let jump = jump.clone();
            message_row::with_render_ctx(ctx, |render| {
                rich_text::rich_text_sized(&nodes, render, FONT_SIZE, HEIGHT)
            })
            .map(move |_| jump.clone())
        }
        None => italic(MEDIA_TEXT),
    };
    let preview = button(
        container(preview)
            .height(HEIGHT)
            .width(Length::Fill)
            .clip(true),
    )
    .padding(0)
    .width(Length::Fill)
    .style(link_style)
    .on_press(jump);
    row![
        container(picture).padding(Padding {
            right: AVATAR_GAP,
            ..Padding::ZERO
        }),
        container(name).padding(Padding {
            right: NAME_GAP,
            ..Padding::ZERO
        }),
        preview
    ]
    .align_y(iced::Center)
    .height(HEIGHT)
    .into()
}

/// `.repliedTextPreview`: no chrome, `--text-primary-muted`, `--text-chat` while hovered.
fn link_style(theme: &Theme, status: button::Status) -> button::Style {
    let colors = theme.colors();
    button::Style {
        background: None,
        text_color: match status {
            button::Status::Hovered | button::Status::Pressed => colors.text_chat,
            button::Status::Active | button::Status::Disabled => colors.text_primary_muted,
        },
        ..button::Style::default()
    }
}

/// `.repliedItalic`.
fn italic<'a>(label: &'static str) -> Element<'a, Message> {
    text(label)
        .size(FONT_SIZE)
        .line_height(LineHeight::Absolute(Pixels(HEIGHT)))
        .font(FONT_SANS_ITALIC)
        .wrapping(text::Wrapping::None)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary_muted),
        })
        .into()
}

/// `.repliedIconContainer` with the bold reply arrow, for a target the line cannot show.
fn icon<'a>() -> Element<'a, Message> {
    container(
        svg(icons::svg(IconName::ArrowBendUpLeftBold))
            .width(ICON_WIDTH)
            .height(ICON_HEIGHT)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary),
            }),
    )
    .center(ICON_BOX)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_primary.into()),
        border: border::rounded(ICON_BOX / 2.0),
        ..container::Style::default()
    })
    .into()
}

/// `.repliedMessage:before`: from the centre of the avatar column, up to the middle of the
/// line, then right to the line's start, with a rounded corner. It reaches
/// [`SPINE_GAP`] under the line's box, towards the avatar.
struct Spine {
    width: f32,
}

impl Spine {
    /// The spine's box in the widget's coordinates: its left and top borders are drawn.
    fn rect(&self) -> Rectangle {
        let left = DARK.layout.message_avatar / 2.0;
        let top = HEIGHT / 2.0 - SPINE_WIDTH / 2.0;
        Rectangle {
            x: left,
            y: top,
            width: (self.width - SPINE_GAP - left).max(0.0),
            height: HEIGHT + SPACING + SPINE_GAP - top,
        }
    }
}

impl<Message> Widget<Message, Theme, iced::Renderer> for Spine {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.width), Length::Fixed(HEIGHT))
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &iced::Renderer,
        _limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(Size::new(self.width, HEIGHT))
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut iced::Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let origin = layout.bounds().position();
        let rect = self.rect();
        let clip = Rectangle {
            x: origin.x + rect.x,
            y: origin.y + rect.y,
            ..rect
        };
        // A bordered box bigger than the clip: only its left and top borders show.
        let overflow = SPINE_RADIUS * 2.0;
        renderer.with_layer(clip, |renderer| {
            renderer.fill_quad(
                Quad {
                    bounds: Rectangle {
                        width: clip.width + overflow,
                        height: clip.height + overflow,
                        ..clip
                    },
                    border: iced::Border {
                        color: spine_color(),
                        width: SPINE_WIDTH,
                        radius: iced::border::Radius::default().top_left(SPINE_RADIUS),
                    },
                    ..Quad::default()
                },
                Color::TRANSPARENT,
            );
        });
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        mouse::Interaction::default()
    }
}

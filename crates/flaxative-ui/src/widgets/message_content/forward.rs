//! A forwarded message (`fork:fluxer_app/src/features/channel/components/MessageAttachments.tsx`,
//! `ForwardedMessageContent` and `ForwardedFromSource`; `MessageAttachments.module.css`): a
//! 4 px `--interactive-muted` bar, "↪ *Forwarded*", the snapshot's text with its "(edited)",
//! then "Forwarded from" and where the original is, which jumps to it.
//!
//! The snapshot's attachments, embeds and stickers are drawn by the views of Text chat 22 and
//! 23; until they are, each kind is a muted placeholder line, as the message row has for its
//! own.

use flaxative_core::App;
use flaxative_core::theme_css::Part;
use fluxer_markdown_parser::Node;
use fluxer_proto::{ChannelType, Message as ProtoMessage, Snowflake};
use iced::widget::text::LineHeight;
use iced::widget::{Column, button, container, row, svg, text};
use iced::{Fill, Padding, Pixels, border};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_ITALIC, FONT_SANS_MEDIUM};
use crate::theme::icons::{self, IconName};
use crate::theme::skin::{dressed_button, row_states};
use crate::widgets::emoji::EmojiImages;
use crate::widgets::emoji_text;
use crate::widgets::message_row::{self, RowCtx};
use crate::widgets::rich_text;

/// The header's label.
pub const FORWARDED_TEXT: &str = "Forwarded";
/// The source button's label.
pub const FORWARDED_FROM_TEXT: &str = "Forwarded from";

/// `.forwardedBar { width: 0.25rem; border-radius: 0.25rem; margin-inline-end: 0.75rem }`.
const BAR_WIDTH: f32 = 4.0;
const BAR_GAP: f32 = 12.0;
/// `.forwardedContent { padding: 0.25rem 0 }`.
const CONTENT_PADDING_Y: f32 = 4.0;
/// `.forwardedHeader { gap: 0.25rem; margin-bottom: 0.25rem; font-size: 0.75rem; line-height: 1rem }`.
const HEADER_SIZE: f32 = 12.0;
const HEADER_LINE: f32 = 16.0;
const HEADER_GAP: f32 = 4.0;
/// `.forwardedIcon`: 0.75rem.
const HEADER_ICON: f32 = 12.0;
/// `.forwardedSourceButton { margin-top: 0.5rem; gap: 0.375rem; padding: 0.375rem 0.5rem;
/// border-radius: 0.375rem }`.
const SOURCE_MARGIN: f32 = 8.0;
const SOURCE_GAP: f32 = 6.0;
const SOURCE_PADDING: Padding = Padding {
    top: 6.0,
    right: 8.0,
    bottom: 6.0,
    left: 8.0,
};
const SOURCE_RADIUS: f32 = 6.0;
/// `.forwardedSourceIcon`: 1rem.
const SOURCE_ICON: f32 = 16.0;
const LINE: f32 = 22.0;
/// The message text size.
const TEXT_SIZE: f32 = 16.0;
/// `--message-edited-label-font-size`.
const EDITED_SIZE: f32 = 10.0;

/// What the forward shows.
#[derive(Clone, Debug, PartialEq)]
pub struct ForwardModel {
    /// The snapshot's Markdown text.
    pub content: String,
    pub edited: bool,
    pub attachments: usize,
    pub embeds: usize,
    pub stickers: usize,
    /// Where the original is, when the user can see that channel.
    pub source: Option<ForwardSource>,
}

/// "Forwarded from": the original's channel.
#[derive(Clone, Debug, PartialEq)]
pub struct ForwardSource {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    /// The guild's name, for a guild channel.
    pub guild: Option<String>,
    /// The channel's name (a DM's: the other user's).
    pub channel: String,
    pub kind: ChannelType,
}

/// The forward in `message`: `None` unless its reference is a forward (`type` 1) with a
/// snapshot.
#[must_use]
pub fn model(app: &App, message: &ProtoMessage) -> Option<ForwardModel> {
    let reference = message.message_reference.as_ref()?;
    if reference.r#type != 1 {
        return None;
    }
    let snapshot = message.message_snapshots.first()?;
    // `useForwardedMessageContext`: shown only when the client has the source channel.
    let source = reference.message_id.and_then(|message_id| {
        let channel = app.channels.by_id.get(&reference.channel_id)?;
        let guild = channel
            .guild_id
            .and_then(|guild| app.guilds.by_id.get(&guild))
            .map(|record| record.guild.name.clone());
        Some(ForwardSource {
            channel_id: channel.id,
            message_id,
            guild,
            channel: crate::screens::main::channel_name(app, channel),
            kind: channel.r#type,
        })
    });
    Some(ForwardModel {
        content: snapshot.content.clone(),
        edited: snapshot.edited_timestamp.is_some(),
        attachments: snapshot.attachments.len(),
        embeds: snapshot.embeds.len(),
        stickers: snapshot.sticker_items.len(),
        source,
    })
}

/// What the user did in a forward.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// "Forwarded from …" was clicked: go to the original.
    Jump {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// A link or a spoiler of the snapshot's text was clicked.
    RichText(rich_text::Message),
}

/// Draws the forward of `model`; `nodes` is its parsed text.
pub fn view<'a>(model: &ForwardModel, nodes: &[Node], ctx: &RowCtx<'_>) -> Element<'a, Message> {
    let header = row![
        svg(icons::svg(IconName::ArrowBendUpRightBold))
            .width(HEADER_ICON)
            .height(HEADER_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_chat_muted),
            }),
        text(FORWARDED_TEXT)
            .size(HEADER_SIZE)
            .line_height(LineHeight::Absolute(Pixels(HEADER_LINE)))
            .font(FONT_SANS_ITALIC)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_chat_muted),
            }),
    ]
    .spacing(HEADER_GAP)
    .align_y(iced::Center);
    let mut body = Column::new().push(container(header).padding(Padding {
        bottom: HEADER_GAP,
        ..Padding::ZERO
    }));
    if !model.content.is_empty() {
        let rich = message_row::with_render_ctx(ctx, |render| rich_text::rich_text(nodes, render));
        body = body.push(rich.map(Message::RichText));
        if model.edited {
            body = body.push(text(message_row::EDITED_TEXT).size(EDITED_SIZE).style(
                |theme: &Theme| text::Style {
                    color: Some(theme.colors().text_chat_muted),
                },
            ));
        }
    }
    for line in placeholders(model) {
        body = body.push(
            text(line)
                .size(TEXT_SIZE)
                .line_height(LineHeight::Absolute(Pixels(LINE)))
                .font(FONT_SANS_ITALIC)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
        );
    }
    if let Some(source) = &model.source {
        body = body.push(
            container(source_button(
                source,
                message_row::emoji_images(ctx).as_ref(),
            ))
            .padding(Padding {
                top: SOURCE_MARGIN,
                ..Padding::ZERO
            }),
        );
    }
    let bar = container(iced::widget::space())
        .width(BAR_WIDTH)
        .height(Fill)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().interactive_muted.into()),
            border: border::rounded(BAR_WIDTH),
            ..container::Style::default()
        });
    row![
        bar,
        container(body).width(Fill).padding(Padding {
            top: CONTENT_PADDING_Y,
            bottom: CONTENT_PADDING_Y,
            ..Padding::ZERO
        })
    ]
    .spacing(BAR_GAP)
    .height(iced::Length::Shrink)
    .into()
}

/// One line per kind of media the snapshot has, until Text chat 22 and 23 draw them.
fn placeholders(model: &ForwardModel) -> Vec<String> {
    let mut lines = Vec::new();
    let mut add = |count: usize, one: &str, many: &str| match count {
        0 => {}
        1 => lines.push(one.to_owned()),
        n => lines.push(format!("[{n} {many}]")),
    };
    add(model.attachments, "[1 attachment]", "attachments");
    add(model.embeds, "[embed]", "embeds");
    add(model.stickers, "[sticker]", "stickers");
    lines
}

/// `.forwardedSourceButton`: "Forwarded from", then the guild and the channel (or the DM).
/// The guild's and channel's names draw their emoji from `names` (#622).
fn source_button<'a>(
    source: &ForwardSource,
    names: Option<&EmojiImages<'_>>,
) -> Element<'a, Message> {
    let label = |content: String, color: fn(&Theme) -> iced::Color, medium: bool| {
        let mut label = emoji_text::name(&content, names)
            .size(HEADER_SIZE)
            .line_height(HEADER_LINE)
            .style(move |theme: &Theme| text::Style {
                color: Some(color(theme)),
            });
        if medium {
            label = label.font(FONT_SANS_MEDIUM);
        }
        label
    };
    let muted: fn(&Theme) -> iced::Color = |theme| theme.colors().text_chat_muted;
    let primary: fn(&Theme) -> iced::Color = |theme| theme.colors().text_primary;
    let icon = |name: IconName, size: f32| {
        svg(icons::svg(name))
            .width(size)
            .height(size)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_secondary),
            })
    };
    let mut content = row![label(FORWARDED_FROM_TEXT.to_owned(), muted, false)]
        .spacing(SOURCE_GAP)
        .align_y(iced::Center);
    if let Some(guild) = &source.guild {
        content = content
            .push(label(guild.clone(), primary, true))
            .push(icon(IconName::CaretRight, HEADER_ICON));
    }
    if !matches!(
        source.kind,
        ChannelType::Dm | ChannelType::GroupDm | ChannelType::DmPersonalNotes
    ) {
        content = content.push(icon(IconName::Hash, SOURCE_ICON));
    }
    content = content.push(label(source.channel.clone(), primary, true));
    button(content)
        .padding(SOURCE_PADDING)
        .style(|theme: &Theme, status| {
            let colors = theme.colors();
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let background = if hovered {
                colors.background_secondary_alt
            } else {
                colors.background_secondary
            };
            let native = button::Style {
                background: Some(background.into()),
                border: border::rounded(SOURCE_RADIUS)
                    .width(1)
                    .color(colors.background_modifier_accent),
                ..button::Style::default()
            };
            dressed_button(
                theme,
                Part::ForwardSource,
                row_states(false, hovered),
                native,
            )
        })
        .on_press(Message::Jump {
            channel_id: source.channel_id,
            message_id: source.message_id,
        })
        .into()
}

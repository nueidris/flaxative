//! The hover bar of a message (`fork:fluxer_app/src/features/channel/components/MessageActionBar.tsx:463-690`,
//! `MessageActionBar.module.css`, `ui/action_toolbar/ActionToolbar.module.css`): a bordered
//! toolbar at the top right of the hovered row, its bottom 0.625 rem under the message's top
//! edge, with 1.75 rem buttons and 20 px icons. Its items are the store's
//! ([`ActionsModel::bar`](flaxative_core::chat::ActionsModel), with "Publish" of an
//! announcement message from [`publish`]) without those a permission denies; Shift expands
//! it, and the chat settings hide it, reduce it to More or leave out the quick reactions. A
//! line stands between the quick reactions and the buttons.
//!
//! [`model`] is the testable half; [`view`] draws the bar and [`over`] floats it over its
//! row, as an overlay so that it may stick out above the row (`.actionBarContainer` is
//! positioned outside the message).

use flaxative_core::chat::{ActionBlock, BarItem, EmojiRef, MessageAction};
use flaxative_core::selectors::quick_reactions;
use flaxative_core::theme_css::{Part, States};
use flaxative_core::{App, Auth, MessageState};
use fluxer_proto::Snowflake;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Shell, Widget, overlay, renderer};
use iced::widget::tooltip::Position;
use iced::widget::{Row, button, container, float, mouse_area, space, svg};
use iced::{Center, Element as IcedElement, Event, Length, Rectangle, Size, Vector, border, mouse};
use url::Url;

use super::{Message, icon, label};
use crate::Element;
use crate::screens::main::announcements::publish;
use crate::screens::main::expressions::emoji_grid;
use crate::screens::main::media;
use crate::theme::icons;
use crate::theme::{Theme, palette, skin};
use crate::widgets::emoji::{self, EmojiImages};
use crate::widgets::glass::OnGlass as _;
use crate::widgets::{popout, tooltip::tooltip_for};

/// `--action-toolbar-item-size: 1.75rem`.
pub const ITEM_SIZE: f32 = 28.0;
/// `.actionBarIcon`, `.emojiImage { width: 1.25rem }`.
pub const ICON_SIZE: f32 = 20.0;
/// `.actionBar { --action-toolbar-padding: 0.125rem; --action-toolbar-gap: 0 }`.
const PADDING: f32 = 2.0;
/// `.toolbar { border: 0.0625rem solid; border-radius: 0.5rem }`.
const BORDER: f32 = 1.0;
const RADIUS: f32 = 8.0;
/// `--action-toolbar-item-radius: 0.375rem`.
const ITEM_RADIUS: f32 = 6.0;
/// `.divider { width: 0.0625rem; height: 1.25rem; margin-inline: 0.25rem }`.
const DIVIDER: Size = Size::new(1.0, 20.0);
const DIVIDER_MARGIN: f32 = 4.0;
/// The bar's height.
pub const HEIGHT: f32 = ITEM_SIZE + 2.0 * (PADDING + BORDER);
/// `.actionBarContainer { padding-inline-end: 0.875rem }`: from the row's right edge.
const RIGHT_INSET: f32 = 14.0;
/// `.actionBarContainer { bottom: calc(100% - 0.25rem - 12px); padding-block-end: 0.375rem }`:
/// the bar's bottom edge is this far under the message's top edge.
const BOTTOM_UNDER_TOP: f32 = 4.0 + 12.0 - 6.0;
/// `--message-group-spacing`: the first message of a group starts this far under its row's
/// top (the row's padding).
const GROUP_SPACING: f32 = 16.0;
/// `--message-action-bar-danger-text`: `color-mix(--status-danger 78%, --text-primary 22%)`.
const DANGER_TEXT_MIX: f32 = 22.0;
/// `--message-action-bar-danger-background`: `--status-danger` at 6 % over the hover colour.
const DANGER_BACKGROUND_MIX: f32 = 6.0;
/// `.button.disabled .actionBarIcon { opacity: 0.5 }`.
const DISABLED_OPACITY: f32 = 0.5;

/// One button of the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarButton {
    pub action: MessageAction,
    /// Its tooltip: the item's name, or why a blocked edit is disabled.
    pub label: &'static str,
    pub icon: icons::IconName,
    pub enabled: bool,
    /// Drawn in the danger colour (Delete).
    pub danger: bool,
}

/// One item of the bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BarEntry {
    Reaction(EmojiRef),
    /// The line after the quick reactions.
    Divider,
    Button(BarButton),
}

fn button_of(item: BarItem) -> BarButton {
    BarButton {
        action: item.action,
        label: item
            .reason
            .and_then(ActionBlock::text)
            .unwrap_or(label(item.action)),
        icon: icon(item.action),
        enabled: item.enabled,
        danger: item.action.is_danger(),
    }
}

/// The bar of `message_id` with Shift held or not; `None` when no bar shows (the setting is
/// off, the message is unknown or being sent).
#[must_use]
pub fn model(
    app: &App,
    channel_id: Snowflake,
    message_id: Snowflake,
    shift: bool,
) -> Option<Vec<BarEntry>> {
    let settings = &app.chat.settings;
    if !settings.show_message_action_bar {
        return None;
    }
    let shift = shift && settings.show_message_action_bar_shift_expand;
    let actions = publish::actions(app, channel_id, message_id, shift);
    if actions.bar.is_empty() {
        return None;
    }
    let sent = app
        .messages
        .by_channel
        .get(&channel_id)
        .and_then(|channel| channel.items.get(&message_id))
        .is_some_and(|record| record.state == MessageState::Sent);
    // `onlyMoreButton`: a sent message's bar is More alone.
    if sent && settings.show_message_action_bar_only_more {
        let more = actions
            .bar
            .iter()
            .find(|item| item.action == MessageAction::More)
            .copied()
            .unwrap_or(BarItem {
                action: MessageAction::More,
                enabled: true,
                reason: None,
            });
        return Some(vec![BarEntry::Button(button_of(BarItem {
            action: MessageAction::More,
            ..more
        }))]);
    }
    let mut entries = Vec::with_capacity(actions.bar.len() + 3);
    for item in actions.bar {
        match item.action {
            MessageAction::QuickReactions(n) => {
                if settings.show_message_action_bar_quick_reactions {
                    let reactions = quick_reactions(app, Some(channel_id), usize::from(n));
                    if !reactions.is_empty() {
                        entries.extend(reactions.into_iter().map(BarEntry::Reaction));
                        entries.push(BarEntry::Divider);
                    }
                }
            }
            _ if item.reason.is_some_and(ActionBlock::hides) => {}
            _ => entries.push(BarEntry::Button(button_of(item))),
        }
    }
    Some(entries)
}

/// Whether the bar's quick reaction `emoji` plays: an animated custom emoji, while "Animate
/// emoji" is on (`animate`) or while the pointer is on it (`hovered`, its id)
/// (`MessageActionBar.tsx`, `QuickReactionButton`: `useShouldAnimate({kind: 'emoji',
/// isHovering})`).
#[must_use]
pub fn animates(emoji: &EmojiRef, animate: bool, hovered: Option<Snowflake>) -> bool {
    match emoji {
        EmojiRef::Custom {
            id, animated: true, ..
        } => animate || hovered == Some(*id),
        _ => false,
    }
}

/// The hover label of a quick reaction (`QuickReactionButton`): name the emoji and action.
#[must_use]
pub fn quick_reaction_tooltip(emoji: &EmojiRef) -> String {
    let name = match emoji {
        EmojiRef::Unicode(glyph) => glyph.as_str().to_owned(),
        EmojiRef::Custom { name, .. } => format!(":{name}:"),
    };
    format!("{name} · Click to react")
}

/// The animated quick reactions the bar of `message_id` plays now, `hovered` being the
/// emoji under the pointer ([`animates`]).
#[must_use]
pub fn wanted_animated(
    app: &App,
    channel_id: Snowflake,
    message_id: Snowflake,
    shift: bool,
    hovered: Option<Snowflake>,
) -> Vec<Url> {
    let Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        return Vec::new();
    };
    let animate = media::animate_emoji(app);
    model(app, channel_id, message_id, shift)
        .into_iter()
        .flatten()
        .filter_map(|entry| match entry {
            BarEntry::Reaction(emoji) if animates(&emoji, animate, hovered) => {
                emoji::url(&emoji_grid::to_widget(&emoji), endpoints, ICON_SIZE, true)
            }
            _ => None,
        })
        .collect()
}

/// Draws the bar of `message_id`: the quick reactions as their emoji (from `images`, else the
/// Unicode glyph; an animated one playing as [`animates`] says, with `animate` the "Animate
/// emoji" setting and `hovered` the emoji under the pointer), the buttons with their icon and
/// a tooltip. Add reaction and More report where they are, for the picker and the menu that
/// open beside them.
pub fn view<'a>(
    entries: &[BarEntry],
    channel_id: Snowflake,
    message_id: Snowflake,
    images: Option<EmojiImages<'_>>,
    animate: bool,
    hovered: Option<Snowflake>,
) -> Element<'a, Message> {
    let items = entries.iter().map(|entry| match entry {
        BarEntry::Reaction(emoji) => {
            let picture = emoji_picture(emoji, images.as_ref(), animates(emoji, animate, hovered));
            let item: Element<'a, Message> = item_button(picture, false, true)
                .on_press(Message::QuickReaction {
                    channel_id,
                    message_id,
                    emoji: emoji.clone(),
                })
                .into();
            let item: Element<'a, Message> =
                tooltip_for(item, &quick_reaction_tooltip(emoji), Position::Top).into();
            match emoji {
                // Only an animated emoji follows the pointer (`beginEmojiHover`).
                EmojiRef::Custom {
                    id, animated: true, ..
                } => mouse_area(item)
                    .on_enter(Message::QuickReactionHovered {
                        message_id,
                        emoji: *id,
                        entered: true,
                    })
                    .on_exit(Message::QuickReactionHovered {
                        message_id,
                        emoji: *id,
                        entered: false,
                    })
                    .into(),
                _ => item,
            }
        }
        BarEntry::Divider => divider(),
        BarEntry::Button(entry) => button_view(*entry, channel_id, message_id),
    });
    let bar = container(Row::with_children(items).align_y(Center))
        .padding(PADDING)
        .style(bar_style)
        .on_glass(Part::MessageActions, RADIUS);
    mouse_area(bar)
        .on_enter(Message::BarHovered {
            message_id,
            entered: true,
        })
        .on_exit(Message::BarHovered {
            message_id,
            entered: false,
        })
        .into()
}

/// `.divider`, in the colour of the bar's border.
fn divider<'a>() -> Element<'a, Message> {
    let line = container(space())
        .width(DIVIDER.width)
        .height(DIVIDER.height)
        .style(|theme: &Theme| {
            container::Style::default().background(theme.colors().background_modifier_accent)
        });
    container(line).padding([0.0, DIVIDER_MARGIN]).into()
}

/// A button of the bar with its tooltip.
fn button_view<'a>(
    entry: BarButton,
    channel_id: Snowflake,
    message_id: Snowflake,
) -> Element<'a, Message> {
    let danger = entry.danger;
    let enabled = entry.enabled;
    let picture: Element<'a, Message> = svg(icons::svg(entry.icon))
        .width(ICON_SIZE)
        .height(ICON_SIZE)
        .style(move |theme: &Theme, status| svg::Style {
            color: Some(icon_color(theme, danger, enabled, status)),
        })
        .into();
    let action = entry.action;
    let content: Element<'a, Message> =
        if enabled && matches!(action, MessageAction::AddReaction | MessageAction::More) {
            popout::trigger(item_button(picture, danger, enabled), move |bounds| {
                Message::Action {
                    channel_id,
                    message_id,
                    action,
                    anchor: Some(bounds),
                }
            })
        } else {
            let button = item_button(picture, danger, enabled);
            if enabled {
                button
                    .on_press(Message::Action {
                        channel_id,
                        message_id,
                        action,
                        anchor: None,
                    })
                    .into()
            } else {
                button.into()
            }
        };
    tooltip_for(content, entry.label, Position::Top).into()
}

/// The colour of an icon: `--text-tertiary`, `--text-primary` when hovered, the danger
/// colour for Delete, `--text-chat-muted` at half opacity when disabled.
fn icon_color(theme: &Theme, danger: bool, enabled: bool, status: svg::Status) -> iced::Color {
    let colors = theme.colors();
    if !enabled {
        return colors.text_chat_muted.scale_alpha(DISABLED_OPACITY);
    }
    if danger {
        return palette::mix(colors.status_danger, colors.text_primary, DANGER_TEXT_MIX);
    }
    match status {
        svg::Status::Hovered => colors.text_primary,
        svg::Status::Idle => colors.text_tertiary,
    }
}

/// `.button`: a 1.75 rem square with its hover background.
fn item_button<'a>(
    content: Element<'a, Message>,
    danger: bool,
    enabled: bool,
) -> iced::widget::Button<'a, Message, Theme> {
    button(container(content).center(ITEM_SIZE))
        .width(ITEM_SIZE)
        .height(ITEM_SIZE)
        .padding(0)
        .style(move |theme: &Theme, status| {
            let colors = theme.colors();
            let hovered =
                enabled && matches!(status, button::Status::Hovered | button::Status::Pressed);
            let background = if !hovered {
                None
            } else if danger {
                Some(palette::mix(
                    colors.background_modifier_hover,
                    colors.status_danger,
                    DANGER_BACKGROUND_MIX,
                ))
            } else {
                Some(colors.background_modifier_hover)
            };
            button::Style {
                background: background.map(Into::into),
                text_color: colors.text_tertiary,
                border: border::rounded(ITEM_RADIUS),
                ..button::Style::default()
            }
        })
}

/// A quick reaction's emoji at 20 px, playing when `animate`.
fn emoji_picture<'a>(
    emoji: &EmojiRef,
    images: Option<&EmojiImages<'_>>,
    animate: bool,
) -> Element<'a, Message> {
    let widget = emoji_grid::to_widget(emoji);
    match images {
        Some(images) => emoji::view(&widget, ICON_SIZE, images, animate),
        None => match widget {
            emoji::EmojiRef::Unicode(glyph) => iced::widget::text(glyph)
                .size(ICON_SIZE * 0.85)
                .line_height(iced::widget::text::LineHeight::Absolute(iced::Pixels(
                    ICON_SIZE,
                )))
                .into(),
            emoji::EmojiRef::Custom { .. } => space().width(ICON_SIZE).height(ICON_SIZE).into(),
        },
    }
}

/// `.toolbar`: `--form-surface-background` (`--background-tertiary` in the dark theme) with
/// a `--background-modifier-accent` border. Its shadow is left out, as the tooltips' is (the
/// software renderer keeps a shadow on screen after its widget is gone).
fn bar_style(theme: &Theme) -> container::Style {
    let colors = theme.colors();
    let native = container::Style {
        background: Some(palette::form_surface(theme).into()),
        border: border::rounded(RADIUS)
            .width(BORDER)
            .color(colors.background_modifier_accent),
        ..container::Style::default()
    };
    skin::dressed(theme, Part::MessageActions, States::NONE, native)
}

/// `row` with `bar` (when there is one) floating at its top right: the bar's bottom edge
/// [`BOTTOM_UNDER_TOP`] under the top of the message (under the group spacing of a row that
/// starts a group), moved down to stay inside what the list shows.
///
/// The row is wrapped the same way with or without its bar, so that the bar showing does
/// not rebuild the row's widget state: its pointer area keeps knowing it is hovered and
/// says so when the pointer leaves, which takes the bar away again (#646).
pub fn over<'a, M: 'a>(
    row: Element<'a, M>,
    bar: Option<Element<'a, M>>,
    grouped: bool,
) -> Element<'a, M> {
    let top = if grouped { 0.0 } else { GROUP_SPACING };
    let lift = HEIGHT - BOTTOM_UNDER_TOP - top;
    let bar = bar.map(|bar| {
        float(bar)
            .translate(move |bounds, viewport| {
                // Up by `lift`, but not past the top of what is shown.
                let up = lift.min((bounds.y - viewport.y).max(0.0));
                Vector::new(0.0, -up)
            })
            .into()
    });
    IcedElement::new(Overhang { row, bar })
}

/// A row and its bar. The bar is laid out at the row's top right with room for its full
/// height even over a row lower than it, and drawn as the [`float`] overlay it is wrapped in.
/// Without a bar it is the row alone.
struct Overhang<'a, M> {
    row: Element<'a, M>,
    bar: Option<Element<'a, M>>,
}

impl<'a, M> Overhang<'a, M> {
    /// The row, then the bar.
    fn parts(&self) -> impl Iterator<Item = &Element<'a, M>> {
        std::iter::once(&self.row).chain(self.bar.as_ref())
    }

    fn parts_mut(&mut self) -> impl Iterator<Item = &mut Element<'a, M>> {
        std::iter::once(&mut self.row).chain(self.bar.as_mut())
    }
}

impl<M> Widget<M, Theme, iced::Renderer> for Overhang<'_, M> {
    fn children(&self) -> Vec<Tree> {
        self.parts().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.parts().collect::<Vec<_>>());
    }

    fn size(&self) -> Size<Length> {
        self.row.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let row = self
            .row
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        let size = row.size();
        let mut children = vec![row];
        if let Some(bar) = &mut self.bar {
            let bar = bar.as_widget_mut().layout(
                &mut tree.children[1],
                renderer,
                &layout::Limits::new(Size::ZERO, Size::new(size.width, f32::INFINITY)),
            );
            let x = (size.width - bar.size().width - RIGHT_INSET).max(0.0);
            children.push(bar.move_to((x, 0.0)));
        }
        layout::Node::with_children(size, children)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        for ((child, tree), layout) in self
            .parts_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            child
                .as_widget_mut()
                .operate(tree, layout, renderer, operation);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        // The bar is on top: it sees events first.
        let mut parts: Vec<_> = self
            .parts_mut()
            .zip(tree.children.iter_mut())
            .zip(layout.children())
            .collect();
        for ((child, tree), layout) in parts.iter_mut().rev() {
            child.as_widget_mut().update(
                tree, event, *layout, cursor, renderer, clipboard, shell, viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.parts()
            .zip(&tree.children)
            .zip(layout.children())
            .map(|((child, tree), layout)| {
                child
                    .as_widget()
                    .mouse_interaction(tree, layout, cursor, viewport, renderer)
            })
            .max()
            .unwrap_or_default()
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        for ((child, tree), layout) in self.parts().zip(&tree.children).zip(layout.children()) {
            child
                .as_widget()
                .draw(tree, renderer, theme, style, layout, cursor, viewport);
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, Theme, iced::Renderer>> {
        let children: Vec<overlay::Element<'b, M, Theme, iced::Renderer>> = self
            .parts_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
            .filter_map(|((child, tree), layout)| {
                child
                    .as_widget_mut()
                    .overlay(tree, layout, renderer, viewport, translation)
            })
            .collect();
        (!children.is_empty()).then(|| overlay::Group::with_children(children).overlay())
    }
}

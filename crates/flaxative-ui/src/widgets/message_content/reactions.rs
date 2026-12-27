//! The reactions row (`fork:fluxer_app/src/features/channel/components/MessageReactions.tsx`,
//! `MessageReactions.module.css`): one pill per emoji with its count, the user's own in the
//! brand tint; a click toggles the user's reaction. Resting on a pill for 500 ms shows who
//! reacted ("{emoji} reacted by A, B, and N others", `ReactionTooltip.tsx`,
//! `ReactionUtils.getReactionTooltip`) with "Click to view all reactions", which opens the
//! reactors modal. Opening the tooltip asks the store for the first three reactors
//! (`ReactionTooltip.tsx:69-89`); while they are on their way the card shows the spinner.
//! An animated custom emoji plays with "Play animated emoji" (`animate_emoji`), else while
//! its pill is hovered or its tooltip is open (`MessageReactions.tsx:142`). After the pills,
//! the add-reaction button (the emoji picker is Text chat 27's). Hidden when "Show emoji
//! reactions on messages" (`render_reactions`) is off.
//!
//! A right click on a custom emoji pill opens the expression menu.

use std::time::Duration;

use flaxative_core::App;
use flaxative_core::chat::EmojiRef;
use flaxative_core::chat::reactions::ReactionModel;
use flaxative_core::theme_css::{Part, States};
use fluxer_proto::{ReactionEmoji, Snowflake};
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, overlay, renderer};
use iced::time::Instant;
use iced::widget::text::LineHeight;
use iced::widget::{Column, Row, button, container, row, svg, text};
use iced::{
    Center, Color, Element as IcedElement, Event, Length, Padding, Pixels, Point, Rectangle, Size,
    Vector, border, mouse, window,
};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::skin;
use crate::theme::tokens::Colors;
use crate::widgets::emoji::{self, EmojiImages};
use crate::widgets::panel::moving;

/// `useHoverFloatingTooltip(500)`.
pub const TOOLTIP_DELAY: Duration = Duration::from_millis(500);
/// `CLICK_TO_VIEW_ALL_REACTIONS_DESCRIPTOR`, under the tooltip's text.
pub const CLICK_TO_VIEW_ALL: &str = "Click to view all reactions";
/// `ADD_REACTION_DESCRIPTOR`.
pub const ADD_REACTION: &str = "Add Reaction";

/// `.reactionsGrid { padding-top: 0.25rem }`, `.reactionContainer { margin-inline-end: 0.25rem }`.
const ROW_TOP: f32 = 4.0;
const PILL_GAP: f32 = 4.0;
/// `.reactionButton { border-radius: 0.5rem; border: 0.0625rem }`.
const RADIUS: f32 = 8.0;
/// `.reactionInner { padding: 0.125rem 0.375rem }`.
const INNER: Padding = Padding {
    top: 2.0,
    right: 6.0,
    bottom: 2.0,
    left: 6.0,
};
/// `.emoji { 1.25rem; margin: 0.125rem 0 }`.
pub const EMOJI_SIZE: f32 = 20.0;
const EMOJI_MARGIN: f32 = 2.0;
/// `.countWrapper { font-weight: 600; line-height: 1; height: 1rem;
/// margin-inline-start: 0.375rem }`, at the message's 1rem.
const COUNT_SIZE: f32 = 16.0;
const COUNT_GAP: f32 = 6.0;
/// `.reactionPickerButton { padding: 0.25rem 0.375rem }`, a 20 px `SmileyIcon`.
const PICKER_PADDING: Padding = Padding {
    top: 4.0,
    right: 6.0,
    bottom: 4.0,
    left: 6.0,
};
/// The height of a pill: the emoji with its margins, the inner padding and the border.
pub const PILL_HEIGHT: f32 = EMOJI_SIZE + 2.0 * EMOJI_MARGIN + INNER.top + INNER.bottom + 2.0;
/// The height of the row: a line of pills under its top padding.
pub const ROW_HEIGHT: f32 = ROW_TOP + PILL_HEIGHT;

/// `EmojiTooltipContent`: the tooltip card's emoji, text and subtext.
const TOOLTIP_EMOJI: f32 = 32.0;
const TOOLTIP_MAX_WIDTH: f32 = 240.0;
const TOOLTIP_PADDING: f32 = 10.0;
const TOOLTIP_GAP: f32 = 8.0;

/// Whether reactions are shown: the synced `render_reactions`, on unless it is `false`.
#[must_use]
pub fn visible(app: &App) -> bool {
    app.session
        .user_settings
        .as_ref()
        .is_none_or(|settings| settings.render_reactions())
}

/// `getEmojiNameWithColons`: `:name:` of a custom emoji or of a Unicode emoji the dataset
/// knows (its first name), else the emoji itself.
#[must_use]
pub fn emoji_name(emoji: &EmojiRef) -> String {
    match emoji {
        EmojiRef::Custom { name, .. } => format!(":{name}:"),
        EmojiRef::Unicode(surrogates) => flaxative_emoji::dataset()
            .by_surrogate(surrogates)
            .map_or_else(|| surrogates.clone(), |emoji| format!(":{}:", emoji.name())),
    }
}

/// `getReactionTooltip`: "{emoji} reacted by A, B, and N others", the names as the client
/// knows them (at most three) joined as an English list. Before anyone is known (the
/// original shows a spinner while it fetches them), the emoji's name alone.
#[must_use]
pub fn tooltip_text(model: &ReactionModel) -> String {
    let name = emoji_name(&model.emoji);
    let names = &model.tooltip_names;
    if names.is_empty() {
        return name;
    }
    let reactors = u32::try_from(names.len())
        .unwrap_or(u32::MAX)
        .max(model.count);
    let others = reactors.saturating_sub(u32::try_from(names.len()).unwrap_or(u32::MAX));
    let mut parts: Vec<String> = names.clone();
    match others {
        0 => {}
        1 => parts.push("1 other".to_owned()),
        n => parts.push(format!("{n} others")),
    }
    format!("{name} reacted by {}", conjunction(&parts))
}

pub(crate) use flaxative_core::chat::system_text::conjunction;

/// The colours of a pill.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PillStyle {
    pub background: Color,
    pub border: Color,
    /// The count's colour.
    pub text: Color,
}

/// What a pill is drawn on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    /// Under a message (`--background-primary`).
    Message,
    /// On a forum post card (`--background-secondary`, #620): a resting pill of others'
    /// reactions takes `--background-tertiary`, as the card's default reaction
    /// (`Forum.module.css` `.reaction`), so it stands out from the card.
    Card,
}

/// `.reactionButton`, `.reactionMe .reactionButton` and their `:hover`.
#[must_use]
pub fn pill_style(colors: &Colors, me: bool, hovered: bool) -> PillStyle {
    pill_style_on(colors, me, hovered, Surface::Message)
}

/// [`pill_style`] on `surface`.
#[must_use]
pub fn pill_style_on(colors: &Colors, me: bool, hovered: bool, surface: Surface) -> PillStyle {
    match (me, hovered) {
        (false, false) if surface == Surface::Card => PillStyle {
            background: colors.background_tertiary,
            border: Color::TRANSPARENT,
            text: colors.text_tertiary,
        },
        (true, false) => PillStyle {
            background: colors.brand_tint,
            border: colors.brand_tint_border,
            text: colors.text_on_brand_tint,
        },
        (true, true) => PillStyle {
            background: colors.brand_tint_hover,
            border: colors.brand_tint_border,
            text: colors.text_on_brand_tint,
        },
        (false, false) => PillStyle {
            background: colors.background_secondary,
            border: Color::TRANSPARENT,
            text: colors.text_tertiary,
        },
        (false, true) => PillStyle {
            background: colors.background_modifier_hover,
            border: colors.background_modifier_accent,
            text: colors.text_tertiary,
        },
    }
}

/// [`pill_style_on`] in `theme`: the light theme's rules where it has them
/// (`MessageReactions.module.css:95-118`; on a forum card `Forum.module.css:766-776`). A pill
/// of others' reactions is tinted with 6 % `--brand-primary-light` over the surface, its
/// border 10 %; hovered 8 % and a 12 % `--brand-primary` border; the user's own hovered pill
/// has a `--brand-primary-foreground` border. The count keeps its colour (`.countWrapper`).
#[must_use]
pub fn pill_style_in(theme: &Theme, me: bool, hovered: bool, surface: Surface) -> PillStyle {
    let colors = theme.colors();
    let style = pill_style_on(colors, me, hovered, surface);
    if !crate::theme::palette::is_light(theme) {
        return style;
    }
    let mix = crate::theme::palette::mix;
    let (light, brand) = (colors.brand_primary_light, colors.brand_primary);
    let (primary, secondary) = (colors.background_primary, colors.background_secondary);
    match (me, hovered, surface) {
        (true, true, _) => PillStyle {
            border: colors.brand_primary_foreground,
            ..style
        },
        (true, false, _) => style,
        // `.reaction`: 6 % over `--background-primary`, the border over `--background-secondary`,
        // `--text-primary` (`Forum.module.css:766-770`).
        (false, false, Surface::Card) => PillStyle {
            background: mix(primary, light, 6.0),
            border: mix(secondary, light, 10.0),
            text: colors.text_primary,
        },
        (false, false, Surface::Message) => PillStyle {
            background: mix(secondary, light, 6.0),
            border: mix(secondary, light, 10.0),
            ..style
        },
        (false, true, Surface::Message) => PillStyle {
            background: mix(secondary, light, 8.0),
            border: mix(secondary, brand, 12.0),
            ..style
        },
        // The forum module has no light hover rule.
        (false, true, Surface::Card) => style,
    }
}

/// What the user did in the row.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Context(Snowflake, Point),
    /// A pill was clicked: add the user's reaction, or take it back.
    Toggle(ReactionEmoji),
    /// "Click to view all reactions" of a pill's tooltip.
    OpenReactors(ReactionEmoji),
    /// The add-reaction button, with its bounds in window coordinates: the emoji picker opens
    /// beside it for the message.
    AddReaction(Rectangle),
    /// The pointer entered a pill or its open tooltip (`hovering`), or left both: its
    /// animated emoji plays meanwhile.
    Hover {
        emoji: ReactionEmoji,
        hovering: bool,
    },
    /// A pill's tooltip opened: its first reactors are asked for.
    TooltipOpened(ReactionEmoji),
}

/// What the row needs to draw emoji.
#[derive(Clone, Copy)]
pub struct Draw<'a> {
    pub images: Option<EmojiImages<'a>>,
    /// Animated custom emoji play (`animate_emoji`).
    pub animate: bool,
    /// The custom emoji whose pill is hovered (or whose tooltip is open), with the time since
    /// the hover began: it plays even when `animate` is off, from its first frame.
    pub hovered: Option<(Snowflake, Duration)>,
}

/// `useShouldAnimate({kind: 'emoji', isHovering})`: with "Play animated emoji" on, always;
/// otherwise while hovered.
#[must_use]
pub fn animates(animate_emoji: bool, hovered: bool) -> bool {
    animate_emoji || hovered
}

/// Whether `emoji`'s pill plays its animation, and the clock it plays on.
fn pill_draw<'a>(emoji: &EmojiRef, draw: Draw<'a>) -> (Option<EmojiImages<'a>>, bool) {
    let hovered = match (emoji, draw.hovered) {
        (EmojiRef::Custom { id, .. }, Some((hovered, since))) if *id == hovered => Some(since),
        _ => None,
    };
    let animate = animates(draw.animate, hovered.is_some());
    let images = draw.images.map(|images| match hovered {
        // Played by the hover alone: from the start of the hover, as the original's `<img>`
        // whose source just turned animated.
        Some(since) if !draw.animate => EmojiImages {
            elapsed: since,
            ..images
        },
        _ => images,
    });
    (images, animate)
}

/// The row of `reactions`, with the add-reaction button when `can_add`.
pub fn view<'a>(
    reactions: &[ReactionModel],
    can_add: bool,
    draw: Draw<'_>,
) -> Element<'a, Message> {
    let mut pills: Vec<Element<'a, Message>> = reactions
        .iter()
        .map(|reaction| {
            container(pill(reaction, draw))
                .padding(Padding {
                    right: PILL_GAP,
                    ..Padding::ZERO
                })
                .into()
        })
        .collect();
    if can_add && !reactions.is_empty() {
        pills.push(add_button());
    }
    container(IcedElement::from(
        Row::with_children(pills).wrap().vertical_spacing(PILL_GAP),
    ))
    .padding(Padding {
        top: ROW_TOP,
        ..Padding::ZERO
    })
    .into()
}

/// `emoji` `size` large from the pictures of the pill's size (the tooltip shows the pill's
/// picture, `hoveredEmojiUrl`).
pub(crate) fn emoji_view<'a, M: 'a>(
    emoji: &EmojiRef,
    size: f32,
    images: Option<EmojiImages<'_>>,
    animate: bool,
) -> Element<'a, M> {
    let as_widget = to_widget_emoji(emoji);
    match images {
        Some(images) => emoji::view_from(&as_widget, size, EMOJI_SIZE, &images, animate),
        None => match emoji {
            EmojiRef::Unicode(surrogates) => text(surrogates.clone())
                .size(size * 0.8)
                .line_height(LineHeight::Absolute(Pixels(size)))
                .into(),
            EmojiRef::Custom { .. } => iced::widget::space().width(size).height(size).into(),
        },
    }
}

/// The emoji a reaction names.
#[must_use]
pub fn from_reaction(emoji: &ReactionEmoji) -> EmojiRef {
    match emoji.id {
        Some(id) => EmojiRef::Custom {
            id,
            name: emoji.name.clone(),
            animated: emoji.animated,
        },
        None => EmojiRef::Unicode(emoji.name.clone()),
    }
}

/// The emoji as the emoji widget names it.
#[must_use]
pub fn to_widget_emoji(emoji: &EmojiRef) -> emoji::EmojiRef {
    match emoji {
        EmojiRef::Unicode(surrogates) => emoji::EmojiRef::Unicode(surrogates.clone()),
        EmojiRef::Custom { id, name, animated } => emoji::EmojiRef::Custom {
            id: *id,
            name: name.clone(),
            animated: *animated,
        },
    }
}

/// The width of a pill showing `count`, for laying out a single line of pills: the border,
/// the inner padding, the emoji, the gap and the count's digits (16 px semibold digits are
/// at most 10 px wide).
#[must_use]
pub fn pill_width(count: u32) -> f32 {
    let digits = u16::try_from(count.max(1).ilog10() + 1).map_or(10.0, f32::from);
    2.0 + INNER.left + INNER.right + EMOJI_SIZE + COUNT_GAP + 10.0 * digits
}

/// The gap after each pill of a row.
pub const PILL_SPACING: f32 = PILL_GAP;

/// A pill on its own, without the tooltip: the emoji and the count in the pill's colours,
/// sending `on_press` when clicked (none: drawn, but not clickable). The reactions row wraps
/// it in its tooltip; a forum post card shows its starter's reactions with it (#620).
pub fn pill_button<'a, M: Clone + 'a>(
    reaction: &ReactionModel,
    draw: Draw<'_>,
    surface: Surface,
    on_press: Option<M>,
) -> Element<'a, M> {
    let (images, animate) = pill_draw(&reaction.emoji, draw);
    pill_content(reaction, images, animate, surface, on_press)
}

fn pill_content<'a, M: Clone + 'a>(
    reaction: &ReactionModel,
    images: Option<EmojiImages<'_>>,
    animate: bool,
    surface: Surface,
    on_press: Option<M>,
) -> Element<'a, M> {
    let me = reaction.me;
    let count = text(reaction.count.to_string())
        .size(COUNT_SIZE)
        .line_height(LineHeight::Absolute(Pixels(COUNT_SIZE)))
        .font(FONT_SANS_SEMIBOLD)
        .align_x(Center)
        .style(move |theme: &Theme| text::Style {
            color: Some(pill_style_in(theme, me, false, surface).text),
        });
    let inner = row![
        container(emoji_view(&reaction.emoji, EMOJI_SIZE, images, animate)).padding(Padding {
            top: EMOJI_MARGIN,
            bottom: EMOJI_MARGIN,
            ..Padding::ZERO
        }),
        container(count).width(Length::Shrink).padding(Padding {
            left: COUNT_GAP,
            ..Padding::ZERO
        }),
    ]
    .align_y(Center);
    let button = button(container(inner).padding(INNER).height(PILL_HEIGHT - 2.0))
        .padding(Padding::new(1.0))
        .style(move |theme: &Theme, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let style = pill_style_in(theme, me, hovered, surface);
            let native = button::Style {
                background: Some(style.background.into()),
                text_color: style.text,
                border: border::rounded(RADIUS).width(1).color(style.border),
                ..button::Style::default()
            };
            skin::dressed_button(
                theme,
                Part::Reaction,
                skin::row_states(false, hovered),
                native,
            )
        })
        .on_press_maybe(on_press);
    moving(Part::Reaction, States::NONE, button)
}

fn pill<'a>(reaction: &ReactionModel, draw: Draw<'_>) -> Element<'a, Message> {
    let (images, animate) = pill_draw(&reaction.emoji, draw);
    let emoji = reaction.emoji.reaction_emoji();
    let button = pill_content(
        reaction,
        images,
        animate,
        Surface::Message,
        Some(Message::Toggle(emoji.clone())),
    );
    let button = match emoji.id {
        Some(id) => crate::screens::main::message_actions::row_input(
            button,
            move |position| Message::Context(id, position),
            None,
        ),
        None => button,
    };
    // The card is open only while the pill counts as hovered: its emoji plays as the pill's.
    let card = tooltip_card(reaction, images, animate);
    IcedElement::new(HoverCard {
        content: button,
        card,
        on_click: Message::OpenReactors(emoji.clone()),
        on_open: Message::TooltipOpened(emoji.clone()),
        on_enter: Message::Hover {
            emoji: emoji.clone(),
            hovering: true,
        },
        on_leave: Message::Hover {
            emoji,
            hovering: false,
        },
        delay: TOOLTIP_DELAY,
    })
}

/// `Spinner` (medium): three 8 px dots of `--text-secondary` at 30 %, drawn still.
fn spinner<'a>() -> Element<'a, Message> {
    let dot = || {
        container(iced::widget::space())
            .width(8)
            .height(8)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().text_secondary.scale_alpha(0.3).into()),
                border: border::rounded(4),
                ..container::Style::default()
            })
    };
    row![dot(), dot(), dot()].spacing(2).into()
}

/// `EmojiTooltipContent`: the emoji, who reacted, and "Click to view all reactions"; the
/// spinner in place of the text while the names are on their way (`isLoading`).
fn tooltip_card<'a>(
    reaction: &ReactionModel,
    images: Option<EmojiImages<'_>>,
    animate: bool,
) -> Element<'a, Message> {
    let body: Element<'a, Message> = if reaction.tooltip_loading {
        spinner()
    } else {
        Column::new()
            .push(
                text(tooltip_text(reaction))
                    .size(13.0)
                    .line_height(LineHeight::Absolute(Pixels(18.0)))
                    .font(FONT_SANS_MEDIUM),
            )
            .push(
                text(CLICK_TO_VIEW_ALL)
                    .size(12.0)
                    .line_height(LineHeight::Absolute(Pixels(16.0)))
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.colors().text_primary_muted),
                    }),
            )
            .into()
    };
    container(
        row![
            emoji_view(&reaction.emoji, TOOLTIP_EMOJI, images, animate),
            body
        ]
        .spacing(TOOLTIP_GAP)
        .align_y(Center),
    )
    .max_width(TOOLTIP_MAX_WIDTH)
    .padding(TOOLTIP_PADDING)
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_tertiary.into()),
            text_color: Some(colors.text_primary),
            border: border::rounded(8)
                .width(1)
                .color(colors.background_modifier_accent),
            ..container::Style::default()
        }
    })
    .into()
}

/// `.reactionPickerButton` with the 20 px smiley. A press publishes its bounds in window
/// coordinates, which the emoji picker opens beside (#1514); a button widget would take the
/// press, so the hovered look is a `hover` layer.
fn add_button<'a>() -> Element<'a, Message> {
    let face = |hovered: bool| -> Element<'a, Message> {
        let icon = svg(icons::svg(IconName::Smiley))
            .width(EMOJI_SIZE)
            .height(EMOJI_SIZE)
            .style(move |theme: &Theme, _| svg::Style {
                color: Some(if hovered {
                    theme.colors().text_primary
                } else {
                    theme.colors().text_tertiary
                }),
            });
        container(icon)
            .padding(PICKER_PADDING)
            .style(move |theme: &Theme| container::Style {
                background: hovered.then(|| theme.colors().background_modifier_hover.into()),
                border: border::rounded(RADIUS),
                ..container::Style::default()
            })
            .into()
    };
    let button = crate::widgets::popout::trigger(
        iced::widget::hover(face(false), face(true)),
        Message::AddReaction,
    );
    crate::widgets::tooltip::tooltip_for(button, ADD_REACTION, iced::widget::tooltip::Position::Top)
        .into()
}

/// A tooltip that can be clicked: `card` above `content` once the pointer has rested on it
/// for `delay` (publishing `on_open`); it stays while the pointer moves onto the card, and a
/// click on the card publishes `on_click`. `on_enter` and `on_leave` say when the pointer
/// enters the content and when it has left both the content and the open card.
struct HoverCard<'a> {
    content: Element<'a, Message>,
    card: Element<'a, Message>,
    on_click: Message,
    on_open: Message,
    on_enter: Message,
    on_leave: Message,
    delay: Duration,
}

/// The card's phase, and whether the pointer is over the content or the open card.
#[derive(Clone, Copy, Debug, Default)]
struct CardState {
    phase: HoverState,
    active: bool,
}

#[derive(Clone, Copy, Debug, Default)]
enum HoverState {
    #[default]
    Idle,
    Hovered {
        at: Instant,
    },
    Open {
        /// Where the card was last laid out, in window coordinates.
        card: Rectangle,
    },
}

impl HoverState {
    fn is_open(self) -> bool {
        matches!(self, Self::Open { .. })
    }
}

impl Widget<Message, Theme, iced::Renderer> for HoverCard<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<CardState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(CardState::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content), Tree::new(&self.card)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&[&self.content, &self.card]);
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if let Event::Mouse(_) | Event::Window(window::Event::RedrawRequested(_)) = event {
            let card_state = tree.state.downcast_mut::<CardState>();
            let state = &mut card_state.phase;
            // A redraw's time, so that the delay is the frames' clock.
            let now = match event {
                Event::Window(window::Event::RedrawRequested(at)) => *at,
                _ => Instant::now(),
            };
            let over = cursor.is_over(layout.bounds());
            match *state {
                HoverState::Idle if over => {
                    *state = HoverState::Hovered { at: now };
                    shell.request_redraw_at(now + self.delay);
                }
                HoverState::Hovered { .. } if !over => *state = HoverState::Idle,
                HoverState::Hovered { at } if now.saturating_duration_since(at) < self.delay => {
                    shell.request_redraw_at(at + self.delay);
                }
                HoverState::Hovered { .. } => {
                    *state = HoverState::Open {
                        card: Rectangle::default(),
                    };
                    shell.publish(self.on_open.clone());
                    shell.invalidate_layout();
                    shell.request_redraw();
                }
                HoverState::Open { card } => {
                    // The gap between the pill and the card counts as the card's.
                    let bridge = Rectangle {
                        y: card.y,
                        height: card.height + TOOLTIP_GAP + 1.0,
                        ..card
                    };
                    if !over && !cursor.is_over(bridge) {
                        *state = HoverState::Idle;
                        shell.invalidate_layout();
                        shell.request_redraw();
                    }
                }
                HoverState::Idle => {}
            }
            let active = over || state.is_open();
            if active != card_state.active {
                card_state.active = active;
                shell.publish(if active {
                    self.on_enter.clone()
                } else {
                    self.on_leave.clone()
                });
            }
        }
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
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
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        let open = tree.state.downcast_ref::<CardState>().phase.is_open();
        let (state, children) = (&mut tree.state, &mut tree.children);
        let mut children = children.iter_mut();
        let content = self.content.as_widget_mut().overlay(
            children.next()?,
            layout,
            renderer,
            viewport,
            translation,
        );
        let card_tree = children.next()?;
        let card = open.then(|| {
            overlay::Element::new(Box::new(CardOverlay {
                card: &mut self.card,
                tree: card_tree,
                state: state.downcast_mut::<CardState>(),
                anchor: layout.bounds() + translation,
                on_click: self.on_click.clone(),
                on_leave: self.on_leave.clone(),
            }))
        });
        if content.is_none() && card.is_none() {
            return None;
        }
        Some(overlay::Group::with_children(content.into_iter().chain(card).collect()).overlay())
    }
}

struct CardOverlay<'a, 'b> {
    card: &'b mut Element<'a, Message>,
    tree: &'b mut Tree,
    state: &'b mut CardState,
    /// The pill, in window coordinates.
    anchor: Rectangle,
    on_click: Message,
    on_leave: Message,
}

impl overlay::Overlay<Message, Theme, iced::Renderer> for CardOverlay<'_, '_> {
    fn layout(&mut self, renderer: &iced::Renderer, bounds: Size) -> layout::Node {
        let node = self.card.as_widget_mut().layout(
            self.tree,
            renderer,
            &layout::Limits::new(Size::ZERO, bounds),
        );
        let size = node.size();
        // Above the pill, centred on it, kept inside the window.
        let x = (self.anchor.center_x() - size.width / 2.0)
            .clamp(0.0, (bounds.width - size.width).max(0.0));
        let above = self.anchor.y - TOOLTIP_GAP - size.height;
        let y = if above >= 0.0 {
            above
        } else {
            self.anchor.y + self.anchor.height + TOOLTIP_GAP
        };
        if let HoverState::Open { card } = &mut self.state.phase {
            *card = Rectangle::new(Point::new(x, y), size);
        }
        node.move_to(Point::new(x, y))
    }

    fn operate(
        &mut self,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.card
            .as_widget_mut()
            .operate(self.tree, layout, renderer, operation);
    }

    fn draw(
        &self,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        self.card.as_widget().draw(
            self.tree,
            renderer,
            theme,
            style,
            layout,
            cursor,
            &layout.bounds(),
        );
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event
            && cursor.is_over(layout.bounds())
        {
            self.state.phase = HoverState::Idle;
            if std::mem::take(&mut self.state.active) {
                shell.publish(self.on_leave.clone());
            }
            shell.publish(self.on_click.clone());
            shell.capture_event();
            shell.invalidate_layout();
        }
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }
}

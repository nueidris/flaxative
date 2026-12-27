//! A surface of the client that a CSS theme can restyle: the community rail, the channel
//! list, the messages and the other large areas.
//!
//! Without a theme it is the native container. With one it draws the background, border,
//! corners and shadow the theme gives the part, moves to the part's `:hover` look and back over
//! the theme's transition, and plays its animation. [`moving`] does the last two for a part
//! that draws itself. iced clips to rectangles only, so what is inside a panel can reach over
//! its rounded corners.

use std::sync::Arc;
use std::time::{Duration, Instant};

use flaxative_core::theme_css::{self, Content, Easing, Part, Pseudo, States, Style};
use iced::advanced::renderer::Renderer as _;
use iced::advanced::text::{self, Paragraph as _, Renderer as _, Text};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::widget::container;
use iced::{Color, Event, Font, Length, Padding, Point, Rectangle, Size, Vector, mouse, window};

use crate::Element;
use crate::theme::fonts::{FONT_SANS, FONT_SANS_BOLD, FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::skin::{Moment, during, pixels, surface, to_iced};
use crate::theme::{Skin, Theme, user_fonts};

type Paragraph = <iced::Renderer as text::Renderer>::Paragraph;

/// The size of text a theme gives none.
const DEFAULT_FONT_SIZE: f32 = 16.0;

/// The time between two pictures of an animation, which may never end.
const FRAME: Duration = Duration::from_millis(33);

/// `content` as the panel `part`, drawn as `native` where the theme says nothing. The panel is
/// as large as its content and the theme's line around it.
pub fn panel<'a, Message: 'a>(
    part: Part,
    native: impl Fn(&Theme) -> container::Style + 'a,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    Element::new(Panel {
        part,
        states: States::NONE,
        native: Some(Box::new(native)),
        content: content.into(),
        skin: crate::theme::view_theme().skin(),
    })
}

/// `content`, which draws itself as `part` in `states` with [`dressed`], in the moves a theme
/// gives the part.
///
/// [`dressed`]: crate::theme::skin::dressed
pub fn moving<'a, Message: 'a>(
    part: Part,
    states: States,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let content = content.into();
    match crate::theme::view_theme().skin() {
        Some(skin) => Element::new(Panel {
            part,
            states,
            native: None,
            content,
            skin: Some(skin),
        }),
        None => content,
    }
}

/// `content` in the box a theme draws around `part`, which has none without a theme.
pub fn boxed<'a, Message: 'a>(
    part: Part,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let content = content.into();
    let Some(skin) = crate::theme::view_theme().skin() else {
        return content;
    };
    container(content)
        .padding(padding(&skin, part))
        .style(surface(part, |_| container::Style::default()))
        .into()
}

/// `content`, which fills the width it gets, in the box of [`boxed`]. The theme also sizes this
/// one, sets it in from the sides and moves it to its `:hover` look.
pub fn framed<'a, Message: 'a>(
    part: Part,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let content = content.into();
    let Some(skin) = crate::theme::view_theme().skin() else {
        return content;
    };
    let style = skin.style(part, States::NONE);
    let [_, right, _, left] = skin
        .margin(part)
        .map(|margin| margin.unwrap_or(0.0).max(0.0));
    let short = [style.width, style.max_width]
        .into_iter()
        .flatten()
        .filter_map(theme_css::Size::short_of_whole)
        .fold(0.0, f32::max);
    let inside = container(content).padding(padding(&skin, part));
    let frame = container(panel(part, |_| container::Style::default(), inside))
        .width(pixels(style.width).map_or(Length::Fill, Length::Fixed))
        .max_width(pixels(style.max_width).unwrap_or(f32::INFINITY))
        .max_height(pixels(style.max_height).unwrap_or(f32::INFINITY));
    container(frame)
        .width(Length::Fill)
        .padding(Padding::ZERO.left(left).right(right.max(short - left)))
        .into()
}

fn padding(skin: &Skin, part: Part) -> Padding {
    let [top, right, bottom, left] = skin.padding(part).map(Option::unwrap_or_default);
    Padding {
        top,
        right,
        bottom,
        left,
    }
}

struct Panel<'a, Message> {
    part: Part,
    /// The part's own states, without the pointer's.
    states: States,
    /// `None` for content that draws itself.
    native: Option<container::StyleFn<'a, Theme>>,
    content: Element<'a, Message>,
    skin: Option<Arc<Skin>>,
}

#[derive(Debug, Default)]
struct State {
    hover: Hover,
    clock: Option<Clock>,
    /// The window is not the one in use, so that nothing has to be animated for long.
    in_background: bool,
    label: Option<Label>,
}

/// The way between the idle and the hovered look.
#[derive(Debug, Default)]
struct Hover {
    /// 0 for the idle look and 1 for the hovered one.
    progress: f32,
    hovered: bool,
    /// Where the move under way started, and when.
    under_way: Option<(f32, Instant)>,
}

impl Hover {
    const fn at(hovered: bool) -> Self {
        Self {
            progress: if hovered { 1.0 } else { 0.0 },
            hovered,
            under_way: None,
        }
    }

    fn rests(&self, hovered: bool) -> bool {
        self.hovered == hovered && self.under_way.is_none()
    }

    /// Moves on to what `now` shows. A move that turns round halfway back takes the part of
    /// the time that is left of the way, as in CSS.
    fn step(&mut self, hovered: bool, (duration, easing): (Duration, Easing), now: Instant) {
        if self.hovered != hovered {
            self.hovered = hovered;
            self.under_way = Some((self.progress, now));
        }
        let Some((from, start)) = self.under_way else {
            return;
        };
        let to = if hovered { 1.0 } else { 0.0 };
        let whole = duration.mul_f32((to - from).abs().min(1.0));
        let elapsed = now.saturating_duration_since(start);
        if elapsed >= whole {
            *self = Self::at(hovered);
        } else {
            self.progress = from + (to - from) * easing.at(elapsed.div_duration_f32(whole));
        }
    }
}

/// How long the animation `name` has been playing.
#[derive(Debug)]
struct Clock {
    name: Option<String>,
    start: Instant,
    now: Instant,
}

/// The text a theme writes on the panel, shaped.
#[derive(Debug)]
struct Label {
    shown: LabelText,
    text: Paragraph,
}

/// What a label is shaped from.
#[derive(Debug, PartialEq)]
struct LabelText {
    content: String,
    size: f32,
    font: Font,
    /// Of the fonts the user chose.
    generation: u64,
}

impl LabelText {
    fn of(style: &Style) -> Option<Self> {
        let Some(Content::Text(content)) = &style.content else {
            return None;
        };
        Some(Self {
            content: content.clone(),
            size: style.font_size.unwrap_or(DEFAULT_FONT_SIZE),
            font: sans(style.font_weight.unwrap_or(400)),
            generation: user_fonts::generation(),
        })
    }

    fn shape(&self) -> Paragraph {
        Paragraph::with_text(Text {
            content: &self.content,
            bounds: Size::INFINITE,
            size: self.size.into(),
            line_height: text::LineHeight::default(),
            font: self.font,
            align_x: text::Alignment::Default,
            align_y: iced::alignment::Vertical::Top,
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::None,
        })
    }
}

impl State {
    fn moment(&self) -> Moment {
        Moment {
            hover: self.hover.under_way.map(|_| self.hover.progress),
            elapsed: self
                .clock
                .as_ref()
                .map(|clock| clock.now.saturating_duration_since(clock.start)),
        }
    }

    /// Moves `part` on, and asks for the next picture while there is more to come.
    fn update<Message>(
        &mut self,
        skin: &Skin,
        (part, own): (Part, States),
        event: &Event,
        (hovered, visible): (bool, bool),
        shell: &mut Shell<'_, Message>,
    ) {
        match event {
            Event::Window(window::Event::Focused) => {
                self.in_background = false;
                if self.clock.is_some() {
                    shell.request_redraw();
                }
            }
            Event::Window(window::Event::Unfocused) => self.in_background = true,
            _ => {}
        }
        let states = if hovered {
            own.union(States::HOVER)
        } else {
            own
        };
        let now = match event {
            Event::Window(window::Event::RedrawRequested(now)) => Some(*now),
            _ => None,
        };
        if !self.hover.rests(hovered) {
            // A list has a single pointer target. A slow exit on every row
            // leaves a trail and keeps repainting rows already scrolled away.
            if !visible || (!hovered && matches!(part, Part::DmItem | Part::ChannelItem)) {
                self.hover = Hover::at(false);
                if visible {
                    shell.request_redraw();
                }
            } else if !skin.reacts(part, own) {
                self.hover = Hover::at(hovered);
            } else if let Some(now) = now {
                self.hover.step(hovered, skin.transition(part, states), now);
            }
            if visible && !self.in_background && !self.hover.rests(hovered) {
                shell.request_redraw();
            }
        }
        let Some(now) = now else {
            return;
        };
        let Some(motion) = skin.motion(part, states) else {
            self.clock = None;
            return;
        };
        let clock = match &mut self.clock {
            Some(clock) if clock.name == motion.animation.name => {
                clock.now = now;
                clock
            }
            clock => clock.insert(Clock {
                name: motion.animation.name.clone(),
                start: now,
                now,
            }),
        };
        let played = now.saturating_duration_since(clock.start);
        if visible && !self.in_background && motion.animation.runs(played) {
            shell.request_redraw_at(window::RedrawRequest::At(now + FRAME));
        }
    }
}

impl<Message> Panel<'_, Message> {
    /// The look of the panel at `moment`, unless its content draws it.
    fn style(
        &self,
        theme: &Theme,
        hovered: bool,
        moment: Moment,
        size: Size,
    ) -> Option<container::Style> {
        let native = self.native.as_ref()?(theme);
        let states = if hovered {
            self.states.union(States::HOVER)
        } else {
            self.states
        };
        Some(match &self.skin {
            Some(skin) => skin.surface_at(self.part, states, native, size, moment),
            None => native,
        })
    }

    /// The skin, for what a panel draws and content that draws itself does not have.
    fn dress(&self) -> Option<&Skin> {
        self.skin.as_deref().filter(|_| self.native.is_some())
    }
}

impl<Message> Widget<Message, Theme, iced::Renderer> for Panel<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let label = &mut tree.state.downcast_mut::<State>().label;
        let dress = self.skin.as_deref().filter(|_| self.native.is_some());
        match dress
            .and_then(|skin| skin.pseudo(self.part, Pseudo::After))
            .and_then(LabelText::of)
        {
            Some(shown) if label.as_ref().is_none_or(|label| label.shown != shown) => {
                *label = Some(Label {
                    text: shown.shape(),
                    shown,
                });
            }
            Some(_) => {}
            None => *label = None,
        }
        // As in CSS, the content is inside the line, and a fixed size includes it.
        let line = dress.map_or(0.0, |skin| skin.line(self.part));
        let size = self.content.as_widget().size();
        let mut inside = *limits;
        if let Length::Fixed(width) = size.width {
            inside = inside.max_width(width);
        }
        if let Length::Fixed(height) = size.height {
            inside = inside.max_height(height);
        }
        let lines = Size::new(line * 2.0, line * 2.0);
        let content = self.content.as_widget_mut().layout(
            &mut tree.children[0],
            renderer,
            &inside.shrink(lines),
        );
        let size = content.size() + lines;
        layout::Node::with_children(size, vec![content.translate(Vector::new(line, line))])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(content) = layout.children().next() {
            self.content.as_widget_mut().operate(
                &mut tree.children[0],
                content,
                renderer,
                operation,
            );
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
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if let Some(skin) = &self.skin {
            let bounds = layout.bounds();
            tree.state.downcast_mut::<State>().update(
                skin,
                (self.part, self.states),
                event,
                (
                    cursor.is_over(bounds) && cursor.is_over(*viewport),
                    bounds.intersects(viewport),
                ),
                shell,
            );
        }
        if let Some(content) = layout.children().next() {
            self.content.as_widget_mut().update(
                &mut tree.children[0],
                event,
                content,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        inherited: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_ref::<State>();
        let moment = state.moment();
        let style = self.style(theme, state.hover.hovered, moment, bounds.size());
        if let Some(style) = &style {
            container::draw_background(renderer, style, bounds);
        }
        let color = style
            .and_then(|style| style.text_color)
            .unwrap_or(inherited.text_color);
        if let Some(content) = layout.children().next() {
            let mut draw = || {
                self.content.as_widget().draw(
                    &tree.children[0],
                    renderer,
                    theme,
                    &renderer::Style { text_color: color },
                    content,
                    cursor,
                    viewport,
                );
            };
            if self.native.is_none() {
                during(self.part, moment, draw);
            } else {
                draw();
            }
        }
        if let Some(skin) = self.dress()
            && let Some(label) = &state.label
            && let Some(look) = skin.pseudo(self.part, Pseudo::After)
        {
            let inside = bounds.shrink(skin.line(self.part));
            draw_label(renderer, look, label, inside, color, viewport);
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
        layout
            .children()
            .next()
            .map_or_else(mouse::Interaction::default, |content| {
                self.content.as_widget().mouse_interaction(
                    &tree.children[0],
                    content,
                    cursor,
                    viewport,
                    renderer,
                )
            })
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout.children().next()?,
            renderer,
            viewport,
            translation,
        )
    }
}

/// The text a theme writes on a panel, over its content and its line. `inside` is what its
/// offsets are measured from.
fn draw_label(
    renderer: &mut iced::Renderer,
    style: &Style,
    label: &Label,
    inside: Rectangle,
    inherited: Color,
    viewport: &Rectangle,
) {
    let size = label.text.min_bounds();
    let [top, right, bottom, left] = style.inset.map(pixels);
    let place = Rectangle::new(
        Point::new(
            match (left, right) {
                (None, Some(right)) => inside.x + inside.width - right - size.width,
                _ => inside.x + left.unwrap_or(0.0),
            },
            match (top, bottom) {
                (None, Some(bottom)) => inside.y + inside.height - bottom - size.height,
                _ => inside.y + top.unwrap_or(0.0),
            },
        ),
        size,
    );
    let Some(clip) = place.expand(1.0).intersection(viewport) else {
        return;
    };
    let color = style.color.map_or(inherited, to_iced);
    renderer.with_layer(clip, |renderer| {
        renderer.fill_paragraph(
            &label.text,
            place.position(),
            color.scale_alpha(style.opacity.unwrap_or(1.0)),
            clip,
        );
    });
}

/// The client's font in the nearest of its weights.
const fn sans(weight: u16) -> Font {
    match weight {
        ..450 => FONT_SANS,
        450..550 => FONT_SANS_MEDIUM,
        550..650 => FONT_SANS_SEMIBOLD,
        650.. => FONT_SANS_BOLD,
    }
}

#[cfg(test)]
mod tests {
    use iced::widget::Space;

    use super::*;
    use crate::UiMessage;
    use crate::offscreen::Offscreen;

    #[test]
    fn a_list_sweep_clears_the_previous_row_on_the_first_exit_frame() {
        let sheet = theme_css::Theme::parse(
            "
            [class*='dmItem_'] { background: #000; transition: background-color 5s linear }
            [class*='dmItem_']:hover { background: #c80000 }
        ",
        )
        .unwrap();
        let skin = Skin::new(&sheet, Theme::DARK, Size::new(200.0, 200.0), false).unwrap();
        let mut renderer = Offscreen::tiny_skia().with_theme(skin.theme());
        let view = || -> Element<'_, UiMessage> {
            let rows = (0..5).map(|_| {
                panel(
                    Part::DmItem,
                    |_| container::Style::default(),
                    Space::new().width(40).height(20),
                )
            });
            iced::widget::Column::with_children(rows).into()
        };
        let start = Instant::now();
        for row in 0_u16..5 {
            let cursor = Point::new(10.0, 10.0 + 20.0 * f32::from(row));
            for ms in [0, 6000] {
                let tick = Event::Window(window::Event::RedrawRequested(
                    start + Duration::from_millis(u64::from(row) * 6010 + ms),
                ));
                renderer.event(view(), (40, 100), cursor, &tick);
            }
            let image = renderer.render_at(view(), (40, 100), mouse::Cursor::Available(cursor));
            for y in 0..5 {
                assert_eq!(
                    image.get_pixel(10, y * 20 + 10).0[0],
                    if y == u32::from(row) { 200 } else { 0 }
                );
            }
            let exit = renderer.render_at(view(), (40, 100), mouse::Cursor::Unavailable);
            assert_eq!(exit.get_pixel(10, u32::from(row) * 20 + 10).0[0], 0);
        }
    }

    #[test]
    fn a_panel_moves_over_the_time_the_theme_gives_and_back() {
        let start = Instant::now();
        let after = |ms| start + Duration::from_millis(ms);
        let linear = (Duration::from_millis(200), Easing::Linear);
        let near = |hover: &Hover, progress: f32| {
            let off = (hover.progress - progress).abs();
            assert!(off < 1e-4, "{hover:?} instead of {progress}");
        };
        let mut hover = Hover::default();
        hover.step(true, linear, start);
        near(&hover, 0.0);
        hover.step(true, linear, after(50));
        near(&hover, 0.25);
        // Back from a quarter of the way takes a quarter of the time.
        hover.step(false, linear, after(60));
        near(&hover, 0.25);
        hover.step(false, linear, after(85));
        near(&hover, 0.125);
        hover.step(false, linear, after(110));
        near(&hover, 0.0);
        assert!(hover.rests(false) && !hover.rests(true));
        hover.step(true, (Duration::ZERO, Easing::Linear), after(111));
        assert!(hover.rests(true));
        // The way back starts slowly too, instead of running the way there backwards.
        let slow = (Duration::from_millis(100), Easing::EaseIn);
        hover.step(false, slow, after(200));
        hover.step(false, slow, after(220));
        near(&hover, 1.0 - Easing::EaseIn.at(0.2));
    }

    /// The red of `part` 20 s after a first frame with the pointer at `cursor`, drawn by a
    /// panel or by its own content, under a theme whose moves all take 40 s.
    fn red_after_20_s(css: &str, part: Part, cursor: Point, reduced_motion: bool) -> u8 {
        const SIZE: (u32, u32) = (40, 40);
        let sheet = theme_css::Theme::parse(css).expect("a style sheet");
        let window = Size::new(1280.0, 720.0);
        let skin = Skin::new(&sheet, Theme::DARK, window, reduced_motion).expect("a theme");
        let mut offscreen = Offscreen::tiny_skia().with_theme(skin.theme());
        let view = || -> Element<'_, UiMessage> {
            let native = |_: &Theme| container::Style::default();
            let content = Space::new().width(20).height(20);
            if part == Part::DmItem {
                moving(
                    part,
                    States::NONE,
                    container(content).style(surface(part, native)),
                )
            } else {
                panel(part, native, content)
            }
        };
        let first = Instant::now()
            .checked_sub(Duration::from_secs(20))
            .expect("the machine has been on for longer");
        let redraw = Event::Window(window::Event::RedrawRequested(first));
        offscreen.event(view(), SIZE, cursor, &redraw);
        let image = offscreen.render_at(view(), SIZE, mouse::Cursor::Available(cursor));
        image.get_pixel(10, 10).0[0]
    }

    #[test]
    fn a_frame_has_the_size_and_the_place_the_theme_gives_it() {
        const SIZE: (u32, u32) = (100, 40);
        const STATUS: &str = "UserProfilePopout.module__profileCustomStatus_";
        let window = Size::new(1280.0, 720.0);
        // The red box of the part: left, top, right and bottom.
        let frame = |css: &str| {
            let css = format!("[class*='{STATUS}'] {{ background: #c80000; {css} }}");
            let sheet = theme_css::Theme::parse(&css).expect("a style sheet");
            let skin = Skin::new(&sheet, Theme::DARK, window, false).expect("a theme");
            let mut offscreen = Offscreen::tiny_skia().with_theme(skin.theme());
            let content = Space::new().width(Length::Fill).height(16);
            let view: Element<'_, UiMessage> = framed(Part::ProfileCardStatus, content);
            let image = offscreen.render_at(view, SIZE, mouse::Cursor::Unavailable);
            image
                .enumerate_pixels()
                .filter(|(_, _, pixel)| pixel.0[0] == 200)
                .fold(
                    [u32::MAX, u32::MAX, 0, 0],
                    |[left, top, right, bottom], (x, y, _)| {
                        [left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1)]
                    },
                )
        };
        for (css, expected) in [
            ("", [0, 0, 100, 16]),
            ("padding: 2px 0", [0, 0, 100, 20]),
            ("width: 60px", [0, 0, 60, 16]),
            ("width: 60px; max-width: 50px", [0, 0, 50, 16]),
            ("max-width: 300px", [0, 0, 100, 16]),
            ("width: calc(100% - 20px)", [0, 0, 80, 16]),
            ("width: calc(100% - 20px); margin-left: 5px", [5, 0, 85, 16]),
            ("margin: 0 10px 0 5px", [5, 0, 90, 16]),
            ("max-height: 10px", [0, 0, 100, 10]),
            ("max-height: 30px", [0, 0, 100, 16]),
        ] {
            assert_eq!(frame(css), expected, "{css}");
        }
    }

    const ON: Point = Point::new(10.0, 10.0);
    const OFF: Point = Point::new(35.0, 35.0);

    #[test]
    fn a_frame_shows_how_far_an_animation_and_a_transition_are() {
        let half = |red: u8| assert!((100..110).contains(&red), "{red} of 200");
        for (part, class) in [
            (
                Part::GuildNavbar,
                "GuildNavbar.module__guildNavbarContainer_",
            ),
            (Part::DmItem, "DirectMessageList.module__dmItem_"),
        ] {
            let animated = format!(
                "@keyframes glow {{ from {{ background-color: #000000 }}
                                    to {{ background-color: #c80000 }} }}
                 [class*='{class}'] {{ background-color: #000000;
                                       animation: glow 40s linear }}"
            );
            half(red_after_20_s(&animated, part, OFF, false));

            let hovered = format!(
                "[class*='{class}'] {{ background-color: #000000;
                                       transition: background-color 40s linear }}
                 [class*='{class}']:hover {{ background-color: #c80000 }}"
            );
            half(red_after_20_s(&hovered, part, ON, false));
            assert_eq!(red_after_20_s(&hovered, part, OFF, false), 0);

            if part == Part::GuildNavbar {
                assert_eq!(red_after_20_s(&animated, part, OFF, true), 0);
                assert_eq!(red_after_20_s(&hovered, part, ON, true), 200);
            }
        }
    }
}

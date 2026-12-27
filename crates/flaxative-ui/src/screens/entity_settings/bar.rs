//! The unsaved-changes bar: while the open tab has changes not yet saved, it takes the
//! header's place ("You have unsaved changes.", "Reset", "Save changes") on
//! `--background-primary`; when the caller's flash counter grows (the user tried to leave),
//! the header turns `--status-danger` with white text for 300 ms.
//!
//! The original: `DLG/components/SettingsModalHeader.{tsx,module.css}` (the banner in the
//! header, its colours), `DLG/shared/UnsavedChangesBannerContent.tsx` (the strings and the
//! two small buttons, Save `submitting` while saving) and
//! `feat/user/hooks/useUnsavedChangesFlash.ts` (a flash per new trigger, 300 ms).
//! The original's fades are kept (#777 item 5): [`header`] fades the title out and the bar
//! in (and back) over 250 ms each (`AnimatePresence mode="wait"`, `duration: 0.25`), and the
//! flash's colours change over 200 ms (`.headerTransition`); with reduced motion both are
//! immediate. A bar that goes away has no model left to fade out with: the title then fades
//! in after the bar's 250 ms are over.
//!
//! The bar is a plain UI model ([`BarModel`]); whoever fills it decides what Reset and Save
//! do. The flash is the bar's own: [`FlashState`] lives in the widget tree, so a view only
//! passes the counter.

use std::time::{Duration, Instant};

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::widget::{Column, button, container, row, space, stack, text};
use iced::{
    Center, Color, Element as IcedElement, Event, Fill, Length, Padding, Pixels, Rectangle, Size,
    Vector, border, mouse, window,
};

use super::shell::{HEADER_HEIGHT, HEADER_PADDING_X, Message};
use crate::Element;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::{Theme, palette};
use crate::widgets::settings_shell::{self, Room};

/// How long the header stays red after a blocked navigation
/// (`useUnsavedChangesFlash.ts`: `setTimeout(() => setFlashBanner(false), 300)`).
pub const FLASH_DURATION: Duration = Duration::from_millis(300);

/// `transition={{duration: 0.25}}` of each side of the swap between title and bar.
pub const FADE: Duration = Duration::from_millis(250);
/// `.headerTransition { transition-duration: 200ms }`: the flash's colours.
pub const COLOR_FADE: Duration = Duration::from_millis(200);

/// `.bannerText { font-weight: 500; font-size: 0.875rem; line-height: 1.25rem }`.
const TEXT_SIZE: f32 = 14.0;
const TEXT_LINE_HEIGHT: f32 = 20.0;
/// The save error under the text: the size of a field error.
const ERROR_SIZE: f32 = 12.0;
const ERROR_LINE_HEIGHT: f32 = 16.0;
/// `.bannerActions { gap: 0.75rem }`.
const ACTIONS_GAP: f32 = 12.0;
/// `.button.small { height: 2.125rem; min-width: 3.5rem; padding: 0.375rem 0.625rem }`.
const BUTTON_HEIGHT: f32 = 34.0;
const BUTTON_PADDING: Padding = Padding {
    top: 6.0,
    right: 10.0,
    bottom: 6.0,
    left: 10.0,
};
/// `.button { font-size: 0.8125rem; line-height: 1.125rem }`.
const BUTTON_TEXT_SIZE: f32 = 13.0;
const BUTTON_LINE_HEIGHT: f32 = 18.0;
/// The spinner of a submitting button: three 6 px dots, 4 px apart.
const DOT: f32 = 6.0;
const DOT_GAP: f32 = 4.0;

/// What the bar shows. Present only while the open tab has unsaved changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BarModel {
    /// "You have unsaved changes." (or the tab's own `bannerText`).
    pub text: String,
    /// "Reset".
    pub reset_label: String,
    /// "Save changes".
    pub save_label: String,
    /// The save is on its way: Save shows its spinner, neither button answers.
    pub saving: bool,
    /// The last save failed: the original's message, under the text.
    pub error: Option<String>,
    /// Grows by one each time the user is stopped from leaving; each new value flashes the
    /// bar. The value the bar first appears with does not.
    pub flash: u32,
}

/// The flash of the bar: the last counter seen and when it last grew.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlashState {
    seen: u32,
    since: Option<Instant>,
}

impl FlashState {
    /// A bar that appears with the counter at `flash`: not flashing.
    #[must_use]
    pub fn new(flash: u32) -> Self {
        Self {
            seen: flash,
            since: None,
        }
    }

    /// Takes in the counter at `now`: a value above the last one seen starts the flash
    /// again (`flashTrigger > lastFlashTrigger`); a lower one is only noted.
    pub fn observe(&mut self, flash: u32, now: Instant) {
        if flash > self.seen {
            self.since = Some(now);
        }
        self.seen = flash;
    }

    /// Whether the bar is red at `now`.
    #[must_use]
    pub fn is_flashing(&self, now: Instant) -> bool {
        self.until().is_some_and(|until| now < until)
    }

    /// When the current flash ends, if one started.
    #[must_use]
    pub fn until(&self) -> Option<Instant> {
        self.since.map(|since| since + FLASH_DURATION)
    }

    /// How red the bar is at `now`, from 0 to 1: up over [`COLOR_FADE`] when the flash
    /// starts, down over it when the flash ends (at once with `reduced` motion).
    #[must_use]
    pub fn redness(&self, now: Instant, reduced: bool) -> f32 {
        let Some(since) = self.since else {
            return 0.0;
        };
        if reduced {
            return if self.is_flashing(now) { 1.0 } else { 0.0 };
        }
        let fade = COLOR_FADE.as_secs_f32();
        let elapsed = now.saturating_duration_since(since).as_secs_f32();
        let flash = FLASH_DURATION.as_secs_f32();
        if elapsed < flash {
            (elapsed / fade).min(1.0)
        } else {
            // Down from where the rise had got to.
            let peak = (flash / fade).min(1.0);
            (peak - (elapsed - flash) / fade).max(0.0)
        }
    }

    /// Whether the colour is still moving at `now`.
    fn animating(&self, now: Instant) -> bool {
        self.since
            .is_some_and(|since| now < since + FLASH_DURATION + COLOR_FADE)
    }
}

/// `a` moved towards `b` by `t` (0 to 1), in sRGB as CSS's colour transitions.
fn mix(a: Color, b: Color, t: f32) -> Color {
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

/// The bar, the size of the header it replaces.
pub fn view<'a, M: Clone + From<Message> + 'a>(
    model: BarModel,
    reduced_motion: bool,
) -> Element<'a, M> {
    view_in(model, reduced_motion, None)
}

fn view_in<'a, M: Clone + From<Message> + 'a>(
    model: BarModel,
    reduced_motion: bool,
    room: Option<&Room>,
) -> Element<'a, M> {
    // The text inherits its colour from the flash: `--text-primary`, white while red.
    let words = Column::new()
        .push(
            text(model.text)
                .size(TEXT_SIZE)
                .line_height(Pixels(TEXT_LINE_HEIGHT))
                .font(FONT_SANS_MEDIUM),
        )
        .push(model.error.map(|error| {
            text(error)
                .size(ERROR_SIZE)
                .line_height(Pixels(ERROR_LINE_HEIGHT))
                .style(palette::text::danger)
        }))
        .width(Fill);
    let reset = small_button(
        text_label(&model.reset_label),
        palette::button::secondary,
        (!model.saving).then(|| M::from(Message::Reset)),
    );
    let save_label: Element<'a, M> = if model.saving {
        // `Button submitting`: the label kept for the width but hidden, the spinner over it.
        stack![
            text_label(&model.save_label).color(Color::TRANSPARENT),
            container(spinner()).center(Fill),
        ]
        .into()
    } else {
        text_label(&model.save_label).into()
    };
    let save = small_button(
        save_label,
        palette::button::primary,
        (!model.saving).then(|| M::from(Message::Save)),
    );
    let content = container(
        row![words, row![reset, save].spacing(ACTIONS_GAP)]
            .spacing(ACTIONS_GAP)
            .align_y(Center),
    )
    .width(Fill)
    .height(HEADER_HEIGHT - 1.0)
    .center_y(HEADER_HEIGHT - 1.0)
    .padding(Padding {
        left: HEADER_PADDING_X,
        right: HEADER_PADDING_X,
        ..Padding::ZERO
    })
    .style(palette::container::transparent);
    Flash {
        content: content.into(),
        flash: model.flash,
        reduced_motion,
        room: room.cloned(),
    }
    .into()
}

/// The header of a settings screen: `title` (the screen's title row), or the bar while
/// there is one, the swap faded (`AnimatePresence mode="wait"`): the old side fades out over
/// [`FADE`], then the new one in over [`FADE`]. With `reduced_motion` the swap is immediate.
pub fn header<'a, M: Clone + From<Message> + 'a>(
    title: Element<'a, M>,
    bar: Option<BarModel>,
    reduced_motion: bool,
) -> Element<'a, M> {
    header_in(title, bar, reduced_motion, None)
}

/// [`header`] of the settings dialog whose sizes are in `room`: the colours that fill it are
/// opaque and keep inside the dialog's round corner. With `None` it is [`header`].
pub fn header_in<'a, M: Clone + From<Message> + 'a>(
    title: Element<'a, M>,
    bar: Option<BarModel>,
    reduced_motion: bool,
    room: Option<&Room>,
) -> Element<'a, M> {
    Fade {
        title,
        bar: bar.map(|bar| view_in(bar, reduced_motion, room)),
        reduced_motion,
        room: room.cloned(),
    }
    .into()
}

/// `color` over the whole header at `bounds`, as the header of a dialog when it is in one.
fn fill(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    room: Option<&Room>,
    bounds: Rectangle,
    color: Color,
) {
    let radius = room.map_or_else(border::Radius::default, |room| room.page_corner(theme));
    renderer::Renderer::fill_quad(
        renderer,
        renderer::Quad {
            bounds,
            border: border::rounded(radius),
            ..renderer::Quad::default()
        },
        color,
    );
}

/// Which side of the header shows, and since when.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FadeState {
    bar: bool,
    since: Option<Instant>,
}

/// What [`FadeState`] draws at a moment: the side, and how opaque it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FadeFrame {
    /// The title, at this opacity.
    Title(f32),
    /// The bar, at this opacity.
    Bar(f32),
}

impl FadeState {
    /// A header that first shows the bar (`bar`) or the title: no fade.
    #[must_use]
    pub fn new(bar: bool) -> Self {
        Self { bar, since: None }
    }

    /// Takes in whether the bar shows at `now`: a change starts the swap.
    pub fn observe(&mut self, bar: bool, now: Instant) {
        if bar != self.bar {
            self.bar = bar;
            self.since = Some(now);
        }
    }

    /// What shows at `now`: the old side fading out, then the new one fading in. The bar
    /// that went away is not drawn while it fades out (there is no bar left).
    #[must_use]
    pub fn frame(&self, now: Instant, reduced: bool) -> FadeFrame {
        let new = |opacity| {
            if self.bar {
                FadeFrame::Bar(opacity)
            } else {
                FadeFrame::Title(opacity)
            }
        };
        let Some(since) = self.since.filter(|_| !reduced) else {
            return new(1.0);
        };
        let fade = FADE.as_secs_f32();
        let elapsed = now.saturating_duration_since(since).as_secs_f32();
        if elapsed < fade {
            let out = 1.0 - elapsed / fade;
            if self.bar {
                FadeFrame::Title(out)
            } else {
                FadeFrame::Bar(0.0)
            }
        } else {
            new(((elapsed - fade) / fade).min(1.0))
        }
    }

    fn animating(&self, now: Instant) -> bool {
        self.since.is_some_and(|since| now < since + FADE * 2)
    }
}

/// The header's swap between the title and the bar.
struct Fade<'a, M> {
    title: Element<'a, M>,
    bar: Option<Element<'a, M>>,
    reduced_motion: bool,
    room: Option<Room>,
}

/// What [`Fade`] keeps: the swap, and the frame last drawn.
struct FadeTree {
    state: FadeState,
    frame: FadeFrame,
}

impl<M> Fade<'_, M> {
    /// The side events go to and that is laid out: the bar while there is one.
    fn current(&self) -> &Element<'_, M> {
        self.bar.as_ref().unwrap_or(&self.title)
    }
}

impl<M> Widget<M, Theme, iced::Renderer> for Fade<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<FadeTree>()
    }

    fn state(&self) -> tree::State {
        let bar = self.bar.is_some();
        tree::State::new(FadeTree {
            state: FadeState::new(bar),
            frame: if bar {
                FadeFrame::Bar(1.0)
            } else {
                FadeFrame::Title(1.0)
            },
        })
    }

    fn children(&self) -> Vec<Tree> {
        std::iter::once(Tree::new(&self.title))
            .chain(self.bar.as_ref().map(Tree::new))
            .collect()
    }

    fn diff(&self, tree: &mut Tree) {
        match &self.bar {
            Some(bar) => tree.diff_children(&[&self.title, bar]),
            None => tree.diff_children(std::slice::from_ref(&self.title)),
        }
    }

    fn size(&self) -> Size<Length> {
        self.title.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let title = self
            .title
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        let mut children = vec![title.clone()];
        if let Some(bar) = &mut self.bar {
            children.push(
                bar.as_widget_mut()
                    .layout(&mut tree.children[1], renderer, limits),
            );
        }
        layout::Node::with_children(title.size(), children)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        let index = usize::from(self.bar.is_some());
        let Some(child) = layout.children().nth(index) else {
            return;
        };
        let element = match &mut self.bar {
            Some(bar) => bar,
            None => &mut self.title,
        };
        element
            .as_widget_mut()
            .operate(&mut tree.children[index], child, renderer, operation);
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
        let index = usize::from(self.bar.is_some());
        if let Some(child) = layout.children().nth(index) {
            let element = match &mut self.bar {
                Some(bar) => bar,
                None => &mut self.title,
            };
            element.as_widget_mut().update(
                &mut tree.children[index],
                event,
                child,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            let fade: &mut FadeTree = tree.state.downcast_mut();
            fade.state.observe(self.bar.is_some(), *now);
            fade.frame = fade.state.frame(*now, self.reduced_motion);
            if !self.reduced_motion && fade.state.animating(*now) {
                shell.request_redraw();
            }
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
        let index = usize::from(self.bar.is_some());
        layout
            .children()
            .nth(index)
            .map_or(mouse::Interaction::default(), |child| {
                self.current().as_widget().mouse_interaction(
                    &tree.children[index],
                    child,
                    cursor,
                    viewport,
                    renderer,
                )
            })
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
        let frame = tree.state.downcast_ref::<FadeTree>().frame;
        let (index, opacity) = match frame {
            FadeFrame::Title(opacity) => (0, opacity),
            FadeFrame::Bar(opacity) => (1, opacity),
        };
        let element = match index {
            0 => Some(&self.title),
            _ => self.bar.as_ref(),
        };
        let (Some(element), Some(child)) = (element, layout.children().nth(index)) else {
            return;
        };
        if opacity <= 0.0 {
            return;
        }
        element.as_widget().draw(
            &tree.children[index],
            renderer,
            theme,
            style,
            child,
            cursor,
            viewport,
        );
        if opacity < 1.0 {
            // A veil in the colour under the header, thinning as the side fades in.
            let under = match &self.room {
                Some(_) => settings_shell::on_page(theme, Color::TRANSPARENT),
                None => palette::settings_content(theme),
            };
            fill(
                renderer,
                theme,
                self.room.as_ref(),
                layout.bounds(),
                under.scale_alpha(1.0 - opacity),
            );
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
        let index = usize::from(self.bar.is_some());
        let child = layout.children().nth(index)?;
        let element = match &mut self.bar {
            Some(bar) => bar,
            None => &mut self.title,
        };
        element.as_widget_mut().overlay(
            &mut tree.children[index],
            child,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, M: 'a> From<Fade<'a, M>> for IcedElement<'a, M, Theme, iced::Renderer> {
    fn from(fade: Fade<'a, M>) -> Self {
        Self::new(fade)
    }
}

fn text_label<'a>(label: &str) -> iced::widget::Text<'a, Theme> {
    text(label.to_owned())
        .size(BUTTON_TEXT_SIZE)
        .line_height(Pixels(BUTTON_LINE_HEIGHT))
        .font(FONT_SANS_SEMIBOLD)
        .align_y(Center)
}

/// `Button small`: 34 px high, 6 × 10 px padding; without `on_press` it is drawn disabled.
fn small_button<'a, M: Clone + 'a>(
    label: impl Into<Element<'a, M>>,
    style: fn(&Theme, button::Status) -> button::Style,
    on_press: Option<M>,
) -> Element<'a, M> {
    button(container(label).center_y(Fill))
        .height(BUTTON_HEIGHT)
        .padding(BUTTON_PADDING)
        .style(style)
        .on_press_maybe(on_press)
        .into()
}

/// The primary button's spinner, still: three dots in the button's text colour.
pub(crate) fn spinner<'a, M: 'a>() -> Element<'a, M> {
    let dot = || {
        container(space())
            .width(DOT)
            .height(DOT)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().brand_primary_fill.into()),
                border: border::rounded(f32::MAX),
                ..container::Style::default()
            })
    };
    row![dot(), dot(), dot()].spacing(DOT_GAP).into()
}

/// The bar's background and text colour, red for [`FLASH_DURATION`] after the counter
/// grows.
struct Flash<'a, M> {
    content: Element<'a, M>,
    flash: u32,
    reduced_motion: bool,
    room: Option<Room>,
}

/// What the widget keeps between frames: the flash, and how red the last frame was.
struct FlashTree {
    state: FlashState,
    redness: f32,
}

impl<M> Widget<M, Theme, iced::Renderer> for Flash<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<FlashTree>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(FlashTree {
            state: FlashState::new(self.flash),
            redness: 0.0,
        })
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
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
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
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            let flash: &mut FlashTree = tree.state.downcast_mut();
            flash.state.observe(self.flash, *now);
            flash.redness = flash.state.redness(*now, self.reduced_motion);
            if self.reduced_motion {
                if flash.state.is_flashing(*now)
                    && let Some(until) = flash.state.until()
                {
                    shell.request_redraw_at(until);
                }
            } else if flash.state.animating(*now) {
                shell.request_redraw();
            }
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
        _style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let redness = tree.state.downcast_ref::<FlashTree>().redness;
        let colors = theme.colors();
        // `backgroundColor = flashBanner ? 'var(--status-danger)' : 'var(--background-primary)'`;
        // `.bannerTextFlash { color: white }`, `.bannerTextNormal { color: var(--text-primary) }`;
        // both moved over 200 ms (`.headerTransition`).
        let background = mix(colors.background_primary, colors.status_danger, redness);
        let text_color = mix(colors.text_primary, Color::WHITE, redness);
        let background = match &self.room {
            Some(_) => settings_shell::on_page(theme, background),
            None => background,
        };
        fill(
            renderer,
            theme,
            self.room.as_ref(),
            layout.bounds(),
            background,
        );
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            &renderer::Style { text_color },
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
    ) -> Option<overlay::Element<'b, M, Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, M: 'a> From<Flash<'a, M>> for IcedElement<'a, M, Theme, iced::Renderer> {
    fn from(flash: Flash<'a, M>) -> Self {
        Self::new(flash)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flash_colour_fades_in_and_out() {
        let start = Instant::now();
        let mut state = FlashState::new(0);
        state.observe(1, start);
        let at = |ms: u64| state.redness(start + Duration::from_millis(ms), false);
        assert!(at(0).abs() < f32::EPSILON);
        assert!((at(100) - 0.5).abs() < 0.01);
        assert!((at(250) - 1.0).abs() < f32::EPSILON);
        assert!((at(400) - 0.5).abs() < 0.01);
        assert!(at(500).abs() < f32::EPSILON);
        assert!(
            (state.redness(start + Duration::from_millis(10), true) - 1.0).abs() < f32::EPSILON
        );
    }

    #[test]
    fn the_swap_fades_out_then_in() {
        let start = Instant::now();
        let mut state = FadeState::new(false);
        assert_eq!(state.frame(start, false), FadeFrame::Title(1.0));
        state.observe(true, start);
        let at = |ms: u64| state.frame(start + Duration::from_millis(ms), false);
        assert_eq!(at(0), FadeFrame::Title(1.0));
        assert!(matches!(at(125), FadeFrame::Title(o) if (o - 0.5).abs() < 0.01));
        assert!(matches!(at(375), FadeFrame::Bar(o) if (o - 0.5).abs() < 0.01));
        assert_eq!(at(600), FadeFrame::Bar(1.0));
        assert_eq!(state.frame(start, true), FadeFrame::Bar(1.0));
        // Back to the title: no bar to fade out, then the title fades in.
        let back = start + Duration::from_secs(1);
        state.observe(false, back);
        assert_eq!(state.frame(back, false), FadeFrame::Bar(0.0));
        assert_eq!(
            state.frame(back + Duration::from_millis(500), false),
            FadeFrame::Title(1.0)
        );
    }

    #[test]
    fn a_lower_counter_does_not_flash() {
        let now = Instant::now();
        let mut state = FlashState::new(5);
        state.observe(0, now);
        assert!(!state.is_flashing(now));
        state.observe(1, now);
        assert!(state.is_flashing(now));
    }
}

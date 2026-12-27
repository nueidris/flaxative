//! The web app's desktop settings dialog, without what it shows: a rounded card in the middle
//! of the window ([`dialog`]) with a sidebar on the left and a page on the right, and the
//! page's centred column ([`column`]).
//!
//! The original: `DLG/Modal.module.css` (`.root.fullscreen`, `.layerFullscreen`) and
//! `DLG/shared/SettingsModalLayout.module.css`. Its sizes are `clamp()`s that change with the
//! window's width; [`Geometry::of`] computes them from the room the dialog is given.
//!
//! Its surfaces are opaque whatever a CSS theme makes of them: a translucent colour keeps its
//! tint, over the theme's own canvas, so that no wallpaper and nothing of the screen below
//! shows through the settings' text.

use std::cell::Cell;
use std::rc::Rc;

use flaxative_core::theme_css::{Part, States};
use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::theme::Base as _;
use iced::widget::{Id, container, stack};
use iced::{
    Background, Color, Event, Fill, Gradient, Length, Point, Rectangle, Shrink, Size, Vector,
    border,
};

use crate::Element;
use crate::theme::{Theme, palette, skin};
use crate::widgets::modal;

/// The [`Id`]s under which the shell reports its boxes to an operation.
pub const DIALOG_ID: &str = "settings-dialog";
pub const SIDEBAR_ID: &str = "settings-dialog-sidebar";
pub const PAGE_ID: &str = "settings-dialog-page";

/// `.root.fullscreen { border: 1px solid }`, on both sides.
const FRAME: f32 = 2.0;
/// `.desktopSidebar { border-right: 1px solid var(--background-modifier-accent) }`.
const SIDEBAR_LINE: f32 = 1.0;
/// `.desktopScrollSpacerTop { height: 1.25rem }`, `.desktopScrollSpacerBottom { height: 2rem }`.
const COLUMN_TOP: f32 = 20.0;
const COLUMN_BOTTOM: f32 = 32.0;

/// CSS's `clamp(min, percent, max)`.
#[derive(Debug, Clone, Copy)]
struct Clamp {
    min: f32,
    percent: f32,
    max: f32,
}

const fn clamp(min: f32, percent: f32, max: f32) -> Clamp {
    Clamp { min, percent, max }
}

impl Clamp {
    /// The size, its percentage taken of `whole`.
    fn of(self, whole: f32) -> f32 {
        (whole * self.percent / 100.0).min(self.max).max(self.min)
    }
}

/// `.root.fullscreen { max-width: calc(clamp(60rem, 96vw, 87.5rem) - 0.125rem) }`.
const MAX_WIDTH: Clamp = clamp(960.0, 96.0, 1400.0);
/// `.root.fullscreen { border-radius: clamp(0.5rem, 1vw, 0.75rem) }`.
const RADIUS: Clamp = clamp(8.0, 1.0, 12.0);
/// `.desktopSidebar { width: clamp(15.75rem, 24%, 20rem) }`.
const SIDEBAR: Clamp = clamp(252.0, 24.0, 320.0);

/// The windows' widths from which each tier holds: `min-width` 48, 64, 90, 120 and 160rem.
const TIERS: [f32; 5] = [768.0, 1024.0, 1440.0, 1920.0, 2560.0];

/// `.layerFullscreen { padding }`, above and below: `vh`.
const PADDING_Y: [Clamp; 6] = [
    clamp(8.0, 1.5, 16.0),
    clamp(12.0, 2.0, 24.0),
    clamp(16.0, 2.5, 32.0),
    clamp(20.0, 3.0, 40.0),
    clamp(24.0, 3.5, 48.0),
    clamp(28.0, 4.0, 56.0),
];
/// `.layerFullscreen { padding }`, left and right.
const PADDING_X: [Clamp; 6] = [
    clamp(12.0, 2.0, 24.0),
    clamp(24.0, 4.0, 64.0),
    clamp(32.0, 6.0, 96.0),
    clamp(48.0, 8.0, 128.0),
    clamp(64.0, 10.0, 200.0),
    clamp(96.0, 12.0, 320.0),
];
/// `--settings-edge-gutter`.
const GUTTER: [Clamp; 6] = [
    clamp(16.0, 3.0, 24.0),
    clamp(20.0, 4.0, 32.0),
    clamp(24.0, 5.0, 48.0),
    clamp(32.0, 6.0, 64.0),
    clamp(40.0, 7.0, 80.0),
    clamp(48.0, 8.0, 96.0),
];
/// `.desktopScrollInner { max-width }`, of the page's width. It has no 48rem tier.
const COLUMN: [Clamp; 6] = [
    clamp(640.0, 90.0, 800.0),
    clamp(640.0, 90.0, 800.0),
    clamp(740.0, 85.0, 960.0),
    clamp(820.0, 80.0, 1040.0),
    clamp(900.0, 75.0, 1120.0),
    clamp(1000.0, 70.0, 1200.0),
];

/// The one of `sizes` that holds in a window `width` wide.
fn tier(sizes: &[Clamp; 6], width: f32) -> Clamp {
    sizes[TIERS.iter().filter(|from| width >= **from).count()]
}

/// The dialog's sizes.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Geometry {
    /// The dialog, its border included.
    pub size: Size,
    pub radius: f32,
    /// The sidebar, its line included.
    pub sidebar: f32,
    /// The space kept free on both sides of the page's column.
    pub gutter: f32,
    /// The width of the room the dialog is in.
    area: f32,
}

impl Geometry {
    /// The dialog in the middle of `area`.
    #[must_use]
    pub fn of(area: Size) -> Self {
        // A whole margin keeps the card's edges on pixels.
        let centered = |area: f32, size: f32| {
            let margin = ((area - size) / 2.0).floor().max(0.0);
            (area - 2.0 * margin).max(0.0)
        };
        let width = (area.width - 2.0 * tier(&PADDING_X, area.width).of(area.width))
            .min(MAX_WIDTH.of(area.width) - FRAME);
        let height = area.height - 2.0 * tier(&PADDING_Y, area.width).of(area.height) - FRAME;
        let size = Size::new(centered(area.width, width), centered(area.height, height));
        Self {
            size,
            radius: RADIUS.of(area.width),
            // At large desktop zooms even the minimum window can be under the
            // desktop breakpoint. Reserve at least 60% of it for actual controls.
            sidebar: SIDEBAR
                .of(area.width)
                .min(size.width * 0.4)
                .round()
                .min(size.width),
            gutter: tier(&GUTTER, area.width).of(area.width).round(),
            area: area.width,
        }
    }

    /// The width of the content on a page `page` wide, between its gutters.
    #[must_use]
    pub fn column(&self, page: f32) -> f32 {
        let outer = tier(&COLUMN, self.area).of(page).min(page);
        (outer - 2.0 * self.gutter).max(0.0).floor()
    }
}

/// The [`Geometry`] of the last layout, shared by the parts of one dialog: the dialog's layout
/// writes it before its children are laid out.
#[derive(Debug, Clone, Default)]
pub struct Room(Rc<Cell<Geometry>>);

impl Room {
    #[must_use]
    pub fn geometry(&self) -> Geometry {
        self.0.get()
    }

    /// The page's top right corner, inside the dialog's border: what fills the page's header
    /// takes it.
    #[must_use]
    pub fn page_corner(&self, theme: &Theme) -> border::Radius {
        let corners = skin::inside(dialog_style(theme, self.geometry().radius).border);
        border::top_right(corners.top_right)
    }
}

/// Keep the ordinary content in the same stack slot while settings open and close. Its
/// text fields and scroll position survive, but its inputs and popouts are not interactive.
pub fn over_screen<'a, M: 'a>(
    base: Element<'a, M>,
    layer: Option<Element<'a, M>>,
) -> Element<'a, M> {
    match layer {
        Some(layer) => stack![super::covered::deafened(base), layer].into(),
        None => super::covered::alone(base),
    }
}

/// The dialog, as large as [`Geometry::of`] makes it of the room it is given: `sidebar` and
/// `page` side by side, each given its exact size and drawn on its own opaque surface.
pub fn dialog<'a, M: 'a>(
    room: &Room,
    sidebar: Element<'a, M>,
    page: Element<'a, M>,
) -> Element<'a, M> {
    let native = border::rounded(RADIUS.min).width(FRAME / 2.0);
    Element::new(Dialog {
        room: room.clone(),
        line: skin::view_border(Part::Modal, native).width,
        children: [sidebar, page],
    })
}

/// `content` in the page's centred column, for the page's scrollable.
pub fn column<'a, M: 'a>(room: &Room, content: Element<'a, M>) -> Element<'a, M> {
    Element::new(Column {
        room: room.clone(),
        content,
    })
}

/// The colour under everything of the dialog: the theme's canvas, which is always opaque.
fn ground(theme: &Theme) -> Color {
    let color = theme.base().background_color;
    Color { a: 1.0, ..color }
}

/// `background` with nothing showing through it: over `ground`.
fn opaque(background: Option<Background>, ground: Color) -> Background {
    match background {
        None => ground.into(),
        Some(Background::Color(color)) => skin::over(color, ground).into(),
        Some(Background::Gradient(Gradient::Linear(mut linear))) => {
            for stop in linear.stops.iter_mut().flatten() {
                stop.color = skin::over(stop.color, ground);
            }
            Gradient::Linear(linear).into()
        }
    }
}

/// The dialog's own surface, with corners of `radius` where the theme has none of its own.
#[must_use]
pub fn dialog_style(theme: &Theme, radius: f32) -> container::Style {
    let native = modal::native_card_style(theme, radius);
    let style = skin::dressed(theme, Part::Modal, States::NONE, native);
    container::Style {
        background: Some(opaque(style.background, ground(theme))),
        border: skin::border_of(theme, Part::Modal, native.border),
        ..style
    }
}

/// A side of the dialog: `native` as the theme draws `part`, opaque over the dialog.
fn side_style(theme: &Theme, part: Part, native: container::Style) -> container::Style {
    let under = match dialog_style(theme, RADIUS.min).background {
        Some(Background::Color(color)) => color,
        _ => ground(theme),
    };
    let style = skin::dressed(theme, part, States::NONE, native);
    container::Style {
        background: Some(opaque(style.background, under)),
        ..style
    }
}

/// The sidebar's surface: `.desktopSidebar { background: var(--form-surface-background) }`.
#[must_use]
pub fn sidebar_style(theme: &Theme) -> container::Style {
    let native = palette::container::form_surface(theme);
    side_style(theme, Part::SettingsSidebar, native)
}

/// The page's surface: `.desktopContent`.
#[must_use]
pub fn page_style(theme: &Theme) -> container::Style {
    let native = palette::container::settings_content(theme);
    side_style(theme, Part::SettingsContent, native)
}

/// `color` drawn on the page, opaque: a header that fills its place, or the veil over it.
#[must_use]
pub fn on_page(theme: &Theme, color: Color) -> Color {
    match page_style(theme).background {
        Some(Background::Color(page)) => skin::over(color, page),
        _ => skin::over(color, ground(theme)),
    }
}

struct Dialog<'a, M> {
    room: Room,
    /// The width of the border, inside which the two sides are.
    line: f32,
    /// The sidebar and the page.
    children: [Element<'a, M>; 2],
}

impl<M> Widget<M, Theme, iced::Renderer> for Dialog<'_, M> {
    fn children(&self) -> Vec<Tree> {
        self.children.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.children);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Shrink, Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let geometry = Geometry::of(limits.max());
        self.room.0.set(geometry);
        let Size { width, height } = geometry.size;
        let line = self.line;
        let sidebar = geometry.sidebar.min((width - 2.0 * line).max(0.0));
        let height = (height - 2.0 * line).max(0.0);
        let sizes = [
            Size::new((sidebar - SIDEBAR_LINE).max(0.0), height),
            Size::new((width - sidebar - 2.0 * line).max(0.0), height),
        ];
        let lefts = [line, line + sidebar];
        let nodes = self
            .children
            .iter_mut()
            .zip(&mut tree.children)
            .zip(sizes)
            .zip(lefts)
            .map(|(((child, tree), size), left)| {
                child
                    .as_widget_mut()
                    .layout(tree, renderer, &layout::Limits::new(size, size))
                    .move_to(Point::new(left, line))
            })
            .collect();
        layout::Node::with_children(geometry.size, nodes)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(Some(&Id::new(DIALOG_ID)), layout.bounds());
        operation.traverse(&mut |operation| {
            for (((child, tree), layout), id) in self
                .children
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
                .zip([SIDEBAR_ID, PAGE_ID])
            {
                operation.container(Some(&Id::new(id)), layout.bounds());
                child
                    .as_widget_mut()
                    .operate(tree, layout, renderer, operation);
            }
        });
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
        for ((child, tree), layout) in self
            .children
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            child.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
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
        self.children
            .iter()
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
        let bounds = layout.bounds();
        let geometry = self.room.geometry();
        let card = dialog_style(theme, geometry.radius);
        container::draw_background(renderer, &card, bounds);

        let corners = skin::inside(card.border);
        let inside = Rectangle {
            x: bounds.x + self.line,
            y: bounds.y + self.line,
            width: (bounds.width - 2.0 * self.line).max(0.0),
            height: (bounds.height - 2.0 * self.line).max(0.0),
        };
        let sidebar = Rectangle {
            width: geometry.sidebar.min(inside.width),
            ..inside
        };
        let page = Rectangle {
            x: inside.x + sidebar.width,
            width: inside.width - sidebar.width,
            ..inside
        };
        let left = border::Radius {
            top_left: corners.top_left,
            bottom_left: corners.bottom_left,
            ..border::Radius::default()
        };
        let right = border::Radius {
            top_right: corners.top_right,
            bottom_right: corners.bottom_right,
            ..border::Radius::default()
        };
        let mut sides = [sidebar_style(theme), page_style(theme)];
        for ((side, bounds), radius) in sides.iter_mut().zip([sidebar, page]).zip([left, right]) {
            side.border.radius = radius;
            container::draw_background(renderer, side, bounds);
        }
        renderer::Renderer::fill_quad(
            renderer,
            renderer::Quad {
                bounds: Rectangle {
                    x: page.x - SIDEBAR_LINE,
                    width: SIDEBAR_LINE,
                    ..inside
                },
                ..renderer::Quad::default()
            },
            theme.colors().background_modifier_accent,
        );

        for (((child, tree), layout), side) in self
            .children
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .zip(sides)
        {
            let style = renderer::Style {
                text_color: side.text_color.unwrap_or(style.text_color),
            };
            child
                .as_widget()
                .draw(tree, renderer, theme, &style, layout, cursor, viewport);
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
        overlay::from_children(
            &mut self.children,
            tree,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

struct Column<'a, M> {
    room: Room,
    content: Element<'a, M>,
}

impl<M> Widget<M, Theme, iced::Renderer> for Column<'_, M> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        Size::new(Fill, Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let page = limits.max().width;
        let width = self.room.geometry().column(page);
        let node = self
            .content
            .as_widget_mut()
            .layout(
                &mut tree.children[0],
                renderer,
                &limits.loose().width(width),
            )
            .move_to(Point::new(((page - width) / 2.0).floor(), COLUMN_TOP));
        let height = node.size().height + COLUMN_TOP + COLUMN_BOTTOM;
        layout::Node::with_children(Size::new(page, height), vec![node])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        for (tree, layout) in tree.children.iter_mut().zip(layout.children()) {
            self.content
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
        for (tree, layout) in tree.children.iter_mut().zip(layout.children()) {
            self.content.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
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
        tree.children
            .iter()
            .zip(layout.children())
            .map(|(tree, layout)| {
                self.content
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
        for (tree, layout) in tree.children.iter().zip(layout.children()) {
            self.content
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
        overlay::from_children(
            std::slice::from_mut(&mut self.content),
            tree,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn near(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() <= 1.0,
            "{actual} is not {expected}"
        );
    }

    /// The owner's window: the original's card is 1398 wide there and as tall as its padding
    /// of 3vh leaves.
    #[test]
    fn a_full_hd_window_gets_the_original_card() {
        let geometry = Geometry::of(Size::new(1919.0, 1079.0));
        near(geometry.size.width, 1398.0);
        near(geometry.size.height, 1012.0);
        near(geometry.radius, 12.0);
        near(geometry.sidebar, 320.0);
        near(geometry.gutter, 64.0);
        near(geometry.column(1398.0 - 320.0 - 2.0), 733.0);
    }

    #[test]
    fn a_small_window_keeps_a_margin_all_around() {
        let geometry = Geometry::of(Size::new(900.0, 600.0));
        near(geometry.size.width, 828.0);
        near(geometry.size.height, 574.0);
        near(geometry.sidebar, 252.0);
        near(geometry.gutter, 32.0);
        near(geometry.column(828.0 - 252.0 - 2.0), 510.0);
    }

    #[test]
    fn high_zoom_reserves_room_for_the_page() {
        let geometry = Geometry::of(Size::new(500.0, 375.0));
        assert!(geometry.sidebar < 200.0);
        assert!(geometry.column(geometry.size.width - geometry.sidebar) >= 225.0);
    }

    #[test]
    fn the_card_never_leaves_its_area_and_its_margins_are_whole() {
        for width in (0_u16..=4000).step_by(37) {
            for height in (0_u16..=2200).step_by(53) {
                let area = Size::new(f32::from(width), f32::from(height));
                let Geometry { size, sidebar, .. } = Geometry::of(area);
                assert!(size.width >= 0.0 && size.width <= area.width, "{area:?}");
                assert!(size.height >= 0.0 && size.height <= area.height, "{area:?}");
                assert!(sidebar <= size.width, "{area:?}");
                let margin = (area.width - size.width) / 2.0;
                assert!((margin - margin.round()).abs() < 0.01, "{area:?}");
            }
        }
    }

    #[test]
    fn a_translucent_surface_keeps_its_tint_and_hides_what_is_behind() {
        let ground = Color::BLACK;
        let Background::Color(color) = opaque(Some(Color::WHITE.scale_alpha(0.25).into()), ground)
        else {
            panic!("a colour stays a colour");
        };
        assert!((color.a - 1.0).abs() < f32::EPSILON);
        assert!((color.r - 0.25).abs() < 0.01);
        assert_eq!(opaque(None, ground), Background::Color(ground));
    }

    #[test]
    fn a_translucent_gradient_is_opaque_at_every_stop() {
        let gradient = iced::gradient::Linear::new(iced::Radians(0.0))
            .add_stop(0.0, Color::WHITE.scale_alpha(0.1))
            .add_stop(1.0, Color::TRANSPARENT);
        let Background::Gradient(Gradient::Linear(linear)) =
            opaque(Some(gradient.into()), Color::BLACK)
        else {
            panic!("a gradient stays a gradient");
        };
        let stops: Vec<_> = linear.stops.iter().flatten().collect();
        assert_eq!(stops.len(), 2);
        assert!(
            stops
                .iter()
                .all(|stop| (stop.color.a - 1.0).abs() < f32::EPSILON)
        );
    }

    #[test]
    fn the_native_surfaces_are_the_theme_tokens() {
        let theme = Theme::DARK;
        let colors = theme.colors();
        assert_eq!(
            dialog_style(&theme, 12.0).background,
            Some(colors.background_secondary.into())
        );
        assert_eq!(
            sidebar_style(&theme).background,
            Some(palette::form_surface(&theme).into())
        );
        assert_eq!(
            page_style(&theme).background,
            Some(palette::settings_content(&theme).into())
        );
    }
}

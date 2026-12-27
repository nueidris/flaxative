//! A CSS theme worn by the client: the tokens it replaces and the look of each part.
//!
//! [`Skin::new`] compiles a style sheet against the tokens of one of the base themes, and
//! [`Skin::theme`] gives the [`Theme`] to draw with. A `Theme` is copied everywhere, so it only
//! carries the skin's [`SkinId`]; [`Theme::skin`] finds the skin while its owner keeps it.

use std::cell::Cell;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, PoisonError, RwLock, Weak};
use std::time::Duration;

use flaxative_core::theme_css::{
    self, CompiledTheme, Direction, Easing, Environment, Image, Justify, Length, LinearGradient,
    Media, Motion, NativeVariable, Part, Pseudo, States, Style, ThemeCssError,
};
use iced::alignment::Horizontal;
use iced::gradient::{ColorStop, Linear};
use iced::theme::{Base, Mode};
use iced::widget::{button, container};
use iced::{Background, Border, Color, Degrees, Gradient, Shadow, Size, Vector, border};

use super::tokens::{COLOR_NAMES, Colors, Tokens};
use super::{DARK, Theme, view_theme};

/// The variables of the original's theme block that have no token, written as CSS. The
/// generator does not read them, so these are estimates.
const ESTIMATED: [(&str, &str); 7] = [
    ("--transition-fast", "0.1s ease"),
    ("--transition-normal", "0.2s ease"),
    ("--transition-slow", "0.3s ease"),
    ("--shadow-sm", "0 1px 2px rgba(0, 0, 0, 0.1)"),
    ("--shadow-md", "0 2px 4px rgba(0, 0, 0, 0.12)"),
    ("--shadow-lg", "0 4px 8px rgba(0, 0, 0, 0.15)"),
    ("--shadow-xl", "0 8px 16px rgba(0, 0, 0, 0.2)"),
];

/// The user area stands under the lists here instead of floating over their end.
const OVERLAY_HEIGHT: &str = "--layout-user-area-overlay-height";

/// Which skin a [`Theme`] wears.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SkinId(u32);

/// A line around a part that takes no room in the layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ring {
    pub width: f32,
    /// From the edge of the part out to the line; a line inside the part has less than 0.
    pub gap: f32,
    pub color: Color,
}

/// A CSS theme compiled over one base theme.
#[derive(Debug)]
pub struct Skin {
    theme: Theme,
    compiled: CompiledTheme,
    canvas: Color,
    reduced_motion: bool,
}

static WORN: RwLock<Vec<(SkinId, Weak<Skin>)>> = RwLock::new(Vec::new());

impl Skin {
    /// Compiles `sheet` over the tokens of `base`, for a window of `viewport` logical pixels.
    pub fn new(
        sheet: &theme_css::Theme,
        base: Theme,
        viewport: Size,
        reduced_motion: bool,
    ) -> Result<Arc<Self>, ThemeCssError> {
        static NEXT: AtomicU32 = AtomicU32::new(0);

        let compiled = sheet.compile(&Environment {
            media: Media {
                viewport: (viewport.width, viewport.height),
                reduced_motion,
                dark: base.mode() == Mode::Dark,
            },
            variables: natives(base.tokens()),
            text: to_css(base.colors().text_primary),
        })?;
        let id = SkinId(NEXT.fetch_add(1, Ordering::Relaxed));
        let square = compiled.style(Part::Other, States::NONE).is_square();
        let theme = base.wearing(replace(*base.tokens(), &compiled), id, square);
        let canvas = canvas(&theme, &base, &compiled);
        let skin = Arc::new(Self {
            theme,
            compiled,
            canvas,
            reduced_motion,
        });
        let mut worn = WORN.write().unwrap_or_else(PoisonError::into_inner);
        worn.retain(|(_, skin)| skin.strong_count() > 0);
        worn.push((id, Arc::downgrade(&skin)));
        Ok(skin)
    }

    pub(super) fn find(id: SkinId) -> Option<Arc<Self>> {
        let worn = WORN.read().unwrap_or_else(PoisonError::into_inner);
        let (_, skin) = worn.iter().find(|(worn, _)| *worn == id)?;
        skin.upgrade()
    }

    /// The theme to draw with. It falls back to its replaced tokens alone once the skin is
    /// dropped.
    #[must_use]
    pub const fn theme(&self) -> Theme {
        self.theme
    }

    /// What the window is cleared with, always opaque.
    pub(super) const fn canvas(&self) -> Color {
        self.canvas
    }

    #[must_use]
    pub const fn compiled(&self) -> &CompiledTheme {
        &self.compiled
    }

    #[must_use]
    pub fn style(&self, part: Part, states: States) -> &Style {
        self.compiled.style(part, states)
    }

    #[must_use]
    pub fn pseudo(&self, part: Part, pseudo: Pseudo) -> Option<&Style> {
        self.compiled.pseudo(part, States::NONE, pseudo)
    }

    /// `native` with what the theme says about `part` over it. Percentages in corner radii
    /// are of the smaller side of `size`.
    #[must_use]
    pub fn surface(
        &self,
        part: Part,
        states: States,
        native: container::Style,
        size: Size,
    ) -> container::Style {
        self.painted(part, self.style(part, states), native, size)
    }

    /// [`surface`](Self::surface) in the middle of what moves it.
    #[must_use]
    pub fn surface_at(
        &self,
        part: Part,
        states: States,
        native: container::Style,
        size: Size,
        moment: Moment,
    ) -> container::Style {
        let look = |states| {
            let still = self.style(part, states);
            let moved = moment
                .elapsed
                .and_then(|elapsed| self.motion(part, states)?.at(still, elapsed));
            self.painted(part, moved.as_ref().unwrap_or(still), native, size)
        };
        match moment.hover {
            None => look(states),
            Some(hover) => between(
                &look(states.without(States::HOVER)),
                &look(states.union(States::HOVER)),
                hover,
            ),
        }
    }

    fn painted(
        &self,
        part: Part,
        style: &Style,
        native: container::Style,
        size: Size,
    ) -> container::Style {
        let mut background = background(style);
        if part.floats() && style.blurs_behind() && OVER_GLASS.get() != Some(part) {
            background = background.map(|own| own.map(dense));
        }
        // A colour that comes from the elements around the part is left out: the tokens
        // already carry the client's text colours.
        let around = part
            .parent()
            .and_then(|parent| self.style(parent, States::NONE).color);
        let text_color = style.color.filter(|own| Some(*own) != around);
        container::Style {
            text_color: text_color.map(to_iced).or(native.text_color),
            background: background.unwrap_or(native.background),
            border: outline(style, native.border, size),
            shadow: shadow(style).unwrap_or(native.shadow),
            ..native
        }
    }

    /// Whether the theme blurs what is behind any popup.
    #[must_use]
    pub fn blurs_behind_popups(&self) -> bool {
        Part::ALL
            .iter()
            .any(|part| part.floats() && self.style(*part, States::NONE).blurs_behind())
    }

    /// The space the theme leaves between the children of `part`, along a row and a column.
    #[must_use]
    pub fn gaps(&self, part: Part) -> (Option<f32>, Option<f32>) {
        let style = self.style(part, States::NONE);
        let pixels = |gap: Option<Length>| gap.map(|gap| gap.px.max(0.0));
        (pixels(style.column_gap), pixels(style.row_gap))
    }

    /// The padding the theme gives `part`: top, right, bottom, left.
    #[must_use]
    pub fn padding(&self, part: Part) -> [Option<f32>; 4] {
        let sides = self.style(part, States::NONE).padding;
        sides.map(|side| pixels(side).map(|side| side.max(0.0)))
    }

    /// The margins the theme gives `part`: top, right, bottom, left.
    #[must_use]
    pub fn margin(&self, part: Part) -> [Option<f32>; 4] {
        self.style(part, States::NONE).margin.map(pixels)
    }

    /// The width of `part`, which is `native` wide without the theme.
    #[must_use]
    pub fn width(&self, part: Part, native: f32) -> f32 {
        let style = self.style(part, States::NONE);
        let width = pixels(style.width).unwrap_or(native);
        let most = pixels(style.max_width).unwrap_or(f32::INFINITY);
        let least = pixels(style.min_width).unwrap_or(0.0);
        width.min(most).max(least).max(0.0)
    }

    /// The two lists share one drag handle and one manual width.
    pub(crate) fn sizes_sidebar(&self) -> bool {
        [Part::GuildNavbar, Part::DmList].into_iter().any(|part| {
            let style = self.style(part, States::NONE);
            [style.width, style.min_width, style.max_width]
                .into_iter()
                .any(|size| pixels(size).is_some())
        })
    }

    pub(crate) fn sidebar_width(&self, dms: bool, native: u16, manual: Option<u16>) -> u16 {
        use flaxative_core::ui::{SIDEBAR_WIDTH_MAX, SIDEBAR_WIDTH_MIN};
        let part = if dms { Part::DmList } else { Part::GuildNavbar };
        let width = manual.map_or_else(|| self.width(part, f32::from(native)), f32::from);
        crate::widgets::resizable_split::clamped_width(width, SIDEBAR_WIDTH_MIN, SIDEBAR_WIDTH_MAX)
    }

    /// The thickness of the community rail. The theme decides on it while the rail is at a
    /// side, as long as an icon fits.
    #[must_use]
    pub fn rail_width(&self) -> f32 {
        let layout = DARK.layout;
        if self.rail_side().across() {
            return layout.guild_list_width;
        }
        self.width(Part::GuildRail, layout.guild_list_width)
            .max(layout.guild_icon)
    }

    /// How much shorter than what holds it the theme makes `part`, as in `calc(100% - 10px)`.
    #[must_use]
    pub fn shortfall(&self, part: Part) -> f32 {
        match self.style(part, States::NONE).height {
            Some(theme_css::Size::Length(Length { px, percent })) if percent > 0.0 => {
                (-px).max(0.0)
            }
            _ => 0.0,
        }
    }

    /// Whether the theme decides on the line around `part`, which replaces the client's own
    /// edge lines.
    #[must_use]
    pub fn outlines(&self, part: Part) -> bool {
        let style = self.style(part, States::NONE);
        (0..4).any(|side| style.border(side).is_some())
    }

    /// The width of the line the theme draws around `part`; what is inside starts after it.
    #[must_use]
    pub fn line(&self, part: Part) -> f32 {
        widest(self.style(part, States::NONE)).map_or(0.0, |(width, _)| width.max(0.0))
    }

    /// The corners inside the line around `part`, for content that reaches into them.
    #[must_use]
    pub fn inner_corners(&self, part: Part) -> border::Radius {
        let style = self.style(part, States::NONE);
        let line = self.line(part);
        let [top_left, top_right, bottom_right, bottom_left] = style
            .border_radius
            .map(|radius| radius.map_or(0.0, |radius| (radius.px - line).max(0.0)));
        border::Radius {
            top_left,
            top_right,
            bottom_right,
            bottom_left,
        }
    }

    /// The corner radius of `part`, a square of edge `size`, when the theme gives it one.
    #[must_use]
    pub fn corner(&self, part: Part, states: States, size: f32) -> Option<f32> {
        let radius = self.style(part, states).border_radius[0]?;
        Some(radius.resolve(size).min(size / 2.0).max(0.0))
    }

    /// The one line drawn over or around `part` without moving anything: its outline, else its
    /// border, else a shadow that is only spread.
    #[must_use]
    pub fn ring(&self, part: Part, states: States) -> Option<Ring> {
        let style = self.style(part, states);
        let (width, gap, color) = if let Some((width, color)) = style.outline() {
            (width, style.outline_offset.unwrap_or(0.0), color)
        } else if let Some((width, color)) = widest(style).filter(|(width, _)| *width > 0.0) {
            (width, -width, color)
        } else {
            let shadow = style.shadow.iter().flatten().find(|shadow| {
                !shadow.inset
                    && shadow.spread > 0.0
                    && [shadow.x, shadow.y, shadow.blur] == [0.0; 3]
            })?;
            (shadow.spread, 0.0, Some(shadow.color))
        };
        Some(Ring {
            width,
            gap,
            color: color.map_or(self.theme.colors().text_primary, to_iced),
        })
    }

    /// Whether the pointer on `part` changes how it looks while it is in `states`.
    #[must_use]
    pub fn reacts(&self, part: Part, states: States) -> bool {
        self.style(part, states.union(States::HOVER)) != self.style(part, states)
    }

    /// The animation `part` plays while it is in `states`.
    #[must_use]
    pub fn motion(&self, part: Part, states: States) -> Option<&Motion> {
        self.compiled
            .motion(part, states)
            .filter(|_| !self.reduced_motion)
    }

    /// How long `part` takes to its look in `states`, and how it moves there.
    #[must_use]
    pub fn transition(&self, part: Part, states: States) -> (Duration, Easing) {
        match &self.style(part, states).transition {
            Some(transition) if !self.reduced_motion => (
                Duration::from_secs_f32((transition.duration_ms / 1000.0).clamp(0.0, 60.0)),
                transition.easing,
            ),
            _ => (Duration::ZERO, Easing::Linear),
        }
    }

    /// Whether the theme takes `part` away.
    #[must_use]
    pub fn hides(&self, part: Part) -> bool {
        self.style(part, States::NONE).display == Some(theme_css::Display::None)
    }

    /// How far the theme turns the list of communities, clockwise and in degrees.
    fn rail_turn(&self) -> f32 {
        RAIL.map(|part| self.style(part, States::NONE).turn())
            .iter()
            .sum()
    }

    /// Where the theme puts the community rail. A list of communities lying on its side is a
    /// row across the screen, wherever the theme says nothing else.
    #[must_use]
    pub fn rail_side(&self) -> RailSide {
        let direction = self.style(Part::GuildsLayout, States::NONE).flex_direction;
        let lies = (self.rail_turn().rem_euclid(180.0) - 90.0).abs() < 1.0;
        match direction {
            Some(Direction::ColumnReverse) => RailSide::Bottom,
            Some(Direction::Column) => RailSide::Top,
            _ if lies => RailSide::Top,
            Some(Direction::RowReverse) => RailSide::Right,
            _ => RailSide::Left,
        }
    }

    /// How the communities stand in a rail that runs across the screen.
    #[must_use]
    pub fn rail_row(&self) -> RailRow {
        // Turned clockwise, the top of the list comes to the right.
        let reversed = (self.rail_turn().rem_euclid(360.0) - 90.0).abs() < 1.0;
        let justify = RAIL
            .iter()
            .find_map(|part| self.style(*part, States::NONE).justify_content);
        let direction = self.style(Part::GuildsLayout, States::NONE).flex_direction;
        let align = match justify {
            Some(Justify::Center) => Horizontal::Center,
            Some(Justify::End) if reversed => Horizontal::Left,
            Some(Justify::End) => Horizontal::Right,
            None if direction == Some(Direction::RowReverse) => Horizontal::Right,
            _ if reversed => Horizontal::Right,
            _ => Horizontal::Left,
        };
        RailRow { reversed, align }
    }
}

/// What holds the communities, from the inside out.
const RAIL: [Part; 3] = [
    Part::GuildRailContent,
    Part::GuildRailScroll,
    Part::GuildRail,
];

/// The edge of the screen the community rail is at.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RailSide {
    #[default]
    Left,
    Right,
    Top,
    Bottom,
}

impl RailSide {
    /// Whether the rail is a row, as wide as the screen.
    #[must_use]
    pub const fn across(self) -> bool {
        matches!(self, Self::Top | Self::Bottom)
    }
}

/// See [`Skin::rail_row`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RailRow {
    /// The first item is at the right end.
    pub reversed: bool,
    /// Where the items stand while there is room to spare.
    pub align: Horizontal,
}

/// A size in pixels alone: a percentage needs what is around the part, which the layout of the
/// client decides.
#[must_use]
pub const fn pixels(size: Option<theme_css::Size>) -> Option<f32> {
    match size {
        Some(theme_css::Size::Length(Length { px, percent: 0.0 })) => Some(px),
        _ => None,
    }
}

/// The background of the page: the document's own when the theme gives it one.
fn canvas(theme: &Theme, base: &Theme, compiled: &CompiledTheme) -> Color {
    let bottom = base.colors().background_primary;
    let own = [Part::Html, Part::Body]
        .map(|part| compiled.style(part, States::NONE).background_color)
        .into_iter()
        .flatten()
        .map(to_iced)
        .reduce(|under, top| over(top, under));
    over(own.unwrap_or(theme.colors().background_primary), bottom)
}

/// A container's style as the theme draws `part`, or `native` when no theme is worn.
pub fn surface(
    part: Part,
    native: impl Fn(&Theme) -> container::Style,
) -> impl Fn(&Theme) -> container::Style {
    move |theme| dressed(theme, part, States::NONE, native(theme))
}

/// `native` as the skin of `theme` draws `part` in `states`, or as it is without one.
#[must_use]
pub fn dressed(
    theme: &Theme,
    part: Part,
    states: States,
    native: container::Style,
) -> container::Style {
    let Some(skin) = theme.skin() else {
        return native;
    };
    let radii = skin.style(part, states).border_radius;
    if radii.iter().any(Option::is_some) {
        keep_corners();
    }
    match MOMENT.get() {
        Some((moving, moment)) if moving == part => {
            skin.surface_at(part, states, native, Size::INFINITE, moment)
        }
        _ => skin.surface(part, states, native, Size::INFINITE),
    }
}

thread_local! {
    /// Whether the style function that is running took its corners from the theme.
    static OWN_CORNERS: Cell<bool> = const { Cell::new(false) };
}

/// Called in a style function whose corners are the theme's own, which a theme that takes the
/// corners of everything else leaves alone. [`dressed`] does it where it applies.
pub fn keep_corners() {
    OWN_CORNERS.set(true);
}

/// Runs the style function `style` and says whether it called [`keep_corners`].
pub(super) fn noting_corners<S>(style: impl FnOnce() -> S) -> (S, bool) {
    let outer = OWN_CORNERS.replace(false);
    let style = style();
    (style, OWN_CORNERS.replace(outer))
}

/// Where a part is between its looks.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Moment {
    /// How far it is from its idle look (0) to its hovered one (1), while it moves there.
    pub hover: Option<f32>,
    /// For how long its animation has been playing.
    pub elapsed: Option<Duration>,
}

thread_local! {
    static MOMENT: Cell<Option<(Part, Moment)>> = const { Cell::new(None) };
}

/// Runs `draw`, in which [`dressed`] shows `part` as it is at `moment`: style functions are
/// not told where the widget that calls them is in its moves.
pub fn during(part: Part, moment: Moment, draw: impl FnOnce()) {
    let outer = MOMENT.replace(Some((part, moment)));
    draw();
    MOMENT.set(outer);
}

thread_local! {
    static OVER_GLASS: Cell<Option<Part>> = const { Cell::new(None) };
}

/// Runs `draw`, in which the popup `part` has what is behind it blurred under it, and so keeps
/// the background the theme gives it.
pub fn over_glass(part: Part, draw: impl FnOnce()) {
    let outer = OVER_GLASS.replace(Some(part));
    draw();
    OVER_GLASS.set(outer);
}

/// The border `part` has in the view being built, which is `native` when no theme is worn.
#[must_use]
pub fn view_border(part: Part, native: Border) -> Border {
    border_of(&view_theme(), part, native)
}

/// The border `part` has in `theme`, or `native`.
#[must_use]
pub fn border_of(theme: &Theme, part: Part, native: Border) -> Border {
    let native = container::Style {
        border: native,
        ..container::Style::default()
    };
    theme
        .cornered(|| dressed(theme, part, States::NONE, native))
        .border
}

/// The corners inside the line of `border`, for content that reaches into them.
#[must_use]
pub fn inside(border: Border) -> border::Radius {
    let inside = |radius: f32| (radius - border.width).max(0.0);
    border::Radius {
        top_left: inside(border.radius.top_left),
        top_right: inside(border.radius.top_right),
        bottom_right: inside(border.radius.bottom_right),
        bottom_left: inside(border.radius.bottom_left),
    }
}

/// The states of a row of a list or of a button.
#[must_use]
pub const fn row_states(selected: bool, hovered: bool) -> States {
    match (selected, hovered) {
        (false, false) => States::NONE,
        (false, true) => States::HOVER,
        (true, false) => States::SELECTED,
        (true, true) => States::SELECTED.union(States::HOVER),
    }
}

/// [`dressed`] for a button.
#[must_use]
pub fn dressed_button(
    theme: &Theme,
    part: Part,
    states: States,
    native: button::Style,
) -> button::Style {
    let dressed = dressed(
        theme,
        part,
        states,
        container::Style {
            text_color: Some(native.text_color),
            background: native.background,
            border: native.border,
            shadow: native.shadow,
            snap: native.snap,
        },
    );
    button::Style {
        text_color: dressed.text_color.unwrap_or(native.text_color),
        background: dressed.background,
        border: dressed.border,
        shadow: dressed.shadow,
        ..native
    }
}

#[must_use]
pub fn to_iced(color: theme_css::Color) -> Color {
    Color::from_rgba(color.r, color.g, color.b, color.a)
}

const fn to_css(color: Color) -> theme_css::Color {
    theme_css::Color {
        r: color.r,
        g: color.g,
        b: color.b,
        a: color.a,
    }
}

/// `top` drawn over `bottom`.
#[must_use]
pub fn over(top: Color, bottom: Color) -> Color {
    let alpha = top.a + bottom.a * (1.0 - top.a);
    if alpha <= 0.0 {
        return Color::TRANSPARENT;
    }
    let part = |top_part: f32, bottom_part: f32| {
        (top_part * top.a + bottom_part * bottom.a * (1.0 - top.a)) / alpha
    };
    Color::from_rgba(
        part(top.r, bottom.r),
        part(top.g, bottom.g),
        part(top.b, bottom.b),
        alpha,
    )
}

/// Mixes two colours as CSS does, by their premultiplied channels.
#[must_use]
pub fn mixed(from: Color, to: Color, at: f32) -> Color {
    let alpha = from.a + (to.a - from.a) * at;
    if alpha <= 0.0 {
        return Color::TRANSPARENT;
    }
    let channel = |from_channel: f32, to_channel: f32| {
        // Even a valid mix of two blue=1 colours can round to 1.0000001.
        // Native renderers require bounded colours (also for easing overshoot).
        ((from_channel * from.a * (1.0 - at) + to_channel * to.a * at) / alpha).clamp(0.0, 1.0)
    };
    Color::from_rgba(
        channel(from.r, to.r),
        channel(from.g, to.g),
        channel(from.b, to.b),
        alpha.clamp(0.0, 1.0),
    )
}

/// The look `at` of the way between two others. An easing can lead a little past either.
fn between(from: &container::Style, to: &container::Style, at: f32) -> container::Style {
    let number = |from: f32, to: f32| (from + (to - from) * at).max(0.0);
    container::Style {
        text_color: match (from.text_color, to.text_color) {
            (Some(from), Some(to)) => Some(mixed(from, to, at)),
            _ => to.text_color,
        },
        background: background_between(from.background, to.background, at),
        border: Border {
            color: mixed(from.border.color, to.border.color, at),
            width: number(from.border.width, to.border.width),
            radius: border::Radius {
                top_left: number(from.border.radius.top_left, to.border.radius.top_left),
                top_right: number(from.border.radius.top_right, to.border.radius.top_right),
                bottom_right: number(
                    from.border.radius.bottom_right,
                    to.border.radius.bottom_right,
                ),
                bottom_left: number(from.border.radius.bottom_left, to.border.radius.bottom_left),
            },
        },
        shadow: Shadow {
            color: mixed(from.shadow.color, to.shadow.color, at),
            offset: from.shadow.offset + (to.shadow.offset - from.shadow.offset) * at,
            blur_radius: number(from.shadow.blur_radius, to.shadow.blur_radius),
        },
        snap: to.snap,
    }
}

/// Colours fade into each other, and gradients that have the same stops. Another change shows
/// at once, as `background-image` does in CSS.
fn background_between(
    from: Option<Background>,
    to: Option<Background>,
    at: f32,
) -> Option<Background> {
    let clear = Background::Color(Color::TRANSPARENT);
    Some(match (from.unwrap_or(clear), to.unwrap_or(clear)) {
        (Background::Color(from), Background::Color(to)) => mixed(from, to, at).into(),
        (
            Background::Gradient(Gradient::Linear(from)),
            Background::Gradient(Gradient::Linear(mut to)),
        ) => {
            for (to, from) in to.stops.iter_mut().zip(from.stops) {
                if let (Some(to), Some(from)) = (to, from) {
                    to.color = mixed(from.color, to.color, at);
                }
            }
            Background::Gradient(Gradient::Linear(to))
        }
        (_, to) => to,
    })
}

/// What the theme paints behind the part: `None` when it says nothing, `Some(None)` when it
/// clears it.
#[must_use]
pub fn background(style: &Style) -> Option<Option<Background>> {
    if style.background_color.is_none() && style.background_image.is_none() {
        return None;
    }
    let color = style.background_color.map_or(Color::TRANSPARENT, to_iced);
    Some(match &style.background_image {
        Some(Image::Linear(linear)) => Some(gradient(linear, color).into()),
        _ => (color.a > 0.0).then_some(Background::Color(color)),
    })
}

/// `background` letting through a fifth of what it does: it stands in for the blur of what is
/// behind a popup where that is not drawn, so that its text stays readable.
fn dense(background: Background) -> Background {
    let dense = |color: Color| Color {
        a: if color.a > 0.0 {
            1.0 - (1.0 - color.a) * 0.2
        } else {
            0.0
        },
        ..color
    };
    match background {
        Background::Color(color) => dense(color).into(),
        Background::Gradient(Gradient::Linear(mut linear)) => {
            for stop in linear.stops.iter_mut().flatten() {
                stop.color = dense(stop.color);
            }
            Gradient::Linear(linear).into()
        }
    }
}

/// `linear` over a plain colour. iced keeps eight stops and measures a slanted gradient a
/// little shorter than CSS does.
fn gradient(linear: &LinearGradient, under: Color) -> Gradient {
    let mut stops = [None; 8];
    for (place, &(offset, color)) in stops.iter_mut().zip(&linear.stops) {
        *place = Some(ColorStop {
            offset,
            color: over(to_iced(color), under),
        });
    }
    Gradient::Linear(Linear {
        angle: Degrees(linear.angle).into(),
        stops,
    })
}

/// The widest of the theme's four lines around a part.
fn widest(style: &Style) -> Option<(f32, Option<theme_css::Color>)> {
    (0..4)
        .filter_map(|side| style.border(side))
        .max_by(|(a, _), (b, _)| a.total_cmp(b))
}

/// One line around the whole part, as iced draws it: the widest of the theme's four.
fn outline(style: &Style, native: Border, size: Size) -> Border {
    let mut border = native;
    if let Some((width, color)) = widest(style) {
        border.width = width;
        border.color = color.map_or(native.color, to_iced);
    } else if let Some(color) = style.border_color.iter().flatten().next() {
        border.color = to_iced(*color);
    }
    let whole = size.width.min(size.height).min(10_000.0);
    let corner = |index: usize, native: f32| {
        style.border_radius[index].map_or(native, |radius| radius.resolve(whole).max(0.0))
    };
    border.radius = border::Radius {
        top_left: corner(0, native.radius.top_left),
        top_right: corner(1, native.radius.top_right),
        bottom_right: corner(2, native.radius.bottom_right),
        bottom_left: corner(3, native.radius.bottom_left),
    };
    border
}

/// The first outer shadow. iced draws one, without spread.
fn shadow(style: &Style) -> Option<Shadow> {
    let outer = style.shadow.as_ref()?.iter().find(|shadow| !shadow.inset);
    Some(outer.map_or_else(Shadow::default, |shadow| Shadow {
        color: to_iced(shadow.color),
        offset: Vector::new(shadow.x, shadow.y),
        blur_radius: shadow.blur,
    }))
}

/// The line of message text, which a theme may also write as a multiple of the text.
const MESSAGE_LINE: &str = "--message-line-height";
/// The size of message text the tokens are given for.
const MESSAGE_TEXT: f32 = 16.0;

/// The lengths of the tokens, by the variable they come from, and whether views read them
/// from the theme they are drawn with.
fn lengths(tokens: &mut Tokens) -> [(&'static str, &mut f32, bool); 29] {
    let Tokens {
        radii,
        spacing,
        layout,
        ..
    } = tokens;
    [
        ("--radius-sm", &mut radii.sm, true),
        ("--radius-md", &mut radii.md, true),
        ("--radius-lg", &mut radii.lg, true),
        ("--radius-xl", &mut radii.xl, true),
        ("--radius-2xl", &mut radii.r2xl, true),
        ("--radius-full", &mut radii.full, true),
        ("--spacing-0", &mut spacing.s0, false),
        ("--spacing-1", &mut spacing.s1, false),
        ("--spacing-1-5", &mut spacing.s1_5, false),
        ("--spacing-2", &mut spacing.s2, false),
        ("--spacing-3", &mut spacing.s3, false),
        ("--spacing-4", &mut spacing.s4, false),
        ("--spacing-5", &mut spacing.s5, false),
        ("--spacing-6", &mut spacing.s6, false),
        ("--spacing-8", &mut spacing.s8, false),
        ("--spacing-10", &mut spacing.s10, false),
        ("--spacing-12", &mut spacing.s12, false),
        ("--spacing-16", &mut spacing.s16, false),
        ("--spacing-20", &mut spacing.s20, false),
        ("--spacing-24", &mut spacing.s24, false),
        (
            "--layout-guild-list-width",
            &mut layout.guild_list_width,
            false,
        ),
        ("--layout-sidebar-width", &mut layout.sidebar_width, false),
        ("--layout-header-height", &mut layout.header_height, false),
        (
            "--layout-member-list-width",
            &mut layout.member_list_width,
            false,
        ),
        ("--message-avatar-size", &mut layout.message_avatar, false),
        ("--message-gutter", &mut layout.message_gutter, false),
        (MESSAGE_LINE, &mut layout.message_line_height, true),
        ("--guild-icon-size", &mut layout.guild_icon, false),
        (
            "--guild-list-item-box-size",
            &mut layout.guild_item_box,
            false,
        ),
    ]
}

/// The client's variables as a theme can read them.
fn natives(tokens: &Tokens) -> Vec<NativeVariable> {
    let mut tokens = *tokens;
    let colors = COLOR_NAMES.into_iter().zip(tokens.colors.to_array());
    let colors: Vec<_> = colors
        .map(|(name, color)| {
            let [r, g, b] = [color.r, color.g, color.b].map(|part| part * 255.0);
            (name, format!("rgba({r}, {g}, {b}, {})", color.a), true)
        })
        .collect();
    let lengths =
        lengths(&mut tokens).map(|(name, length, drawn)| (name, format!("{length}px"), drawn));
    let rest = ESTIMATED
        .into_iter()
        .chain([(OVERLAY_HEIGHT, "0px")])
        .map(|(name, css)| (name, css.to_owned(), false));
    colors
        .into_iter()
        .chain(lengths)
        .chain(rest)
        .filter_map(|(name, css, drawn)| NativeVariable::new(name, &css, drawn))
        .collect()
}

/// `tokens` with the values the theme gives them. A token the original derives from another
/// one keeps its value: the generated tokens do not say what they are derived from.
fn replace(mut tokens: Tokens, compiled: &CompiledTheme) -> Tokens {
    let mut colors = tokens.colors.to_array();
    for name in compiled.replaced() {
        if let Some(index) = COLOR_NAMES.iter().position(|known| *known == name) {
            if let Some(color) = compiled.color(Part::App, name) {
                colors[index] = to_iced(color);
            }
        } else if name == MESSAGE_LINE {
            if let Some(line) = compiled.line_height(Part::App, name, MESSAGE_TEXT) {
                tokens.layout.message_line_height = line.clamp(MESSAGE_TEXT, 4.0 * MESSAGE_TEXT);
            }
        } else if let Some((_, length, _)) = lengths(&mut tokens)
            .into_iter()
            .find(|(known, ..)| *known == name)
            && let Some(replaced) = compiled.length(Part::App, name)
        {
            *length = replaced.max(0.0);
        }
    }
    tokens.colors = Colors::from_array(colors);
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeId;

    fn skin(css: &str) -> Arc<Skin> {
        let sheet = theme_css::Theme::parse(css).unwrap();
        Skin::new(&sheet, Theme::DARK, Size::new(1280.0, 720.0), false).unwrap()
    }

    #[test]
    fn sidebar_width_respects_css_until_dragged_and_always_fits_the_split() {
        let styled = skin(
            "
            [class*='guildNavbarContainer_'] { width: 350px; max-width: 290px }
            [class*='dmListContainer_'] { width: 120px; min-width: 250px }
        ",
        );
        assert!(styled.sizes_sidebar());
        assert_eq!(styled.sidebar_width(false, 320, None), 290);
        assert_eq!(styled.sidebar_width(true, 320, None), 250);
        for dms in [false, true] {
            assert_eq!(styled.sidebar_width(dms, 320, Some(370)), 370);
            assert_eq!(styled.sidebar_width(dms, 320, Some(0)), 200);
            assert_eq!(styled.sidebar_width(dms, 320, Some(u16::MAX)), 480);
        }
        let extreme = skin(
            "
            [class*='guildNavbarContainer_'] { width: 900px }
            [class*='dmListContainer_'] { width: 10px }
        ",
        );
        assert_eq!(extreme.sidebar_width(false, 320, None), 480);
        assert_eq!(extreme.sidebar_width(true, 320, None), 200);
        let invalid = skin("[class*='dmListContainer_'] { width: bogus }");
        assert!(!invalid.sizes_sidebar());
        assert_eq!(invalid.sidebar_width(true, 281, None), 281);
    }

    fn close(a: Color, b: Color) -> bool {
        let near = |a: f32, b: f32| (a - b).abs() < 0.002;
        near(a.r, b.r) && near(a.g, b.g) && near(a.b, b.b) && near(a.a, b.a)
    }

    #[test]
    fn a_theme_that_says_nothing_leaves_every_base_theme_as_it_is() {
        let sheet = theme_css::Theme::parse("").unwrap();
        for id in ThemeId::ALL {
            let base = Theme::new(id, 0.4);
            let skin = Skin::new(&sheet, base, Size::new(800.0, 600.0), false).unwrap();
            assert_eq!(skin.theme().tokens(), base.tokens(), "{id:?}");
            for &part in Part::ALL {
                let native = container::Style {
                    background: Some(Color::WHITE.into()),
                    border: Border {
                        color: Color::BLACK,
                        width: 2.0,
                        radius: 3.0.into(),
                    },
                    ..container::Style::default()
                };
                let drawn = skin.surface(part, States::HOVER, native, Size::INFINITE);
                assert_eq!(drawn, native, "{part:?}");
            }
        }
    }

    #[test]
    fn every_native_value_can_be_read_by_a_theme() {
        let mut tokens = *Theme::DARK.tokens();
        let expected = COLOR_NAMES.len() + lengths(&mut tokens).len() + ESTIMATED.len() + 1;
        assert_eq!(natives(&tokens).len(), expected);
        let skin = skin(":root { --unused: 1px }");
        for (name, color) in COLOR_NAMES.into_iter().zip(tokens.colors.to_array()) {
            let read = skin.compiled().color(Part::App, name).map(to_iced);
            assert!(read.is_some_and(|read| close(read, color)), "{name}");
        }
    }

    #[test]
    fn a_theme_replaces_colours_and_radii() {
        let skin = skin(
            ":root { --mine: #102030; --background-primary: var(--mine); \
             --radius-lg: calc(4px * 3); --text-primary: nonsense }",
        );
        let base = Theme::DARK;
        let theme = skin.theme();
        assert!(close(
            theme.colors().background_primary,
            Color::from_rgb8(0x10, 0x20, 0x30)
        ));
        assert!((theme.tokens().radii.lg - 12.0).abs() < f32::EPSILON);
        assert_eq!(theme.colors().text_primary, base.colors().text_primary);
        assert_eq!(
            theme.colors().background_secondary,
            base.colors().background_secondary
        );
        assert_eq!(theme.id(), base.id());
    }

    #[test]
    fn a_theme_sets_the_line_of_message_text() {
        for (css, line) in [
            ("24px", 24.0),
            ("1.5rem", 24.0),
            ("1.5", 24.0),
            ("150%", 24.0),
            ("calc(var(--spacing-4) + 9px)", 25.0),
            ("0", MESSAGE_TEXT),
            ("nonsense", 22.0),
        ] {
            let skin = skin(&format!(":root {{ --message-line-height: {css} }}"));
            let read = skin.theme().tokens().layout.message_line_height;
            assert!((read - line).abs() < 0.001, "{css}: {read}");
        }
    }

    #[test]
    fn a_part_takes_the_background_border_and_corners_of_the_theme() {
        let skin = skin(
            "[class*='GuildNavbar.module__guildNavbarContainer_'] { \
               background: linear-gradient(90deg, rgb(255 0 0 / 50%), transparent) #000; \
               border: 3px solid lime; border-radius: 20px 50% 0 0 } \
             [class*='GuildNavbar.module__guildNavbarContainer_']:hover { background: none }",
        );
        let native = container::Style {
            background: Some(Color::WHITE.into()),
            ..container::Style::default()
        };
        let size = Size::new(200.0, 100.0);
        let idle = skin.surface(Part::GuildNavbar, States::NONE, native, size);
        let Some(Background::Gradient(Gradient::Linear(linear))) = idle.background else {
            panic!("{:?}", idle.background);
        };
        assert!((linear.angle.0 - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        assert!(close(
            linear.stops[0].unwrap().color,
            Color::from_rgb(0.5, 0.0, 0.0)
        ));
        assert_eq!(linear.stops[1].unwrap().color, Color::BLACK);
        assert_eq!(idle.border.color, Color::from_rgb(0.0, 1.0, 0.0));
        assert!((idle.border.width - 3.0).abs() < f32::EPSILON);
        let radius = idle.border.radius;
        assert_eq!(
            [radius.top_left, radius.top_right, radius.bottom_right],
            [20.0, 50.0, 0.0]
        );

        let hovered = skin.surface(Part::GuildNavbar, States::HOVER, native, size);
        assert_eq!(hovered.background, None);
        assert_eq!(hovered.border, idle.border);
    }

    #[test]
    fn a_colour_alone_recolours_the_line_the_client_draws() {
        let skin =
            skin("[class*='GuildNavbar.module__guildNavbarContainer_'] { border-color: lime }");
        let native = container::Style {
            border: Border {
                width: 2.0,
                ..Border::default()
            },
            ..container::Style::default()
        };
        let drawn = skin.surface(Part::GuildNavbar, States::NONE, native, Size::INFINITE);
        assert_eq!(drawn.border.color, Color::from_rgb(0.0, 1.0, 0.0));
        assert!((drawn.border.width - 2.0).abs() < f32::EPSILON);
        assert!(!skin.outlines(Part::GuildNavbar));
    }

    #[test]
    fn a_ring_comes_from_the_outline_the_border_or_a_spread_shadow() {
        let ring = |css: &str| {
            let skin = skin(&format!(
                "[data-flx='ui.status-aware-avatar.avatar'][data-flx-status='idle'] {{ {css} }}"
            ));
            assert_eq!(skin.ring(Part::Avatar, States::ONLINE), None);
            let ring = skin.ring(Part::Avatar, States::IDLE)?;
            assert_eq!(ring.color, Color::from_rgb(0.0, 1.0, 0.0));
            Some((ring.width, ring.gap))
        };
        assert_eq!(
            ring("outline: 2px solid lime; outline-offset: 3px; border: 1px solid red"),
            Some((2.0, 3.0))
        );
        assert_eq!(ring("border: 2px solid lime"), Some((2.0, -2.0)));
        assert_eq!(ring("box-shadow: 0 0 0 4px lime"), Some((4.0, 0.0)));
        assert_eq!(ring("box-shadow: 0 0 8px lime"), None);
        assert_eq!(ring("border: none"), None);
    }

    #[test]
    fn a_theme_finds_its_skin_while_the_owner_keeps_it() {
        let first = skin("body { opacity: 1 }");
        let second = skin("body { opacity: 0 }");
        let theme = first.theme();
        assert!(Arc::ptr_eq(&theme.skin().unwrap(), &first));
        assert!(Arc::ptr_eq(&second.theme().skin().unwrap(), &second));
        assert!(Theme::DARK.skin().is_none());
        drop(first);
        assert!(theme.skin().is_none());
    }

    #[test]
    fn a_popup_that_blurs_what_is_behind_it_is_denser() {
        let native = container::Style::default();
        let background = |part: &str, blur: &str| {
            let skin = skin(&format!(
                "[class*='{part}'] {{ background: rgb(0 0 0 / 50%); backdrop-filter: {blur} }}"
            ));
            let of = |part| {
                let style = skin.surface(part, States::NONE, native, Size::INFINITE);
                style.background
            };
            (of(Part::Modal), of(Part::GuildNavbar))
        };
        let black = |alpha: f32| {
            Some(Background::Color(Color {
                a: alpha,
                ..Color::BLACK
            }))
        };
        assert_eq!(background("Modal.module__root_", "blur(8px)").0, black(0.9));
        assert_eq!(background("Modal.module__root_", "blur(0)").0, black(0.5));
        let list = background("GuildNavbar.module__guildNavbarContainer_", "blur(8px)");
        assert_eq!(list.1, black(0.5));
        over_glass(Part::Modal, || {
            let blurred = background("Modal.module__root_", "blur(8px)").0;
            assert_eq!(blurred, black(0.5), "the blur itself is there");
        });
        over_glass(Part::Tooltip, || {
            let other = background("Modal.module__root_", "blur(8px)").0;
            assert_eq!(other, black(0.9));
        });
    }

    #[test]
    fn a_button_and_a_row_look_as_the_theme_says_in_each_state() {
        let skin = skin(
            "[class*='Button.module__secondary_'] { background: red; color: blue } \
             [class*='Button.module__secondary_']:hover { background: lime } \
             [class*='DirectMessageList.module__dmItemSelected_'] { background: red } \
             [class*='DirectMessageList.module__dmItemSelected_']:hover { background: lime }",
        );
        let theme = skin.theme();
        let (red, lime) = (
            Color::from_rgb(1.0, 0.0, 0.0),
            Color::from_rgb(0.0, 1.0, 0.0),
        );
        let native = button::Style {
            text_color: Color::WHITE,
            ..button::Style::default()
        };
        let button = |theme, states| dressed_button(theme, Part::SecondaryButton, states, native);
        assert_eq!(button(&Theme::DARK, States::HOVER), native);
        let idle = button(&theme, States::NONE);
        assert_eq!(idle.background, Some(red.into()));
        assert_eq!(idle.text_color, Color::from_rgb(0.0, 0.0, 1.0));
        assert_eq!(button(&theme, States::HOVER).background, Some(lime.into()));

        let row = |selected, hovered| {
            let states = row_states(selected, hovered);
            dressed(&theme, Part::DmItem, states, container::Style::default()).background
        };
        assert_eq!(row(false, false), None);
        assert_eq!(row(false, true), None);
        assert_eq!(row(true, false), Some(red.into()));
        assert_eq!(row(true, true), Some(lime.into()));
    }

    #[test]
    fn a_colour_fades_in_without_the_black_of_transparent() {
        let red = Color::from_rgb(1.0, 0.0, 0.0);
        let half = Color::from_rgba(1.0, 0.0, 0.0, 0.5);
        assert_eq!(mixed(Color::TRANSPARENT, red, 0.5), half);
        assert_eq!(
            background_between(None, Some(red.into()), 0.5),
            Some(half.into())
        );
    }

    #[test]
    fn selected_folder_colour_mix_stays_in_the_native_rgba_range() {
        let colors = Theme::DARK.colors();
        let white = colors.background_modifier_selected;
        let accent = colors.brand_primary_light;
        let folder = mixed(white, accent, 0.18);
        assert_eq!(folder.b, 1.0);
        assert!((folder.a - 0.262).abs() < 0.000_001);
        assert!(
            [folder.r, folder.g, folder.b, folder.a]
                .into_iter()
                .all(|v| (0.0..=1.0).contains(&v))
        );
        assert_eq!(
            mixed(Color::TRANSPARENT, Color::TRANSPARENT, 0.5),
            Color::TRANSPARENT
        );
    }

    #[test]
    fn a_row_that_draws_itself_moves_with_the_moment() {
        let css = "@keyframes pulse { 50% { border-radius: 8px } } \
             [class*='DirectMessageList.module__dmItem_'] { background: rgb(255 0 0 / 0); border-radius: 0; \
               animation: pulse 2s linear infinite } \
             [class*='DirectMessageList.module__dmItem_']:hover { background: rgb(255 0 0) }";
        let moving = skin(css);
        let theme = moving.theme();
        let row = |part| {
            let style = dressed(&theme, part, States::NONE, container::Style::default());
            (style.background, style.border.radius.top_left)
        };
        let still = row(Part::DmItem);
        assert_eq!(still, (None, 0.0));
        let moment = Moment {
            hover: Some(0.5),
            elapsed: Some(Duration::from_millis(500)),
        };
        during(Part::DmItem, moment, || {
            let half = Color::from_rgba(1.0, 0.0, 0.0, 0.5);
            assert_eq!(row(Part::DmItem), (Some(half.into()), 4.0));
            during(Part::Reaction, Moment::default(), || {
                assert_eq!(row(Part::DmItem), still, "only the innermost part moves");
            });
            assert_eq!(row(Part::DmItem).1, 4.0);
            assert_eq!(row(Part::ChannelItem), still);
        });
        assert_eq!(row(Part::DmItem), still);

        let sheet = theme_css::Theme::parse(css).unwrap();
        let calm = Skin::new(&sheet, Theme::DARK, Size::new(1280.0, 720.0), true).unwrap();
        assert!(moving.motion(Part::DmItem, States::NONE).is_some());
        assert!(calm.motion(Part::DmItem, States::NONE).is_none());
    }

    #[test]
    fn rounding_off_squares_all_but_what_the_theme_rounds() {
        use iced::widget::{button, container, toggler};

        let skin = skin(
            "* { border-radius: 0 !important } \
             [class*='Tooltip.module__'] { border-radius: 7px !important }",
        );
        let square = skin.theme();
        let native = |_: &Theme| container::Style {
            border: border::rounded(9),
            ..container::Style::default()
        };
        let container = |theme: &Theme, class: container::StyleFn<'_, Theme>| {
            container::Catalog::style(theme, &class).border.radius
        };
        assert_eq!(container(&Theme::DARK, Box::new(native)), 9.0.into());
        assert_eq!(container(&square, Box::new(native)), 0.0.into());
        let tooltip = || Box::new(surface(Part::Tooltip, native));
        assert_eq!(container(&square, tooltip()), 7.0.into());
        assert_eq!(container(&square, Box::new(native)), 0.0.into());

        let class = <Theme as button::Catalog>::default();
        let button = button::Catalog::style(&square, &class, button::Status::Active);
        assert_eq!(button.border.radius, 0.0.into());
        let class = <Theme as toggler::Catalog>::default();
        let status = toggler::Status::Active { is_toggled: true };
        let toggler = toggler::Catalog::style(&square, &class, status);
        assert_eq!(toggler.border_radius, Some(0.0.into()));

        assert_eq!([square.corner(4.0), Theme::DARK.corner(4.0)], [0.0, 4.0]);
    }

    #[test]
    fn a_picture_follows_the_corners_inside_the_line() {
        let corners = inside(Border {
            width: 4.0,
            radius: border::top(10.0).bottom_left(2.0),
            ..Border::default()
        });
        assert_eq!(corners, border::top(6.0));
    }

    #[test]
    fn the_window_is_opaque_whatever_the_theme_clears() {
        let canvas = |css: &str| Base::base(&skin(css).theme()).background_color;
        let native = Theme::DARK.colors().background_primary;
        assert_eq!(canvas(""), native);
        assert_eq!(
            canvas(":root { --background-primary: transparent }"),
            native
        );
        assert_eq!(canvas("body { background: transparent }"), native);
        let red = Color::from_rgb(1.0, 0.0, 0.0);
        assert_eq!(canvas(":root { --background-primary: red }"), red);
        let half = canvas("html { background: red } body { background: rgb(0 0 0 / 50%) }");
        assert!(close(half, Color::from_rgb(0.5, 0.0, 0.0)), "{half:?}");
    }

    #[test]
    fn only_a_colour_set_on_the_part_itself_recolours_its_text() {
        let skin = skin("body { color: red } .x, [class*='Tooltip.module__'] { color: blue }");
        let native = container::Style::default();
        let chat = skin.surface(Part::Chat, States::NONE, native, Size::INFINITE);
        assert_eq!(chat.text_color, None);
        let tooltip = skin.surface(Part::Tooltip, States::NONE, native, Size::INFINITE);
        assert_eq!(tooltip.text_color, Some(Color::from_rgb(0.0, 0.0, 1.0)));
    }
}

//! CSS values that are not colours: lengths, `calc()`, images, shadows and filters.

use super::color::{Color, color};
use super::syntax::{Bracket, Component, split_commas, split_spaces, trim};

/// Why a declaration has no effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reject {
    /// A browser ignores it too.
    Invalid,
    /// A browser accepts it, this engine does not. Names the part it stops at.
    Unsupported(&'static str),
}

/// What relative lengths are relative to, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Units {
    pub font_size: f32,
    pub root_font_size: f32,
    pub viewport: (f32, f32),
}

impl Default for Units {
    fn default() -> Self {
        Self {
            font_size: 16.0,
            root_font_size: 16.0,
            viewport: (1280.0, 720.0),
        }
    }
}

/// A length: pixels plus a fraction of whatever the property measures against.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Length {
    pub px: f32,
    pub percent: f32,
}

impl Length {
    pub const ZERO: Self = Self::px(0.0);
    pub const FULL: Self = Self {
        px: 0.0,
        percent: 1.0,
    };

    #[must_use]
    pub const fn px(px: f32) -> Self {
        Self { px, percent: 0.0 }
    }

    #[must_use]
    pub fn resolve(self, whole: f32) -> f32 {
        self.px + self.percent * whole
    }

    /// What lies `at` of the way to `to`.
    #[must_use]
    pub fn mixed(self, to: Self, at: f32) -> Self {
        Self {
            px: self.px + (to.px - self.px) * at,
            percent: self.percent + (to.percent - self.percent) * at,
        }
    }

    fn is_negative(self) -> bool {
        self.px <= 0.0 && self.percent <= 0.0 && self != Self::ZERO
    }

    fn scale(self, by: f32) -> Self {
        Self {
            px: self.px * by,
            percent: self.percent * by,
        }
    }
}

/// The result of a calculation. Angles are in degrees and times in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Quantity {
    Number(f32),
    Length(Length),
    Angle(f32),
    Time(f32),
}

impl Quantity {
    fn add(self, other: Self) -> Result<Self, Reject> {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => Ok(Self::Number(a + b)),
            (Self::Angle(a), Self::Angle(b)) => Ok(Self::Angle(a + b)),
            (Self::Time(a), Self::Time(b)) => Ok(Self::Time(a + b)),
            (Self::Length(a), Self::Length(b)) => Ok(Self::Length(Length {
                px: a.px + b.px,
                percent: a.percent + b.percent,
            })),
            _ => Err(Reject::Invalid),
        }
    }

    fn scale(self, by: f32) -> Self {
        match self {
            Self::Number(a) => Self::Number(a * by),
            Self::Angle(a) => Self::Angle(a * by),
            Self::Time(a) => Self::Time(a * by),
            Self::Length(a) => Self::Length(a.scale(by)),
        }
    }

    fn multiply(self, other: Self) -> Result<Self, Reject> {
        match (self, other) {
            (Self::Number(by), value) | (value, Self::Number(by)) => Ok(value.scale(by)),
            _ => Err(Reject::Invalid),
        }
    }

    fn divide(self, other: Self) -> Result<Self, Reject> {
        match other {
            Self::Number(by) if by != 0.0 => Ok(self.scale(1.0 / by)),
            _ => Err(Reject::Invalid),
        }
    }

    /// The single number two quantities are compared by.
    fn comparable(self, other: Self) -> Result<(f32, f32), Reject> {
        match (self, other) {
            (Self::Number(a), Self::Number(b))
            | (Self::Angle(a), Self::Angle(b))
            | (Self::Time(a), Self::Time(b)) => Ok((a, b)),
            (Self::Length(a), Self::Length(b)) if a.percent == b.percent => Ok((a.px, b.px)),
            (Self::Length(a), Self::Length(b)) if a.px == b.px => Ok((a.percent, b.percent)),
            (Self::Length(_), Self::Length(_)) => {
                Err(Reject::Unsupported("comparing pixels with percentages"))
            }
            _ => Err(Reject::Invalid),
        }
    }

    fn min(self, other: Self) -> Result<Self, Reject> {
        let (a, b) = self.comparable(other)?;
        Ok(if b < a { other } else { self })
    }

    fn max(self, other: Self) -> Result<Self, Reject> {
        let (a, b) = self.comparable(other)?;
        Ok(if b > a { other } else { self })
    }
}

fn dimension(value: f32, unit: &str, units: &Units) -> Result<Quantity, Reject> {
    let (width, height) = units.viewport;
    let px = |factor: f32| Ok(Quantity::Length(Length::px(value * factor)));
    match unit {
        "px" => px(1.0),
        "rem" => px(units.root_font_size),
        "em" => px(units.font_size),
        // The usual width of "0" and of a lower-case letter: fonts are not measured here.
        "ch" | "ex" => px(units.font_size * 0.5),
        "vw" | "dvw" | "svw" | "lvw" => px(width / 100.0),
        "vh" | "dvh" | "svh" | "lvh" => px(height / 100.0),
        "vmin" => px(width.min(height) / 100.0),
        "vmax" => px(width.max(height) / 100.0),
        "pt" => px(96.0 / 72.0),
        "pc" => px(16.0),
        "in" => px(96.0),
        "cm" => px(96.0 / 2.54),
        "mm" => px(96.0 / 25.4),
        "deg" => Ok(Quantity::Angle(value)),
        "turn" => Ok(Quantity::Angle(value * 360.0)),
        "rad" => Ok(Quantity::Angle(value.to_degrees())),
        "grad" => Ok(Quantity::Angle(value * 0.9)),
        "ms" => Ok(Quantity::Time(value)),
        "s" => Ok(Quantity::Time(value * 1000.0)),
        _ => Err(Reject::Invalid),
    }
}

/// Whether a length in `items` is relative to the size of the window.
pub fn measures_viewport(items: &[Component]) -> bool {
    items.iter().any(|item| match item {
        Component::Dimension(_, unit) => {
            let unit = unit.strip_prefix(['d', 's', 'l']).unwrap_or(unit);
            matches!(unit, "vw" | "vh" | "vmin" | "vmax")
        }
        Component::Function(_, items) | Component::Block(_, items) => measures_viewport(items),
        _ => false,
    })
}

/// Reads one number, dimension, percentage or math function.
pub fn calc(items: &[Component], units: &Units) -> Result<Quantity, Reject> {
    match trim(items) {
        [Component::Number(value)] => Ok(Quantity::Number(*value)),
        [Component::Percentage(value)] => Ok(Quantity::Length(Length {
            px: 0.0,
            percent: value / 100.0,
        })),
        [Component::Dimension(value, unit)] => dimension(*value, unit, units),
        [Component::Function(name, args)] => {
            let list = || split_commas(args).map(|arg| sum(arg, units));
            match name.to_ascii_lowercase().as_str() {
                "calc" => sum(args, units),
                "min" => fold(list(), Quantity::min),
                "max" => fold(list(), Quantity::max),
                "clamp" => match list().collect::<Result<Vec<_>, _>>()?[..] {
                    [low, value, high] => value.min(high)?.max(low),
                    _ => Err(Reject::Invalid),
                },
                "env" | "round" | "mod" | "rem" | "abs" | "sign" | "sin" | "cos" | "tan"
                | "pow" | "sqrt" | "anchor" | "anchor-size" => {
                    Err(Reject::Unsupported("this math function"))
                }
                _ => Err(Reject::Invalid),
            }
        }
        _ => Err(Reject::Invalid),
    }
}

fn fold(
    mut list: impl Iterator<Item = Result<Quantity, Reject>>,
    join: fn(Quantity, Quantity) -> Result<Quantity, Reject>,
) -> Result<Quantity, Reject> {
    let first = list.next().ok_or(Reject::Invalid)??;
    list.try_fold(first, |best, next| join(best, next?))
}

/// `a + b - c`, where the signs need white space on both sides.
fn sum(items: &[Component], units: &Units) -> Result<Quantity, Reject> {
    let items = trim(items);
    let mut total = None;
    let mut sign = 1.0;
    let mut start = 0;
    let mut add = |term: &[Component], sign: f32| {
        let term = product(term, units)?.scale(sign);
        let next = match total {
            Some(total) => Quantity::add(total, term)?,
            None => term,
        };
        total = Some(next);
        Ok(next)
    };
    for (at, window) in items.windows(3).enumerate() {
        let next = match window {
            [
                Component::Space,
                Component::Delim(sign @ ('+' | '-')),
                Component::Space,
            ] => {
                if *sign == '-' {
                    -1.0
                } else {
                    1.0
                }
            }
            _ => continue,
        };
        add(&items[start..at], sign)?;
        (sign, start) = (next, at + 3);
    }
    add(&items[start..], sign)
}

fn product(items: &[Component], units: &Units) -> Result<Quantity, Reject> {
    let mut total: Option<Quantity> = None;
    let mut operator = '*';
    for part in items.split_inclusive(|item| matches!(item, Component::Delim('*' | '/'))) {
        let (factor, next) = match part {
            [factor @ .., Component::Delim(next @ ('*' | '/'))] => (factor, Some(*next)),
            factor => (factor, None),
        };
        let factor = match trim(factor) {
            [Component::Block(Bracket::Round, inner)] => sum(inner, units)?,
            factor => calc(factor, units)?,
        };
        total = Some(match total {
            None => factor,
            Some(total) if operator == '*' => total.multiply(factor)?,
            Some(total) => total.divide(factor)?,
        });
        operator = next.unwrap_or('\0');
    }
    match total {
        Some(total) if operator == '\0' => Ok(total),
        _ => Err(Reject::Invalid),
    }
}

/// Reads a length or percentage; only a bare `0` may leave the unit out.
pub fn length(items: &[Component], units: &Units) -> Result<Length, Reject> {
    match calc(items, units)? {
        Quantity::Length(length) => Ok(length),
        Quantity::Number(0.0) if matches!(trim(items), [Component::Number(_)]) => Ok(Length::ZERO),
        _ => Err(Reject::Invalid),
    }
}

pub fn positive_length(items: &[Component], units: &Units) -> Result<Length, Reject> {
    let length = length(items, units)?;
    let literal = !matches!(trim(items), [Component::Function(..)]);
    match length.is_negative() {
        true if literal => Err(Reject::Invalid),
        // A calculation is clamped into the range the property allows.
        true => Ok(Length::ZERO),
        false => Ok(length),
    }
}

/// A length that may not be a percentage, in pixels.
pub fn pixels(items: &[Component], units: &Units) -> Result<f32, Reject> {
    match length(items, units)? {
        Length { px, percent: 0.0 } => Ok(px),
        _ => Err(Reject::Invalid),
    }
}

pub fn number(items: &[Component], units: &Units) -> Result<f32, Reject> {
    match calc(items, units)? {
        Quantity::Number(value) => Ok(value),
        _ => Err(Reject::Invalid),
    }
}

/// A number, or a percentage as its fraction.
pub fn fraction(items: &[Component], units: &Units) -> Result<f32, Reject> {
    match calc(items, units)? {
        Quantity::Number(value)
        | Quantity::Length(Length {
            px: 0.0,
            percent: value,
        }) => Ok(value),
        _ => Err(Reject::Invalid),
    }
}

/// A time in milliseconds.
pub fn time(items: &[Component], units: &Units) -> Result<f32, Reject> {
    match calc(items, units)? {
        Quantity::Time(value) => Ok(value),
        _ => Err(Reject::Invalid),
    }
}

/// `keyword` in lower case when `items` is a single identifier.
pub fn keyword(items: &[Component]) -> Option<String> {
    match trim(items) {
        [Component::Ident(name)] => Some(name.to_ascii_lowercase()),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Size {
    Auto,
    Length(Length),
    /// The room the parent leaves (`stretch`, `-webkit-fill-available`).
    Fill,
    /// As large as the content (`fit-content` and its relatives).
    Content,
    /// No limit, for the maximum sizes.
    None,
}

impl Size {
    /// By how many pixels this is less than all there is, as in `calc(100% - 10px)`.
    #[must_use]
    pub fn short_of_whole(self) -> Option<f32> {
        match self {
            Self::Length(Length { px, percent })
                if px <= 0.0 && (percent - 1.0).abs() < f32::EPSILON =>
            {
                Some(-px)
            }
            _ => None,
        }
    }
}

/// Reads a size. `negative` allows lengths below zero, as margins and insets do.
pub fn size(items: &[Component], units: &Units, negative: bool) -> Result<Size, Reject> {
    match keyword(items).as_deref() {
        Some("auto") => Ok(Size::Auto),
        Some("stretch" | "-webkit-fill-available" | "-moz-available") => Ok(Size::Fill),
        Some("fit-content" | "max-content" | "min-content") => Ok(Size::Content),
        Some(_) => Err(Reject::Invalid),
        None if negative => length(items, units).map(Size::Length),
        None => positive_length(items, units).map(Size::Length),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Image {
    None,
    /// An address as written. Nothing is loaded from it here.
    Url(String),
    Linear(LinearGradient),
}

#[derive(Debug, Clone, PartialEq)]
pub struct LinearGradient {
    /// Clockwise from "to top", in degrees.
    pub angle: f32,
    /// From 0 to 1 along the gradient line, in order.
    pub stops: Vec<(f32, Color)>,
}

pub fn image(items: &[Component], units: &Units, current: Color) -> Result<Image, Reject> {
    match trim(items) {
        [Component::Ident(name)] if name.eq_ignore_ascii_case("none") => Ok(Image::None),
        [Component::Url(address)] => Ok(Image::Url(address.clone())),
        [Component::Function(name, args)] => match name.to_ascii_lowercase().as_str() {
            "linear-gradient" => linear_gradient(args, units, current).map(Image::Linear),
            "radial-gradient"
            | "conic-gradient"
            | "repeating-linear-gradient"
            | "repeating-radial-gradient"
            | "repeating-conic-gradient"
            | "image-set"
            | "-webkit-image-set"
            | "cross-fade" => Err(Reject::Unsupported("this kind of image")),
            _ => Err(Reject::Invalid),
        },
        _ => Err(Reject::Invalid),
    }
}

fn linear_gradient(
    args: &[Component],
    units: &Units,
    current: Color,
) -> Result<LinearGradient, Reject> {
    let mut parts: Vec<_> = split_commas(args).collect();
    let angle = match direction(parts[0], units)? {
        Some(angle) => {
            parts.remove(0);
            angle
        }
        None => 180.0,
    };
    let mut stops: Vec<(Option<f32>, Color)> = Vec::new();
    for part in parts {
        let words = split_spaces(part);
        let [value, positions @ ..] = &words[..] else {
            return Err(Reject::Invalid);
        };
        let color = color(value, units, current)?;
        let position = |items: &[Component]| match length(items, units)? {
            Length { px: 0.0, percent } => Ok(Some(percent)),
            _ => Err(Reject::Unsupported("gradient stops in pixels")),
        };
        match positions {
            [] => stops.push((None, color)),
            [at] => stops.push((position(at)?, color)),
            [from, to] => stops.extend([(position(from)?, color), (position(to)?, color)]),
            _ => return Err(Reject::Invalid),
        }
    }
    if stops.len() < 2 {
        return Err(Reject::Invalid);
    }
    Ok(LinearGradient {
        angle,
        stops: place_stops(&stops),
    })
}

/// The angle of a gradient's first argument, or `None` when that is already a stop.
fn direction(items: &[Component], units: &Units) -> Result<Option<f32>, Reject> {
    if let Ok(Quantity::Angle(angle)) = calc(items, units) {
        return Ok(Some(angle));
    }
    let words = split_spaces(items);
    let [first, sides @ ..] = &words[..] else {
        return Err(Reject::Invalid);
    };
    match (keyword(first).as_deref(), sides) {
        (Some("to"), [side]) => match keyword(side).as_deref() {
            Some("top") => Ok(Some(0.0)),
            Some("right") => Ok(Some(90.0)),
            Some("bottom") => Ok(Some(180.0)),
            Some("left") => Ok(Some(270.0)),
            _ => Err(Reject::Invalid),
        },
        (Some("to"), [_, _]) => Err(Reject::Unsupported("gradients towards a corner")),
        (Some("in"), _) => Err(Reject::Unsupported("gradient colour spaces")),
        _ => Ok(None),
    }
}

/// Fills in the positions a gradient leaves out and keeps them in order.
#[expect(
    clippy::cast_precision_loss,
    reason = "a gradient has few stops, far below the precision of f32"
)]
fn place_stops(stops: &[(Option<f32>, Color)]) -> Vec<(f32, Color)> {
    let last = stops.len() - 1;
    let mut placed: Vec<(f32, Color)> = Vec::with_capacity(stops.len());
    let mut floor = 0.0_f32;
    for (index, &(position, color)) in stops.iter().enumerate() {
        let at = match position {
            Some(at) => at,
            None if index == 0 => 0.0,
            None if index == last => 1.0,
            None => {
                let (steps, next) = stops[index..]
                    .iter()
                    .enumerate()
                    .find_map(|(steps, (at, _))| at.map(|at| (steps, at)))
                    .unwrap_or((last - index, 1.0));
                floor + (next.max(floor) - floor) / (steps + 1) as f32
            }
        };
        floor = if index == 0 { at } else { at.max(floor) };
        placed.push((floor, color));
    }
    placed
}

/// The alignment of a background image inside its box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position {
    pub x: Length,
    pub y: Length,
}

impl Position {
    pub const TOP_LEFT: Self = Self {
        x: Length::ZERO,
        y: Length::ZERO,
    };
}

pub fn position(items: &[Component], units: &Units) -> Result<Position, Reject> {
    const CENTER: Length = Length {
        px: 0.0,
        percent: 0.5,
    };
    enum Part {
        X(Length),
        Y(Length),
        Either(Length),
    }
    let part = |items: &[Component]| {
        Ok(match keyword(items).as_deref() {
            Some("left") => Part::X(Length::ZERO),
            Some("right") => Part::X(Length::FULL),
            Some("top") => Part::Y(Length::ZERO),
            Some("bottom") => Part::Y(Length::FULL),
            Some("center") => Part::Either(CENTER),
            Some(_) => return Err(Reject::Invalid),
            None => Part::Either(length(items, units)?),
        })
    };
    match split_spaces(items)[..] {
        [one] => Ok(match part(one)? {
            Part::X(x) | Part::Either(x) => Position { x, y: CENTER },
            Part::Y(y) => Position { x: CENTER, y },
        }),
        [first, second] => match (part(first)?, part(second)?) {
            (Part::X(x) | Part::Either(x), Part::Y(y) | Part::Either(y))
            | (Part::Y(y), Part::X(x) | Part::Either(x)) => Ok(Position { x, y }),
            (Part::Either(y), Part::X(x)) if keyword(first).is_some() => Ok(Position { x, y }),
            _ => Err(Reject::Invalid),
        },
        [_, _, _] | [_, _, _, _] => Err(Reject::Unsupported("positions measured from an edge")),
        _ => Err(Reject::Invalid),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BackgroundSize {
    Cover,
    Contain,
    /// Width and height; `None` keeps the picture's own proportion.
    Explicit(Option<Length>, Option<Length>),
}

pub fn background_size(items: &[Component], units: &Units) -> Result<BackgroundSize, Reject> {
    let side = |items: &[Component]| match keyword(items).as_deref() {
        Some("auto") => Ok(None),
        _ => positive_length(items, units).map(Some),
    };
    match split_spaces(items)[..] {
        [one] => match keyword(one).as_deref() {
            Some("cover") => Ok(BackgroundSize::Cover),
            Some("contain") => Ok(BackgroundSize::Contain),
            _ => Ok(BackgroundSize::Explicit(side(one)?, None)),
        },
        [width, height] => Ok(BackgroundSize::Explicit(side(width)?, side(height)?)),
        _ => Err(Reject::Invalid),
    }
}

/// Whether a background image repeats along each axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Repeat {
    pub x: bool,
    pub y: bool,
}

pub fn repeat(items: &[Component]) -> Result<Repeat, Reject> {
    let axis = |items: &[Component]| match keyword(items).as_deref() {
        Some("repeat") => Ok(true),
        Some("no-repeat") => Ok(false),
        Some("space" | "round") => Err(Reject::Unsupported("spaced and rounded repeats")),
        _ => Err(Reject::Invalid),
    };
    match split_spaces(items)[..] {
        [one] => match keyword(one).as_deref() {
            Some("repeat-x") => Ok(Repeat { x: true, y: false }),
            Some("repeat-y") => Ok(Repeat { x: false, y: true }),
            _ => axis(one).map(|both| Repeat { x: both, y: both }),
        },
        [x, y] => Ok(Repeat {
            x: axis(x)?,
            y: axis(y)?,
        }),
        _ => Err(Reject::Invalid),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shadow {
    pub inset: bool,
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
}

impl Shadow {
    /// The shadow that is not there yet, of the kind `self` is.
    const fn absent(self) -> Self {
        Self {
            inset: self.inset,
            x: 0.0,
            y: 0.0,
            blur: 0.0,
            spread: 0.0,
            color: Color::TRANSPARENT,
        }
    }

    fn mixed(self, to: Self, at: f32) -> Option<Self> {
        let number = |from: f32, to: f32| from + (to - from) * at;
        (self.inset == to.inset).then(|| Self {
            inset: to.inset,
            x: number(self.x, to.x),
            y: number(self.y, to.y),
            blur: number(self.blur, to.blur),
            spread: number(self.spread, to.spread),
            color: self.color.mixed(to.color, at),
        })
    }
}

/// The shadows `at` of the way between two lists. `None` when an inner one would have to
/// become an outer one, for which there is nothing in between.
pub fn shadows_between(from: &[Shadow], to: &[Shadow], at: f32) -> Option<Vec<Shadow>> {
    (0..from.len().max(to.len()))
        .map(|index| {
            let (from, to) = (from.get(index).copied(), to.get(index).copied());
            let from = from.or_else(|| to.map(Shadow::absent))?;
            from.mixed(to.unwrap_or(from.absent()), at)
        })
        .collect()
}

pub fn shadows(items: &[Component], units: &Units, current: Color) -> Result<Vec<Shadow>, Reject> {
    if keyword(items).as_deref() == Some("none") {
        return Ok(Vec::new());
    }
    split_commas(items)
        .map(|item| shadow(item, units, current))
        .collect()
}

fn shadow(items: &[Component], units: &Units, current: Color) -> Result<Shadow, Reject> {
    let mut inset = false;
    let mut tint = None;
    let mut lengths = Vec::new();
    for word in split_spaces(items) {
        if keyword(word).as_deref() == Some("inset") && !inset {
            inset = true;
        } else if let Ok(value) = pixels(word, units) {
            lengths.push(value);
        } else if tint.is_none() {
            tint = Some(color(word, units, current)?);
        } else {
            return Err(Reject::Invalid);
        }
    }
    let (x, y, blur, spread) = match lengths[..] {
        [x, y] => (x, y, 0.0, 0.0),
        [x, y, blur] => (x, y, blur, 0.0),
        [x, y, blur, spread] => (x, y, blur, spread),
        _ => return Err(Reject::Invalid),
    };
    if blur < 0.0 {
        return Err(Reject::Invalid);
    }
    Ok(Shadow {
        inset,
        x,
        y,
        blur,
        spread,
        color: tint.unwrap_or(current),
    })
}

/// The supported part of `filter` and `backdrop-filter`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Filter {
    /// The standard deviation of the blur, in pixels.
    pub blur: f32,
    pub brightness: f32,
}

impl Filter {
    pub const NONE: Self = Self {
        blur: 0.0,
        brightness: 1.0,
    };
}

pub fn filter(items: &[Component], units: &Units) -> Result<Filter, Reject> {
    let mut filter = Filter::NONE;
    if keyword(items).as_deref() == Some("none") {
        return Ok(filter);
    }
    let functions = split_spaces(items);
    if functions.is_empty() {
        return Err(Reject::Invalid);
    }
    for function in functions {
        let [Component::Function(name, args)] = function else {
            return Err(Reject::Invalid);
        };
        match name.to_ascii_lowercase().as_str() {
            "blur" => filter.blur += pixels(args, units)?.max(0.0),
            "brightness" => filter.brightness *= fraction(args, units)?.max(0.0),
            "contrast" | "drop-shadow" | "grayscale" | "hue-rotate" | "invert" | "opacity"
            | "saturate" | "sepia" => return Err(Reject::Unsupported("this filter")),
            _ => return Err(Reject::Invalid),
        }
    }
    Ok(filter)
}

#[cfg(test)]
mod tests {
    use super::super::syntax::components;
    use super::*;

    fn len(css: &str) -> Result<Length, Reject> {
        length(&components(css).unwrap(), &Units::default())
    }

    #[test]
    fn calculations_follow_precedence() {
        assert_eq!(len("calc(1rem + 2px * 3)"), Ok(Length::px(22.0)));
        assert_eq!(len("calc((1px + 2px)*2)"), Ok(Length::px(6.0)));
        assert_eq!(len("calc(0px - 10px - 1px*2)"), Ok(Length::px(-12.0)));
        assert_eq!(len("calc(12px / 4 * 2)"), Ok(Length::px(6.0)));
        assert_eq!(
            len("calc(100% - 10px)"),
            Ok(Length {
                px: -10.0,
                percent: 1.0
            })
        );
    }

    #[test]
    fn bad_calculations_are_invalid() {
        for css in [
            "calc(1px+2px)",
            "calc(1px + 2)",
            "calc(1px * 2px)",
            "calc(1px / 0)",
            "calc(1px +)",
            "calc()",
            "5",
            "1deg",
        ] {
            assert_eq!(len(css), Err(Reject::Invalid), "{css}");
        }
        assert_eq!(len("0"), Ok(Length::ZERO));
    }

    #[test]
    fn min_max_and_clamp() {
        assert_eq!(len("min(3px, 1px, 2px)"), Ok(Length::px(1.0)));
        assert_eq!(len("clamp(1px, 9px, 1rem / 2)"), Ok(Length::px(8.0)));
        assert!(matches!(len("max(10%, 3px)"), Err(Reject::Unsupported(_))));
    }

    #[test]
    fn a_negative_literal_is_invalid_and_a_negative_calculation_is_zero() {
        let read = |css: &str| positive_length(&components(css).unwrap(), &Units::default());
        assert_eq!(read("-1px"), Err(Reject::Invalid));
        assert_eq!(read("calc(1px - 2px)"), Ok(Length::ZERO));
    }

    #[test]
    fn gradients_place_their_stops() {
        let css = components("linear-gradient(90deg, red, lime, blue 80%, white)").unwrap();
        let Ok(Image::Linear(gradient)) =
            image(&css, &Units::default(), Color::from_rgba8([0, 0, 0, 255]))
        else {
            panic!("not a gradient");
        };
        assert_eq!(gradient.angle, 90.0);
        let places: Vec<f32> = gradient.stops.iter().map(|(at, _)| *at).collect();
        assert_eq!(places, [0.0, 0.4, 0.8, 1.0]);
    }

    #[test]
    fn positions_accept_keywords_in_either_order() {
        let read = |css: &str| position(&components(css).unwrap(), &Units::default());
        let top = read("top").unwrap();
        assert_eq!((top.x.percent, top.y.percent), (0.5, 0.0));
        assert_eq!(read("bottom left"), read("0% 100%"));
        assert_eq!(read("left left"), Err(Reject::Invalid));
    }

    #[test]
    fn shadows_and_filters() {
        let units = Units::default();
        let black = Color::from_rgba8([0, 0, 0, 255]);
        let css = components("0 4px 8px #000, inset 1px 1px").unwrap();
        let list = shadows(&css, &units, black).unwrap();
        assert_eq!((list.len(), list[0].blur, list[1].inset), (2, 8.0, true));
        let css = components("blur(2px) brightness(120%)").unwrap();
        assert_eq!(
            filter(&css, &units),
            Ok(Filter {
                blur: 2.0,
                brightness: 1.2
            })
        );
        let css = components("blur(2)").unwrap();
        assert_eq!(filter(&css, &units), Err(Reject::Invalid));
    }
}

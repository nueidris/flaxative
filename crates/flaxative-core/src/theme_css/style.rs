//! The typed properties of one element, and how declarations set them.

use super::animation::Animation;
use super::color::{Color, color};
use super::sheet::families;
use super::syntax::{Component, split_commas, split_spaces, trim};
use super::value::{
    BackgroundSize, Filter, Image, Length, Position, Quantity, Reject, Repeat, Shadow, Size, Units,
    background_size, calc, filter, fraction, image, keyword, number, pixels, position,
    positive_length, repeat, shadows, shadows_between, size, time,
};

/// Top, right, bottom, left.
pub type Sides<T> = [T; 4];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineStyle {
    None,
    Solid,
    /// Dashed, dotted and the other decorated lines.
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Display {
    None,
    Flex,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Row,
    RowReverse,
    Column,
    ColumnReverse,
}

/// Where the parts of a row or column stand in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Justify {
    Start,
    Center,
    End,
    /// Spread over the whole of it, in one of several ways.
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blend {
    Normal,
    Overlay,
}

/// What stands before an entry of a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListMarker {
    None,
    Disc,
    Circle,
    Square,
    /// Numbers, letters and the marks a theme writes itself.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    /// The pseudo-element does not exist.
    None,
    Text(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Easing {
    Linear,
    Ease,
    EaseIn,
    EaseOut,
    EaseInOut,
}

impl Easing {
    /// How far the change is after `time`, both from 0 to 1.
    #[must_use]
    pub fn at(self, time: f32) -> f32 {
        let (x1, y1, x2, y2) = match self {
            Self::Linear => return time.clamp(0.0, 1.0),
            Self::Ease => (0.25, 0.1, 0.25, 1.0),
            Self::EaseIn => (0.42, 0.0, 1.0, 1.0),
            Self::EaseOut => (0.0, 0.0, 0.58, 1.0),
            Self::EaseInOut => (0.42, 0.0, 0.58, 1.0),
        };
        let curve = |first: f32, second: f32, at: f32| {
            let left = 1.0 - at;
            3.0 * left * left * at * first + 3.0 * left * at * at * second + at * at * at
        };
        // The curve's `x` only grows, so halving finds the point at `time`.
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..16 {
            let middle = f32::midpoint(low, high);
            if curve(x1, x2, middle) < time {
                low = middle;
            } else {
                high = middle;
            }
        }
        curve(y1, y2, high)
    }
}

/// How a change of the listed properties moves.
#[derive(Debug, Clone, PartialEq)]
pub struct Transition {
    pub duration_ms: f32,
    pub easing: Easing,
}

/// What a theme says about one element. `None` means it says nothing, and the native look
/// stays; a property a theme takes back (`unset`) holds its CSS initial value instead.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Style {
    pub color: Option<Color>,
    pub background_color: Option<Color>,
    pub background_image: Option<Image>,
    pub background_position: Option<Position>,
    pub background_size: Option<BackgroundSize>,
    pub background_repeat: Option<Repeat>,
    pub border_width: Sides<Option<f32>>,
    pub border_style: Sides<Option<LineStyle>>,
    pub border_color: Sides<Option<Color>>,
    /// Top left, top right, bottom right, bottom left.
    pub border_radius: Sides<Option<Length>>,
    pub outline_width: Option<f32>,
    pub outline_style: Option<LineStyle>,
    pub outline_color: Option<Color>,
    /// The space between the part and its outline; an outline inside the part has less than 0.
    pub outline_offset: Option<f32>,
    pub margin: Sides<Option<Size>>,
    pub padding: Sides<Option<Size>>,
    pub inset: Sides<Option<Size>>,
    pub row_gap: Option<Length>,
    pub column_gap: Option<Length>,
    pub width: Option<Size>,
    pub height: Option<Size>,
    pub min_width: Option<Size>,
    pub min_height: Option<Size>,
    pub max_width: Option<Size>,
    pub max_height: Option<Size>,
    pub display: Option<Display>,
    pub flex_direction: Option<Direction>,
    pub justify_content: Option<Justify>,
    /// Clockwise, in degrees. Of `transform` only its turns in the plane are kept.
    pub transform: Option<f32>,
    /// Clockwise, in degrees, and on top of `transform`.
    pub rotate: Option<f32>,
    pub opacity: Option<f32>,
    pub filter: Option<Filter>,
    pub backdrop_filter: Option<Filter>,
    pub blend: Option<Blend>,
    pub shadow: Option<Vec<Shadow>>,
    pub content: Option<Content>,
    pub font_family: Option<Vec<String>>,
    pub font_size: Option<f32>,
    pub font_weight: Option<u16>,
    pub letter_spacing: Option<f32>,
    pub transition: Option<Transition>,
    /// The property names a transition covers; empty means all of them.
    pub transition_property: Option<Vec<String>>,
    pub animation: Option<Animation>,
    pub list_marker: Option<ListMarker>,
    pub container_names: Option<Vec<String>>,
}

impl Style {
    /// The border of one side as it is drawn: without a line style it has no width.
    #[must_use]
    pub fn border(&self, side: usize) -> Option<(f32, Option<Color>)> {
        match (self.border_style[side], self.border_width[side]) {
            (Some(LineStyle::None), _) => Some((0.0, None)),
            (_, Some(width)) => Some((width, self.border_color[side])),
            (Some(_), None) => Some((MEDIUM, self.border_color[side])),
            (None, None) => None,
        }
    }

    /// The width and the colour of the outline, when one is drawn.
    #[must_use]
    pub fn outline(&self) -> Option<(f32, Option<Color>)> {
        match self.outline_style {
            None | Some(LineStyle::None) => None,
            Some(_) => {
                let width = self.outline_width.unwrap_or(MEDIUM);
                (width > 0.0).then_some((width, self.outline_color))
            }
        }
    }

    /// Whether the theme takes the roundness of every corner away.
    #[must_use]
    pub fn is_square(&self) -> bool {
        self.border_radius == [Some(Length::ZERO); 4]
    }

    /// How far the part is turned, clockwise and in degrees.
    #[must_use]
    pub fn turn(&self) -> f32 {
        self.transform.unwrap_or(0.0) + self.rotate.unwrap_or(0.0)
    }

    /// Whether what is behind the part is blurred.
    #[must_use]
    pub fn blurs_behind(&self) -> bool {
        self.backdrop_filter.is_some_and(|filter| filter.blur > 0.0)
    }

    fn initial() -> Self {
        const CLEAR: Option<Color> = Some(Color::TRANSPARENT);
        let zero = Some(Size::Length(Length::ZERO));
        Self {
            color: None,
            background_color: CLEAR,
            background_image: Some(Image::None),
            background_position: Some(Position::TOP_LEFT),
            background_size: Some(BackgroundSize::Explicit(None, None)),
            background_repeat: Some(Repeat { x: true, y: true }),
            border_width: [Some(MEDIUM); 4],
            border_style: [Some(LineStyle::None); 4],
            border_color: [None; 4],
            border_radius: [Some(Length::ZERO); 4],
            outline_width: Some(MEDIUM),
            outline_style: Some(LineStyle::None),
            outline_color: None,
            outline_offset: Some(0.0),
            margin: [zero; 4],
            padding: [zero; 4],
            inset: [Some(Size::Auto); 4],
            row_gap: Some(Length::ZERO),
            column_gap: Some(Length::ZERO),
            width: Some(Size::Auto),
            height: Some(Size::Auto),
            min_width: Some(Size::Auto),
            min_height: Some(Size::Auto),
            max_width: Some(Size::None),
            max_height: Some(Size::None),
            display: Some(Display::Other),
            flex_direction: Some(Direction::Row),
            justify_content: Some(Justify::Start),
            transform: Some(0.0),
            rotate: Some(0.0),
            opacity: Some(1.0),
            filter: Some(Filter::NONE),
            backdrop_filter: Some(Filter::NONE),
            blend: Some(Blend::Normal),
            shadow: Some(Vec::new()),
            content: Some(Content::None),
            font_family: None,
            font_size: None,
            font_weight: Some(400),
            letter_spacing: Some(0.0),
            transition: Some(Transition {
                duration_ms: 0.0,
                easing: Easing::Ease,
            }),
            transition_property: Some(Vec::new()),
            animation: Some(Animation::NONE),
            list_marker: Some(ListMarker::Disc),
            container_names: Some(Vec::new()),
        }
    }

    /// The style an element starts from: the inherited properties of the one around it.
    pub fn inherited(parent: &Self) -> Self {
        let mut style = Self::default();
        for name in INHERITED {
            style.copy(name, parent);
        }
        style
    }

    /// Applies `inherit`, `initial`, `unset` and `revert`, and what is invalid once its
    /// variables are filled in (as `unset`).
    pub fn reset(&mut self, name: &str, how: Reset, parent: &Self) {
        let inherits = match how {
            Reset::Inherit => true,
            Reset::Initial => false,
            Reset::Unset => INHERITED.contains(&name),
        };
        if inherits {
            self.copy(name, parent);
        } else {
            self.copy(name, &Self::initial());
        }
    }

    /// Takes the property `name`, with all it stands for, from another style.
    fn copy(&mut self, name: &str, from: &Self) {
        macro_rules! take {
            ($($field:ident),+) => {{ $(self.$field = from.$field.clone();)+ }};
        }
        if let Some(sides) = logical_margin_sides(name) {
            for &side in sides {
                self.margin[side] = from.margin[side];
            }
            return;
        }
        if let Some((group, side)) = sided(name) {
            match group {
                Group::Margin => self.margin[side] = from.margin[side],
                Group::Padding => self.padding[side] = from.padding[side],
                Group::Inset => self.inset[side] = from.inset[side],
                Group::Radius => self.border_radius[side] = from.border_radius[side],
                Group::BorderWidth => self.border_width[side] = from.border_width[side],
                Group::BorderStyle => self.border_style[side] = from.border_style[side],
                Group::BorderColor => self.border_color[side] = from.border_color[side],
                Group::Border => {
                    self.border_width[side] = from.border_width[side];
                    self.border_style[side] = from.border_style[side];
                    self.border_color[side] = from.border_color[side];
                }
            }
            return;
        }
        match name {
            "background" => take!(
                background_color,
                background_image,
                background_position,
                background_size,
                background_repeat
            ),
            "background-color" => take!(background_color),
            "background-image" => take!(background_image),
            "background-position" => take!(background_position),
            "background-size" => take!(background_size),
            "background-repeat" => take!(background_repeat),
            "color" => take!(color),
            "border" => take!(border_width, border_style, border_color),
            "border-width" => take!(border_width),
            "border-style" => take!(border_style),
            "border-color" => take!(border_color),
            "border-radius" => take!(border_radius),
            "outline" => take!(outline_width, outline_style, outline_color),
            "outline-width" => take!(outline_width),
            "outline-style" => take!(outline_style),
            "outline-color" => take!(outline_color),
            "outline-offset" => take!(outline_offset),
            "margin" => take!(margin),
            "padding" => take!(padding),
            "inset" => take!(inset),
            "gap" => take!(row_gap, column_gap),
            "row-gap" => take!(row_gap),
            "column-gap" => take!(column_gap),
            "width" => take!(width),
            "height" => take!(height),
            "min-width" => take!(min_width),
            "min-height" => take!(min_height),
            "max-width" => take!(max_width),
            "max-height" => take!(max_height),
            "display" => take!(display),
            "flex-direction" => take!(flex_direction),
            "justify-content" => take!(justify_content),
            "transform" => take!(transform),
            "rotate" => take!(rotate),
            "opacity" => take!(opacity),
            "filter" => take!(filter),
            "backdrop-filter" | "-webkit-backdrop-filter" => take!(backdrop_filter),
            "mix-blend-mode" => take!(blend),
            "box-shadow" => take!(shadow),
            "content" => take!(content),
            "font-family" => take!(font_family),
            "font-size" => take!(font_size),
            "font-weight" => take!(font_weight),
            "letter-spacing" => take!(letter_spacing),
            "transition" => take!(transition, transition_property),
            "transition-duration" | "transition-timing-function" => take!(transition),
            "transition-property" => take!(transition_property),
            "list-style" | "list-style-type" => take!(list_marker),
            "container-name" | "container" => take!(container_names),
            _ if name.starts_with("animation") => take!(animation),
            _ => {}
        }
    }

    /// Gives the longhand `name` what lies `at` of the way between two styles. What has
    /// nothing in between changes halfway, as in CSS; so does what one of them leaves to the
    /// client.
    pub fn mix(&mut self, name: &str, from: &Self, to: &Self, at: f32) {
        let number = |from: Option<f32>, to: Option<f32>| {
            from.zip(to).map(|(from, to)| from + (to - from) * at)
        };
        let tint = |from: Option<Color>, to: Option<Color>| {
            from.zip(to).map(|(from, to)| from.mixed(to, at))
        };
        let length = |from: Option<Length>, to: Option<Length>| {
            from.zip(to).map(|(from, to)| from.mixed(to, at))
        };
        macro_rules! blend {
            ($between:expr, $field:ident $([$side:ident])?) => {
                if let Some(value) = $between(from.$field$([$side])?, to.$field$([$side])?) {
                    self.$field$([$side])? = Some(value);
                }
            };
        }
        self.copy(name, if at < 0.5 { from } else { to });
        match sided(name) {
            Some((Group::BorderWidth, side)) => blend!(number, border_width[side]),
            Some((Group::BorderColor, side)) => blend!(tint, border_color[side]),
            Some((Group::Radius, side)) => blend!(length, border_radius[side]),
            Some(_) => {}
            None => match name {
                "color" => blend!(tint, color),
                "background-color" => blend!(tint, background_color),
                "outline-width" => blend!(number, outline_width),
                "outline-color" => blend!(tint, outline_color),
                "outline-offset" => blend!(number, outline_offset),
                "opacity" => blend!(number, opacity),
                "box-shadow" => {
                    if let (Some(from), Some(to)) = (&from.shadow, &to.shadow)
                        && let Some(shadows) = shadows_between(from, to, at)
                    {
                        self.shadow = Some(shadows);
                    }
                }
                _ => {}
            },
        }
    }

    /// Sets the property `name` from a value without variables. On an error nothing changes.
    pub fn set(
        &mut self,
        name: &str,
        value: &[Component],
        units: &Units,
        current: Color,
    ) -> Result<(), Reject> {
        let value = trim(value);
        if let Some(sides) = logical_margin_sides(name) {
            let (start, end) = match split_spaces(value)[..] {
                [both] => {
                    let length = size(both, units, true)?;
                    (length, length)
                }
                [start, end] if sides.len() == 2 => {
                    (size(start, units, true)?, size(end, units, true)?)
                }
                _ => return Err(Reject::Invalid),
            };
            self.margin[sides[0]] = Some(start);
            if let Some(&side) = sides.get(1) {
                self.margin[side] = Some(end);
            }
            return Ok(());
        }
        if let Some((group, side)) = sided(name) {
            return self.set_side(group, side, value, units, current);
        }
        if let Some(part) = name.strip_prefix("animation-") {
            let mut animation = self.animation.clone().unwrap_or(Animation::NONE);
            animation.set(part, value, units)?;
            self.animation = Some(animation);
            return Ok(());
        }
        match name {
            "background" => self.set_background(value, units, current)?,
            "background-color" => self.background_color = Some(color(value, units, current)?),
            "background-image" => self.background_image = Some(image(value, units, current)?),
            "background-position" => self.background_position = Some(position(value, units)?),
            "background-size" => self.background_size = Some(background_size(value, units)?),
            "background-repeat" => self.background_repeat = Some(repeat(value)?),
            "color" => self.color = Some(color(value, units, current)?),
            "border" => {
                let (width, style, color) = line(value, units, current)?;
                self.border_width = [Some(width); 4];
                self.border_style = [Some(style); 4];
                self.border_color = [Some(color); 4];
            }
            "border-width" => self.border_width = sides(value, |v| line_width(v, units))?,
            "border-style" => self.border_style = sides(value, line_style)?,
            "border-color" => self.border_color = sides(value, |v| color(v, units, current))?,
            "border-radius" => {
                if value.contains(&Component::Delim('/')) {
                    return Err(Reject::Unsupported("elliptical corners"));
                }
                self.border_radius = sides(value, |v| positive_length(v, units))?;
            }
            "outline" => {
                let (width, style, color) = line(value, units, current)?;
                self.outline_width = Some(width);
                self.outline_style = Some(style);
                self.outline_color = Some(color);
            }
            "outline-width" => self.outline_width = Some(line_width(value, units)?),
            "outline-style" => {
                self.outline_style = Some(match keyword(value).as_deref() {
                    Some("auto") => LineStyle::Solid,
                    _ => line_style(value)?,
                });
            }
            "outline-color" => self.outline_color = Some(color(value, units, current)?),
            "outline-offset" => self.outline_offset = Some(pixels(value, units)?),
            "margin" => self.margin = sides(value, |v| size(v, units, true))?,
            "padding" => self.padding = sides(value, |v| padding(v, units))?,
            "inset" => self.inset = sides(value, |v| size(v, units, true))?,
            "gap" => {
                let (row, column) = match split_spaces(value)[..] {
                    [both] => (gap(both, units)?, gap(both, units)?),
                    [row, column] => (gap(row, units)?, gap(column, units)?),
                    _ => return Err(Reject::Invalid),
                };
                (self.row_gap, self.column_gap) = (Some(row), Some(column));
            }
            "row-gap" => self.row_gap = Some(gap(value, units)?),
            "column-gap" => self.column_gap = Some(gap(value, units)?),
            "width" => self.width = Some(size(value, units, false)?),
            "height" => self.height = Some(size(value, units, false)?),
            "min-width" => self.min_width = Some(size(value, units, false)?),
            "min-height" => self.min_height = Some(size(value, units, false)?),
            "max-width" => self.max_width = Some(limit(value, units)?),
            "max-height" => self.max_height = Some(limit(value, units)?),
            "display" => self.display = Some(display(value)?),
            "flex-direction" => self.flex_direction = Some(direction(value)?),
            "justify-content" => self.justify_content = Some(justify(value)?),
            "transform" => self.transform = Some(transform(value, units)?),
            "rotate" => self.rotate = Some(rotate(value, units)?),
            "opacity" => self.opacity = Some(fraction(value, units)?.clamp(0.0, 1.0)),
            "filter" => self.filter = Some(filter(value, units)?),
            "backdrop-filter" | "-webkit-backdrop-filter" => {
                self.backdrop_filter = Some(filter(value, units)?);
            }
            "mix-blend-mode" => self.blend = Some(blend(value)?),
            "box-shadow" => self.shadow = Some(shadows(value, units, current)?),
            "content" => self.content = Some(content(value)?),
            "font-family" => {
                let names = families(value);
                if names.len() != split_commas(value).count() {
                    return Err(Reject::Invalid);
                }
                self.font_family = Some(names);
            }
            "font-size" => self.font_size = Some(font_size(value, units)?),
            "font-weight" => self.font_weight = Some(font_weight(value, units)?),
            "letter-spacing" => {
                self.letter_spacing = Some(match keyword(value).as_deref() {
                    Some("normal") => 0.0,
                    _ => pixels(value, units)?,
                });
            }
            "transition" => self.set_transition(value, units)?,
            "transition-duration" => {
                let duration_ms = first(value, |v| time(v, units))?.max(0.0);
                self.transition_mut().duration_ms = duration_ms;
            }
            "transition-timing-function" => {
                let easing = first(value, |v| easing(v).unwrap_or(Err(Reject::Invalid)))?;
                self.transition_mut().easing = easing;
            }
            "transition-property" => self.transition_property = Some(transition_names(value)?),
            "animation" => self.animation = Some(Animation::read(value, units)?),
            "list-style" | "list-style-type" => self.list_marker = Some(list_marker(value)?),
            "container-name" => self.container_names = Some(container_names(value)?),
            "container" => {
                let names = value.split(|item| *item == Component::Delim('/')).next();
                self.container_names = Some(container_names(names.unwrap_or_default())?);
            }
            _ => return Err(Reject::Unsupported("this property")),
        }
        Ok(())
    }

    fn set_side(
        &mut self,
        group: Group,
        side: usize,
        value: &[Component],
        units: &Units,
        current: Color,
    ) -> Result<(), Reject> {
        match group {
            Group::Margin => self.margin[side] = Some(size(value, units, true)?),
            Group::Padding => self.padding[side] = Some(padding(value, units)?),
            Group::Inset => self.inset[side] = Some(size(value, units, true)?),
            Group::Radius => self.border_radius[side] = Some(positive_length(value, units)?),
            Group::BorderWidth => self.border_width[side] = Some(line_width(value, units)?),
            Group::BorderStyle => self.border_style[side] = Some(line_style(value)?),
            Group::BorderColor => self.border_color[side] = Some(color(value, units, current)?),
            Group::Border => {
                let (width, style, color) = line(value, units, current)?;
                self.border_width[side] = Some(width);
                self.border_style[side] = Some(style);
                self.border_color[side] = Some(color);
            }
        }
        Ok(())
    }

    fn set_background(
        &mut self,
        value: &[Component],
        units: &Units,
        current: Color,
    ) -> Result<(), Reject> {
        if value.contains(&Component::Comma) {
            return Err(Reject::Unsupported("several background layers"));
        }
        let mut style = Self::initial();
        let (before, after) = match value.iter().position(|item| *item == Component::Delim('/')) {
            Some(at) => (&value[..at], Some(&value[at + 1..])),
            None => (value, None),
        };
        let mut words = split_spaces(before);
        let mut trailing = after.map(split_spaces).unwrap_or_default();
        if after.is_some() {
            let is_size = |word: &&[Component]| background_size(word, units).is_ok();
            let count = trailing.iter().take(2).take_while(|w| is_size(w)).count();
            let sizes: Vec<_> = trailing.drain(..count).collect();
            style.background_size = Some(background_size(&sizes.join(&Component::Space), units)?);
        }
        words.append(&mut trailing);
        let mut places: Vec<&[Component]> = Vec::new();
        let mut repeats: Vec<&[Component]> = Vec::new();
        let (mut has_color, mut has_image) = (false, false);
        for word in words {
            if position(word, units).is_ok() {
                places.push(word);
            } else if matches!(repeat(word), Ok(_) | Err(Reject::Unsupported(_))) {
                repeats.push(word);
            } else if matches!(
                keyword(word).as_deref(),
                Some("scroll" | "fixed" | "local" | "border-box" | "padding-box" | "content-box")
            ) {
                // The box and the attachment make no difference to a part's fill.
            } else {
                match image(word, units, current) {
                    Ok(image) if !has_image => {
                        (style.background_image, has_image) = (Some(image), true);
                    }
                    Err(reason @ Reject::Unsupported(_)) => return Err(reason),
                    _ if !has_color => {
                        style.background_color = Some(color(word, units, current)?);
                        has_color = true;
                    }
                    _ => return Err(Reject::Invalid),
                }
            }
        }
        if !places.is_empty() {
            let places = places.join(&Component::Space);
            style.background_position = Some(position(&places, units)?);
        } else if after.is_some() {
            return Err(Reject::Invalid);
        }
        if !repeats.is_empty() {
            style.background_repeat = Some(repeat(&repeats.join(&Component::Space))?);
        }
        if value.is_empty() {
            return Err(Reject::Invalid);
        }
        self.copy("background", &style);
        Ok(())
    }

    fn transition_mut(&mut self) -> &mut Transition {
        self.transition.get_or_insert(Transition {
            duration_ms: 0.0,
            easing: Easing::Ease,
        })
    }

    /// Reads the shorthand. Themes give every listed property the same timing, so the
    /// longest duration stands for all of them.
    fn set_transition(&mut self, value: &[Component], units: &Units) -> Result<(), Reject> {
        let mut transition = Transition {
            duration_ms: 0.0,
            easing: Easing::Ease,
        };
        let mut names = Vec::new();
        for part in split_commas(value) {
            let mut times = Vec::new();
            for word in split_spaces(part) {
                if let Ok(value) = time(word, units) {
                    times.push(value);
                } else if let Some(easing) = easing(word) {
                    transition.easing = easing?;
                } else {
                    names.extend(transition_names(word)?);
                }
            }
            if times.len() > 2 || part.is_empty() {
                return Err(Reject::Invalid);
            }
            let duration = times.first().copied().unwrap_or(0.0);
            transition.duration_ms = transition.duration_ms.max(duration);
        }
        self.transition = Some(transition);
        self.transition_property = Some(names);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reset {
    Inherit,
    Initial,
    Unset,
}

impl Reset {
    pub fn read(value: &[Component]) -> Option<Self> {
        match keyword(value).as_deref() {
            Some("inherit") => Some(Self::Inherit),
            Some("initial") => Some(Self::Initial),
            Some("unset" | "revert" | "revert-layer") => Some(Self::Unset),
            _ => None,
        }
    }
}

const INHERITED: [&str; 7] = [
    "color",
    "font-family",
    "font-size",
    "font-weight",
    "letter-spacing",
    "list-style",
    "list-style-type",
];

/// The properties the shorthand `name` stands for, or `name` alone.
pub fn longhands(name: &str) -> Vec<String> {
    let each = |parts: &[&str]| -> Vec<String> {
        parts.iter().map(|part| format!("{name}-{part}")).collect()
    };
    let sides = ["top", "right", "bottom", "left"];
    if let Some(logical) = logical_margin_sides(name) {
        return logical.iter().map(|&side| format!("margin-{}", sides[side])).collect();
    }
    match name {
        "background" => each(&["color", "image", "position", "size", "repeat"]),
        "outline" => each(&["width", "style", "color"]),
        "margin" | "padding" => each(&sides),
        "inset" => sides.map(str::to_owned).to_vec(),
        "gap" => vec!["row-gap".to_owned(), "column-gap".to_owned()],
        "border-radius" => ["top-left", "top-right", "bottom-right", "bottom-left"]
            .map(|corner| format!("border-{corner}-radius"))
            .to_vec(),
        "border" => ["width", "style", "color"]
            .iter()
            .flat_map(|kind| sides.map(|side| format!("border-{side}-{kind}")))
            .collect(),
        "border-width" | "border-style" | "border-color" => {
            let kind = name.trim_start_matches("border-");
            sides.map(|side| format!("border-{side}-{kind}")).to_vec()
        }
        "border-top" | "border-right" | "border-bottom" | "border-left" => {
            each(&["width", "style", "color"])
        }
        "-webkit-backdrop-filter" => vec!["backdrop-filter".to_owned()],
        _ => vec![name.to_owned()],
    }
}

/// The `border-width` a line gets when it names none.
const MEDIUM: f32 = 3.0;

#[derive(Debug, Clone, Copy)]
enum Group {
    Margin,
    Padding,
    Inset,
    Radius,
    Border,
    BorderWidth,
    BorderStyle,
    BorderColor,
}

/// The native layout is horizontal and left-to-right. Resolve logical CSS margins to
/// its physical box sides once, for declarations, resets and animation longhands.
pub(super) fn logical_margin_sides(name: &str) -> Option<&'static [usize]> {
    Some(match name {
        "margin-inline" => &[3, 1],
        "margin-block" => &[0, 2],
        "margin-inline-start" => &[3],
        "margin-inline-end" => &[1],
        "margin-block-start" | "-webkit-margin-before" => &[0],
        "margin-block-end" | "-webkit-margin-after" => &[2],
        _ => return None,
    })
}

/// Splits a property for one side or corner, such as `border-left-color`.
fn sided(name: &str) -> Option<(Group, usize)> {
    let side = |name: &str| {
        ["top", "right", "bottom", "left"]
            .iter()
            .position(|side| *side == name)
    };
    if let Some(at) = side(name) {
        return Some((Group::Inset, at));
    }
    let (head, rest) = name.split_once('-')?;
    match head {
        "margin" => Some((Group::Margin, side(rest)?)),
        "padding" => Some((Group::Padding, side(rest)?)),
        "border" => {
            if let Some(corner) = rest.strip_suffix("-radius") {
                let corners = ["top-left", "top-right", "bottom-right", "bottom-left"];
                let at = corners.iter().position(|known| *known == corner)?;
                return Some((Group::Radius, at));
            }
            match rest.split_once('-') {
                None => Some((Group::Border, side(rest)?)),
                Some((at, "width")) => Some((Group::BorderWidth, side(at)?)),
                Some((at, "style")) => Some((Group::BorderStyle, side(at)?)),
                Some((at, "color")) => Some((Group::BorderColor, side(at)?)),
                Some(_) => None,
            }
        }
        _ => None,
    }
}

/// One to four values, in the order of the CSS box shorthands.
fn sides<T: Copy>(
    value: &[Component],
    read: impl Fn(&[Component]) -> Result<T, Reject>,
) -> Result<Sides<Option<T>>, Reject> {
    let words = split_spaces(value)
        .into_iter()
        .map(read)
        .collect::<Result<Vec<_>, _>>()?;
    let [a, b, c, d] = match words[..] {
        [a] => [a, a, a, a],
        [a, b] => [a, b, a, b],
        [a, b, c] => [a, b, c, b],
        [a, b, c, d] => [a, b, c, d],
        _ => return Err(Reject::Invalid),
    };
    Ok([Some(a), Some(b), Some(c), Some(d)])
}

/// The first of a list whose entries all have to be valid.
fn first<T>(
    value: &[Component],
    read: impl Fn(&[Component]) -> Result<T, Reject>,
) -> Result<T, Reject> {
    let mut values = split_commas(value)
        .map(read)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(values.swap_remove(0))
}

fn padding(value: &[Component], units: &Units) -> Result<Size, Reject> {
    positive_length(value, units).map(Size::Length)
}

fn gap(value: &[Component], units: &Units) -> Result<Length, Reject> {
    match keyword(value).as_deref() {
        Some("normal") => Ok(Length::ZERO),
        _ => positive_length(value, units),
    }
}

fn limit(value: &[Component], units: &Units) -> Result<Size, Reject> {
    match keyword(value).as_deref() {
        Some("none") => Ok(Size::None),
        Some("auto") => Err(Reject::Invalid),
        _ => size(value, units, false),
    }
}

fn line_width(value: &[Component], units: &Units) -> Result<f32, Reject> {
    match keyword(value).as_deref() {
        Some("thin") => Ok(1.0),
        Some("medium") => Ok(MEDIUM),
        Some("thick") => Ok(5.0),
        _ => match positive_length(value, units)? {
            Length { px, percent: 0.0 } => Ok(px),
            _ => Err(Reject::Invalid),
        },
    }
}

fn line_style(value: &[Component]) -> Result<LineStyle, Reject> {
    match keyword(value).as_deref() {
        Some("none" | "hidden") => Ok(LineStyle::None),
        Some("solid") => Ok(LineStyle::Solid),
        Some("dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset") => {
            Ok(LineStyle::Other)
        }
        _ => Err(Reject::Invalid),
    }
}

/// `border`: a width, a style and a colour in any order, each optional.
fn line(
    value: &[Component],
    units: &Units,
    current: Color,
) -> Result<(f32, LineStyle, Color), Reject> {
    let (mut width, mut style, mut tint) = (None, None, None);
    let words = split_spaces(value);
    if words.is_empty() {
        return Err(Reject::Invalid);
    }
    for word in words {
        if style.is_none()
            && let Ok(read) = line_style(word)
        {
            style = Some(read);
        } else if width.is_none()
            && let Ok(read) = line_width(word, units)
        {
            width = Some(read);
        } else if tint.is_none() {
            tint = Some(color(word, units, current)?);
        } else {
            return Err(Reject::Invalid);
        }
    }
    Ok((
        width.unwrap_or(MEDIUM),
        style.unwrap_or(LineStyle::None),
        tint.unwrap_or(current),
    ))
}

fn display(value: &[Component]) -> Result<Display, Reject> {
    match keyword(value).as_deref() {
        Some("none") => Ok(Display::None),
        Some("flex" | "inline-flex") => Ok(Display::Flex),
        Some(
            "block" | "inline" | "inline-block" | "grid" | "inline-grid" | "contents" | "flow-root"
            | "table" | "table-row" | "table-cell" | "list-item",
        ) => Ok(Display::Other),
        _ => Err(Reject::Invalid),
    }
}

fn direction(value: &[Component]) -> Result<Direction, Reject> {
    match keyword(value).as_deref() {
        Some("row") => Ok(Direction::Row),
        Some("row-reverse") => Ok(Direction::RowReverse),
        Some("column") => Ok(Direction::Column),
        Some("column-reverse") => Ok(Direction::ColumnReverse),
        _ => Err(Reject::Invalid),
    }
}

fn justify(value: &[Component]) -> Result<Justify, Reject> {
    let words = split_spaces(value);
    let place = match words[..] {
        [place] => place,
        [safety, place] if matches!(keyword(safety).as_deref(), Some("safe" | "unsafe")) => place,
        _ => return Err(Reject::Invalid),
    };
    match keyword(place).as_deref() {
        Some("start" | "flex-start" | "left" | "normal" | "stretch") => Ok(Justify::Start),
        Some("center") => Ok(Justify::Center),
        Some("end" | "flex-end" | "right") => Ok(Justify::End),
        Some("space-between" | "space-around" | "space-evenly") => Ok(Justify::Other),
        _ => Err(Reject::Invalid),
    }
}

/// An angle in degrees; only zero may go without its unit.
fn angle(value: &[Component], units: &Units) -> Result<f32, Reject> {
    match calc(value, units)? {
        Quantity::Angle(degrees) => Ok(degrees),
        Quantity::Number(0.0) => Ok(0.0),
        _ => Err(Reject::Invalid),
    }
}

/// The turns in the plane of a `transform`, in degrees; its other functions count as none.
fn transform(value: &[Component], units: &Units) -> Result<f32, Reject> {
    if keyword(value).as_deref() == Some("none") {
        return Ok(0.0);
    }
    if value.is_empty() {
        return Err(Reject::Invalid);
    }
    let mut turn = 0.0;
    for function in value.iter().filter(|item| **item != Component::Space) {
        let Component::Function(name, args) = function else {
            return Err(Reject::Invalid);
        };
        match name.to_ascii_lowercase().as_str() {
            "rotate" | "rotatez" => turn += angle(args, units)?,
            "translate" | "translatex" | "translatey" | "translatez" | "translate3d" | "scale"
            | "scalex" | "scaley" | "scalez" | "scale3d" | "skew" | "skewx" | "skewy"
            | "rotatex" | "rotatey" | "rotate3d" | "matrix" | "matrix3d" | "perspective" => {}
            _ => return Err(Reject::Invalid),
        }
    }
    Ok(turn)
}

fn rotate(value: &[Component], units: &Units) -> Result<f32, Reject> {
    match split_spaces(value)[..] {
        [word] if keyword(word).as_deref() == Some("none") => Ok(0.0),
        [turn] => angle(turn, units),
        [axis, turn] => match keyword(axis).as_deref() {
            Some("z") => angle(turn, units),
            Some("x" | "y") => Err(Reject::Unsupported("turns out of the plane")),
            _ => Err(Reject::Invalid),
        },
        _ => Err(Reject::Invalid),
    }
}

fn blend(value: &[Component]) -> Result<Blend, Reject> {
    match keyword(value).as_deref() {
        Some("normal") => Ok(Blend::Normal),
        Some("overlay") => Ok(Blend::Overlay),
        Some(
            "multiply" | "screen" | "darken" | "lighten" | "color-dodge" | "color-burn"
            | "hard-light" | "soft-light" | "difference" | "exclusion" | "hue" | "saturation"
            | "color" | "luminosity" | "plus-lighter",
        ) => Err(Reject::Unsupported("this blend mode")),
        _ => Err(Reject::Invalid),
    }
}

/// The type in `list-style` or alone; where the mark stands makes no difference here.
fn list_marker(value: &[Component]) -> Result<ListMarker, Reject> {
    let mut marker = None;
    for word in split_spaces(value) {
        let read = match (word, keyword(word).as_deref()) {
            (_, Some("inside" | "outside")) => continue,
            (_, Some("none")) => ListMarker::None,
            (_, Some("disc")) => ListMarker::Disc,
            (_, Some("circle")) => ListMarker::Circle,
            (_, Some("square")) => ListMarker::Square,
            ([Component::Ident(_) | Component::Str(_)], _) => ListMarker::Other,
            ([Component::Function(..) | Component::Url(_)], _) => {
                return Err(Reject::Unsupported("pictures before the entries of a list"));
            }
            _ => return Err(Reject::Invalid),
        };
        if marker.replace(read).is_some() {
            return Err(Reject::Invalid);
        }
    }
    if value.is_empty() {
        return Err(Reject::Invalid);
    }
    Ok(marker.unwrap_or(ListMarker::Disc))
}

fn content(value: &[Component]) -> Result<Content, Reject> {
    if let Some("none" | "normal") = keyword(value).as_deref() {
        return Ok(Content::None);
    }
    let mut written = String::new();
    for word in split_spaces(value) {
        match word {
            [Component::Str(part)] => written.push_str(part),
            [Component::Function(..) | Component::Url(_)] => {
                return Err(Reject::Unsupported("generated content other than text"));
            }
            _ => return Err(Reject::Invalid),
        }
    }
    Ok(Content::Text(written))
}

fn font_size(value: &[Component], units: &Units) -> Result<f32, Reject> {
    match keyword(value).as_deref() {
        Some("medium") => Ok(units.root_font_size),
        Some("small") => Ok(units.root_font_size * 13.0 / 16.0),
        Some("large") => Ok(units.root_font_size * 18.0 / 16.0),
        Some("smaller") => Ok(units.font_size / 1.2),
        Some("larger") => Ok(units.font_size * 1.2),
        _ => Ok(positive_length(value, units)?.resolve(units.font_size)),
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the weight is checked to lie between 1 and 1000"
)]
fn font_weight(value: &[Component], units: &Units) -> Result<u16, Reject> {
    match keyword(value).as_deref() {
        Some("normal") => Ok(400),
        Some("bold") => Ok(700),
        Some("bolder" | "lighter") => Err(Reject::Unsupported("relative weights")),
        _ => match number(value, units)? {
            weight if (1.0..=1000.0).contains(&weight) => Ok(weight as u16),
            _ => Err(Reject::Invalid),
        },
    }
}

/// `None` when the words are not a timing function at all.
pub fn easing(value: &[Component]) -> Option<Result<Easing, Reject>> {
    if let [Component::Function(name, _)] = value {
        return matches!(name.as_str(), "cubic-bezier" | "steps" | "linear").then(|| {
            // The curves themes pick are all close to this one.
            Ok(if name == "linear" {
                Easing::Linear
            } else {
                Easing::EaseOut
            })
        });
    }
    let easing = match keyword(value)?.as_str() {
        "linear" => Easing::Linear,
        "ease" => Easing::Ease,
        "ease-in" => Easing::EaseIn,
        "ease-out" => Easing::EaseOut,
        "ease-in-out" => Easing::EaseInOut,
        _ => return None,
    };
    Some(Ok(easing))
}

fn transition_names(value: &[Component]) -> Result<Vec<String>, Reject> {
    let names = split_commas(value)
        .map(|name| keyword(name).ok_or(Reject::Invalid))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(if names.iter().any(|name| name == "all") {
        Vec::new()
    } else {
        names
    })
}

fn container_names(value: &[Component]) -> Result<Vec<String>, Reject> {
    let names = split_spaces(value)
        .into_iter()
        .map(|word| match word {
            [Component::Ident(name)] => Ok(name.clone()),
            _ => Err(Reject::Invalid),
        })
        .collect::<Result<Vec<_>, _>>()?;
    match &names[..] {
        [] => Err(Reject::Invalid),
        [name] if name.eq_ignore_ascii_case("none") => Ok(Vec::new()),
        _ => Ok(names),
    }
}

#[cfg(test)]
mod tests {
    use super::super::syntax::components;
    use super::*;

    const BLACK: Color = Color {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    };

    #[test]
    fn an_easing_is_the_curve_of_css() {
        for (easing, half) in [
            (Easing::Linear, 0.5),
            (Easing::Ease, 0.8024),
            (Easing::EaseIn, 0.3154),
            (Easing::EaseOut, 0.6846),
            (Easing::EaseInOut, 0.5),
        ] {
            assert!((easing.at(0.5) - half).abs() < 1e-3, "{easing:?}");
            assert!(easing.at(0.0) < 1e-3 && easing.at(1.0) > 0.999);
        }
    }

    fn set(style: &mut Style, name: &str, css: &str) -> Result<(), Reject> {
        style.set(name, &components(css).unwrap(), &Units::default(), BLACK)
    }

    #[test]
    fn the_background_shorthand_resets_what_it_leaves_out() {
        let mut style = Style::default();
        set(&mut style, "background-size", "cover").unwrap();
        set(
            &mut style,
            "background",
            "url(a.png) top / contain no-repeat #222",
        )
        .unwrap();
        assert_eq!(style.background_size, Some(BackgroundSize::Contain));
        assert_eq!(style.background_repeat, Some(Repeat { x: false, y: false }));
        assert_eq!(
            style.background_color.unwrap().to_rgba8(),
            [34, 34, 34, 255]
        );
        set(&mut style, "background", "transparent").unwrap();
        assert_eq!(style.background_image, Some(Image::None));
        assert_eq!(style.background_color, Some(Color::TRANSPARENT));
    }

    #[test]
    fn an_invalid_value_changes_nothing() {
        let mut style = Style::default();
        set(&mut style, "background", "red").unwrap();
        let before = style.clone();
        for (name, css) in [
            ("background", "rgba(rgb(1, 2, 3), .5)"),
            ("background", "red blue"),
            ("padding", "none"),
            ("padding", "-1px"),
            ("border-width", "10%"),
            ("opacity", "2px"),
            ("content", "nav"),
        ] {
            assert_eq!(set(&mut style, name, css), Err(Reject::Invalid), "{css}");
        }
        assert_eq!(style, before);
    }

    #[test]
    fn a_border_without_a_line_style_has_no_width() {
        let mut style = Style::default();
        assert_eq!(style.border(0), None);
        set(&mut style, "border", "1px solid red").unwrap();
        assert_eq!(style.border(0).unwrap().0, 1.0);
        style.reset("border-left", Reset::Unset, &Style::default());
        assert_eq!(style.border(3), Some((0.0, None)));
        set(&mut style, "border", "none").unwrap();
        assert_eq!(style.border(0), Some((0.0, None)));
    }

    #[test]
    fn an_outline_needs_a_line_style() {
        let mut style = Style::default();
        set(&mut style, "outline-color", "red").unwrap();
        set(&mut style, "outline-offset", "-2px").unwrap();
        assert_eq!(style.outline(), None);
        set(&mut style, "outline", "2px solid #000").unwrap();
        assert_eq!(style.outline(), Some((2.0, Some(BLACK))));
        assert_eq!(style.outline_offset, Some(-2.0));
        set(&mut style, "outline", "none").unwrap();
        assert_eq!(style.outline(), None);
    }

    #[test]
    fn box_shorthands_and_single_sides() {
        let mut style = Style::default();
        set(&mut style, "margin", "1px 2px 3px").unwrap();
        set(&mut style, "margin-left", "auto").unwrap();
        let px = |px| Some(Size::Length(Length::px(px)));
        assert_eq!(style.margin, [px(1.0), px(2.0), px(3.0), Some(Size::Auto)]);
        set(&mut style, "border-radius", "4px").unwrap();
        set(&mut style, "border-top-left-radius", "50%").unwrap();
        assert_eq!(style.border_radius[0].unwrap().percent, 0.5);
        assert_eq!(style.border_radius[2], Some(Length::px(4.0)));
    }

    #[test]
    fn logical_margins_share_the_physical_box_and_reset_only_their_sides() {
        let mut style = Style::default();
        let px = |px| Some(Size::Length(Length::px(px)));
        set(&mut style, "margin", "6px 16px").unwrap();
        set(&mut style, "margin-inline", "4px 8px").unwrap();
        assert_eq!(style.margin, [px(6.0), px(8.0), px(6.0), px(4.0)]);
        let previous = style.margin;
        assert!(set(&mut style, "margin-inline", "1px 2px 3px").is_err());
        assert_eq!(style.margin, previous);
        set(&mut style, "margin-inline-end", "12px").unwrap();
        assert_eq!(style.margin[1], px(12.0));
        style.reset("margin-inline", Reset::Unset, &Style::initial());
        style.reset("-webkit-margin-after", Reset::Unset, &Style::initial());
        assert_eq!(style.margin, [px(6.0), px(0.0), px(0.0), px(0.0)]);
        assert_eq!(longhands("margin-inline"), vec!["margin-left", "margin-right"]);
        assert_eq!(longhands("-webkit-margin-after"), vec!["margin-bottom"]);
    }

    #[test]
    fn a_property_moves_from_one_style_to_another() {
        let of = |css: &[(&str, &str)]| {
            let mut style = Style::default();
            for (name, value) in css {
                set(&mut style, name, value).unwrap();
            }
            style
        };
        let from = of(&[
            ("background", "transparent"),
            ("border-radius", "10px"),
            ("box-shadow", "none"),
            ("border", "0 solid #000"),
        ]);
        let to = of(&[
            ("background", "#f00"),
            ("border-radius", "20px"),
            ("box-shadow", "0 4px 8px #000"),
            ("border", "4px solid #000"),
            ("opacity", "0"),
        ]);
        let mut style = Style::default();
        for name in [
            "background",
            "border-radius",
            "box-shadow",
            "border",
            "opacity",
        ] {
            for name in longhands(name) {
                style.mix(&name, &from, &to, 0.25);
            }
        }
        // Halfway to a colour from none is that colour, half as strong.
        assert_eq!(style.background_color.unwrap().to_rgba8(), [255, 0, 0, 64]);
        assert_eq!(style.border_radius, [Some(Length::px(12.5)); 4]);
        let shadow = style.shadow.as_ref().unwrap()[0];
        assert_eq!([shadow.y, shadow.blur, shadow.color.a], [1.0, 2.0, 0.25]);
        assert_eq!(style.border(2), Some((1.0, Some(BLACK))));
        assert_eq!(style.opacity, None, "nothing lies between it and silence");
        style.mix("opacity", &from, &to, 0.5);
        assert_eq!(style.opacity, Some(0.0));
    }

    #[test]
    fn a_shorthand_is_split_into_properties_that_can_be_set() {
        for name in [
            "background",
            "border",
            "border-color",
            "border-left",
            "border-radius",
            "outline",
            "margin",
            "inset",
            "gap",
        ] {
            let parts = longhands(name);
            assert!(parts.len() > 1, "{name}");
            for part in parts {
                let known = set(&mut Style::default(), &part, "oops oops oops");
                let unknown = Err(Reject::Unsupported("this property"));
                assert!(known.is_err() && known != unknown, "{part}");
            }
        }
        assert_eq!(longhands("opacity"), ["opacity"]);
    }

    #[test]
    fn list_markers() {
        let marker = |css: &str| {
            let mut style = Style::default();
            set(&mut style, "list-style", css).map(|()| style.list_marker.unwrap())
        };
        assert_eq!(marker("square inside"), Ok(ListMarker::Square));
        assert_eq!(marker("outside"), Ok(ListMarker::Disc));
        assert_eq!(marker("'- '"), Ok(ListMarker::Other));
        assert_eq!(marker("disc square"), Err(Reject::Invalid));
        assert!(matches!(marker("url(a.png)"), Err(Reject::Unsupported(_))));
    }

    #[test]
    fn turns_add_up() {
        let mut style = Style::default();
        set(
            &mut style,
            "transform",
            "translateX(-50%) rotate(100deg)rotateZ(-10deg)",
        )
        .unwrap();
        set(&mut style, "rotate", "z .5turn").unwrap();
        assert_eq!(style.turn(), 270.0);
        // A later transform without a turn takes the earlier one away.
        set(&mut style, "transform", "scale(1.1)").unwrap();
        assert_eq!(style.turn(), 180.0);
        for (name, css) in [
            ("transform", "rotate(90)"),
            ("transform", "rotate(90deg) none"),
            ("transform", "spin(90deg)"),
            ("rotate", "90"),
            ("rotate", "90deg 90deg"),
        ] {
            assert_eq!(set(&mut style, name, css), Err(Reject::Invalid), "{css}");
        }
        assert!(set(&mut style, "rotate", "x 90deg").is_err());
        assert_eq!(style.turn(), 180.0);
    }

    #[test]
    fn parts_stand_at_a_place_in_their_row() {
        let place = |css: &str| {
            let mut style = Style::default();
            set(&mut style, "justify-content", css).map(|()| style.justify_content.unwrap())
        };
        assert_eq!(place("safe center"), Ok(Justify::Center));
        assert_eq!(place("flex-end"), Ok(Justify::End));
        assert_eq!(place("normal"), Ok(Justify::Start));
        assert_eq!(place("space-between"), Ok(Justify::Other));
        assert_eq!(place("center center"), Err(Reject::Invalid));
    }

    #[test]
    fn transitions() {
        let mut style = Style::default();
        set(
            &mut style,
            "transition",
            "background .2s ease-out, color 100ms",
        )
        .unwrap();
        let transition = style.transition.clone().unwrap();
        assert_eq!(transition.duration_ms, 200.0);
        assert_eq!(transition.easing, Easing::EaseOut);
        assert_eq!(style.transition_property.unwrap(), ["background", "color"]);
    }
}

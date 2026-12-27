//! `@property`: custom properties with a syntax and an initial value.

use super::color::{Color, color};
use super::syntax::{Component, split_commas, split_spaces, trim};
use super::value::{Length, Quantity, Units, calc, image, length};

#[derive(Debug, Clone, PartialEq)]
pub struct Registration {
    pub inherits: bool,
    pub initial: Option<Vec<Component>>,
    syntax: Syntax,
}

#[derive(Debug, Clone, PartialEq)]
enum Syntax {
    Universal,
    OneOf(Vec<(Kind, Multiplier)>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Multiplier {
    One,
    Spaces,
    Commas,
}

#[derive(Debug, Clone, PartialEq)]
enum Kind {
    Keyword(String),
    AnyKeyword,
    Color,
    Length,
    Percentage,
    LengthPercentage,
    Number,
    Integer,
    Angle,
    Time,
    Image,
    Url,
    Str,
}

impl Registration {
    /// Checks the three descriptors as a browser does; `None` ignores the whole rule.
    pub fn new(
        syntax: Option<&[Component]>,
        inherits: Option<&[Component]>,
        initial: Option<&[Component]>,
    ) -> Option<Self> {
        let [Component::Str(syntax)] = syntax? else {
            return None;
        };
        let mut registration = Self {
            inherits: match inherits? {
                [item] if item.is_ident("true") => true,
                [item] if item.is_ident("false") => false,
                _ => return None,
            },
            initial: None,
            syntax: Syntax::read(syntax)?,
        };
        registration.initial = match initial {
            Some(value) if value.iter().all(is_independent) => {
                Some(registration.compute(value, &Units::default())?)
            }
            None if registration.syntax == Syntax::Universal => None,
            _ => return None,
        };
        Some(registration)
    }

    /// The words the syntax names.
    pub fn keywords(&self) -> impl Iterator<Item = &str> {
        let choices = match &self.syntax {
            Syntax::Universal => &[],
            Syntax::OneOf(choices) => choices.as_slice(),
        };
        choices.iter().filter_map(|(kind, _)| match kind {
            Kind::Keyword(word) => Some(word.as_str()),
            _ => None,
        })
    }

    /// `value` as this property computes it, or `None` when it does not fit the syntax.
    pub fn compute(&self, value: &[Component], units: &Units) -> Option<Vec<Component>> {
        let value = trim(value);
        let Syntax::OneOf(choices) = &self.syntax else {
            return Some(value.to_vec());
        };
        choices.iter().find_map(|(kind, multiplier)| {
            let list = |parts: Vec<&[Component]>, separator: Component| {
                let parts = parts
                    .into_iter()
                    .map(|part| kind.compute(part, units))
                    .collect::<Option<Vec<_>>>()?;
                (!parts.is_empty()).then(|| parts.join(&separator))
            };
            match multiplier {
                Multiplier::One => kind.compute(value, units),
                Multiplier::Spaces => list(split_spaces(value), Component::Space),
                Multiplier::Commas => list(split_commas(value).collect(), Component::Comma),
            }
        })
    }
}

/// Whether a value means the same on every element, as an initial value has to.
fn is_independent(item: &Component) -> bool {
    match item {
        Component::Dimension(_, unit) => !matches!(unit.as_str(), "em" | "rem" | "ch" | "ex"),
        Component::Function(name, args) => {
            !name.eq_ignore_ascii_case("var") && args.iter().all(is_independent)
        }
        Component::Block(_, items) => items.iter().all(is_independent),
        _ => true,
    }
}

impl Syntax {
    fn read(text: &str) -> Option<Self> {
        if text.trim() == "*" {
            return Some(Self::Universal);
        }
        text.split('|')
            .map(|choice| {
                let choice = choice.trim();
                let (name, multiplier) = match choice.strip_suffix('+') {
                    Some(name) => (name, Multiplier::Spaces),
                    None => choice
                        .strip_suffix('#')
                        .map_or((choice, Multiplier::One), |name| (name, Multiplier::Commas)),
                };
                Kind::read(name).map(|kind| (kind, multiplier))
            })
            .collect::<Option<_>>()
            .map(Self::OneOf)
    }
}

impl Kind {
    fn read(name: &str) -> Option<Self> {
        Some(match name {
            "<color>" => Self::Color,
            "<length>" => Self::Length,
            "<percentage>" => Self::Percentage,
            "<length-percentage>" => Self::LengthPercentage,
            "<number>" => Self::Number,
            "<integer>" => Self::Integer,
            "<angle>" => Self::Angle,
            "<time>" => Self::Time,
            "<image>" => Self::Image,
            "<url>" => Self::Url,
            "<string>" => Self::Str,
            "<custom-ident>" => Self::AnyKeyword,
            _ => {
                let word = !name.is_empty()
                    && name
                        .chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'));
                return word.then(|| Self::Keyword(name.to_owned()));
            }
        })
    }

    fn compute(&self, value: &[Component], units: &Units) -> Option<Vec<Component>> {
        let quantity = || calc(value, units).ok();
        let fits = match self {
            // Unlike the keywords of ordinary properties, these are case-sensitive.
            Self::Keyword(word) => matches!(value, [Component::Ident(name)] if name == word),
            Self::AnyKeyword => matches!(value, [Component::Ident(_)]),
            Self::Color => color(value, units, Color::TRANSPARENT).is_ok(),
            Self::Image => image(value, units, Color::TRANSPARENT).is_ok(),
            Self::Url => matches!(value, [Component::Url(_)]),
            Self::Str => matches!(value, [Component::Str(_)]),
            Self::Number => {
                return match quantity()? {
                    Quantity::Number(number) => Some(vec![Component::Number(number)]),
                    _ => None,
                };
            }
            Self::Integer => matches!(quantity()?, Quantity::Number(n) if n.fract() == 0.0),
            Self::Angle => matches!(quantity()?, Quantity::Angle(_)),
            Self::Time => matches!(quantity()?, Quantity::Time(_)),
            Self::Length | Self::Percentage | Self::LengthPercentage => {
                let length = length(value, units).ok()?;
                let is_percentage = matches!(value, [Component::Percentage(_)]);
                match length {
                    Length { px, percent: 0.0 } if !is_percentage && *self != Self::Percentage => {
                        return Some(vec![Component::Dimension(px, "px".to_owned())]);
                    }
                    _ => {
                        *self == Self::LengthPercentage || (is_percentage && *self != Self::Length)
                    }
                }
            }
        };
        fits.then(|| value.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::super::syntax::components;
    use super::*;

    fn register(syntax: &str, initial: Option<&str>) -> Option<Registration> {
        let initial = initial.map(|css| components(css).unwrap());
        Registration::new(
            Some(&[Component::Str(syntax.to_owned())]),
            Some(&[Component::Ident("true".to_owned())]),
            initial.as_deref(),
        )
    }

    fn accepts(syntax: &str, initial: &str, value: &str) -> bool {
        register(syntax, Some(initial))
            .unwrap()
            .compute(&components(value).unwrap(), &Units::default())
            .is_some()
    }

    #[test]
    fn keyword_choices() {
        assert!(accepts("on | off", "off", " on "));
        assert!(!accepts("on | off", "off", "maybe"));
        assert!(!accepts("on | off", "off", "On"));
    }

    #[test]
    fn an_initial_value_has_to_fit_and_to_stand_alone() {
        assert!(register("on | off", Some("left")).is_none());
        assert!(register("<length>", Some("1rem")).is_none());
        assert!(register("<length>", Some("var(--x)")).is_none());
        assert!(register("<length>", None).is_none());
        assert!(register("*", None).is_some());
    }

    #[test]
    fn typed_values_are_computed() {
        let length = register("<length>", Some("0px")).unwrap();
        let value = components("calc(1rem + 1px)").unwrap();
        assert_eq!(
            length.compute(&value, &Units::default()),
            Some(vec![Component::Dimension(17.0, "px".to_owned())])
        );
        assert!(!accepts("<length>", "0px", "5%"));
        assert!(accepts("<percentage>", "0%", "5%"));
        assert!(accepts("<color>#", "red", "red, #fff"));
        assert!(!accepts("<color>", "red", "red, #fff"));
    }
}

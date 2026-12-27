//! What a theme lets its reader set: the custom properties it gives the whole page that are a
//! word out of a few or a single number.

use std::collections::HashSet;
use std::fmt;
use std::ops::RangeInclusive;
use std::sync::Arc;

use super::Theme;
use super::condition::Condition;
use super::sheet::Rule;
use super::syntax::{Component, components, trim};

#[derive(Debug, Clone, PartialEq)]
pub struct ThemeOption {
    /// The custom property, with its dashes.
    pub name: String,
    pub value: OptionValue,
}

#[derive(Debug, Clone, PartialEq)]
pub enum OptionValue {
    Choice { chosen: String, words: Vec<String> },
    Number { number: f32, unit: String },
}

/// As a theme writes it.
impl fmt::Display for OptionValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Choice { chosen, .. } => f.write_str(chosen),
            Self::Number { number, unit } => write!(f, "{number}{unit}"),
        }
    }
}

impl OptionValue {
    /// The same option set to `css`, or `None` when that is not a value for it.
    #[must_use]
    pub fn with(&self, css: &str) -> Option<Self> {
        let value = components(css).ok()?;
        match (self, trim(&value)) {
            (Self::Choice { words, .. }, [Component::Ident(word)]) => {
                words.contains(word).then(|| Self::Choice {
                    chosen: word.clone(),
                    words: words.clone(),
                })
            }
            (Self::Number { .. }, value) => number(value).map(|(number, unit)| Self::Number {
                number,
                unit: unit.to_owned(),
            }),
            _ => None,
        }
    }

    /// The numbers worth offering in place of this one, and the step between them.
    #[must_use]
    pub fn range(&self) -> Option<(RangeInclusive<f32>, f32)> {
        let Self::Number { number, unit } = self else {
            return None;
        };
        let (usual, step) = match unit.as_str() {
            "%" => (100.0, 1.0),
            "px" => (40.0, 1.0),
            "ms" => (1000.0, 10.0),
            "" | "s" => (1.0, 0.05),
            _ => (4.0, 0.125),
        };
        let most = if number.abs() <= usual {
            usual
        } else {
            (number.abs() * 2.0).ceil()
        };
        let least = if *number < 0.0 { -most } else { 0.0 };
        Some((least..=most, step))
    }
}

impl Theme {
    /// The options in the order the theme writes them, with the values it gives them.
    #[must_use]
    pub fn options(&self) -> Vec<ThemeOption> {
        let mut options: Vec<ThemeOption> = Vec::new();
        let rules = self.sheet.rules.iter().filter(|rule| is_for_page(rule));
        for declaration in rules.flat_map(|rule| &rule.declarations) {
            let name = &declaration.name;
            if !declaration.is_custom() {
                continue;
            }
            let Some(value) = self.option_value(name, &declaration.value) else {
                options.retain(|option| option.name != *name);
                continue;
            };
            match options.iter_mut().find(|option| option.name == *name) {
                Some(option) => option.value = value,
                None => options.push(ThemeOption {
                    name: name.clone(),
                    value,
                }),
            }
        }
        options
    }

    /// This theme with other values for some of its [options](Self::options), as if its file
    /// had them. A name it does not have, or a value that is not one, changes nothing.
    #[must_use]
    pub fn with_options<'a>(&self, values: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let mut theme = self.clone();
        let options = self.options();
        for (name, css) in values {
            let option = options.iter().find(|option| option.name == name);
            let Some(value) = option
                .and_then(|option| option.value.with(css))
                .and_then(|value| components(&value.to_string()).ok())
            else {
                continue;
            };
            let rules = theme.sheet.rules.iter_mut();
            for declaration in rules
                .filter(|rule| is_for_page(rule))
                .flat_map(|rule| &mut rule.declarations)
                .filter(|declaration| declaration.name == name)
            {
                declaration.value.clone_from(&value);
            }
        }
        theme
    }

    fn option_value(&self, name: &str, value: &[Component]) -> Option<OptionValue> {
        if let Some((number, unit)) = number(value) {
            return Some(OptionValue::Number {
                number,
                unit: unit.to_owned(),
            });
        }
        let [Component::Ident(chosen)] = value else {
            return None;
        };
        let words = self.words(name, chosen);
        (words.len() > 1).then(|| OptionValue::Choice {
            chosen: chosen.clone(),
            words,
        })
    }

    /// The words the theme knows for `name`: those of its `@property` syntax and those its
    /// conditions ask for.
    fn words<'a>(&'a self, name: &str, chosen: &'a str) -> Vec<String> {
        let mut words = Vec::new();
        if let Some(registration) = self.sheet.registrations.get(name) {
            words.extend(registration.keywords());
        }
        let conditions = self.sheet.rules.iter().flat_map(|rule| &rule.conditions);
        for condition in conditions.map(Arc::as_ref) {
            let Condition::Container { query, .. } = condition else {
                continue;
            };
            query.each(&mut |test| {
                if test.name == name
                    && let Some([Component::Ident(word)]) = test.value.as_deref()
                {
                    words.push(word);
                }
            });
        }
        if words.is_empty() {
            return Vec::new();
        }
        words.push(chosen);
        // A theme that only asks for one of a pair still has a switch.
        match chosen {
            "on" => words.push("off"),
            "off" => words.push("on"),
            _ => {}
        }
        let mut seen = HashSet::new();
        words.retain(|word| seen.insert(*word));
        words.into_iter().map(str::to_owned).collect()
    }
}

/// Whether `rule` always holds and is about the page as a whole.
fn is_for_page(rule: &Rule) -> bool {
    rule.conditions.is_empty()
        && rule.text.split(',').all(|selector| {
            matches!(
                selector.trim().to_ascii_lowercase().as_str(),
                ":root" | "html" | "body"
            )
        })
}

fn number(value: &[Component]) -> Option<(f32, &str)> {
    match value {
        [Component::Number(number)] => Some((*number, "")),
        [Component::Percentage(number)] => Some((*number, "%")),
        [Component::Dimension(number, unit)]
            if matches!(
                unit.as_str(),
                "px" | "rem" | "em" | "vw" | "vh" | "s" | "ms"
            ) =>
        {
            Some((*number, unit))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CSS: &str = "
        @property --Round { syntax: 'on | off'; inherits: true; initial-value: on }
        :root { --margin: 10px; --fade: .5; --tint: red; --half: calc(1px / 2) }
        body { container-name: body; --Round: on; --Side: left; --Labels: off; --word: serif }
        @media (max-width: 1px) { body { --margin: 2px } }
        .x { --inside: 1px }
        @container body style(--Side: left) { p { top: 0 } }
        @container body (style(--Side: right) or style(--Side: center)) { p { top: 0 } }
        @container body style(--Labels: on) { p { top: 0 } }";

    fn theme() -> Theme {
        Theme::parse(CSS).unwrap()
    }

    fn choice(chosen: &str, words: &[&str]) -> OptionValue {
        OptionValue::Choice {
            chosen: chosen.to_owned(),
            words: words.iter().map(|word| (*word).to_owned()).collect(),
        }
    }

    #[test]
    fn the_words_and_numbers_of_the_page_are_options() {
        let options = theme().options();
        let names: Vec<_> = options.iter().map(|option| option.name.as_str()).collect();
        assert_eq!(
            names,
            ["--margin", "--fade", "--Round", "--Side", "--Labels"]
        );
        let number = |number, unit: &str| OptionValue::Number {
            number,
            unit: unit.to_owned(),
        };
        let values: Vec<_> = options.into_iter().map(|option| option.value).collect();
        assert_eq!(
            values,
            [
                number(10.0, "px"),
                number(0.5, ""),
                choice("on", &["on", "off"]),
                choice("left", &["left", "right", "center"]),
                choice("off", &["on", "off"]),
            ]
        );
    }

    #[test]
    fn an_option_takes_only_a_value_of_its_kind() {
        let set = |name, value| {
            let options = theme().with_options([(name, value)]).options();
            options
                .into_iter()
                .find(|option| option.name == name)
                .map(|option| option.value)
        };
        assert_eq!(set("--Labels", "on"), Some(choice("on", &["on", "off"])));
        assert_eq!(set("--Side", "up"), set("--Side", "left"));
        assert_eq!(set("--Side", "4px"), set("--Side", "left"));
        let margin = set("--margin", " 1.5rem ");
        assert!(matches!(
            margin,
            Some(OptionValue::Number { number: 1.5, .. })
        ));
        for bad in ["", "red", "1px 2px", "1px } body { color: red", "url(a)"] {
            assert_eq!(set("--margin", bad), set("--margin", "10px"), "{bad}");
        }
        assert_eq!(set("--tint", "blue"), None);
    }

    #[test]
    fn a_number_can_grow_past_the_usual_range() {
        let range = |number, unit: &str| {
            let unit = unit.to_owned();
            OptionValue::Number { number, unit }.range().unwrap().0
        };
        assert_eq!(range(10.0, "px"), 0.0..=40.0);
        assert_eq!(range(90.0, "px"), 0.0..=180.0);
        assert_eq!(range(-0.5, ""), -1.0..=1.0);
        assert_eq!(choice("on", &["on", "off"]).range(), None);
    }
}

//! Themes written as CSS for the original client, computed for the parts of this one.
//!
//! [`Theme::parse`] reads a style sheet and [`Theme::compile`] runs the cascade over the
//! [`Part`]s: selectors, specificity, `!important`, custom properties, `@media` and
//! `@container style()`. The result is one [`Style`] for each part and state, and a
//! [`Coverage`] that says what became of every declaration. Nothing here loads anything:
//! addresses in a theme are only handed on.

mod animation;
mod cascade;
mod color;
mod condition;
mod drawn;
mod options;
mod registered;
mod report;
mod selector;
mod sheet;
mod style;
mod syntax;
mod tree;
mod value;

#[cfg(test)]
mod tests;

pub use animation::{Animation, Motion, Playback};
pub use cascade::{CompiledTheme, Environment, NativeVariable};
pub use color::Color;
pub use condition::Media;
pub use options::{OptionValue, ThemeOption};
pub use report::{Coverage, Issue, Status};
pub use selector::Pseudo;
pub use sheet::FontFace;
pub use style::{
    Blend, Content, Direction, Display, Easing, Justify, LineStyle, ListMarker, Sides, Style,
    Transition,
};
pub use tree::{Part, States};
pub use value::{
    BackgroundSize, Filter, Image, Length, LinearGradient, Position, Repeat, Shadow, Size,
};

use sheet::{Declaration, Sheet};

/// The largest theme that is read, in bytes.
pub const MAX_SOURCE: usize = 1 << 20;

/// Why a theme is refused as a whole. Smaller problems only cost the rule they are in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ThemeCssError {
    #[error("the theme is larger than 1 MiB")]
    TooLarge,
    #[error("the theme nests its blocks too deeply")]
    TooDeep,
    #[error("the selectors of the theme take too long to match")]
    TooComplex,
}

/// A theme as written, ready to be computed.
#[derive(Debug, Clone)]
pub struct Theme {
    sheet: Sheet,
}

impl Theme {
    pub fn parse(source: &str) -> Result<Self, ThemeCssError> {
        Sheet::parse(source).map(|sheet| Self { sheet })
    }

    pub fn compile(&self, environment: &Environment) -> Result<CompiledTheme, ThemeCssError> {
        cascade::Cascade::run(self, environment)
    }

    /// Whether the theme looks the same in windows of these two sizes, in logical pixels, so
    /// that it need not be compiled again for the other one.
    #[must_use]
    pub fn same_in(&self, one: (f32, f32), other: (f32, f32)) -> bool {
        let measures = |declarations: &[Declaration]| {
            let mut values = declarations.iter().map(|one| &one.value);
            values.any(|value| value::measures_viewport(value))
        };
        let mut frames = self.sheet.keyframes.values().flatten();
        one == other
            || self.sheet.rules.iter().all(|rule| {
                rule.conditions
                    .iter()
                    .all(|one_of| one_of.same_in(one, other))
                    && !measures(&rule.declarations)
            }) && !frames.any(|(_, declarations)| measures(declarations))
    }

    /// The style sheets the theme asks for. They are not loaded.
    #[must_use]
    pub fn imports(&self) -> &[String] {
        &self.sheet.imports
    }

    #[must_use]
    pub fn fonts(&self) -> &[FontFace] {
        &self.sheet.fonts
    }

    fn declaration(&self, (rule, index): (usize, usize)) -> &Declaration {
        &self.sheet.rules[rule].declarations[index]
    }
}

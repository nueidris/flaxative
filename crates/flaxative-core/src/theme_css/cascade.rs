//! From rules to one computed style for each part, state and pseudo-element.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use super::animation::{Frame, Motion};
use super::color::{Color, color};
use super::condition::{Condition, Media, StyleTest};
use super::drawn::{NO_SCREEN, NOT_DRAWN, Verdict, drawn, moving, still};
use super::report::{Coverage, Issue, Status};
use super::selector::{Matcher, Pseudo, Specificity};
use super::sheet::{Declaration, Sheet};
use super::style::{Content, Reset, Style};
use super::syntax::{Component, components, text, trim, weight};
use super::tree::{Part, States};
use super::value::{Image, Reject, Units, fraction, pixels};
use super::{Theme, ThemeCssError};

/// How many simple selectors one compilation may test.
const MAX_STEPS: u32 = 50_000_000;
/// How many components a value may grow to while its variables are filled in.
const MAX_VALUE: usize = 4096;
/// How many variables may refer to each other in a row.
const MAX_CHAIN: usize = 128;
/// How deep a value may nest once its variables are filled in.
const MAX_DEPTH: usize = 64;

/// The pointer and keyboard states every part is computed for.
const INTERACTIONS: [States; 6] = [
    States::NONE,
    States::HOVER,
    States::HOVER.union(States::ACTIVE),
    States::FOCUS,
    States::FOCUS_WITHIN,
    States::DISABLED,
];

/// A custom property the client itself defines, which a theme may read and replace.
#[derive(Debug, Clone, PartialEq)]
pub struct NativeVariable {
    pub name: String,
    pub value: Vec<Component>,
    /// Whether the client draws with the value, so that replacing it shows.
    pub drawn: bool,
}

impl NativeVariable {
    /// `None` when `css` is not a value.
    #[must_use]
    pub fn new(name: &str, css: &str, drawn: bool) -> Option<Self> {
        Some(Self {
            name: name.to_owned(),
            value: trim(&components(css).ok()?).to_vec(),
            drawn,
        })
    }
}

/// What a theme is compiled for.
#[derive(Debug, Clone, PartialEq)]
pub struct Environment {
    pub media: Media,
    pub variables: Vec<NativeVariable>,
    /// What `currentcolor` means where the theme sets no colour.
    pub text: Color,
}

type Variables = HashMap<String, Vec<Component>>;
type Key = (Part, States, Option<Pseudo>);

/// The cascaded and computed values of one element.
#[derive(Debug, Clone, Default)]
struct Computed {
    style: Style,
    variables: Arc<Variables>,
    motion: Option<Motion>,
}

/// A theme computed for every part of the client.
#[derive(Debug, Clone)]
pub struct CompiledTheme {
    elements: HashMap<Key, Arc<Computed>>,
    initial: Variables,
    /// The custom properties of the client the theme gives another value.
    replaced: Vec<String>,
    /// The custom properties that something drawn depends on.
    used: HashSet<String>,
    pub coverage: Coverage,
}

impl CompiledTheme {
    fn element(&self, part: Part, states: States, pseudo: Option<Pseudo>) -> &Computed {
        let interaction = [
            States::DISABLED,
            States::ACTIVE,
            States::FOCUS,
            States::HOVER,
            States::FOCUS_WITHIN,
        ]
        .into_iter()
        .find(|state| states.intersects(*state));
        let interaction = match interaction {
            Some(States::ACTIVE) => States::HOVER.union(States::ACTIVE),
            interaction => interaction.unwrap_or(States::NONE),
        };
        let own = part.own_states().find(|state| states.intersects(*state));
        let states = own.unwrap_or(States::NONE).union(interaction);
        &self.elements[&(part, states, pseudo)]
    }

    /// The style of `part` while it is in `states`.
    #[must_use]
    pub fn style(&self, part: Part, states: States) -> &Style {
        &self.element(part, states, None).style
    }

    /// The keyframes `part` plays while it is in `states`.
    #[must_use]
    pub fn motion(&self, part: Part, states: States) -> Option<&Motion> {
        self.element(part, states, None).motion.as_ref()
    }

    /// The style of a pseudo-element, when the theme gives it content.
    #[must_use]
    pub fn pseudo(&self, part: Part, states: States, pseudo: Pseudo) -> Option<&Style> {
        let style = &self.element(part, states, Some(pseudo)).style;
        matches!(style.content, Some(Content::Text(_))).then_some(style)
    }

    /// The value of a custom property as the elements inside `part` see it.
    #[must_use]
    pub fn variable(&self, part: Part, name: &str) -> Option<&[Component]> {
        let variables = &self.element(part, States::NONE, None).variables;
        variables
            .get(name)
            .or_else(|| self.initial.get(name))
            .map(Vec::as_slice)
    }

    /// The font-family list in a theme's inherited custom property.
    #[must_use]
    pub fn font_families(&self, part: Part, name: &str) -> Vec<String> {
        self.variable(part, name)
            .map(super::sheet::families)
            .unwrap_or_default()
    }

    #[must_use]
    pub fn color(&self, part: Part, name: &str) -> Option<Color> {
        color(
            self.variable(part, name)?,
            &Units::default(),
            Color::TRANSPARENT,
        )
        .ok()
    }

    #[must_use]
    pub fn length(&self, part: Part, name: &str) -> Option<f32> {
        pixels(self.variable(part, name)?, &Units::default()).ok()
    }

    /// A custom property used as the `line-height` of text of `font_size`: a length, or a
    /// multiple of the text.
    #[must_use]
    pub fn line_height(&self, part: Part, name: &str, font_size: f32) -> Option<f32> {
        let value = self.variable(part, name)?;
        let units = Units::default();
        pixels(value, &units)
            .or_else(|_| fraction(value, &units).map(|times| times * font_size))
            .ok()
    }

    /// The custom properties of the client that have another value in this theme.
    pub fn replaced(&self) -> impl Iterator<Item = &str> {
        self.replaced.iter().map(String::as_str)
    }

    /// Whether another value of the custom property `name` can change what the client draws.
    #[must_use]
    pub fn uses(&self, name: &str) -> bool {
        self.used.contains(name)
    }

    /// Every image address a computed style shows. Nothing is loaded from them here.
    #[must_use]
    pub fn image_addresses(&self) -> BTreeSet<&str> {
        self.elements
            .values()
            .filter_map(|element| match &element.style.background_image {
                Some(Image::Url(address)) => Some(address.as_str()),
                _ => None,
            })
            .collect()
    }
}

/// One declaration of the sheet: the rule and the place in it.
type At = (usize, usize);

/// A rule that selects an element, for one of its pseudo-elements.
#[derive(Clone, Copy)]
struct Match {
    rule: usize,
    pseudo: Option<Pseudo>,
    specificity: Specificity,
    /// Whether only the state of something around the element made it match.
    by_ancestor: bool,
}

pub(super) struct Cascade<'a> {
    theme: &'a Theme,
    environment: &'a Environment,
    matcher: Matcher,
    matches: HashMap<(Part, States), Arc<[Match]>>,
    elements: HashMap<Key, Arc<Computed>>,
    report: Report,
}

impl<'a> Cascade<'a> {
    pub fn run(
        theme: &'a Theme,
        environment: &'a Environment,
    ) -> Result<CompiledTheme, ThemeCssError> {
        let mut cascade = Self {
            theme,
            environment,
            matcher: Matcher::new(MAX_STEPS),
            matches: HashMap::new(),
            elements: HashMap::new(),
            report: Report::default(),
        };
        for &part in Part::ALL {
            for own in std::iter::once(States::NONE).chain(part.own_states()) {
                for interaction in INTERACTIONS {
                    for pseudo in [None, Some(Pseudo::Before), Some(Pseudo::After)] {
                        cascade.element((part, own.union(interaction), pseudo));
                    }
                }
            }
            if cascade.matcher.exhausted() {
                return Err(ThemeCssError::TooComplex);
            }
        }
        let inside = &cascade.elements[&(Part::App, States::NONE, None)].variables;
        let replaced = environment
            .variables
            .iter()
            .filter(|native| inside.get(&native.name) != Some(&native.value))
            .map(|native| native.name.clone())
            .collect();
        let registrations = theme.sheet.registrations.iter();
        let initial = registrations
            .filter_map(|(name, registration)| Some((name.clone(), registration.initial.clone()?)))
            .collect();
        cascade.report.settle(&theme.sheet, environment);
        let readers = cascade.report.readers.iter();
        Ok(CompiledTheme {
            used: readers
                .filter(|(_, reader)| reader.best >= Status::Approximated)
                .map(|(name, _)| name.clone())
                .collect(),
            coverage: cascade.report.finish(&theme.sheet),
            elements: cascade.elements,
            initial,
            replaced,
        })
    }

    fn matches(&mut self, part: Part, states: States) -> Arc<[Match]> {
        if let Some(matches) = self.matches.get(&(part, states)) {
            return Arc::clone(matches);
        }
        let path = part.path(states);
        let mut found = Vec::new();
        for (rule, entry) in self.theme.sheet.rules.iter().enumerate() {
            for pseudo in [None, Some(Pseudo::Before), Some(Pseudo::After)] {
                let best = entry
                    .selectors
                    .iter()
                    .filter(|selector| {
                        selector.pseudo == pseudo && self.matcher.matches(selector, &path)
                    })
                    .max_by_key(|selector| selector.specificity);
                found.extend(best.map(|selector| Match {
                    rule,
                    pseudo,
                    specificity: selector.specificity,
                    by_ancestor: selector.uses_ancestor_state(),
                }));
            }
        }
        let found: Arc<[Match]> = found.into();
        self.matches.insert((part, states), Arc::clone(&found));
        found
    }

    /// The elements around one, nearest first. A pseudo-element is inside its own element.
    fn around((part, states, pseudo): Key) -> Vec<Key> {
        let mut path = part.path(states);
        if pseudo.is_none() {
            path.pop();
        }
        path.iter()
            .rev()
            .map(|element| (element.part, element.states, None))
            .collect()
    }

    fn element(&mut self, key: Key) -> Arc<Computed> {
        if let Some(element) = self.elements.get(&key) {
            return Arc::clone(element);
        }
        let around: Vec<_> = Self::around(key)
            .into_iter()
            .map(|key| self.element(key))
            .collect();
        let element = Arc::new(self.compute(key, &around));
        self.elements.insert(key, Arc::clone(&element));
        element
    }

    fn compute(&mut self, key: Key, around: &[Arc<Computed>]) -> Computed {
        let theme = self.theme;
        let (part, states, pseudo) = key;
        let mut declared: Vec<(bool, Specificity, At, bool)> = Vec::new();
        for found in self.matches(part, states).iter() {
            if found.pseudo != pseudo {
                continue;
            }
            let rule = &theme.sheet.rules[found.rule];
            let holds = rule
                .conditions
                .iter()
                .all(|condition| self.holds(condition, around));
            if holds {
                self.report.active.insert(found.rule);
            }
            for (index, declaration) in rule.declarations.iter().enumerate() {
                let at = (found.rule, index);
                if holds {
                    declared.push((
                        declaration.important,
                        found.specificity,
                        at,
                        found.by_ancestor,
                    ));
                } else {
                    let verdict = (Status::Inactive, "its condition does not hold");
                    self.report.note(at, key, verdict);
                }
            }
        }
        declared.sort_by_key(|&(important, specificity, at, _)| (important, specificity, at));

        let root = Computed::default();
        let parent = around.first().map_or(&root, Arc::as_ref);
        let mut units = Units {
            viewport: self.environment.media.viewport,
            ..Units::default()
        };
        if let Some(html) = around.last() {
            units.root_font_size = html.style.font_size.unwrap_or(units.root_font_size);
        }
        units.font_size = parent.style.font_size.unwrap_or(units.root_font_size);

        let custom: Vec<_> = declared
            .iter()
            .map(|&(_, _, at, _)| (at, theme.declaration(at)))
            .filter(|(_, declaration)| declaration.is_custom())
            .collect();
        let variables = self.variables(&custom, around, &units);
        let mut element = Computed {
            style: Style::inherited(&parent.style),
            variables,
            motion: None,
        };
        let mut animated = Vec::new();
        // What a value means depends on the font size, then on the colour of the text.
        for pass in 0..3 {
            for &(_, _, at, by_ancestor) in &declared {
                let declaration = theme.declaration(at);
                let turn = match declaration.name.as_str() {
                    "font-size" => 0,
                    "color" => 1,
                    _ => 2,
                };
                if declaration.is_custom() || turn != pass {
                    continue;
                }
                let verdict = match self.declare(&mut element, declaration, &parent.style, &units) {
                    Ok(()) if declaration.name.starts_with("animation") => {
                        animated.push(at);
                        continue;
                    }
                    Ok(()) => {
                        match drawn(part, states, pseudo, &declaration.name, &element.style) {
                            (Status::Applied, _) if by_ancestor => (
                                Status::Approximated,
                                "applies while the pointer is on the part itself",
                            ),
                            verdict => verdict,
                        }
                    }
                    Err(problem) => problem,
                };
                self.report.note(at, key, verdict);
            }
            if pass == 0 {
                units.font_size = element.style.font_size.unwrap_or(units.font_size);
                if around.is_empty() {
                    units.root_font_size = units.font_size;
                }
            }
        }
        let verdict = self.animate(key, &mut element, &parent.style, &units);
        for at in animated {
            self.report.note(at, key, verdict);
        }
        element
    }

    /// Computes the keyframes the element plays, and says what becomes of them.
    fn animate(
        &mut self,
        (part, states, pseudo): Key,
        element: &mut Computed,
        parent: &Style,
        units: &Units,
    ) -> Verdict {
        let Some(animation) = element.style.animation.clone() else {
            return still(part);
        };
        let Some(name) = &animation.name else {
            return still(part);
        };
        let Some(keyframes) = self.theme.sheet.keyframes.get(name) else {
            return (Status::Invalid, "names keyframes the theme does not have");
        };
        let plays = moving(part, states, pseudo);
        if plays.0 < Status::Approximated {
            return plays;
        }
        let base = Arc::new(element.style.clone());
        let mut verdicts = Vec::new();
        let mut frames = Vec::with_capacity(keyframes.len());
        for (offset, declarations) in keyframes {
            let mut at = element.clone();
            let mut frame = Frame {
                offset: *offset,
                easing: None,
                style: Arc::clone(&base),
                names: Vec::new(),
            };
            // As in a rule, what a value means depends on the colour of the text.
            let (first, rest): (Vec<_>, Vec<_>) = declarations
                .iter()
                .partition(|declaration| declaration.name == "color");
            for declaration in first.into_iter().chain(rest) {
                let name = &declaration.name;
                // CSS ignores both in keyframes, but a variable would change there.
                if declaration.important {
                    continue;
                }
                if declaration.is_custom() {
                    verdicts.push(NOT_DRAWN);
                    continue;
                }
                let verdict = match self.declare(&mut at, declaration, parent, units) {
                    Ok(()) if name == "animation-timing-function" => {
                        frame.easing = at.style.animation.as_ref().map(|own| own.easing);
                        continue;
                    }
                    Ok(()) => {
                        let verdict = drawn(part, states, pseudo, name, &at.style);
                        if verdict.0 >= Status::Approximated {
                            frame.names.push(name.clone());
                        }
                        verdict
                    }
                    Err(problem) => problem,
                };
                self.report.read_all(&declaration.value, verdict.0.into());
                verdicts.push(verdict);
            }
            frame.style = Arc::new(at.style);
            frames.push(frame);
        }
        element.motion = Motion::new(animation, &base, &frames);
        let shown = |(status, _): &Verdict| *status >= Status::Approximated;
        if !verdicts.iter().any(shown) {
            (Status::Unsupported, "what its keyframes change")
        } else if verdicts.iter().all(shown) {
            // The least exact of them stands for the whole.
            verdicts.into_iter().fold(
                plays,
                |least, verdict| {
                    if verdict.0 < least.0 { verdict } else { least }
                },
            )
        } else {
            (
                Status::Approximated,
                "only a part of what its keyframes change is drawn",
            )
        }
    }

    /// Applies one ordinary declaration.
    fn declare(
        &self,
        element: &mut Computed,
        declaration: &Declaration,
        parent: &Style,
        units: &Units,
    ) -> Result<(), (Status, &'static str)> {
        let name = declaration.name.as_str();
        let current = element.style.color.unwrap_or(self.environment.text);
        let refers = refers(&declaration.value);
        let filled;
        let value = if refers {
            let mut fill = Fill::new(|name: &str| self.lookup(&element.variables, name));
            match fill.run(&declaration.value) {
                Some(value) => {
                    filled = value;
                    filled.as_slice()
                }
                None => {
                    element.style.reset(name, Reset::Unset, parent);
                    return Err((Status::Invalid, "a variable it needs has no value"));
                }
            }
        } else {
            declaration.value.as_slice()
        };
        if let Some(reset) = Reset::read(value) {
            element.style.reset(name, reset, parent);
            return Ok(());
        }
        match element.style.set(name, value, units, current) {
            Ok(()) => Ok(()),
            Err(Reject::Unsupported(what)) => Err((Status::Unsupported, what)),
            Err(Reject::Invalid) if refers => {
                element.style.reset(name, Reset::Unset, parent);
                Err((
                    Status::Invalid,
                    "does not fit once its variables are filled in",
                ))
            }
            Err(Reject::Invalid) => Err((Status::Invalid, "not a value of this property")),
        }
    }

    fn lookup(&self, variables: &Variables, name: &str) -> Option<Vec<Component>> {
        variables.get(name).cloned().or_else(|| {
            let registration = self.theme.sheet.registrations.get(name)?;
            registration.initial.clone()
        })
    }

    fn variables(
        &self,
        declared: &[(At, &Declaration)],
        around: &[Arc<Computed>],
        units: &Units,
    ) -> Arc<Variables> {
        let sheet = &self.theme.sheet;
        let base;
        let parent = if let Some(parent) = around.first() {
            &parent.variables
        } else {
            let natives = self.environment.variables.iter();
            base = Arc::new(
                natives
                    .map(|native| (native.name.clone(), native.value.clone()))
                    .collect(),
            );
            &base
        };
        let stays_outside = |name: &String| {
            let registration = sheet.registrations.get(name);
            registration.is_some_and(|registration| !registration.inherits)
        };
        if declared.is_empty() && !parent.keys().any(stays_outside) {
            return Arc::clone(parent);
        }
        let mut inherited = (**parent).clone();
        inherited.retain(|name, _| !stays_outside(name));
        let mut resolver = Resolver {
            sheet,
            units,
            // Later entries of the sorted list win.
            declared: declared
                .iter()
                .map(|(_, declaration)| (declaration.name.as_str(), &declaration.value))
                .collect(),
            inherited: &inherited,
            done: HashMap::new(),
            open: Vec::new(),
            cyclic: HashSet::new(),
        };
        // Not in the map's order, which is random: it decides where too long a chain is cut.
        for (_, declaration) in declared {
            resolver.resolve(&declaration.name);
        }
        let done = resolver.done.into_iter();
        let done: Vec<_> = done.map(|(name, value)| (name.to_owned(), value)).collect();
        for (name, value) in done {
            match value {
                Some(value) => inherited.insert(name, value),
                None => inherited.remove(&name),
            };
        }
        Arc::new(inherited)
    }

    fn holds(&mut self, condition: &Condition, around: &[Arc<Computed>]) -> bool {
        match condition {
            Condition::Media(queries) => queries.iter().any(|query| {
                query.evaluate(&|test| Some(test.holds(&self.environment.media))) == Some(true)
            }),
            Condition::Container { name, query } => {
                let container = around.iter().find(|element| {
                    name.as_ref().is_none_or(|name| {
                        let names = element.style.container_names.as_ref();
                        names.is_some_and(|names| names.contains(name))
                    })
                });
                let Some(container) = container else {
                    return false;
                };
                let asked = std::cell::RefCell::new(Vec::new());
                let holds = query.evaluate(&|test: &StyleTest| {
                    asked.borrow_mut().push(test.name.clone());
                    Some(self.style_holds(test, container))
                });
                for name in asked.into_inner() {
                    self.report.read(&name, Status::Applied.into());
                }
                holds == Some(true)
            }
        }
    }

    fn style_holds(&self, test: &StyleTest, container: &Computed) -> bool {
        let registration = self.theme.sheet.registrations.get(&test.name);
        let actual = self.lookup(&container.variables, &test.name);
        let wanted = match &test.value {
            // Without a value the question is whether it differs from the initial one.
            None => return actual != registration.and_then(|r| r.initial.clone()),
            Some(value) => {
                Fill::new(|name: &str| self.lookup(&container.variables, name)).run(value)
            }
        };
        let wanted = match registration {
            Some(registration) => {
                let units = Units {
                    font_size: container.style.font_size.unwrap_or(16.0),
                    ..Units::default()
                };
                wanted.and_then(|value| registration.compute(&value, &units))
            }
            None => wanted,
        };
        actual.is_some() && actual == wanted
    }
}

/// Works out the custom properties of one element, which may refer to each other.
struct Resolver<'a> {
    sheet: &'a Sheet,
    units: &'a Units,
    declared: HashMap<&'a str, &'a Vec<Component>>,
    inherited: &'a Variables,
    done: HashMap<&'a str, Option<Vec<Component>>>,
    /// The properties being worked out, each one read by the one before it.
    open: Vec<&'a str>,
    cyclic: HashSet<&'a str>,
}

impl Resolver<'_> {
    fn initial(&self, name: &str) -> Option<Vec<Component>> {
        self.sheet.registrations.get(name)?.initial.clone()
    }

    fn resolve(&mut self, name: &str) -> Option<Vec<Component>> {
        let Some((&name, &value)) = self.declared.get_key_value(name) else {
            return self
                .inherited
                .get(name)
                .cloned()
                .or_else(|| self.initial(name));
        };
        if let Some(value) = self.done.get(name) {
            return value.clone();
        }
        if let Some(start) = self.open.iter().position(|open| *open == name) {
            self.cyclic.extend(&self.open[start..]);
            return None;
        }
        if self.open.len() == MAX_CHAIN {
            return None;
        }
        self.open.push(name);
        let filled = Fill::new(|name: &str| self.resolve(name)).run(value);
        self.open.pop();

        let registration = self.sheet.registrations.get(name);
        let unset = || {
            let inherited = self.inherited.get(name).cloned();
            inherited.or_else(|| self.initial(name))
        };
        let result = match filled {
            _ if self.cyclic.contains(name) => None,
            Some(value) => match Reset::read(&value) {
                Some(Reset::Initial) => self.initial(name),
                Some(Reset::Inherit | Reset::Unset) => unset(),
                None => match registration {
                    Some(registration) => registration.compute(&value, self.units).or_else(unset),
                    None => Some(value),
                },
            },
            None if registration.is_some() => unset(),
            None => None,
        };
        self.done.insert(name, result.clone());
        result
    }
}

/// Puts values in the place of `var()`.
struct Fill<F> {
    lookup: F,
    left: usize,
}

impl<F: FnMut(&str) -> Option<Vec<Component>>> Fill<F> {
    fn new(lookup: F) -> Self {
        Self {
            lookup,
            left: MAX_VALUE,
        }
    }

    /// `None` when a variable without a fallback has no value, or the result grows too large.
    fn run(&mut self, items: &[Component]) -> Option<Vec<Component>> {
        self.value(items)
            .filter(|filled| depth(filled) <= MAX_DEPTH)
    }

    fn value(&mut self, items: &[Component]) -> Option<Vec<Component>> {
        let mut filled = Vec::with_capacity(items.len());
        for item in items {
            match item {
                Component::Function(name, args) if name.eq_ignore_ascii_case("var") => {
                    let (name, fallback) = variable(args)?;
                    let value = (self.lookup)(name);
                    // The fallback counts even when it is not needed: it may close a cycle.
                    let fallback = fallback.map(|items| self.value(items));
                    let value = value.or_else(|| fallback.flatten())?;
                    self.spend(weight(&value))?;
                    filled.extend(value);
                }
                Component::Function(name, args) => {
                    self.spend(1)?;
                    filled.push(Component::Function(name.clone(), self.value(args)?));
                }
                Component::Block(bracket, items) => {
                    self.spend(1)?;
                    filled.push(Component::Block(*bracket, self.value(items)?));
                }
                item => {
                    self.spend(1)?;
                    filled.push(item.clone());
                }
            }
        }
        Some(trim(&filled).to_vec())
    }

    fn spend(&mut self, components: usize) -> Option<()> {
        self.left = self.left.checked_sub(components)?;
        Some(())
    }
}

fn depth(items: &[Component]) -> usize {
    let inside = items.iter().map(|item| match item {
        Component::Function(_, items) | Component::Block(_, items) => 1 + depth(items),
        _ => 0,
    });
    inside.max().unwrap_or(0)
}

/// The name and the fallback inside a `var()`.
fn variable(args: &[Component]) -> Option<(&str, Option<&[Component]>)> {
    let [Component::Ident(name), rest @ ..] = trim(args) else {
        return None;
    };
    let fallback = match trim(rest) {
        [] => None,
        [Component::Comma, fallback @ ..] => Some(trim(fallback)),
        _ => return None,
    };
    name.starts_with("--").then_some((name.as_str(), fallback))
}

fn refers(items: &[Component]) -> bool {
    let mut found = false;
    each_variable(items, &mut |_| found = true);
    found
}

fn each_variable<'a>(items: &'a [Component], found: &mut impl FnMut(&'a str)) {
    for item in items {
        match item {
            Component::Function(name, args) => {
                if name.eq_ignore_ascii_case("var")
                    && let Some((name, _)) = variable(args)
                {
                    found(name);
                }
                each_variable(args, found);
            }
            Component::Block(_, items) => each_variable(items, found),
            _ => {}
        }
    }
}

/// What became of all that reads a custom property.
#[derive(Clone, Copy, PartialEq)]
struct Reader {
    best: Status,
    /// Whether some of it shows less than the theme asks for.
    short: bool,
}

impl From<Status> for Reader {
    fn from(status: Status) -> Self {
        Self {
            best: status,
            short: matches!(
                status,
                Status::Unsupported | Status::NoCounterpart | Status::Approximated
            ),
        }
    }
}

/// What became of a declaration on one part, or on one of its pseudo-elements.
struct Note {
    on: (Part, Option<Pseudo>),
    verdict: Verdict,
}

/// What became of a declaration on all the parts it reaches: applied only when every one of
/// them shows it.
fn overall(notes: &[Note]) -> Verdict {
    let verdicts = || notes.iter().map(|note| note.verdict);
    // Of equals, `min_by_key` takes the first.
    let best = verdicts().min_by_key(|(status, _)| Reverse(*status));
    let best = best.unwrap_or(NOT_DRAWN);
    if best.0 < Status::Approximated {
        return best;
    }
    let lost = |&verdict: &Verdict| {
        matches!(verdict.0, Status::Unsupported | Status::NoCounterpart) && verdict != NO_SCREEN
    };
    if verdicts().any(|verdict| lost(&verdict)) {
        return (
            Status::Approximated,
            "not drawn on every part its rule selects",
        );
    }
    let shown = verdicts().filter(|(status, _)| *status >= Status::Approximated);
    shown.min_by_key(|(status, _)| *status).unwrap_or(best)
}

/// Collects what became of each declaration.
#[derive(Default)]
struct Report {
    /// In the order the parts were computed.
    notes: HashMap<At, Vec<Note>>,
    /// The rules that took part somewhere.
    active: HashSet<usize>,
    readers: BTreeMap<String, Reader>,
}

impl Report {
    /// Keeps the best verdict among the states of one part.
    fn note(&mut self, at: At, (part, _, pseudo): Key, verdict: Verdict) {
        let notes = self.notes.entry(at).or_default();
        let on = (part, pseudo);
        match notes.iter_mut().rfind(|note| note.on == on) {
            Some(note) if verdict.0 > note.verdict.0 => note.verdict = verdict,
            Some(_) => {}
            None => notes.push(Note { on, verdict }),
        }
    }

    fn read(&mut self, name: &str, reader: Reader) {
        if let Some(known) = self.readers.get_mut(name) {
            known.best = known.best.max(reader.best);
            known.short |= reader.short;
        } else {
            self.readers.insert(name.to_owned(), reader);
        }
    }

    fn read_all(&mut self, value: &[Component], reader: Reader) {
        each_variable(value, &mut |name| self.read(name, reader));
    }

    /// Carries what became of each value over to the custom properties it was made of.
    fn settle(&mut self, sheet: &Sheet, environment: &Environment) {
        for native in environment.variables.iter().filter(|native| native.drawn) {
            self.read(&native.name, Status::Applied.into());
        }
        for (index, rule) in sheet.rules.iter().enumerate() {
            for (place, declaration) in rule.declarations.iter().enumerate() {
                if let Some(notes) = self.notes.get(&(index, place))
                    && !declaration.is_custom()
                {
                    let (status, _) = overall(notes);
                    self.read_all(&declaration.value, status.into());
                }
            }
        }
        // A property read by another one is worth what that one is worth.
        loop {
            let before = self.readers.clone();
            let declarations = sheet.rules.iter().flat_map(|rule| &rule.declarations);
            for declaration in declarations.filter(|one| one.is_custom()) {
                if let Some(reader) = before.get(&declaration.name) {
                    self.read_all(&declaration.value, *reader);
                }
            }
            if self.readers == before {
                break;
            }
        }
    }

    fn finish(self, sheet: &Sheet) -> Coverage {
        let mut entries = sheet.issues.clone();
        for (index, rule) in sheet.rules.iter().enumerate() {
            let unsupported = rule.selectors.iter().find_map(|one| one.unsupported);
            for (place, declaration) in rule.declarations.iter().enumerate() {
                let (status, reason) = match self.notes.get(&(index, place)) {
                    _ if self.active.contains(&index) && declaration.is_custom() => {
                        match self.readers.get(&declaration.name) {
                            Some(reader) if reader.best >= Status::Approximated => {
                                if reader.short {
                                    let what = "not all that reads it is drawn exactly";
                                    (Status::Approximated, what)
                                } else {
                                    (Status::Applied, "")
                                }
                            }
                            Some(reader) if reader.best == Status::Inactive => {
                                (Status::Inactive, "read only by what waits for a condition")
                            }
                            Some(_) => (Status::NoCounterpart, "read only by what is not drawn"),
                            None => (Status::NoCounterpart, "nothing reads it"),
                        }
                    }
                    Some(notes) => overall(notes),
                    None => match unsupported {
                        Some(what) => (Status::Unsupported, what),
                        None => (Status::NoCounterpart, "selects nothing the client has"),
                    },
                };
                let written = format!("{}: {}", declaration.name, text(&declaration.value));
                entries.push(Issue::new(&rule.text, &written, status, reason));
            }
        }
        Coverage { entries }
    }
}

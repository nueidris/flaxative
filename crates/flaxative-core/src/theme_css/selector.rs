//! Selectors: parsing, specificity and matching against a path of the part tree.

use std::cell::Cell;
use std::sync::Arc;

use super::syntax::{Bracket, Component, split_commas, trim};
use super::tree::{Element, States};
use super::value::Reject;

/// Ids, then classes, attributes and pseudo-classes, then types and pseudo-elements.
pub type Specificity = (u32, u32, u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pseudo {
    Before,
    After,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Combinator {
    Descendant,
    Child,
    /// `+` and `~`: the tree does not know the order of siblings, so these never match.
    Sibling,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operator {
    Exists,
    Equals,
    Word,
    Prefix,
    Suffix,
    Substring,
    /// `|=`: the value, or the value followed by a hyphen.
    Language,
}

#[derive(Debug, Clone, PartialEq)]
enum Simple {
    Universal,
    Type(String),
    Id(String),
    Class(String),
    Attribute {
        name: String,
        operator: Operator,
        value: String,
        ignore_case: bool,
    },
    Root,
    State(States),
    /// `:is()`, `:where()` and `&`.
    Any(Arc<[Selector]>),
    Not(Arc<[Selector]>),
    /// Valid, but not something the tree can answer.
    Unanswerable,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Selector {
    /// Right to left: the subject first, then each ancestor with the combinator before the
    /// compound on its right.
    subject: Vec<Simple>,
    ancestors: Vec<(Combinator, Vec<Simple>)>,
    pub pseudo: Option<Pseudo>,
    pub specificity: Specificity,
    /// What keeps this selector from ever matching, when something does.
    pub unsupported: Option<&'static str>,
}

impl Selector {
    /// Whether the selector asks for the state of something above its subject.
    pub fn uses_ancestor_state(&self) -> bool {
        let asks = |simple: &Simple| matches!(simple, Simple::State(_));
        self.ancestors
            .iter()
            .any(|(_, compound)| compound.iter().any(asks))
    }
}

/// Reads a selector list. `parent` is the rule around it: `&` stands for its selectors, and a
/// selector that leaves `&` out is relative to them.
pub fn selectors(
    items: &[Component],
    parent: Option<&Arc<[Selector]>>,
) -> Result<Arc<[Selector]>, Reject> {
    split_commas(items)
        .map(|item| {
            let (selector, _) = Reader::new(item, parent).selector(parent.is_some())?;
            Ok(selector)
        })
        .collect()
}

struct Reader<'a> {
    rest: &'a [Component],
    parent: Option<&'a Arc<[Selector]>>,
    nests: bool,
    specificity: Specificity,
    pseudo: Option<Pseudo>,
    unsupported: Option<&'static str>,
}

fn highest(list: &[Selector]) -> Specificity {
    list.iter()
        .map(|selector| selector.specificity)
        .max()
        .unwrap_or_default()
}

impl<'a> Reader<'a> {
    fn new(items: &'a [Component], parent: Option<&'a Arc<[Selector]>>) -> Self {
        Self {
            rest: trim(items),
            parent,
            nests: false,
            specificity: (0, 0, 0),
            pseudo: None,
            unsupported: None,
        }
    }

    /// The selector, and whether it holds `&`.
    fn selector(mut self, relative: bool) -> Result<(Selector, bool), Reject> {
        let mut leading = self.combinator();
        if leading.is_some() && !relative {
            return Err(Reject::Invalid);
        }
        let mut compounds = vec![self.compound()?];
        let mut combinators = Vec::new();
        while !self.rest.is_empty() {
            if self.pseudo.is_some() || self.unsupported == Some(OTHER_PSEUDO_ELEMENT) {
                return Err(Reject::Invalid);
            }
            combinators.push(self.combinator().ok_or(Reject::Invalid)?);
            compounds.push(self.compound()?);
        }
        if relative && !self.nests {
            leading = leading.or(Some(Combinator::Descendant));
        }
        if let Some(combinator) = leading {
            let nesting = self.nesting();
            compounds.insert(0, vec![nesting]);
            combinators.insert(0, combinator);
        }
        if combinators.contains(&Combinator::Sibling) {
            self.unsupported = Some("sibling combinators");
        }
        let subject = compounds.pop().unwrap_or_default();
        combinators.reverse();
        compounds.reverse();
        let selector = Selector {
            subject,
            ancestors: combinators.into_iter().zip(compounds).collect(),
            pseudo: self.pseudo,
            specificity: self.specificity,
            unsupported: self.unsupported,
        };
        Ok((selector, self.nests))
    }

    /// The combinator at the front, white space alone being the descendant one.
    fn combinator(&mut self) -> Option<Combinator> {
        let trimmed = trim(self.rest);
        let combinator = match trimmed.first() {
            Some(Component::Delim('>')) => Combinator::Child,
            Some(Component::Delim('+' | '~')) => Combinator::Sibling,
            _ if self.rest.first() == Some(&Component::Space) => {
                self.rest = trimmed;
                return Some(Combinator::Descendant);
            }
            _ => return None,
        };
        self.rest = trim(&trimmed[1..]);
        Some(combinator)
    }

    fn count(&mut self, (ids, classes, types): Specificity) {
        self.specificity.0 += ids;
        self.specificity.1 += classes;
        self.specificity.2 += types;
    }

    /// `&`: what the parent rule selects, or the root element outside any rule.
    fn nesting(&mut self) -> Simple {
        self.nests = true;
        match self.parent {
            Some(parent) => {
                self.count(highest(parent));
                Simple::Any(Arc::clone(parent))
            }
            None => Simple::Root,
        }
    }

    fn compound(&mut self) -> Result<Vec<Simple>, Reject> {
        let mut simples = Vec::new();
        loop {
            let ended = self.pseudo.is_some() || self.unsupported == Some(OTHER_PSEUDO_ELEMENT);
            let (simple, used) = match self.rest {
                [] | [Component::Space | Component::Delim('>' | '+' | '~'), ..] => break,
                [Component::Colon, Component::Colon, name, ..] => {
                    if ended {
                        return Err(Reject::Invalid);
                    }
                    (self.pseudo_element(name)?, 3)
                }
                [Component::Colon, Component::Ident(name), ..]
                    if matches!(name.to_ascii_lowercase().as_str(), "before" | "after") =>
                {
                    let name = &self.rest[1];
                    (self.pseudo_element(name)?, 2)
                }
                [Component::Colon, name, ..] => {
                    if ended {
                        self.unsupported = Some("states of a pseudo-element");
                    }
                    (self.pseudo_class(name)?, 2)
                }
                _ if ended => return Err(Reject::Invalid),
                [Component::Delim('&'), ..] => (Some(self.nesting()), 1),
                [Component::Delim('*'), ..] if simples.is_empty() => (Some(Simple::Universal), 1),
                [Component::Ident(name), ..] if simples.is_empty() => {
                    self.count((0, 0, 1));
                    (Some(Simple::Type(name.to_ascii_lowercase())), 1)
                }
                [Component::Hash(name), ..] => {
                    self.count((1, 0, 0));
                    (Some(Simple::Id(name.clone())), 1)
                }
                [Component::Delim('.'), Component::Ident(name), ..] => {
                    self.count((0, 1, 0));
                    (Some(Simple::Class(name.clone())), 2)
                }
                [Component::Block(Bracket::Square, items), ..] => {
                    self.count((0, 1, 0));
                    (Some(attribute(items)?), 1)
                }
                _ => return Err(Reject::Invalid),
            };
            // A pseudo-element alone selects from every element.
            simples.push(simple.unwrap_or(Simple::Universal));
            self.rest = &self.rest[used..];
        }
        if simples.is_empty() {
            return Err(Reject::Invalid);
        }
        Ok(simples)
    }

    fn pseudo_element(&mut self, name: &Component) -> Result<Option<Simple>, Reject> {
        let (Component::Ident(name) | Component::Function(name, _)) = name else {
            return Err(Reject::Invalid);
        };
        self.count((0, 0, 1));
        match name.to_ascii_lowercase().as_str() {
            "before" => self.pseudo = Some(Pseudo::Before),
            "after" => self.pseudo = Some(Pseudo::After),
            "backdrop"
            | "cue"
            | "file-selector-button"
            | "first-letter"
            | "first-line"
            | "highlight"
            | "marker"
            | "part"
            | "placeholder"
            | "selection"
            | "slotted"
            | "details-content"
            | "view-transition" => {
                self.unsupported = Some(OTHER_PSEUDO_ELEMENT);
            }
            name if name.starts_with("-webkit-") => self.unsupported = Some(OTHER_PSEUDO_ELEMENT),
            _ => return Err(Reject::Invalid),
        }
        Ok(None)
    }

    fn pseudo_class(&mut self, name: &'a Component) -> Result<Option<Simple>, Reject> {
        let state = match name {
            Component::Function(name, args) => return self.functional(name, args).map(Some),
            Component::Ident(name) => match name.to_ascii_lowercase().as_str() {
                "root" => {
                    self.count((0, 1, 0));
                    return Ok(Some(Simple::Root));
                }
                "hover" => States::HOVER,
                "active" => States::ACTIVE,
                "focus" | "focus-visible" => States::FOCUS,
                "focus-within" => States::FOCUS.union(States::FOCUS_WITHIN),
                "disabled" => States::DISABLED,
                "checked" => States::SELECTED,
                "any-link" | "autofill" | "empty" | "enabled" | "first-child" | "first-of-type"
                | "fullscreen" | "in-range" | "indeterminate" | "invalid" | "last-child"
                | "last-of-type" | "link" | "modal" | "only-child" | "only-of-type" | "open"
                | "optional" | "out-of-range" | "placeholder-shown" | "popover-open"
                | "read-only" | "read-write" | "required" | "scope" | "target" | "user-invalid"
                | "user-valid" | "valid" | "visited" | "default" | "defined" => {
                    return Ok(Some(self.unanswerable()));
                }
                _ => return Err(Reject::Invalid),
            },
            _ => return Err(Reject::Invalid),
        };
        self.count((0, 1, 0));
        Ok(Some(Simple::State(state)))
    }

    fn unanswerable(&mut self) -> Simple {
        self.count((0, 1, 0));
        self.unsupported = Some("this pseudo-class");
        Simple::Unanswerable
    }

    fn functional(&mut self, name: &str, args: &'a [Component]) -> Result<Simple, Reject> {
        let mut read = |item: &'a [Component]| {
            let (selector, nests) = Reader::new(item, self.parent).selector(false)?;
            self.nests |= nests;
            match selector.pseudo {
                Some(_) => Err(Reject::Invalid),
                None => Ok(selector),
            }
        };
        match name.to_ascii_lowercase().as_str() {
            "not" => {
                let list: Arc<[Selector]> =
                    split_commas(args).map(read).collect::<Result<_, _>>()?;
                // Negating something that cannot be answered would match everywhere.
                if let Some(reason) = list.iter().find_map(|selector| selector.unsupported) {
                    self.unsupported = Some(reason);
                }
                self.count(highest(&list));
                Ok(Simple::Not(list))
            }
            kind @ ("is" | "where" | "matches" | "-webkit-any") => {
                // These lists forgive: an invalid entry drops out alone.
                let list: Arc<[Selector]> = split_commas(args)
                    .filter_map(|item| read(item).ok())
                    .collect();
                if kind != "where" {
                    self.count(highest(&list));
                }
                Ok(Simple::Any(list))
            }
            "has" | "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type"
            | "lang" | "dir" | "host" | "host-context" | "state" => Ok(self.unanswerable()),
            _ => Err(Reject::Invalid),
        }
    }
}

const OTHER_PSEUDO_ELEMENT: &str = "this pseudo-element";

fn attribute(items: &[Component]) -> Result<Simple, Reject> {
    let [Component::Ident(name), rest @ ..] = trim(items) else {
        return Err(Reject::Invalid);
    };
    let (operator, rest) = match trim(rest) {
        [] => (Operator::Exists, None),
        [Component::Delim('='), rest @ ..] => (Operator::Equals, Some(rest)),
        [Component::Delim(kind), Component::Delim('='), rest @ ..] => {
            let operator = match kind {
                '~' => Operator::Word,
                '^' => Operator::Prefix,
                '$' => Operator::Suffix,
                '*' => Operator::Substring,
                '|' => Operator::Language,
                _ => return Err(Reject::Invalid),
            };
            (operator, Some(rest))
        }
        _ => return Err(Reject::Invalid),
    };
    let (value, ignore_case) = match rest.map(trim) {
        None => (String::new(), false),
        Some([Component::Ident(value) | Component::Str(value), flag @ ..]) => {
            let ignore_case = match trim(flag) {
                [] => false,
                [flag] if flag.is_ident("s") => false,
                [flag] if flag.is_ident("i") => true,
                _ => return Err(Reject::Invalid),
            };
            (value.clone(), ignore_case)
        }
        Some(_) => return Err(Reject::Invalid),
    };
    Ok(Simple::Attribute {
        name: name.to_ascii_lowercase(),
        operator,
        value,
        ignore_case,
    })
}

fn attribute_matches(actual: &str, operator: Operator, value: &str, ignore_case: bool) -> bool {
    if ignore_case {
        let (actual, value) = (actual.to_ascii_lowercase(), value.to_ascii_lowercase());
        return attribute_matches(&actual, operator, &value, false);
    }
    match operator {
        Operator::Exists => true,
        Operator::Equals => actual == value,
        Operator::Language => actual
            .strip_prefix(value)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('-')),
        _ if value.is_empty() => false,
        Operator::Word => actual.split_ascii_whitespace().any(|word| word == value),
        Operator::Prefix => actual.starts_with(value),
        Operator::Suffix => actual.ends_with(value),
        Operator::Substring => actual.contains(value),
    }
}

/// Matches selectors, counting the work: nested `&` can multiply it without bound.
pub struct Matcher {
    steps: Cell<u32>,
}

impl Matcher {
    pub const fn new(steps: u32) -> Self {
        Self {
            steps: Cell::new(steps),
        }
    }

    /// Whether the budget ran out, which makes every later answer "no".
    pub const fn exhausted(&self) -> bool {
        self.steps.get() == 0
    }

    /// Whether `selector` selects the last element of `path`, whose first is the root. The
    /// caller compares the pseudo-element.
    pub fn matches(&self, selector: &Selector, path: &[Element]) -> bool {
        selector.unsupported.is_none()
            && self.compound(&selector.subject, path)
            && self.ancestors(&selector.ancestors, &path[..path.len() - 1])
    }

    fn ancestors(&self, ancestors: &[(Combinator, Vec<Simple>)], path: &[Element]) -> bool {
        let Some(((combinator, compound), rest)) = ancestors.split_first() else {
            return true;
        };
        let candidates = match combinator {
            Combinator::Descendant => path.len(),
            Combinator::Child => path.len().min(1),
            Combinator::Sibling => 0,
        };
        (0..candidates).any(|skipped| {
            let path = &path[..path.len() - skipped];
            self.compound(compound, path) && self.ancestors(rest, &path[..path.len() - 1])
        })
    }

    fn compound(&self, compound: &[Simple], path: &[Element]) -> bool {
        let Some(element) = path.last() else {
            return false;
        };
        compound.iter().all(|simple| {
            let Some(left) = self.steps.get().checked_sub(1) else {
                return false;
            };
            self.steps.set(left);
            match simple {
                Simple::Universal => true,
                Simple::Type(name) => element.tag() == name,
                Simple::Id(name) => element.attribute("id").as_deref() == Some(name),
                Simple::Class(name) => element.classes().any(|class| class == name),
                Simple::Attribute {
                    name,
                    operator,
                    value,
                    ignore_case,
                } => element.attribute(name).is_some_and(|actual| {
                    attribute_matches(&actual, *operator, value, *ignore_case)
                }),
                Simple::Root => path.len() == 1,
                Simple::State(states) => element.states.intersects(*states),
                Simple::Any(list) => list
                    .iter()
                    .any(|selector| selector.pseudo.is_none() && self.matches(selector, path)),
                Simple::Not(list) => !list.iter().any(|selector| self.matches(selector, path)),
                Simple::Unanswerable => false,
            }
        })
    }
}

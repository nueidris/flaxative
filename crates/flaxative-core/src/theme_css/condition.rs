//! `@media` and `@container` conditions, answered "yes", "no" or "cannot tell".

use super::syntax::{Bracket, Component, split_commas, trim};
use super::value::{Units, pixels};

/// What `@media` can ask about.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Media {
    /// The window's size in logical pixels.
    pub viewport: (f32, f32),
    pub reduced_motion: bool,
    pub dark: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    /// Any of the queries has to hold.
    Media(Vec<Query<MediaTest>>),
    Container {
        name: Option<String>,
        query: Query<StyleTest>,
    },
}

impl Condition {
    /// Whether no `@media` test on the size of the window tells the two sizes apart.
    pub fn same_in(&self, one: (f32, f32), other: (f32, f32)) -> bool {
        let Self::Media(queries) = self else {
            return true;
        };
        let [one, other] = [one, other].map(|viewport| Media {
            viewport,
            reduced_motion: false,
            dark: false,
        });
        let mut same = true;
        for query in queries {
            query.each(&mut |test| same &= test.holds(&one) == test.holds(&other));
        }
        same
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Query<T> {
    Test(T),
    Not(Box<Self>),
    All(Vec<Self>),
    Any(Vec<Self>),
    /// Something this engine does not know: the condition around it does not hold.
    Unknown,
}

impl<T> Query<T> {
    /// Three-valued, so that "not unknown" stays unknown.
    pub fn evaluate(&self, test: &impl Fn(&T) -> Option<bool>) -> Option<bool> {
        match self {
            Self::Test(leaf) => test(leaf),
            Self::Not(query) => query.evaluate(test).map(|holds| !holds),
            Self::All(queries) => join(queries.iter().map(|q| q.evaluate(test)), false),
            Self::Any(queries) => join(queries.iter().map(|q| q.evaluate(test)), true),
            Self::Unknown => None,
        }
    }

    pub fn each<'a>(&'a self, found: &mut impl FnMut(&'a T)) {
        match self {
            Self::Test(leaf) => found(leaf),
            Self::Not(query) => query.each(found),
            Self::All(queries) | Self::Any(queries) => {
                for query in queries {
                    query.each(found);
                }
            }
            Self::Unknown => {}
        }
    }

    pub fn is_known(&self) -> bool {
        match self {
            Self::Test(_) => true,
            Self::Not(query) => query.is_known(),
            Self::All(queries) | Self::Any(queries) => queries.iter().all(Self::is_known),
            Self::Unknown => false,
        }
    }
}

/// `decisive` settles the answer alone; otherwise one unknown makes it unknown.
fn join(answers: impl Iterator<Item = Option<bool>>, decisive: bool) -> Option<bool> {
    let mut joined = Some(!decisive);
    for answer in answers {
        match answer {
            Some(answer) if answer == decisive => return Some(decisive),
            Some(_) => {}
            None => joined = None,
        }
    }
    joined
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MediaTest {
    Always(bool),
    Width { min: f32, max: f32 },
    Height { min: f32, max: f32 },
    ReducedMotion(bool),
    Dark(bool),
}

impl MediaTest {
    pub fn holds(self, media: &Media) -> bool {
        match self {
            Self::Always(answer) => answer,
            Self::Width { min, max } => (min..=max).contains(&media.viewport.0),
            Self::Height { min, max } => (min..=max).contains(&media.viewport.1),
            Self::ReducedMotion(wanted) => media.reduced_motion == wanted,
            Self::Dark(wanted) => media.dark == wanted,
        }
    }
}

/// `style(--name)` or `style(--name: value)`.
#[derive(Debug, Clone, PartialEq)]
pub struct StyleTest {
    pub name: String,
    pub value: Option<Vec<Component>>,
}

pub fn media(prelude: &[Component]) -> Condition {
    let queries = split_commas(prelude).map(media_query).collect();
    Condition::Media(queries)
}

pub fn container(prelude: &[Component]) -> Condition {
    let prelude = trim(prelude);
    let (name, query) = match prelude {
        [Component::Ident(name), rest @ ..] if !name.eq_ignore_ascii_case("not") => {
            (Some(name.clone()), rest)
        }
        _ => (None, prelude),
    };
    Condition::Container {
        name,
        query: query_of(query, &container_test),
    }
}

/// Reads `not X`, `X and Y …` or `X or Y …`, where each term is a group or a `leaf`.
fn query_of<T>(items: &[Component], leaf: &impl Fn(&Component) -> Option<Query<T>>) -> Query<T> {
    let words: Vec<&Component> = items
        .iter()
        .filter(|item| **item != Component::Space)
        .collect();
    let term = |word: &Component| {
        leaf(word).unwrap_or_else(|| match word {
            Component::Block(Bracket::Round, inner) => query_of(inner, leaf),
            _ => Query::Unknown,
        })
    };
    match words[..] {
        [only] => term(only),
        [not, only] if not.is_ident("not") => Query::Not(Box::new(term(only))),
        [first, ref rest @ ..] if rest.len() % 2 == 0 && !rest.is_empty() => {
            let joined_by = |name| rest.iter().step_by(2).all(|word| word.is_ident(name));
            let terms = || {
                std::iter::once(first)
                    .chain(rest.iter().copied().skip(1).step_by(2))
                    .map(term)
                    .collect()
            };
            if joined_by("and") {
                Query::All(terms())
            } else if joined_by("or") {
                Query::Any(terms())
            } else {
                Query::Unknown
            }
        }
        _ => Query::Unknown,
    }
}

fn container_test(word: &Component) -> Option<Query<StyleTest>> {
    match word {
        Component::Function(name, args) if name.eq_ignore_ascii_case("style") => {
            Some(style_test(args).unwrap_or_else(|| {
                query_of(args, &|word| match word {
                    Component::Block(Bracket::Round, inner) => style_test(inner),
                    _ => None,
                })
            }))
        }
        _ => None,
    }
}

fn style_test(items: &[Component]) -> Option<Query<StyleTest>> {
    let [Component::Ident(name), rest @ ..] = trim(items) else {
        return None;
    };
    let value = match trim(rest) {
        [] => None,
        [Component::Colon, value @ ..] => Some(trim(value).to_vec()),
        _ => return None,
    };
    Some(if name.starts_with("--") {
        Query::Test(StyleTest {
            name: name.clone(),
            value,
        })
    } else {
        // Queries on ordinary properties: no browser this theme format targets has them.
        Query::Unknown
    })
}

fn media_query(items: &[Component]) -> Query<MediaTest> {
    let (negated, rest) = match items {
        [not, Component::Space, rest @ ..]
            if not.is_ident("not") && matches!(rest, [Component::Ident(_), ..]) =>
        {
            (true, rest)
        }
        [only, Component::Space, rest @ ..] if only.is_ident("only") => (false, rest),
        _ => (false, items),
    };
    let [Component::Ident(kind), conditions @ ..] = rest else {
        return query_of(rest, &media_test);
    };
    if kind.eq_ignore_ascii_case("not") {
        return query_of(rest, &media_test);
    }
    let kind = Query::Test(MediaTest::Always(matches!(
        kind.to_ascii_lowercase().as_str(),
        "all" | "screen"
    )));
    let query = match trim(conditions) {
        [] => kind,
        [and, rest @ ..] if and.is_ident("and") => {
            Query::All(vec![kind, query_of(rest, &media_test)])
        }
        _ => Query::Unknown,
    };
    if negated {
        Query::Not(Box::new(query))
    } else {
        query
    }
}

fn media_test(word: &Component) -> Option<Query<MediaTest>> {
    let Component::Block(Bracket::Round, inner) = word else {
        return None;
    };
    let inner = trim(inner);
    match inner {
        [Component::Ident(name)] => Some(match name.to_ascii_lowercase().as_str() {
            "width" | "height" | "color" | "hover" => Query::Test(MediaTest::Always(true)),
            "prefers-reduced-motion" => Query::Test(MediaTest::ReducedMotion(true)),
            _ => Query::Unknown,
        }),
        [Component::Ident(name), rest @ ..] if trim(rest).first() == Some(&Component::Colon) => {
            Some(
                media_feature(&name.to_ascii_lowercase(), &trim(rest)[1..])
                    .map_or(Query::Unknown, Query::Test),
            )
        }
        _ if inner
            .iter()
            .any(|i| matches!(i, Component::Delim('<' | '>' | '='))) =>
        {
            Some(media_range(inner).unwrap_or(Query::Unknown))
        }
        _ => None,
    }
}

fn media_feature(name: &str, value: &[Component]) -> Option<MediaTest> {
    let value = trim(value);
    let px = || pixels(value, &Units::default()).ok();
    let is = |keyword| matches!(value, [item] if item.is_ident(keyword));
    Some(match name {
        "min-width" => MediaTest::Width {
            min: px()?,
            max: f32::INFINITY,
        },
        "max-width" => MediaTest::Width {
            min: 0.0,
            max: px()?,
        },
        "width" => MediaTest::Width {
            min: px()?,
            max: px()?,
        },
        "min-height" => MediaTest::Height {
            min: px()?,
            max: f32::INFINITY,
        },
        "max-height" => MediaTest::Height {
            min: 0.0,
            max: px()?,
        },
        "prefers-reduced-motion" if is("reduce") => MediaTest::ReducedMotion(true),
        "prefers-reduced-motion" if is("no-preference") => MediaTest::ReducedMotion(false),
        "prefers-color-scheme" if is("dark") => MediaTest::Dark(true),
        "prefers-color-scheme" if is("light") => MediaTest::Dark(false),
        // A desktop with a mouse.
        "hover" | "any-hover" => MediaTest::Always(is("hover")),
        "pointer" | "any-pointer" => MediaTest::Always(is("fine")),
        _ => return None,
    })
}

/// `width >= 650px`, `650px <= width` or `400px <= width < 650px`.
fn media_range(items: &[Component]) -> Option<Query<MediaTest>> {
    #[derive(Clone, Copy)]
    struct Comparison {
        less: bool,
        inclusive: bool,
    }
    let mut operands: Vec<&[Component]> = Vec::new();
    let mut comparisons = Vec::new();
    let mut rest = items;
    while let Some(at) = rest
        .iter()
        .position(|item| matches!(item, Component::Delim('<' | '>')))
    {
        let less = rest[at] == Component::Delim('<');
        let inclusive = rest.get(at + 1) == Some(&Component::Delim('='));
        operands.push(trim(&rest[..at]));
        comparisons.push(Comparison { less, inclusive });
        rest = &rest[at + 1 + usize::from(inclusive)..];
    }
    operands.push(trim(rest));

    let feature = |items: &[Component]| match items {
        [item] if item.is_ident("width") => Some(true),
        [item] if item.is_ident("height") => Some(false),
        _ => None,
    };
    let at = operands.iter().position(|items| feature(items).is_some())?;
    let wide = feature(operands[at])?;
    let bound = |items: &[Component]| pixels(items, &Units::default()).ok();
    // The next representable size, for the comparisons that leave their bound out.
    let test = |value: f32, below: bool, inclusive: bool| {
        let (min, max) = match (below, inclusive) {
            (true, true) => (0.0, value),
            (true, false) => (0.0, value.next_down()),
            (false, true) => (value, f32::INFINITY),
            (false, false) => (value.next_up(), f32::INFINITY),
        };
        Query::Test(if wide {
            MediaTest::Width { min, max }
        } else {
            MediaTest::Height { min, max }
        })
    };
    let mut tests = Vec::new();
    match (at, &operands[..], &comparisons[..]) {
        (0, [_, value], [c]) => tests.push(test(bound(value)?, c.less, c.inclusive)),
        (1, [value, _], [c]) => tests.push(test(bound(value)?, !c.less, c.inclusive)),
        (1, [low, _, high], [a, b]) if a.less == b.less => {
            tests.push(test(bound(low)?, !a.less, a.inclusive));
            tests.push(test(bound(high)?, b.less, b.inclusive));
        }
        _ => return None,
    }
    Some(Query::All(tests))
}

#[cfg(test)]
mod tests {
    use super::super::syntax::components;
    use super::*;

    fn holds(css: &str, width: f32) -> bool {
        let environment = Media {
            viewport: (width, 700.0),
            reduced_motion: false,
            dark: true,
        };
        let Condition::Media(queries) = media(&components(css).unwrap()) else {
            unreachable!()
        };
        queries
            .iter()
            .any(|query| query.evaluate(&|test| Some(test.holds(&environment))) == Some(true))
    }

    #[test]
    fn widths_compare_with_their_bounds_included() {
        assert!(holds("(min-width: 650px)", 650.0));
        assert!(!holds("(min-width: 650px)", 649.0));
        assert!(holds("(max-width: 40rem)", 640.0));
        assert!(holds("(width >= 650px)", 650.0));
        assert!(!holds("(width > 650px)", 650.0));
        assert!(holds("(400px <= width < 650px)", 649.0));
        assert!(!holds("(400px <= width < 650px)", 650.0));
    }

    #[test]
    fn queries_combine() {
        assert!(holds("screen and (min-width: 1px)", 10.0));
        assert!(!holds("print, (min-width: 100px)", 10.0));
        assert!(holds("print, (max-width: 100px)", 10.0));
        assert!(holds("not print", 10.0));
        assert!(holds(
            "(min-width: 1px) and (prefers-color-scheme: dark)",
            10.0
        ));
        assert!(holds("not (prefers-reduced-motion: reduce)", 10.0));
    }

    #[test]
    fn the_unknown_never_holds() {
        assert!(!holds("(made-up: 1)", 10.0));
        assert!(!holds("not (made-up: 1)", 10.0));
        assert!(holds("(made-up: 1) or (min-width: 1px)", 10.0));
    }
}

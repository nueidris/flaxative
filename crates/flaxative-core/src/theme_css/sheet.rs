//! Component values to rules: nesting flattened, at-rules sorted out, problems noted.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use super::condition::{self, Condition, Query};
use super::registered::Registration;
use super::report::{Issue, Status};
use super::selector::{Selector, selectors};
use super::syntax::{Bracket, Component, components, split_commas, split_spaces, text, trim};
use super::value::Reject;
use super::{MAX_SOURCE, ThemeCssError};

#[derive(Debug, Clone, PartialEq)]
pub struct Declaration {
    /// In lower case, except for custom properties.
    pub name: String,
    pub value: Vec<Component>,
    pub important: bool,
}

impl Declaration {
    pub fn is_custom(&self) -> bool {
        self.name.starts_with("--")
    }
}

/// Declarations with one selector list. A rule with other rules inside is several of these.
#[derive(Debug, Clone)]
pub struct Rule {
    pub selectors: Arc<[Selector]>,
    /// The selector list as written, for the report.
    pub text: Arc<str>,
    pub conditions: Vec<Arc<Condition>>,
    pub declarations: Vec<Declaration>,
}

/// One `@font-face`: a family the theme brings along.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontFace {
    pub family: String,
    /// `font-weight` as written, empty when left out.
    pub weight: String,
    /// The addresses in order of preference. Nothing is loaded from them here.
    pub sources: Vec<String>,
}

/// The offsets from 0 to 1 and what each sets, in order.
pub type Keyframes = Vec<(f32, Vec<Declaration>)>;

#[derive(Debug, Clone, Default)]
pub struct Sheet {
    pub rules: Vec<Rule>,
    pub registrations: HashMap<String, Registration>,
    pub keyframes: BTreeMap<String, Keyframes>,
    pub fonts: Vec<FontFace>,
    pub imports: Vec<String>,
    pub issues: Vec<Issue>,
}

impl Sheet {
    pub fn parse(source: &str) -> Result<Self, ThemeCssError> {
        if source.len() > MAX_SOURCE {
            return Err(ThemeCssError::TooLarge);
        }
        let source = source.strip_prefix('\u{feff}').unwrap_or(source);
        let mut sheet = Self::default();
        sheet.block(&components(source)?, &Context::default());
        Ok(sheet)
    }

    fn block(&mut self, mut items: &[Component], context: &Context) {
        let mut pending = Vec::new();
        while let Some(first) = items.first() {
            match first {
                Component::Space | Component::Semicolon => items = &items[1..],
                Component::AtKeyword(name) => {
                    let (prelude, body, rest) = statement(&items[1..], true);
                    items = rest;
                    if matches!(name.as_str(), "media" | "container") {
                        self.flush(&mut pending, context);
                    }
                    self.at_rule(name, trim(prelude), body, context);
                }
                _ => {
                    if context.style.is_some()
                        && let Some((declaration, rest)) = declaration(items)
                    {
                        items = rest;
                        match declaration {
                            Ok(declaration) => pending.push(declaration),
                            Err(written) => self.issues.push(Issue::invalid(
                                context.text(),
                                &written,
                                "not a declaration",
                            )),
                        }
                        continue;
                    }
                    let (prelude, body, rest) = statement(items, context.style.is_some());
                    items = rest;
                    self.flush(&mut pending, context);
                    self.rule(trim(prelude), body, context);
                }
            }
        }
        self.flush(&mut pending, context);
    }

    /// Ends a run of declarations, so that what follows a nested rule also cascades after it.
    fn flush(&mut self, pending: &mut Vec<Declaration>, context: &Context) {
        let Some(style) = context.style.as_ref().filter(|_| !pending.is_empty()) else {
            return;
        };
        self.rules.push(Rule {
            selectors: Arc::clone(&style.selectors),
            text: Arc::clone(&style.text),
            conditions: context.conditions.clone(),
            declarations: std::mem::take(pending),
        });
    }

    fn rule(&mut self, prelude: &[Component], body: Option<&[Component]>, context: &Context) {
        let written = text(prelude);
        let Some(body) = body else {
            self.issues
                .push(Issue::invalid(&written, "", "a selector without a block"));
            return;
        };
        let parent = context.style.as_ref().map(|style| &style.selectors);
        match selectors(prelude, parent) {
            Ok(selectors) => {
                let context = Context {
                    style: Some(Style {
                        selectors,
                        text: written.into(),
                    }),
                    conditions: context.conditions.clone(),
                };
                self.block(body, &context);
            }
            Err(Reject::Invalid) => {
                self.issues
                    .push(Issue::invalid(&written, "", "not a selector"));
            }
            Err(Reject::Unsupported(what)) => {
                self.issues
                    .push(Issue::new(&written, "", Status::Unsupported, what));
            }
        }
    }

    fn at_rule(
        &mut self,
        name: &str,
        prelude: &[Component],
        body: Option<&[Component]>,
        context: &Context,
    ) {
        let at = format!("@{name}");
        match (name, body) {
            ("charset", None) => {}
            ("import", None) => match prelude {
                [Component::Url(address) | Component::Str(address), ..]
                    if context.is_top() && self.rules.is_empty() =>
                {
                    self.imports.push(address.clone());
                }
                _ => self.issues.push(Issue::invalid(
                    &at,
                    "",
                    "an import has to come before every rule",
                )),
            },
            ("media", Some(body)) => {
                let condition = condition::media(prelude);
                if let Condition::Media(queries) = &condition {
                    self.note_unknown(&at, prelude, queries.iter().all(Query::is_known));
                }
                self.block(body, &context.with(condition));
            }
            ("container", Some(body)) => {
                let condition = condition::container(prelude);
                if let Condition::Container { query, .. } = &condition {
                    self.note_unknown(&at, prelude, query.is_known());
                }
                self.block(body, &context.with(condition));
            }
            // These may sit inside a condition, which is not asked: they only add definitions.
            ("property", Some(body)) if context.style.is_none() => self.property(prelude, body),
            ("font-face", Some(body)) if context.style.is_none() => self.font_face(body),
            ("keyframes" | "-webkit-keyframes", Some(body)) if context.style.is_none() => {
                self.keyframes(prelude, body);
            }
            ("media" | "container" | "property" | "font-face" | "keyframes" | "import", _) => {
                self.issues
                    .push(Issue::invalid(&at, "", "misplaced or incomplete"));
            }
            _ => self
                .issues
                .push(Issue::new(&at, "", Status::Unsupported, "this at-rule")),
        }
    }

    fn note_unknown(&mut self, at: &str, prelude: &[Component], known: bool) {
        if !known {
            let written = format!("{at} {}", text(prelude));
            self.issues.push(Issue::new(
                &written,
                "",
                Status::Unsupported,
                "this condition",
            ));
        }
    }

    fn property(&mut self, prelude: &[Component], body: &[Component]) {
        let written = format!("@property {}", text(prelude));
        let descriptors = declarations(body);
        let descriptor = |name| {
            descriptors
                .iter()
                .rfind(|declaration| declaration.name == name)
                .map(|declaration| declaration.value.as_slice())
        };
        let registration = Registration::new(
            descriptor("syntax"),
            descriptor("inherits"),
            descriptor("initial-value"),
        );
        match (prelude, registration) {
            ([Component::Ident(name)], Some(registration)) if name.starts_with("--") => {
                self.registrations.insert(name.clone(), registration);
            }
            _ => self.issues.push(Issue::invalid(
                &written,
                "",
                "the descriptors do not fit together, so a browser drops the rule",
            )),
        }
    }

    fn font_face(&mut self, body: &[Component]) {
        let mut face = FontFace {
            family: String::new(),
            weight: String::new(),
            sources: Vec::new(),
        };
        for declaration in declarations(body) {
            match declaration.name.as_str() {
                "font-family" => {
                    if let Some(family) = families(&declaration.value).into_iter().next() {
                        face.family = family;
                    }
                }
                "font-weight" => face.weight = text(&declaration.value),
                "src" => {
                    face.sources = split_commas(&declaration.value)
                        .filter_map(|source| match source.first() {
                            Some(Component::Url(address)) => Some(address.clone()),
                            _ => None,
                        })
                        .collect();
                }
                _ => {}
            }
        }
        if face.family.is_empty() || face.sources.is_empty() {
            self.issues.push(Issue::invalid(
                "@font-face",
                "",
                "needs a family and a source",
            ));
        } else {
            self.fonts.push(face);
        }
    }

    fn keyframes(&mut self, prelude: &[Component], body: &[Component]) {
        let [Component::Ident(name) | Component::Str(name)] = prelude else {
            self.issues
                .push(Issue::invalid("@keyframes", "", "needs a name"));
            return;
        };
        let mut frames = Keyframes::new();
        let mut items = trim(body);
        while !items.is_empty() {
            let (prelude, body, rest) = statement(items, false);
            items = trim(rest);
            let offsets: Option<Vec<f32>> = split_commas(prelude)
                .map(|offset| match offset {
                    [Component::Percentage(at)] if (0.0..=100.0).contains(at) => Some(at / 100.0),
                    [word] if word.is_ident("from") => Some(0.0),
                    [word] if word.is_ident("to") => Some(1.0),
                    _ => None,
                })
                .collect();
            let (Some(offsets), Some(body)) = (offsets, body) else {
                self.issues.push(Issue::invalid(
                    &format!("@keyframes {name}"),
                    &text(prelude),
                    "not a keyframe",
                ));
                continue;
            };
            let declarations = declarations(body);
            frames.extend(offsets.into_iter().map(|at| (at, declarations.clone())));
        }
        frames.sort_by(|(a, _), (b, _)| a.total_cmp(b));
        self.keyframes.insert(name.clone(), frames);
    }
}

#[derive(Default)]
struct Context {
    style: Option<Style>,
    conditions: Vec<Arc<Condition>>,
}

struct Style {
    selectors: Arc<[Selector]>,
    text: Arc<str>,
}

impl Context {
    fn is_top(&self) -> bool {
        self.style.is_none() && self.conditions.is_empty()
    }

    fn text(&self) -> &str {
        self.style.as_ref().map_or("", |style| &style.text)
    }

    fn with(&self, condition: Condition) -> Self {
        let mut conditions = self.conditions.clone();
        conditions.push(Arc::new(condition));
        Self {
            style: self.style.as_ref().map(|style| Style {
                selectors: Arc::clone(&style.selectors),
                text: Arc::clone(&style.text),
            }),
            conditions,
        }
    }
}

/// Splits off one statement: what comes before its block, the block, and the rest. With
/// `semicolon`, a `;` ends a statement that has no block.
fn statement(
    items: &[Component],
    semicolon: bool,
) -> (&[Component], Option<&[Component]>, &[Component]) {
    for (at, item) in items.iter().enumerate() {
        match item {
            Component::Block(Bracket::Curly, body) => {
                return (&items[..at], Some(body), &items[at + 1..]);
            }
            Component::Semicolon if semicolon => return (&items[..at], None, &items[at + 1..]),
            _ => {}
        }
    }
    (items, None, &[])
}

/// Splits off a declaration, or `None` when the items start a nested rule instead. The error
/// is the text of a declaration nobody can use.
fn declaration(items: &[Component]) -> Option<(Result<Declaration, String>, &[Component])> {
    let [Component::Ident(name), after @ ..] = items else {
        return None;
    };
    let [Component::Colon, after @ ..] = (match after {
        [Component::Space, after @ ..] => after,
        after => after,
    }) else {
        return None;
    };
    let custom = name.starts_with("--");
    let end = after.iter().position(|item| *item == Component::Semicolon);
    let (value, rest) = match end {
        Some(end) => (&after[..end], &after[end + 1..]),
        None => (after, &after[after.len()..]),
    };
    let has_block = |item| matches!(item, &Component::Block(Bracket::Curly, _));
    if !custom && value.iter().any(has_block) {
        return None;
    }
    let mut value = trim(value);
    let mut important = false;
    if let [before @ .., bang, word] = value
        && word.is_ident("important")
        && *bang == Component::Delim('!')
    {
        (value, important) = (trim(before), true);
    } else if let [before @ .., Component::Delim('!'), Component::Space, word] = value
        && word.is_ident("important")
    {
        (value, important) = (trim(before), true);
    }
    let usable = !value.contains(&Component::Bad)
        && !value.contains(&Component::Delim('!'))
        && (custom || !value.is_empty());
    if !usable {
        return Some((Err(format!("{name}: {}", text(value))), rest));
    }
    let declaration = Declaration {
        name: if custom {
            name.clone()
        } else {
            name.to_ascii_lowercase()
        },
        value: value.to_vec(),
        important,
    };
    Some((Ok(declaration), rest))
}

/// The declarations of a block that holds nothing else, such as a keyframe.
fn declarations(mut items: &[Component]) -> Vec<Declaration> {
    let mut found = Vec::new();
    while let Some(first) = items.first() {
        if matches!(first, Component::Space | Component::Semicolon) {
            items = &items[1..];
        } else if let Some((declaration, rest)) = declaration(items) {
            found.extend(declaration);
            items = rest;
        } else {
            (_, _, items) = statement(items, true);
        }
    }
    found
}

/// The names of a `font-family` list.
pub fn families(value: &[Component]) -> Vec<String> {
    split_commas(value)
        .filter_map(|family| match family {
            [Component::Str(name)] => Some(name.clone()),
            _ => split_spaces(family)
                .into_iter()
                .map(|word| match word {
                    [Component::Ident(word)] => Some(word.as_str()),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()
                .filter(|words| !words.is_empty())
                .map(|words| words.join(" ")),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(sheet: &Sheet) -> Vec<Vec<&str>> {
        let rules = sheet.rules.iter();
        rules
            .map(|rule| rule.declarations.iter().map(|d| d.name.as_str()).collect())
            .collect()
    }

    #[test]
    fn declarations_after_a_nested_rule_come_after_it() {
        let sheet = Sheet::parse("a { color: red; b:hover { top: 0 } left: 0 }").unwrap();
        assert_eq!(names(&sheet), [["color"], ["top"], ["left"]]);
        assert_eq!(&*sheet.rules[1].text, "b:hover");
        assert!(sheet.issues.is_empty());
    }

    #[test]
    fn important_is_split_from_the_value() {
        let sheet = Sheet::parse("a { --x: 1px!important; top: 0 ! IMPORTANT }").unwrap();
        for declaration in &sheet.rules[0].declarations {
            assert!(declaration.important);
            assert_eq!(declaration.value.len(), 1);
        }
    }

    #[test]
    fn an_invalid_rule_goes_alone() {
        let sheet = Sheet::parse("a, 5 { top: 0 } ; b { top 0; left: 0 } c { right: 0 }").unwrap();
        assert_eq!(names(&sheet), [["left"], ["right"]]);
        assert_eq!(sheet.issues.len(), 2);
    }

    #[test]
    fn at_rules_are_sorted_out() {
        let sheet = Sheet::parse(
            r#"
            @import "https://example.invalid/fonts.css";
            @font-face { font-family: 'Made Up'; font-weight: 600; src: url(a.woff2) format("woff2") }
            @property --on { syntax: "on | off"; inherits: true; initial-value: off }
            @property --bad { syntax: "on | off"; inherits: true; initial-value: left }
            @keyframes pop { from, 50% { opacity: 0 } to { opacity: 1 } }
            @media (min-width: 1px) { a { top: 0; @media print { left: 0 } } }
            @supports (top: 0) { a { top: 0 } }
            "#,
        )
        .unwrap();
        assert_eq!(sheet.imports, ["https://example.invalid/fonts.css"]);
        assert_eq!(sheet.fonts[0].family, "Made Up");
        assert_eq!(sheet.registrations.len(), 1);
        let offsets: Vec<f32> = sheet.keyframes["pop"].iter().map(|(at, _)| *at).collect();
        assert_eq!(offsets, [0.0, 0.5, 1.0]);
        let conditions: Vec<usize> = sheet.rules.iter().map(|r| r.conditions.len()).collect();
        assert_eq!(conditions, [1, 2]);
        assert_eq!(sheet.issues.len(), 2);
    }

    #[test]
    fn a_late_import_is_ignored() {
        let sheet = Sheet::parse("a { top: 0 } @import url(b.css);").unwrap();
        assert!(sheet.imports.is_empty());
        assert_eq!(sheet.issues[0].status, Status::Invalid);
    }

    #[test]
    fn a_large_file_is_refused() {
        let source = " ".repeat(MAX_SOURCE + 1);
        assert_eq!(Sheet::parse(&source).unwrap_err(), ThemeCssError::TooLarge);
    }
}

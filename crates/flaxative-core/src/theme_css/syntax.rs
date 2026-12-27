//! CSS text to a tree of component values (CSS Syntax 3), comments removed.

use std::fmt;

use super::ThemeCssError;

/// The deepest `{}`, `()` or `[]` nesting a theme may use.
const MAX_DEPTH: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bracket {
    Curly,
    Square,
    Round,
}

impl Bracket {
    const fn closer(self) -> char {
        match self {
            Self::Curly => '}',
            Self::Square => ']',
            Self::Round => ')',
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Component {
    Space,
    Ident(String),
    AtKeyword(String),
    Hash(String),
    Str(String),
    Url(String),
    Number(f32),
    Percentage(f32),
    Dimension(f32, String),
    Colon,
    Semicolon,
    Comma,
    Delim(char),
    Function(String, Vec<Component>),
    Block(Bracket, Vec<Component>),
    /// An unterminated string or a closer without its opener: whatever holds it is invalid.
    Bad,
}

impl Component {
    pub fn is_ident(&self, name: &str) -> bool {
        matches!(self, Self::Ident(ident) if ident.eq_ignore_ascii_case(name))
    }

    /// The number of components, itself and its children included.
    pub fn weight(&self) -> usize {
        match self {
            Self::Function(_, items) | Self::Block(_, items) => 1 + weight(items),
            _ => 1,
        }
    }
}

pub fn weight(items: &[Component]) -> usize {
    items.iter().map(Component::weight).sum()
}

/// `items` without the white space at either end.
pub fn trim(mut items: &[Component]) -> &[Component] {
    while let [Component::Space, rest @ ..] = items {
        items = rest;
    }
    while let [rest @ .., Component::Space] = items {
        items = rest;
    }
    items
}

/// The items between top-level commas, each trimmed.
pub fn split_commas(items: &[Component]) -> impl Iterator<Item = &[Component]> {
    items.split(|item| *item == Component::Comma).map(trim)
}

/// The items between top-level white space.
pub fn split_spaces(items: &[Component]) -> Vec<&[Component]> {
    items
        .split(|item| *item == Component::Space)
        .filter(|part| !part.is_empty())
        .collect()
}

impl fmt::Display for Component {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Space => f.write_str(" "),
            Self::Ident(name) => f.write_str(name),
            Self::AtKeyword(name) => write!(f, "@{name}"),
            Self::Hash(name) => write!(f, "#{name}"),
            Self::Str(text) => write!(f, "{text:?}"),
            // The address may be private, so it never reaches a report or a log.
            Self::Url(_) => f.write_str("url(…)"),
            Self::Number(value) => write!(f, "{value}"),
            Self::Percentage(value) => write!(f, "{value}%"),
            Self::Dimension(value, unit) => write!(f, "{value}{unit}"),
            Self::Colon => f.write_str(":"),
            Self::Semicolon => f.write_str(";"),
            Self::Comma => f.write_str(","),
            Self::Delim(delim) => write!(f, "{delim}"),
            Self::Function(name, items) => write!(f, "{name}({})", text(items)),
            Self::Block(bracket, items) => {
                let opener = match bracket {
                    Bracket::Curly => '{',
                    Bracket::Square => '[',
                    Bracket::Round => '(',
                };
                write!(f, "{opener}{}{}", text(items), bracket.closer())
            }
            Self::Bad => f.write_str("\u{fffd}"),
        }
    }
}

/// `items` as CSS, for reports. Addresses are left out.
pub fn text(items: &[Component]) -> String {
    trim(items).iter().map(ToString::to_string).collect()
}

/// Parses `source` into component values. As in a browser, everything still open at the end
/// is closed there.
pub fn components(source: &str) -> Result<Vec<Component>, ThemeCssError> {
    let lexer = Lexer { rest: source };
    let mut open: Vec<(Opener, Vec<Component>)> = Vec::new();
    let mut items = Vec::new();
    for lexeme in lexer {
        match lexeme {
            Lexeme::Leaf(Component::Space) if items.last() == Some(&Component::Space) => {}
            Lexeme::Leaf(component) => items.push(component),
            Lexeme::Open(opener) => {
                if open.len() == MAX_DEPTH {
                    return Err(ThemeCssError::TooDeep);
                }
                open.push((opener, std::mem::take(&mut items)));
            }
            Lexeme::Close(closer) => match open.pop() {
                Some((opener, outer)) if opener.closer() == closer => {
                    let inner = std::mem::replace(&mut items, outer);
                    items.push(opener.close(inner));
                }
                Some(unmatched) => {
                    open.push(unmatched);
                    items.push(Component::Bad);
                }
                None => items.push(Component::Bad),
            },
        }
    }
    while let Some((opener, outer)) = open.pop() {
        let inner = std::mem::replace(&mut items, outer);
        items.push(opener.close(inner));
    }
    Ok(items)
}

enum Opener {
    Function(String),
    Block(Bracket),
}

impl Opener {
    const fn closer(&self) -> char {
        match self {
            Self::Function(_) => ')',
            Self::Block(bracket) => bracket.closer(),
        }
    }

    fn close(self, items: Vec<Component>) -> Component {
        match self {
            Self::Function(name) if name.eq_ignore_ascii_case("url") => match trim(&items) {
                [Component::Str(address)] => Component::Url(address.clone()),
                _ => Component::Bad,
            },
            Self::Function(name) => Component::Function(name, items),
            Self::Block(bracket) => Component::Block(bracket, items),
        }
    }
}

enum Lexeme {
    Leaf(Component),
    Open(Opener),
    Close(char),
}

struct Lexer<'a> {
    rest: &'a str,
}

const fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || !c.is_ascii()
}

const fn is_name(c: char) -> bool {
    is_name_start(c) || c.is_ascii_digit() || c == '-'
}

impl Lexer<'_> {
    fn peek(&self, ahead: usize) -> Option<char> {
        self.rest.chars().nth(ahead)
    }

    fn bump(&mut self) -> Option<char> {
        let mut chars = self.rest.chars();
        let next = chars.next();
        self.rest = chars.as_str();
        next
    }

    fn skip_while(&mut self, accept: impl Fn(char) -> bool) {
        self.rest = self.rest.trim_start_matches(accept);
    }

    fn starts_escape(&self, ahead: usize) -> bool {
        self.peek(ahead) == Some('\\') && self.peek(ahead + 1).is_some_and(|c| c != '\n')
    }

    fn starts_ident(&self) -> bool {
        match self.peek(0) {
            Some('-') => {
                self.peek(1).is_some_and(|c| is_name_start(c) || c == '-') || self.starts_escape(1)
            }
            Some(c) => is_name_start(c) || self.starts_escape(0),
            None => false,
        }
    }

    fn starts_number(&self) -> bool {
        let digit = |ahead| self.peek(ahead).is_some_and(|c| c.is_ascii_digit());
        let unsigned = |ahead| digit(ahead) || (self.peek(ahead) == Some('.') && digit(ahead + 1));
        match self.peek(0) {
            Some('+' | '-') => unsigned(1),
            _ => unsigned(0),
        }
    }

    fn escape(&mut self) -> char {
        let digits = self
            .rest
            .chars()
            .take(6)
            .take_while(char::is_ascii_hexdigit)
            .count();
        if digits == 0 {
            return self.bump().unwrap_or(char::REPLACEMENT_CHARACTER);
        }
        let code = u32::from_str_radix(&self.rest[..digits], 16).unwrap_or_default();
        self.rest = &self.rest[digits..];
        if self.peek(0).is_some_and(|c| c.is_ascii_whitespace()) {
            self.bump();
        }
        char::from_u32(code)
            .filter(|c| *c != '\0')
            .unwrap_or(char::REPLACEMENT_CHARACTER)
    }

    fn name(&mut self) -> String {
        let mut name = String::new();
        loop {
            if self.starts_escape(0) {
                self.bump();
                name.push(self.escape());
            } else if let Some(c) = self.peek(0).filter(|c| is_name(*c)) {
                self.bump();
                name.push(c);
            } else {
                return name;
            }
        }
    }

    fn string(&mut self, quote: char) -> Component {
        let mut text = String::new();
        loop {
            match self.peek(0) {
                Some('\n') => return Component::Bad,
                Some('\\') => {
                    self.bump();
                    match self.peek(0) {
                        Some('\n') => {
                            self.bump();
                        }
                        Some(_) => text.push(self.escape()),
                        None => {}
                    }
                }
                Some(c) => {
                    self.bump();
                    if c == quote {
                        return Component::Str(text);
                    }
                    text.push(c);
                }
                None => return Component::Str(text),
            }
        }
    }

    fn number(&mut self) -> Component {
        let bytes = self.rest.as_bytes();
        let digits = |mut at: usize| {
            while bytes.get(at).is_some_and(u8::is_ascii_digit) {
                at += 1;
            }
            at
        };
        let mut end = digits(usize::from(matches!(bytes[0], b'+' | b'-')));
        if bytes.get(end) == Some(&b'.') && bytes.get(end + 1).is_some_and(u8::is_ascii_digit) {
            end = digits(end + 1);
        }
        if matches!(bytes.get(end), Some(b'e' | b'E')) {
            let exponent = end + 1 + usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
            if bytes.get(exponent).is_some_and(u8::is_ascii_digit) {
                end = digits(exponent);
            }
        }
        let value = self.rest[..end].parse().unwrap_or(0.0);
        self.rest = &self.rest[end..];
        if self.peek(0) == Some('%') {
            self.bump();
            Component::Percentage(value)
        } else if self.starts_ident() {
            Component::Dimension(value, self.name().to_ascii_lowercase())
        } else {
            Component::Number(value)
        }
    }

    /// The rest of `url(` when its address is not quoted.
    fn unquoted_url(&mut self) -> Component {
        let (address, rest) = self.rest.split_once(')').unwrap_or((self.rest, ""));
        self.rest = rest;
        let address = address.trim();
        if address.contains(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '(')) {
            Component::Bad
        } else {
            Component::Url(address.replace('\\', ""))
        }
    }

    fn ident_like(&mut self) -> Lexeme {
        let name = self.name();
        if self.peek(0) != Some('(') {
            return Lexeme::Leaf(Component::Ident(name));
        }
        self.bump();
        let quoted = self.rest.trim_start().starts_with(['"', '\'']);
        if name.eq_ignore_ascii_case("url") && !quoted {
            return Lexeme::Leaf(self.unquoted_url());
        }
        Lexeme::Open(Opener::Function(name))
    }
}

impl Iterator for Lexer<'_> {
    type Item = Lexeme;

    fn next(&mut self) -> Option<Lexeme> {
        while let Some(comment) = self.rest.strip_prefix("/*") {
            self.rest = comment.split_once("*/").map_or("", |(_, rest)| rest);
        }
        let first = self.peek(0)?;
        if self.starts_number() {
            return Some(Lexeme::Leaf(self.number()));
        }
        if self.starts_ident() {
            return Some(self.ident_like());
        }
        self.bump();
        let leaf = match first {
            c if c.is_ascii_whitespace() => {
                self.skip_while(|c| c.is_ascii_whitespace());
                Component::Space
            }
            '"' | '\'' => self.string(first),
            '#' if self.peek(0).is_some_and(is_name) || self.starts_escape(0) => {
                Component::Hash(self.name())
            }
            '@' if self.starts_ident() => Component::AtKeyword(self.name().to_ascii_lowercase()),
            ':' => Component::Colon,
            ';' => Component::Semicolon,
            ',' => Component::Comma,
            '{' => return Some(Lexeme::Open(Opener::Block(Bracket::Curly))),
            '[' => return Some(Lexeme::Open(Opener::Block(Bracket::Square))),
            '(' => return Some(Lexeme::Open(Opener::Block(Bracket::Round))),
            '}' | ']' | ')' => return Some(Lexeme::Close(first)),
            c => Component::Delim(c),
        };
        Some(Lexeme::Leaf(leaf))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_and_spaces_collapse() {
        let items = components("a /* x */  b").unwrap();
        assert_eq!(text(&items), "a b");
    }

    #[test]
    fn numbers_keep_their_unit_and_sign() {
        assert_eq!(
            components("-.5rem +2 1e2% 3px").unwrap(),
            [
                Component::Dimension(-0.5, "rem".into()),
                Component::Space,
                Component::Number(2.0),
                Component::Space,
                Component::Percentage(100.0),
                Component::Space,
                Component::Dimension(3.0, "px".into()),
            ]
        );
    }

    #[test]
    fn quoted_and_bare_addresses_are_the_same() {
        let address = [Component::Url("https://example.invalid/a.png".into())];
        assert_eq!(
            components("url( 'https://example.invalid/a.png' )").unwrap(),
            address
        );
        assert_eq!(
            components("url(https://example.invalid/a.png)").unwrap(),
            address
        );
    }

    #[test]
    fn escapes_are_decoded() {
        assert_eq!(
            components(r#""\2022  x" a\:b"#).unwrap(),
            [
                Component::Str("\u{2022} x".into()),
                Component::Space,
                Component::Ident("a:b".into()),
            ]
        );
    }

    #[test]
    fn the_end_of_the_file_closes_what_is_open() {
        assert_eq!(text(&components("a{b(c").unwrap()), "a{b(c)}");
    }

    #[test]
    fn a_stray_closer_does_not_close_the_block() {
        assert_eq!(text(&components("{a)b}").unwrap()), "{a\u{fffd}b}");
    }

    #[test]
    fn nesting_is_bounded() {
        assert_eq!(
            components(&"(".repeat(MAX_DEPTH + 1)),
            Err(ThemeCssError::TooDeep)
        );
    }
}

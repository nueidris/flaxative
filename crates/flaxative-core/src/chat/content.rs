//! Content conversion (Text chat spec §6.2 "Content conversion", Review Focus 2): a draft's
//! mention spans, typed `:name:` emoji and emoticons become the wire form the original sends.
//!
//! - Mention spans become `<@id>`, `<@&id>`, `<#id>`, `@everyone` / `@here`, custom emoji
//!   `<:name:id>` / `<a:name:id>`, Unicode emoji their characters.
//! - A typed `:name:` (or `:name::skin-tone-N:`) of a Unicode emoji becomes the characters;
//!   of a custom emoji the user can use here, its wire form; anything else stays as typed.
//! - With "Turn text smileys into emoji" on, an emoticon that stands alone (after the start
//!   or whitespace, before the end or a space) becomes its emoji
//!   (`fork:fluxer_app/src/features/messaging/utils/EmoticonConversionUtils.ts`).
//! - Nothing inside inline code, a code fence or a bare link is touched; no emoticon inside a
//!   Markdown link (`[text](url)`, `![alt](url)`) is converted (`findMarkdownLinkEnd`, #347).
//! - The result is trimmed; its length counts UTF-16 code units, as `String.length`.
//! - `allowed_mentions` is sent with a reply only, as `{replied_user}` following the "@ On"
//!   toggle (`buildMessageCreateRequest` / `shouldIncludeAllowedMentions`,
//!   `MessageRequestUtils.ts`).

use flaxative_emoji::{dataset, emoticon_at};
use fluxer_proto::models::{AllowedMentions, GuildEmoji};

use super::ChatCtx;
use super::autocomplete::{resolve_shortcode, usable_custom_emoji};
use super::composer::{Draft, MentionKind, MentionSpan};
use super::port::EmojiRef;
use crate::app::App;

/// A draft converted for sending.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WireContent {
    /// The message's `content`.
    pub content: String,
    pub allowed_mentions: Option<AllowedMentions>,
    /// Length in UTF-16 code units, as the original counts (`String.length`).
    pub length_utf16: usize,
}

/// What [`convert`] may use beyond the text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConvertRules {
    /// The custom emoji the user can use where the message goes.
    pub custom_emoji: Vec<GuildEmoji>,
    /// "Turn text smileys into emoji".
    pub convert_emoticons: bool,
}

/// The wire form of the draft's text (the inline edit's text while editing) and its
/// `allowed_mentions`, for the draft's channel.
#[must_use]
pub fn to_wire(draft: &Draft, app: &App) -> WireContent {
    let custom_emoji = ChatCtx::of(app)
        .map(|ctx| usable_custom_emoji(&ctx, &app.chat.expressions, draft.channel_id).1)
        .unwrap_or_default();
    let rules = ConvertRules {
        custom_emoji,
        convert_emoticons: app.chat.settings.convert_emoticons,
    };
    wire_with(draft, &rules)
}

pub(crate) fn wire_with(draft: &Draft, rules: &ConvertRules) -> WireContent {
    let (text, mentions) = match &draft.edit {
        Some(edit) => (edit.text.as_str(), edit.mentions.as_slice()),
        None => (draft.text.as_str(), draft.mentions.as_slice()),
    };
    let content = if draft.edit.as_ref().is_some_and(|edit| edit.literal) && mentions.is_empty() {
        text.to_owned()
    } else {
        convert(text, mentions, rules)
    };
    let allowed_mentions = match (&draft.edit, draft.reply) {
        (None, Some(reply)) => Some(reply.allowed_mentions()),
        _ => None,
    };
    WireContent {
        length_utf16: utf16_len(&content),
        content,
        allowed_mentions,
    }
}

/// Length in UTF-16 code units.
#[must_use]
pub fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The wire form of `text` with its mention `spans` (byte ranges into `text`; ones that do not
/// fit are ignored), trimmed.
#[must_use]
pub fn convert(text: &str, spans: &[MentionSpan], rules: &ConvertRules) -> String {
    let mut spans: Vec<&MentionSpan> = spans
        .iter()
        .filter(|span| {
            span.start < span.end
                && span.end <= text.len()
                && text.is_char_boundary(span.start)
                && text.is_char_boundary(span.end)
        })
        .collect();
    spans.sort_by_key(|span| span.start);

    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    // The end of the Markdown link being copied: no emoticon before it.
    let mut link_end = 0;
    while i < text.len() {
        let rest = &text[i..];
        if i >= link_end
            && let Some(len) = markdown_link_len(text, i)
        {
            link_end = i + len;
        }
        // Code fences, code spans and links are copied unchanged.
        if let Some(len) = protected_len(text, i) {
            out.push_str(&rest[..len]);
            i += len;
            continue;
        }
        if let Some(span) = spans.iter().find(|span| span.start == i) {
            out.push_str(&span_wire(&span.kind));
            i = span.end;
            continue;
        }
        if let Some((wire, len)) = typed_emoji(text, i, rules) {
            out.push_str(&wire);
            i += len;
            continue;
        }
        if rules.convert_emoticons
            && i >= link_end
            && let Some((emoji, len)) = emoticon(text, i)
        {
            out.push_str(emoji);
            i += len;
            continue;
        }
        let Some(c) = rest.chars().next() else {
            break;
        };
        out.push(c);
        i += c.len_utf8();
    }
    out.trim().to_owned()
}

fn span_wire(kind: &MentionKind) -> String {
    match kind {
        MentionKind::User(id) => format!("<@{id}>"),
        MentionKind::Role(id) => format!("<@&{id}>"),
        MentionKind::Channel(id) => format!("<#{id}>"),
        MentionKind::Everyone => "@everyone".to_owned(),
        MentionKind::Here => "@here".to_owned(),
        MentionKind::Emoji(emoji) => emoji_wire(emoji),
    }
}

pub(crate) fn emoji_wire(emoji: &EmojiRef) -> String {
    match emoji {
        EmojiRef::Unicode(surrogates) => surrogates.clone(),
        EmojiRef::Custom { id, name, animated } => {
            format!("<{}:{name}:{id}>", if *animated { "a" } else { "" })
        }
    }
}

/// The length of a code fence, code span, existing custom emoji / mention markup or link that
/// starts at byte `i`, all copied unchanged.
fn protected_len(text: &str, i: usize) -> Option<usize> {
    let rest = &text[i..];
    let ticks = rest.bytes().take_while(|b| *b == b'`').count();
    if ticks > 0 {
        // A run of backticks closes at the next run of the same length (a fence is a run of
        // three or more); an unclosed run is plain text.
        let mut j = ticks;
        while j < rest.len() {
            if rest.as_bytes()[j] == b'`' {
                let run = rest[j..].bytes().take_while(|b| *b == b'`').count();
                if run == ticks {
                    return Some(j + run);
                }
                j += run;
            } else {
                j += 1;
            }
        }
        return Some(ticks);
    }
    if rest.starts_with('<')
        && let Some(close) = rest.find('>')
    {
        let inner = &rest[1..close];
        let markup = inner.starts_with(':')
            || inner.starts_with("a:")
            || inner.starts_with('@')
            || inner.starts_with('#');
        if markup && !inner.chars().any(char::is_whitespace) {
            return Some(close + 1);
        }
    }
    let at_word_start = text[..i]
        .chars()
        .next_back()
        .is_none_or(|c| c.is_whitespace() || c == '(' || c == '<');
    if at_word_start && (rest.starts_with("http://") || rest.starts_with("https://")) {
        return Some(rest.find(char::is_whitespace).unwrap_or(rest.len()));
    }
    None
}

/// A typed `:name:` at byte `i` that converts: its wire form and length.
fn typed_emoji(text: &str, i: usize, rules: &ConvertRules) -> Option<(String, usize)> {
    let rest = text[i..].strip_prefix(':')?;
    // `:name:` or `:name::skin-tone-N:`.
    let name_len = rest.find(':')?;
    let name = &rest[..name_len];
    if name.chars().count() < 2
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '+' | '~' | '.' | '-'))
    {
        return None;
    }
    let after = &rest[name_len + 1..];
    if let Some(tone) = after.strip_prefix(":skin-tone-")
        && let Some(digit) = tone.chars().next()
        && ('1'..='5').contains(&digit)
        && tone[1..].starts_with(':')
    {
        let shortcode = format!("{name}::skin-tone-{digit}");
        if let Some((emoji, skin)) = dataset().by_shortcode(&shortcode) {
            let len = 1 + name_len + 1 + ":skin-tone-".len() + 1 + 1;
            return Some((emoji.with_skin(skin).into_owned(), len));
        }
    }
    let emoji = resolve_shortcode(name, &rules.custom_emoji)?;
    Some((emoji_wire(&emoji), 1 + name_len + 1))
}

/// The length of a Markdown link (`[text](destination)` or `![alt](destination)`, brackets
/// and parentheses nested, backslash escapes skipped) that starts at byte `i`, as the
/// original's `findMarkdownLinkEnd` finds it.
fn markdown_link_len(text: &str, i: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let open = if bytes.get(i) == Some(&b'!') {
        i + 1
    } else {
        i
    };
    if bytes.get(open) != Some(&b'[') {
        return None;
    }
    let close = closing(bytes, open, b'[', b']')?;
    if bytes.get(close + 1) != Some(&b'(') {
        return None;
    }
    let end = closing(bytes, close + 1, b'(', b')')?;
    Some(end + 1 - i)
}

/// The index of the `close` byte matching the `open` byte at `start`, nesting counted and
/// escaped bytes skipped.
fn closing(bytes: &[u8], start: usize, open: u8, close: u8) -> Option<usize> {
    let mut depth = 0usize;
    for index in start + 1..bytes.len() {
        let backslashes = bytes[..index]
            .iter()
            .rev()
            .take_while(|byte| **byte == b'\\')
            .count();
        if backslashes % 2 == 1 {
            continue;
        }
        if bytes[index] == open {
            depth += 1;
        } else if bytes[index] == close {
            if depth == 0 {
                return Some(index);
            }
            depth -= 1;
        }
    }
    None
}

/// An emoticon standing alone at byte `i`: its emoji and its length.
fn emoticon(text: &str, i: usize) -> Option<(&'static str, usize)> {
    let leading = text[..i]
        .chars()
        .next_back()
        .is_none_or(char::is_whitespace);
    if !leading {
        return None;
    }
    let (name, len) = emoticon_at(&text[i..])?;
    let trailing = text[i + len..].chars().next().is_none_or(|c| c == ' ');
    if !trailing {
        return None;
    }
    dataset()
        .by_name(name)
        .map(|emoji| emoji.surrogates())
        .filter(|surrogates| !surrogates.is_empty())
        .map(|surrogates| (surrogates, len))
}

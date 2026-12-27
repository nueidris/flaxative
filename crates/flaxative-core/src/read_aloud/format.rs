//! What is said (read aloud spec §3.5, §3.6): the original's message formatter
//! (`TtsTextFormatter.ts:115-149`) with its tokens, the sentences narration and `/tts` speak,
//! and the text "Speak message" speaks. Pure: the lookups read the store.

use std::sync::LazyLock;

use fluxer_proto::{Message, MessageType, Snowflake};
use regex::{Captures, Regex};

use crate::App;
use crate::chat::system_text;
use crate::selectors::members::display_name;
use crate::time::format::{self as time_format, Style};

/// The sample line of "Play sample" (`AccessibilityTab.tsx`).
pub const SAMPLE_LINE: &str = "Doc, I'm from the future. I came here in a time machine that you invented. Now, I need your help to get back to the year 1985.";

/// The original's substitution tokens.
pub const CODE_BLOCK: &str = " code block ";
pub const SPOILER: &str = "spoiler";
pub const UNKNOWN_USER: &str = "unknown user";
pub const UNKNOWN_ROLE: &str = "unknown role";
pub const UNKNOWN_CHANNEL: &str = "unknown channel";

fn regex(pattern: &str) -> Regex {
    // Constants of this file; `every_pattern_compiles` compiles each one.
    Regex::new(pattern).unwrap_or_else(|error| panic!("bad built-in pattern {pattern}: {error}"))
}

struct Patterns {
    code_block: Regex,
    spoiler: Regex,
    user: Regex,
    role: Regex,
    channel: Regex,
    emoji: Regex,
    slash: Regex,
    timestamp: Regex,
    inline_code: Regex,
    masked_link: Regex,
    bold_italic: Regex,
    bold: Regex,
    underline: Regex,
    strikethrough: Regex,
    italic: Regex,
    blockquote: Regex,
    header: Regex,
    whitespace: Regex,
}

static PATTERNS: LazyLock<Patterns> = LazyLock::new(|| Patterns {
    code_block: regex(r"(?s)```.*?```"),
    spoiler: regex(r"\|\|[^|]+\|\|"),
    user: regex(r"<@!?([0-9]+)>"),
    role: regex(r"<@&([0-9]+)>"),
    channel: regex(r"<#([0-9]+)>"),
    emoji: regex(r"<a?:([^:]+):[0-9]+>"),
    slash: regex(r"</([^:]+):[0-9]+>"),
    timestamp: regex(r"<t:([0-9]+)(?::([tTdDfFR]))?>"),
    inline_code: regex(r"`([^`\n]+)`"),
    masked_link: regex(r"\[([^\]]+)\]\([^)]+\)"),
    bold_italic: regex(r"\*{3}(.+?)\*{3}"),
    bold: regex(r"\*{2}(.+?)\*{2}"),
    underline: regex(r"__(.+?)__"),
    strikethrough: regex(r"~~(.+?)~~"),
    italic: regex(r"\*(.+?)\*"),
    blockquote: regex(r"(?m)^>\s?"),
    header: regex(r"(?m)^(?:-#|#{1,3})\s+"),
    whitespace: regex(r"\s+"),
});

fn snowflake(caps: &Captures<'_>) -> Option<Snowflake> {
    caps.get(1)?.as_str().parse::<u64>().ok().map(Snowflake)
}

/// `formatUserMention`: the nickname, or "unknown user".
fn user_mention(app: &App, guild: Option<Snowflake>, id: Option<Snowflake>) -> String {
    match id {
        Some(id) if app.users.get(id).is_some() => display_name(app, id, guild),
        _ => UNKNOWN_USER.to_owned(),
    }
}

/// `formatRoleMention`: the role's name in the guild, or "unknown role".
fn role_mention(app: &App, guild: Option<Snowflake>, id: Option<Snowflake>) -> String {
    guild
        .zip(id)
        .and_then(|(guild, id)| app.guilds.by_id.get(&guild)?.roles.get(&id))
        .map_or_else(|| UNKNOWN_ROLE.to_owned(), |role| role.name.clone())
}

/// `formatChannelMention`: the channel's name, or "unknown channel".
fn channel_mention(app: &App, id: Option<Snowflake>) -> String {
    id.and_then(|id| app.channels.by_id.get(&id))
        .and_then(|channel| channel.name.clone())
        .unwrap_or_else(|| UNKNOWN_CHANNEL.to_owned())
}

/// `formatTimestampForTts`: the style map of `:57-64`, `ShortDateTime` otherwise (`R`
/// included).
fn timestamp(app: &App, caps: &Captures<'_>) -> String {
    let Some(seconds) = caps.get(1).and_then(|m| m.as_str().parse::<i64>().ok()) else {
        return caps[0].to_owned();
    };
    let Ok(at) = time::OffsetDateTime::from_unix_timestamp(seconds) else {
        return caps[0].to_owned();
    };
    let style = match caps.get(2).map(|m| m.as_str()) {
        Some("t") => Style::ShortTime,
        Some("T") => Style::LongTime,
        Some("d") => Style::ShortDate,
        Some("D") => Style::LongDate,
        Some("F") => Style::LongDateTime,
        _ => Style::ShortDateTime,
    };
    time_format::styled(
        at,
        app.utc_offset(),
        style,
        crate::selectors::settings_pages::time_settings(app),
    )
}

/// The message formatter's body (steps 1–11 of spec §3.6), without the "said" frame.
#[must_use]
pub fn clean(app: &App, content: &str, guild: Option<Snowflake>) -> String {
    let p = &*PATTERNS;
    let text = p.code_block.replace_all(content, CODE_BLOCK);
    let text = p.spoiler.replace_all(&text, SPOILER);
    let text = p.user.replace_all(&text, |c: &Captures<'_>| {
        user_mention(app, guild, snowflake(c))
    });
    let text = p.role.replace_all(&text, |c: &Captures<'_>| {
        role_mention(app, guild, snowflake(c))
    });
    let text = p
        .channel
        .replace_all(&text, |c: &Captures<'_>| channel_mention(app, snowflake(c)));
    let text = p
        .emoji
        .replace_all(&text, |c: &Captures<'_>| format!("emoji {}", &c[1]));
    let text = p
        .slash
        .replace_all(&text, |c: &Captures<'_>| format!("slash {}", &c[1]));
    let text = p
        .timestamp
        .replace_all(&text, |c: &Captures<'_>| timestamp(app, c));
    let text = p.inline_code.replace_all(&text, "$1");
    let text = p.masked_link.replace_all(&text, "$1");
    let text = p.bold_italic.replace_all(&text, "$1");
    let text = p.bold.replace_all(&text, "$1");
    let text = p.underline.replace_all(&text, "$1");
    let text = p.strikethrough.replace_all(&text, "$1");
    let text = p.italic.replace_all(&text, "$1");
    let text = p.blockquote.replace_all(&text, "");
    let text = p.header.replace_all(&text, "");
    p.whitespace.replace_all(&text, " ").trim().to_owned()
}

/// Whether `kind` is a user's message (`DEFAULT`, `REPLY`, `CLIENT_SYSTEM`, `VT:474-476`).
fn is_user_message(kind: MessageType) -> bool {
    matches!(
        kind,
        MessageType::Default | MessageType::Reply | MessageType::ClientSystem
    )
}

/// The author of the message `reference` points at, when the store (or the message itself)
/// has that message loaded.
fn reply_author(app: &App, message: &Message, guild: Option<Snowflake>) -> Option<String> {
    let reference = message.message_reference.as_ref()?;
    let referenced = match &message.referenced_message {
        Some(Some(referenced)) => Some(referenced.author.clone()),
        _ => reference.message_id.and_then(|id| {
            app.messages
                .by_channel
                .get(&reference.channel_id)?
                .items
                .get(&id)
                .map(|record| record.message.author.clone())
        }),
    }?;
    Some(system_text::author_name(app, guild, &referenced))
}

/// The sentence narration and `/tts` speak for `message` (spec §3.5); `None` says nothing.
#[must_use]
pub fn utterance(app: &App, message: &Message, guild: Option<Snowflake>) -> Option<String> {
    if !is_user_message(message.r#type) {
        let text = system_text::model(app, message, guild)?.text();
        return (!text.trim().is_empty()).then_some(text);
    }
    let author = system_text::author_name(app, guild, &message.author);
    if message.content.trim().is_empty() {
        if let Some(poll) = &message.poll {
            let question = clean(app, &poll.question.text, guild);
            return Some(format!("{author} sent a poll: {question}"));
        }
        if !message.sticker_items.is_empty() {
            return Some(format!("{author} sent a sticker"));
        }
        match message.attachments.len() {
            0 => {}
            1 => return Some(format!("{author} sent an attachment")),
            n => return Some(format!("{author} sent {n} attachments")),
        }
        if !message.embeds.is_empty() {
            return Some(format!("{author} sent an embed"));
        }
        return None;
    }
    let formatted = clean(app, &message.content, guild);
    Some(match reply_author(app, message, guild) {
        Some(reply) => format!("Replying to {reply}, {author} said: {formatted}"),
        None => format!("{author} said: {formatted}"),
    })
}

/// The text "Speak message" speaks (spec §3.1, our deviation): the effective content (the
/// content, or the first forward's) through [`clean`], without a frame; `None` when blank.
#[must_use]
pub fn speak_message_text(
    app: &App,
    message: &Message,
    guild: Option<Snowflake>,
) -> Option<String> {
    let content = if message.content.trim().is_empty() {
        message
            .message_snapshots
            .first()
            .map_or("", |snapshot| snapshot.content.as_str())
    } else {
        message.content.as_str()
    };
    if content.trim().is_empty() {
        return None;
    }
    let text = clean(app, content, guild);
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_pattern_compiles() {
        let _ = &*super::PATTERNS;
    }
}

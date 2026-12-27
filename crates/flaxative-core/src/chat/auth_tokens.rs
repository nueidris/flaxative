//! The warning before a Fluxer token is sent (fluxerapp/fluxer#4879,
//! `fluxer_common/js/fluxer-constants/src/AuthTokenPatterns.ts`): [`contains_auth_token`]
//! recognises session, bot and OAuth2 tokens, and [`Held`] is what waits behind
//! [`Confirm::AuthToken`](super::Confirm::AuthToken) for the user's answer.
//!
//! An OAuth2 token has no prefix: 43 base64url characters standing alone count as one when
//! their mix of kinds looks random.

use std::fmt;

use fluxer_proto::{ChannelType, Message, Snowflake};

use super::actions::{Confirm, ForwardRequest};
use super::composer::{Draft, PendingAttachment};
use super::known;
use super::port::FileSource;
use crate::app::App;
use crate::channels::Channels;

const SESSION_PREFIX: &str = "flx_";
const SESSION_LENGTH: usize = 36;
/// The length of a bot token's secret and of an OAuth2 token.
const SECRET_LENGTH: usize = 43;

/// What is sent once the user accepts the token warning, exactly as it was when they were
/// asked: when it has changed since, the answer sends nothing. Its `Debug` leaves the
/// contents out: they hold the token.
#[derive(Clone, PartialEq, Eq)]
pub enum Held {
    Send(Draft),
    /// The draft whose inline edit is saved.
    Edit(Draft),
    /// A forum post, whose body is the draft.
    ForumPost {
        title: String,
        tags: Vec<Snowflake>,
        draft: Draft,
    },
    /// A forward and the message's text it takes along, since the message can be edited
    /// meanwhile.
    Forward {
        request: ForwardRequest,
        content: String,
    },
}

impl fmt::Debug for Held {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Send(_) => "Send(..)",
            Self::Edit(_) => "Edit(..)",
            Self::ForumPost { .. } => "ForumPost(..)",
            Self::Forward { .. } => "Forward(..)",
        })
    }
}

/// The warning to show instead of sending `held`, whose text is `content`, if it needs one.
pub(super) fn warning(
    channels: &Channels,
    destinations: &[Snowflake],
    content: &str,
    held: impl FnOnce() -> Held,
) -> Option<Confirm> {
    needs_token_warning(channels, destinations, content)
        .then(|| Confirm::AuthToken(Box::new(held())))
}

/// `content` and the text sent with it as files (`message.txt`).
pub(super) fn outgoing_text(content: &str, attachments: &[PendingAttachment]) -> String {
    let mut text = content.to_owned();
    for attachment in attachments {
        if let FileSource::Text(file) = &attachment.file.source {
            text.push('\n');
            text.push_str(file);
        }
    }
    text
}

/// The message's own text in a forward (`ForwardModal.tsx`): none when only some of its media
/// goes.
pub(super) fn forwarded_content(message: &Message, media_only: bool) -> &str {
    if media_only { "" } else { &message.content }
}

/// Whether the token warning is about a forward whose message still has the text it had then:
/// accepting it sends the forward, and its modal closes.
#[must_use]
pub fn held_forward_is_current(app: &App) -> bool {
    let Some(Held::Forward { request, content }) =
        app.chat.confirm.as_ref().and_then(Confirm::held)
    else {
        return false;
    };
    known::message(app, request.channel_id, request.message_id)
        .is_some_and(|(_, message)| forwarded_content(message, request.media_only()) == content)
}

/// Whether this forward will wait behind the warning, so that its modal stays open under it.
#[must_use]
pub fn forward_needs_token_warning(
    app: &App,
    (channel_id, message_id): (Snowflake, Snowflake),
    media_only: bool,
    destinations: &[Snowflake],
    comment: &str,
) -> bool {
    known::message(app, channel_id, message_id).is_some_and(|(_, message)| {
        let content = forwarded_content(message, media_only);
        needs_token_warning(
            &app.channels,
            destinations,
            &format!("{content}\n{comment}"),
        )
    })
}

/// Whether `content` has a token and goes anywhere but the user's personal notes.
fn needs_token_warning(channels: &Channels, destinations: &[Snowflake], content: &str) -> bool {
    let shared = destinations.iter().any(|id| {
        channels
            .by_id
            .get(id)
            .is_none_or(|channel| channel.r#type != ChannelType::DmPersonalNotes)
    });
    shared && contains_auth_token(content)
}

/// Whether `content` has something that looks like a Fluxer session, bot or OAuth2 token.
#[must_use]
pub fn contains_auth_token(content: &str) -> bool {
    let mut start = 0;
    content.split(|c: char| !is_token_char(c)).any(|run| {
        let (before, rest) = content.split_at(start);
        let after = &rest[run.len()..];
        let separator = after.chars().next().map_or(0, char::len_utf8);
        start += run.len() + separator;
        is_session_token(run)
            || (run.len() == SECRET_LENGTH
                && ends_token(after)
                && (follows_bot_id(before) || (starts_token(before) && is_random(run))))
    })
}

/// The base64url alphabet.
fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-')
}

fn is_session_token(run: &str) -> bool {
    run.strip_prefix(SESSION_PREFIX).is_some_and(|token| {
        token.len() == SESSION_LENGTH && token.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

/// Whether `before` ends with a bot's id and the dot between it and the secret.
fn follows_bot_id(before: &str) -> bool {
    let Some(before) = before.strip_suffix('.') else {
        return false;
    };
    let rest = before.trim_end_matches(|c: char| c.is_ascii_digit());
    let id = &before[rest.len()..];
    (15..=20).contains(&id.len()) && !id.starts_with('0') && starts_token(rest)
}

/// Whether a token can start after `before`: not inside a word, a path, base64 or a dotted
/// value (a JWT's signature is 43 characters too).
fn starts_token(before: &str) -> bool {
    !before.ends_with(|c: char| is_token_char(c) || matches!(c, '.' | '/' | '+'))
}

/// Whether a token can end before `after`: a full stop may follow, but not another dotted
/// part, a path or more base64.
fn ends_token(after: &str) -> bool {
    match after.strip_prefix('.') {
        Some(rest) => !rest.starts_with(is_token_char),
        None => !after.starts_with(['/', '+', '=']),
    }
}

/// The original's measure of a random `run`, by its upper case letters, its lower case
/// letters, its other characters, and the upper case letters no lower case one follows.
fn is_random(run: &str) -> bool {
    let run = run.as_bytes();
    let upper = run.iter().filter(|b| b.is_ascii_uppercase()).count();
    let lower = run.iter().filter(|b| b.is_ascii_lowercase()).count();
    let other = run.len() - upper - lower;
    let joined = run
        .windows(2)
        .filter(|pair| pair[0].is_ascii_uppercase() && !pair[1].is_ascii_lowercase())
        .count();
    upper >= 5 && lower >= 3 && (other >= 3 || (other >= 2 && joined >= 2) || joined >= 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> String {
        format!("flx_{}", "A1b2".repeat(9))
    }

    /// 43 characters of all the kinds an OAuth2 token has.
    fn secret() -> String {
        format!("{}-_9", "aB3d".repeat(10))
    }

    fn bot() -> String {
        format!("123456789012345678.{}", "a".repeat(SECRET_LENGTH))
    }

    #[test]
    fn finds_each_kind_of_token() {
        for token in [session(), bot(), secret()] {
            for content in [
                token.clone(),
                format!("here: {token} ok"),
                format!("`{token}`"),
                format!("token={token}"),
                format!("é{token}é"),
                format!("It is {token}."),
                format!("first line\n{token}\nlast line"),
                format!("https://example.com/a {token}"),
            ] {
                assert!(contains_auth_token(&content), "{content}");
            }
        }
    }

    #[test]
    fn session_token_boundaries() {
        let token = session();
        for content in [
            format!("x{token}"),
            format!("_{token}"),
            format!("-{token}"),
            format!("{token}x"),
            format!("{token}_"),
            format!("{token}-"),
            token[..token.len() - 1].to_owned(),
            token.replace("flx_", "FLX_"),
            token.replace("flx_", "flx-"),
        ] {
            assert!(!contains_auth_token(&content), "{content}");
        }
    }

    #[test]
    fn bot_token_boundaries() {
        let secret = "a".repeat(SECRET_LENGTH);
        for digits in [15, 20] {
            assert!(contains_auth_token(&format!(
                "{}.{secret}",
                "1".repeat(digits)
            )));
        }
        for content in [
            format!("{}.{secret}", "1".repeat(14)),
            format!("{}.{secret}", "1".repeat(21)),
            format!("0{}.{secret}", "1".repeat(17)),
            format!("x{}", bot()),
            format!("1.{}", bot()),
            format!("https://example.com/{}", bot()),
            format!("{}a", bot()),
            format!("{}.a", bot()),
            format!("{}/a", bot()),
            format!("+{}", bot()),
            format!("{}+", bot()),
            format!("{}=", bot()),
        ] {
            assert!(!contains_auth_token(&content), "{content}");
        }
    }

    #[test]
    fn oauth2_heuristic_leaves_ordinary_text_alone() {
        let secret = secret();
        for content in [
            String::new(),
            "just a normal message, nothing to see".to_owned(),
            "a".repeat(SECRET_LENGTH),
            "aB".repeat(22)[..SECRET_LENGTH].to_owned(),
            "ab12".repeat(11)[..SECRET_LENGTH].to_owned(),
            "0123456789abcdef".repeat(4),
            format!("{secret}a"),
            secret[1..].to_owned(),
            format!("https://example.com/{secret}"),
            format!("eyJhbGciOiJ9.eyJzdWIiOiJ9.{secret}"),
            format!("{secret}.{secret}"),
            format!("{secret}="),
            format!("{secret}+"),
            format!("{secret}/a"),
            format!("+{secret}"),
            format!("-{secret}"),
        ] {
            assert!(!contains_auth_token(&content), "{content}");
        }
    }

    /// Each count at its least, then one below it; filled up to 43 characters.
    #[test]
    fn oauth2_counts() {
        for run in [
            // Three others, with no upper case letters joined.
            format!("{:a<43}", "AaBaCaDaEa1_-"),
            // Two others and two joined; what follows may be an upper case letter or one of
            // the others.
            format!("{:a<43}", "ABCaDaEa12"),
            format!("{:a<43}", "A1B_CaDaEa"),
            // Four joined, with no others.
            format!("{:a<43}", "ABCDEa"),
            // Three lower case letters.
            format!("{:A<43}", "abc"),
        ] {
            assert_eq!(run.len(), SECRET_LENGTH);
            assert!(contains_auth_token(&run), "{run}");
        }
        for run in [
            format!("{:a<43}", "AaBaCaDa1234"),
            format!("{:A<43}", "ab"),
            format!("{:a<43}", "ABaCaDaEa12"),
            format!("{:a<43}", "ABCDaEa1"),
            // The last letter is followed by nothing of the token.
            format!("{:a<42}E", "ABCDa"),
        ] {
            assert_eq!(run.len(), SECRET_LENGTH);
            assert!(!contains_auth_token(&run), "{run}");
            assert!(!contains_auth_token(&format!("{run} 1A")), "{run}");
        }
    }

    #[test]
    fn debug_leaves_the_contents_out() {
        let draft = Draft {
            text: session(),
            ..Draft::default()
        };
        let request = ForwardRequest {
            channel_id: Snowflake(1),
            message_id: Snowflake(2),
            destinations: vec![Snowflake(3)],
            comment: session(),
            attachment_ids: Vec::new(),
            embed_indices: Vec::new(),
        };
        assert!(!format!("{request:?}").contains(&session()));
        for (held, shown) in [
            (Held::Send(draft.clone()), "Send(..)"),
            (Held::Edit(draft.clone()), "Edit(..)"),
            (
                Held::ForumPost {
                    title: session(),
                    tags: Vec::new(),
                    draft,
                },
                "ForumPost(..)",
            ),
            (
                Held::Forward {
                    request,
                    content: session(),
                },
                "Forward(..)",
            ),
        ] {
            assert_eq!(format!("{held:?}"), shown);
        }
    }
}

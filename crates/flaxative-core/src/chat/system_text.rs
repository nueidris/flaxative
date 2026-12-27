//! The text of system messages (`fork:fluxer_app/src/features/channel/components/SystemMessage.tsx`
//! and the components `MessageComponentUtils.tsx:33-105` picks per type; strings of
//! `features/messaging/utils/SystemMessageUtils.tsx:17-144` and the components' `<Trans>`),
//! shared by the message list (`flaxative-ui`'s `message_content::system`, which draws it) and
//! read aloud's narration (read aloud plan Task 2).
//!
//! The thread starter (21) is not a system message here ([`model`] returns `None`), nor are
//! plain messages, replies and the client's own system messages.

use fluxer_proto::{Message as ProtoMessage, MessageType, Snowflake, UserPartial};

use super::polls::{PollResultModel, plain_text};
use crate::selectors::members::display_name;
use crate::voice::{VoiceConnection, VoiceTarget};
use crate::{App, GuildRecord};

/// The welcomes of `SystemMessageUtils.getGuildJoinMessage`, in its order; one is picked by
/// the message id's timestamp modulo their number.
pub const JOIN_MESSAGES: [&str; 17] = [
    "Glad you're here, {username}!",
    "Welcome, {username}! Make yourself at home.",
    "Hello, {username}! Nice to have you here.",
    "Hello, {username}! Jump in whenever you're ready.",
    "Hey {username}, great to see you here!",
    "Hey there, {username}! Hope you enjoy your stay.",
    "Hey, {username}, welcome aboard!",
    "Glad you made it, {username}!",
    "Welcome in, {username}!",
    "Welcome, {username}!",
    "Welcome, {username}! We're glad you're here.",
    "Welcome, {username}! Hope you enjoy your time here.",
    "Welcome, {username}! Your next conversation starts here.",
    "Welcome, {username}. We're happy to have you here.",
    "Great to see you, {username}! Welcome in.",
    "You're here, {username}! Good to have you with us.",
    "You've arrived, {username}! Let's get started.",
];

/// `SEE_ALL_THREADS_DESCRIPTOR`.
pub const SEE_ALL_THREADS: &str = "See all threads";
/// `JOIN_THE_CALL_DESCRIPTOR`: the link of a call message while its call goes on.
pub const JOIN_THE_CALL: &str = "Join the call";
/// `A_FEW_SECONDS_DESCRIPTOR`: a call that lasted under a minute.
pub const A_FEW_SECONDS: &str = "a few seconds";

/// `DURATION_UNITS` of `CallMessage.tsx`: each unit, its length in minutes, and its words for
/// one and for more (`{countLabel} ...`).
const CALL_DURATION_UNITS: [(u64, &str, &str); 6] = [
    (525_600, "1 year", "years"),
    (43_800, "1 month", "months"),
    (10_080, "1 week", "weeks"),
    (1_440, "1 day", "days"),
    (60, "1 hour", "hours"),
    (1, "a minute", "minutes"),
];

/// How long a call lasted, as a call message says it (`CallMessage.tsx`
/// `formatCallDuration`): "a few seconds" under a minute, else the minutes rounded up, split
/// into years, months, weeks, days, hours and minutes, each that is not zero, joined as an
/// English list ("1 hour and 5 minutes").
#[must_use]
pub fn call_duration(seconds: u64) -> String {
    if seconds < 60 {
        return A_FEW_SECONDS.to_owned();
    }
    let mut remaining = seconds.div_ceil(60).max(1);
    let mut parts: Vec<String> = Vec::new();
    for (minutes, one, many) in CALL_DURATION_UNITS {
        if remaining < minutes {
            continue;
        }
        let count = remaining / minutes;
        remaining -= count * minutes;
        parts.push(if count == 1 {
            one.to_owned()
        } else {
            format!("{count} {many}")
        });
    }
    if parts.is_empty() {
        return "a minute".to_owned();
    }
    conjunction(&parts)
}

/// `Intl.ListFormat('en', {type: 'conjunction', style: 'long'})`.
#[must_use]
pub fn conjunction(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [one] => one.clone(),
        [a, b] => format!("{a} and {b}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

/// Which icon a system message has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemIcon {
    /// `ArrowRightIcon` in green: a member joined.
    Join,
    /// `PushPinIcon` (fill).
    Pin,
    /// `UserPlusIcon` in green.
    RecipientAdd,
    /// `UserMinusIcon` in red.
    RecipientRemove,
    /// `PencilSimpleIcon`.
    NameChange,
    /// `ImageSquareIcon`.
    IconChange,
    /// `PhoneIcon` (fill) in `--status-online`: a call going on, or one the user was in.
    Call,
    /// `PhoneIcon` (fill) flipped, in `--text-tertiary-muted`: a call the user missed.
    MissedCall,
    /// `ChatsIcon`.
    ThreadCreated,
    /// `ArrowRightIcon` in green: the channel follows an announcement channel.
    FollowAdd,
    /// `ChartBarHorizontalIcon`: a poll closed.
    Poll,
}

/// What a link of a system message does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link {
    /// "a message" of the pin message: the pinned message.
    JumpToMessage {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// "all pinned messages": the channel's pins.
    OpenPins(Snowflake),
    /// The name of a thread the client knows: open it.
    OpenThread(Snowflake),
    /// "See all threads" of the thread created message: the thread browser of the channel
    /// (`UserAction::OpenThreadBrowser`, Text chat 38).
    SeeAllThreads(Snowflake),
    /// "Join the call" of a call message while its call goes on: join the DM's call
    /// (`CallCommands.joinCall`, `UserAction::AcceptCall`).
    JoinCall(Snowflake),
}

/// A piece of a system message's sentence.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Text(String),
    /// A person (`SystemMessageUsername`): their name in their role colour; a click opens
    /// their profile.
    User {
        user_id: Snowflake,
        name: String,
        /// The highest coloured role's colour, `0xRRGGBB`.
        color: Option<u32>,
    },
    /// A name that is not a link (a channel name, a followed channel).
    Name(String),
    /// `.systemMessageLink`.
    Link {
        label: String,
        link: Link,
    },
}

impl Part {
    /// The words of the part.
    #[must_use]
    pub fn text(&self) -> &str {
        match self {
            Self::Text(text) | Self::Name(text) => text,
            Self::User { name, .. } => name,
            Self::Link { label, .. } => label,
        }
    }
}

/// What a system message shows.
#[derive(Clone, Debug, PartialEq)]
pub struct SystemModel {
    pub icon: SystemIcon,
    pub parts: Vec<Part>,
}

impl SystemModel {
    /// The sentence as plain text.
    #[must_use]
    pub fn text(&self) -> String {
        self.parts.iter().map(Part::text).collect()
    }
}

/// Which of [`JOIN_MESSAGES`] the join `id` shows: its timestamp in milliseconds modulo
/// their number (`SnowflakeUtils.extractTimestamp(messageId) % messageList.length`).
#[must_use]
pub fn join_message_index(id: Snowflake) -> usize {
    // The modulus is 17: the remainder always fits.
    usize::try_from(id.timestamp_millis() % JOIN_MESSAGES.len() as u64).unwrap_or(0)
}

/// The person `user` in the sentence: their nickname in the guild, else their name.
fn person(app: &App, guild: Option<Snowflake>, user: &UserPartial) -> Part {
    Part::User {
        user_id: user.id,
        name: author_name(app, guild, user),
        color: author_color(app, guild, user.id),
    }
}

fn plain(text: &str) -> Part {
    Part::Text(text.to_owned())
}

/// The way to the message `message` is about.
#[must_use]
pub fn referenced(message: &ProtoMessage) -> Option<Link> {
    let reference = message.message_reference.as_ref()?;
    Some(Link::JumpToMessage {
        channel_id: reference.channel_id,
        message_id: reference.message_id?,
    })
}

/// The system message `message` is, or `None` for a message the row draws as a user's.
#[must_use]
pub fn model(app: &App, message: &ProtoMessage, guild: Option<Snowflake>) -> Option<SystemModel> {
    let author = person(app, guild, &message.author);
    let channel_id = message.channel_id;
    let first_mention = message.mentions.first();
    let (icon, parts) = match message.r#type {
        MessageType::UserJoin => {
            let template = JOIN_MESSAGES[join_message_index(message.id)];
            let (before, after) = template.split_once("{username}").unwrap_or((template, ""));
            (SystemIcon::Join, vec![plain(before), author, plain(after)])
        }
        MessageType::ChannelPinnedMessage => {
            let a_message = match referenced(message) {
                Some(link) => Part::Link {
                    label: "a message".to_owned(),
                    link,
                },
                None => plain("a message"),
            };
            (
                SystemIcon::Pin,
                vec![
                    author,
                    plain(" pinned "),
                    a_message,
                    plain(" to this channel. See "),
                    Part::Link {
                        label: "all pinned messages".to_owned(),
                        link: Link::OpenPins(channel_id),
                    },
                    plain("."),
                ],
            )
        }
        MessageType::RecipientAdd => {
            let added = first_mention.filter(|user| app.users.get(user.id).is_some());
            let parts = match added {
                Some(user) => vec![
                    author,
                    plain(" added "),
                    person(app, guild, user),
                    plain(" to the group."),
                ],
                None => vec![author, plain(" added someone to the group.")],
            };
            (SystemIcon::RecipientAdd, parts)
        }
        MessageType::RecipientRemove => {
            let removed = first_mention;
            let parts = match removed {
                Some(user) if user.id == message.author.id => {
                    vec![author, plain(" has left the group.")]
                }
                Some(user) if app.users.get(user.id).is_some() => vec![
                    author,
                    plain(" removed "),
                    person(app, guild, user),
                    plain(" from the group."),
                ],
                _ => vec![author, plain(" removed someone from the group.")],
            };
            (SystemIcon::RecipientRemove, parts)
        }
        MessageType::ChannelNameChange => {
            let parts = if message.content.is_empty() {
                vec![author, plain(" changed the channel name.")]
            } else {
                vec![
                    author,
                    plain(" changed the channel name to "),
                    Part::Name(message.content.clone()),
                    plain("."),
                ]
            };
            (SystemIcon::NameChange, parts)
        }
        MessageType::ChannelIconChange => (
            SystemIcon::IconChange,
            vec![author, plain(" changed the channel icon.")],
        ),
        MessageType::Call => call(app, message, author),
        MessageType::ChannelFollowAdd => (
            SystemIcon::FollowAdd,
            vec![
                author,
                plain(" followed "),
                Part::Name(message.content.clone()),
                plain(" into this channel. Messages published there will appear here."),
            ],
        ),
        MessageType::ThreadCreated => {
            let thread = message
                .message_reference
                .as_ref()
                .map(|reference| reference.channel_id);
            let known = thread.filter(|id| app.channels.by_id.contains_key(id));
            let name = known
                .and_then(|id| app.channels.by_id.get(&id))
                .and_then(|channel| channel.name.clone())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| message.content.clone());
            let name = match known {
                Some(id) => Part::Link {
                    label: name,
                    link: Link::OpenThread(id),
                },
                None => Part::Name(name),
            };
            (
                SystemIcon::ThreadCreated,
                vec![
                    author,
                    plain(" started a thread "),
                    name,
                    plain(". "),
                    Part::Link {
                        label: SEE_ALL_THREADS.to_owned(),
                        link: Link::SeeAllThreads(channel_id),
                    },
                ],
            )
        }
        // `PollResultMessage.tsx`.
        MessageType::PollResult => {
            let question = PollResultModel::of(message)
                .map(|result| plain_text(&result.question).to_owned())
                .unwrap_or_default();
            let question = match referenced(message) {
                Some(link) => Part::Link {
                    label: question,
                    link,
                },
                None => Part::Name(question),
            };
            (
                SystemIcon::Poll,
                vec![author, plain("'s poll "), question, plain(" has closed.")],
            )
        }
        _ => return None,
    };
    let parts = parts
        .into_iter()
        .filter(|part| !part.text().is_empty())
        .collect();
    Some(SystemModel { icon, parts })
}

/// A call message (`CallMessage.tsx`): a call going on says so, with "Join the call" while it
/// can be joined; an ended one says how long it lasted, to the user who missed it as "You
/// missed a call from ..." with the icon flipped and muted. A message without its `call` reads
/// as a call going on.
fn call(app: &App, message: &ProtoMessage, author: Part) -> (SystemIcon, Vec<Part>) {
    let ended = message
        .call
        .as_ref()
        .and_then(|call| call.ended_timestamp.map(|ended| (call, ended)));
    let Some((call, ended)) = ended else {
        let mut parts = vec![author, plain(" started a call.")];
        if call_joinable(app, message.channel_id) {
            parts.push(plain(" "));
            parts.push(Part::Link {
                label: JOIN_THE_CALL.to_owned(),
                link: Link::JoinCall(message.channel_id),
            });
        }
        return (SystemIcon::Call, parts);
    };
    let millis = ended.unix_millis() - message.timestamp.unix_millis();
    let duration = call_duration(u64::try_from(millis).unwrap_or(0) / 1000);
    let me = app.session.user().map(|user| user.id);
    let missed = me.is_some_and(|me| me != message.author.id && !call.participants.contains(&me));
    if missed {
        (
            SystemIcon::MissedCall,
            vec![
                plain("You missed a call from "),
                author,
                Part::Text(format!(" that lasted {duration}.")),
            ],
        )
    } else {
        (
            SystemIcon::Call,
            vec![
                author,
                Part::Text(format!(" started a call that lasted {duration}.")),
            ],
        )
    }
}

/// Whether `message` is a thread's starter (`THREAD_STARTER_MESSAGE`, 21), which the thread
/// view draws (`ThreadSystemMessages.tsx` `ThreadStarterMessage`, Text chat 44).
#[must_use]
pub fn is_thread_starter(message: &ProtoMessage) -> bool {
    message.r#type == MessageType::ThreadStarterMessage
}

/// The colour (`0xRRGGBB`) of the highest role of `user` in `guild` that has a colour.
#[must_use]
pub fn author_color(app: &App, guild: Option<Snowflake>, user: Snowflake) -> Option<u32> {
    let record = app.guilds.by_id.get(&guild?)?;
    role_color(record, &record.members.get(&user)?.roles)
}

/// The colour (`0xRRGGBB`) of the highest of `roles` in `record` that has a colour.
#[must_use]
pub fn role_color(record: &GuildRecord, roles: &[Snowflake]) -> Option<u32> {
    roles
        .iter()
        .filter_map(|role| record.roles.get(role))
        .filter(|role| role.color != 0)
        .max_by_key(|role| (role.position, std::cmp::Reverse(role.id)))
        .map(|role| role.color)
}

/// The name of `author`: their nickname in `guild`, else their name as the store or the
/// message has it.
#[must_use]
pub fn author_name(app: &App, guild: Option<Snowflake>, author: &UserPartial) -> String {
    // The store knows every author it was shown; a row drawn from anything else still
    // has the name the message came with.
    if app.users.get(author.id).is_some() {
        return display_name(app, author.id, guild);
    }
    [
        author.global_name.as_deref(),
        Some(author.username.as_str()),
    ]
    .into_iter()
    .flatten()
    .find(|name| !name.is_empty())
    .map_or_else(|| display_name(app, author.id, guild), str::to_owned)
}

/// Whether the call of the DM `channel_id` can be joined from its call message's "Join the
/// call" (`CallMessage.tsx` `shouldShowJoinLink`, `useCallHeaderState`): the call goes on,
/// with someone in it or rung, and this device is neither in it nor on its way there, nor rung
/// by it.
#[must_use]
pub fn call_joinable(app: &App, channel_id: Snowflake) -> bool {
    let Some(call) = app.voice.calls.by_channel.get(&channel_id) else {
        return false;
    };
    let someone_in_it =
        !call.voice_states.is_empty() || app.voice.states.in_channel(channel_id).next().is_some();
    let going_on = !call.ringing.is_empty() || someone_in_it;
    let connection = &app.voice.connection;
    let in_call = !matches!(connection, VoiceConnection::Failed { .. })
        && connection.target()
            == Some(VoiceTarget {
                guild_id: None,
                channel_id,
            });
    going_on && !in_call && app.voice.calls.incoming != Some(channel_id)
}

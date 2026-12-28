//! The composer of a channel as the UI shows it (Text chat spec §3.2, §9.1): placeholder,
//! text, reply bar, inline edit, character counter, slowmode, what the user may do and the
//! autocomplete popup; what replaces or disables it ([`composer_barrier`]) and how it is set
//! up ([`composer_context`]) (Daily use 22b, spec §3.9).

use fluxer_proto::{Channel, ChannelType, Permissions, Snowflake, Timestamp};

use crate::app::App;
use crate::chat::actions::Confirm;
use crate::chat::autocomplete::{self, AutocompleteModel, Sources};
use crate::chat::channel_kinds::has_messages;
use crate::chat::thread_admin::{ThreadNotice, thread_composer_notice};
use crate::chat::threads::is_thread;
use crate::chat::{ChatCtx, Draft, limits, to_wire};
use crate::event::{FriendAction, FriendSurface, UserAction};
use crate::notif_settings::is_blocked;
use crate::selectors::profile::PRODUCT_NAME;
use crate::social::friend_name;

/// Everything the composer of one channel shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComposerModel {
    /// "Message #general", "Message @Ada", "Message {group}".
    pub placeholder: String,
    /// The draft's text (not the inline edit's).
    pub text: String,
    /// The reply bar.
    pub reply: Option<ReplyModel>,
    /// The inline edit in progress.
    pub editing: Option<EditingModel>,
    /// Shown above 80 % of the length limit.
    pub counter: Option<Counter>,
    /// Shown in a slowmode channel the user does not bypass, or while a cooldown runs.
    pub slowmode: Option<Slowmode>,
    /// The user may send messages here (SEND_MESSAGES; always in a DM).
    pub can_send: bool,
    /// The user may attach files here (ATTACH_FILES; always in a DM).
    pub can_attach: bool,
    /// The open autocomplete popup with its results.
    pub autocomplete: Option<AutocompleteModel>,
    /// The "mention everyone" confirm is waiting for this composer.
    pub everyone_confirm: bool,
}

/// "Replying to **{name}**" with the "@ On/Off" toggle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplyModel {
    pub message_id: Snowflake,
    pub author_id: Snowflake,
    pub can_mention: bool,
    /// The author's name as the message list shows it.
    pub author_name: String,
    pub mention: bool,
}

/// The inline edit of one message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditingModel {
    pub message_id: Snowflake,
    pub text: String,
}

/// "{remaining} characters left".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Counter {
    /// UTF-16 code units left; negative over the limit.
    pub remaining: i64,
    /// Over the limit: the send is blocked.
    pub over: bool,
}

/// "Slowmode is active (mm:ss)".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slowmode {
    /// Whole seconds of cooldown left.
    pub remaining_s: u32,
    /// A cooldown is running: the send is blocked.
    pub active: bool,
}

/// The composer of `channel`.
#[must_use]
pub fn composer(app: &App, channel: Snowflake) -> ComposerModel {
    let chat = &app.chat;
    let draft = chat.composer.by_channel.get(&channel);
    let Some(record) = app.channels.by_id.get(&channel) else {
        return ComposerModel {
            text: draft.map(|draft| draft.text.clone()).unwrap_or_default(),
            ..ComposerModel::default()
        };
    };
    let permissions = app.session.user().map_or_else(Permissions::empty, |me| {
        app.guilds.permissions_in(me.id, record)
    });
    let dm = record.guild_id.is_none();

    let counter = draft.and_then(|draft| {
        let limit = i64::from(limits(app).max_message_length);
        let length = i64::try_from(to_wire(draft, app).length_utf16).unwrap_or(i64::MAX);
        (length * 10 > limit * 8).then_some(Counter {
            remaining: limit - length,
            over: length > limit,
        })
    });
    let left = chat.composer.slowmode.get(&channel).copied().unwrap_or(0);
    let rate = record.rate_limit_per_user.unwrap_or(0);
    let bypass = permissions.contains(Permissions::BYPASS_SLOWMODE);
    let slowmode = ((rate > 0 && !bypass) || left > 0).then_some(Slowmode {
        remaining_s: if bypass { 0 } else { left },
        active: left > 0 && !bypass,
    });

    ComposerModel {
        placeholder: placeholder(app, record),
        text: draft.map(|draft| draft.text.clone()).unwrap_or_default(),
        reply: draft.and_then(|draft| reply(app, draft)),
        editing: draft.and_then(|draft| {
            draft.edit.as_ref().map(|edit| EditingModel {
                message_id: edit.message_id,
                text: edit.text.clone(),
            })
        }),
        counter,
        slowmode,
        can_send: dm || permissions.contains(Permissions::SEND_MESSAGES),
        can_attach: dm || permissions.contains(Permissions::ATTACH_FILES),
        autocomplete: autocomplete_model(app, channel),
        everyone_confirm: chat.confirm
            == Some(Confirm::Everyone {
                channel_id: channel,
            }),
    }
}

fn placeholder(app: &App, channel: &Channel) -> String {
    let user_name = |id: Snowflake| {
        let recipient = channel.recipients.iter().find(|user| user.id == id);
        app.users
            .get(id)
            .and_then(|user| user.global_name.clone())
            .or_else(|| recipient.and_then(|user| user.global_name.clone()))
            .or_else(|| app.users.get(id).map(|user| user.username.clone()))
            .or_else(|| recipient.map(|user| user.username.clone()))
            .unwrap_or_default()
    };
    match channel.r#type {
        ChannelType::Dm => {
            let name = channel
                .recipients
                .first()
                .map(|user| user_name(user.id))
                .unwrap_or_default();
            format!("Message @{name}")
        }
        ChannelType::GroupDm => {
            let name = channel
                .name
                .clone()
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| {
                    channel
                        .recipients
                        .iter()
                        .map(|user| user_name(user.id))
                        .collect::<Vec<_>>()
                        .join(", ")
                });
            format!("Message {name}")
        }
        // `getDMDisplayName`: the notes are "Personal notes" (`PERSONAL_NOTES_DESCRIPTOR`).
        ChannelType::DmPersonalNotes => {
            format!("Message {}", crate::selectors::sidebar::PERSONAL_NOTES_NAME)
        }
        // `ChannelTextarea.tsx:743-756`: a community channel without a name is "#channel"
        // (`CHANNEL_DESCRIPTOR`), any other one "Unknown channel".
        _ => {
            let name = channel.name.clone().filter(|name| !name.is_empty());
            if channel.guild_id.is_some() {
                format!("Message #{}", name.as_deref().unwrap_or("channel"))
            } else {
                format!("Message {}", name.as_deref().unwrap_or("Unknown channel"))
            }
        }
    }
}

fn reply(app: &App, draft: &Draft) -> Option<ReplyModel> {
    let reply = draft.reply?;
    let record = app
        .messages
        .by_channel
        .get(&draft.channel_id)?
        .items
        .get(&reply.message_id)?;
    let author = &record.message.author;
    let nick = app
        .channels
        .by_id
        .get(&draft.channel_id)
        .and_then(|channel| channel.guild_id)
        .and_then(|guild| app.guilds.by_id.get(&guild))
        .and_then(|guild| guild.members.get(&author.id))
        .and_then(|member| member.nick.clone());
    let author_name = nick
        .or_else(|| {
            app.users
                .get(author.id)
                .and_then(|user| user.global_name.clone())
        })
        .or_else(|| author.global_name.clone())
        .unwrap_or_else(|| author.username.clone());
    Some(ReplyModel {
        message_id: reply.message_id,
        author_id: author.id,
        can_mention: reply.can_mention && record.message.webhook_id.is_none(),
        author_name,
        mention: reply.mention,
    })
}

fn autocomplete_model(app: &App, channel: Snowflake) -> Option<AutocompleteModel> {
    let state = app.chat.composer.autocomplete.as_ref()?;
    if state.channel_id != Some(channel) || state.dismissed {
        return None;
    }
    let trigger = state.trigger.as_ref()?;
    let ctx = ChatCtx::of(app)?;
    let sources = Sources {
        ctx: &ctx,
        expressions: &app.chat.expressions,
        settings: &app.chat.settings,
    };
    let sections = autocomplete::build(&sources, channel, trigger);
    let count: usize = sections.iter().map(|section| section.items.len()).sum();
    (count > 0).then(|| AutocompleteModel {
        sections,
        selected: state.selected.min(count - 1),
    })
}

/// The placeholder of a disabled composer (`CANNOT_SEND_MESSAGES_IN_CHANNEL_DESCRIPTOR`,
/// `feat/i18n/utils/CommonMessageDescriptors.ts:197`).
pub const CANNOT_SEND_PLACEHOLDER: &str = "You can't send messages in this channel.";

/// The system user, whose DM is read-only (`FLUXERBOT_ID`,
/// `packages/constants/src/AppConstants.ts:5`).
pub const FLUXERBOT_ID: Snowflake = Snowflake(0);

/// What stands in the composer's way (`barriers/BarrierComponents.tsx`). All but
/// [`Barrier::NoPermission`] replace the composer with a bar: an icon, the
/// [`message`](Self::message) and an optional [`action`](Self::action) or countdown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Barrier {
    /// A DM with a user the user blocked (`BlockedUserBarrier`, `DMChannelView.tsx:478`).
    BlockedUser {
        user_id: Snowflake,
        /// `getNickname(recipient, null)`: the friend nickname, else the global name, else
        /// the username.
        username: String,
    },
    /// The DM of the system user (`SystemDmBarrier`, `isSystemDmChannel`).
    SystemDm,
    /// The user is timed out in the channel's guild (`TimeoutBarrier`,
    /// `GuildVerification.ts:131-141`).
    TimedOut {
        until: Timestamp,
        /// Left of the timeout, by the store's clock; the UI counts it down.
        remaining_ms: u64,
    },
    /// A locked thread, for someone who may not moderate it (`ThreadComposerArea.tsx:31-39`).
    ThreadLocked,
    /// An announcement channel without SEND_MESSAGES (`AnnouncementFollowBarrier`,
    /// `GuildChannelView.tsx:363-371`).
    AnnouncementFollow { channel_id: Snowflake },
    /// No SEND_MESSAGES: the composer stays, disabled, with [`CANNOT_SEND_PLACEHOLDER`]
    /// (`ChannelTextarea.tsx:24-34`).
    NoPermission,
}

impl Barrier {
    /// The barrier's text (the disabled composer's placeholder for
    /// [`Barrier::NoPermission`]).
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::BlockedUser { username, .. } => {
                format!("You have blocked {username}. Unblock them to send messages.")
            }
            Self::SystemDm => {
                format!("System announcements from {PRODUCT_NAME} staff. You can't reply here.")
            }
            Self::TimedOut { .. } => "You're timed out. Messaging, reactions, and voice are \
                                      paused until the timeout expires."
                .to_owned(),
            Self::ThreadLocked => ThreadNotice::Locked.text().to_owned(),
            Self::AnnouncementFollow { .. } => {
                "Follow to get these announcements in a channel you choose.".to_owned()
            }
            Self::NoPermission => CANNOT_SEND_PLACEHOLDER.to_owned(),
        }
    }

    /// The barrier replaces the composer; `false` for a composer that is only disabled.
    #[must_use]
    pub const fn replaces_composer(&self) -> bool {
        !matches!(self, Self::NoPermission)
    }

    /// The barrier's button.
    #[must_use]
    pub const fn action(&self) -> Option<BarrierAction> {
        match self {
            Self::BlockedUser { user_id, .. } => Some(BarrierAction::Unblock { user_id: *user_id }),
            Self::AnnouncementFollow { channel_id } => Some(BarrierAction::Follow {
                channel_id: *channel_id,
            }),
            _ => None,
        }
    }

    /// The timeout's countdown, "M:SS" (`CountdownTimer`); `None` for other barriers.
    #[must_use]
    pub fn countdown(&self) -> Option<String> {
        match self {
            Self::TimedOut { remaining_ms, .. } if *remaining_ms > 0 => {
                Some(countdown(*remaining_ms))
            }
            _ => None,
        }
    }
}

/// The button of a [`Barrier`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarrierAction {
    /// "Unblock": unblocks at once (`unblockUser`, no confirm).
    Unblock { user_id: Snowflake },
    /// "Follow": opens the follow modal (`openChannelFollowModal`).
    Follow { channel_id: Snowflake },
}

impl BarrierAction {
    /// The button's label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Unblock { .. } => "Unblock",
            Self::Follow { .. } => "Follow",
        }
    }

    /// What the button sends.
    #[must_use]
    pub const fn user_action(self) -> UserAction {
        match self {
            Self::Unblock { user_id } => UserAction::Friend {
                action: FriendAction::Unblock(user_id),
                surface: FriendSurface::DmWelcome,
                confirmed: true,
            },
            Self::Follow { channel_id } => UserAction::OpenFollowChannel { channel_id },
        }
    }
}

/// `remaining_ms` as the original's countdown shows it: whole seconds rounded up, "M:SS"
/// (`BarrierComponents.tsx:113-122`).
#[must_use]
pub fn countdown(remaining_ms: u64) -> String {
    let seconds = remaining_ms.div_ceil(1000);
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// What replaces or disables the composer of `channel`, in the original's order
/// (`DMChannelView.tsx:476-495`, `GuildChannelView.tsx:362-445`, `VerificationBarrier.tsx`,
/// `ThreadComposerArea.tsx`, `ChannelTextarea.tsx`):
///
/// - a DM: the system user's ([`Barrier::SystemDm`]), then a blocked recipient's
///   ([`Barrier::BlockedUser`]); group DMs have none;
/// - a guild channel: a running timeout ([`Barrier::TimedOut`]), then a locked thread for a
///   non-moderator ([`Barrier::ThreadLocked`]), then without SEND_MESSAGES an announcement
///   channel's [`Barrier::AnnouncementFollow`] or else [`Barrier::NoPermission`].
///
/// The account and membership age gates, the limited account and "Messaging is temporarily
/// paused in this community." need data the client does not have (spec §3.9); they are not
/// built. `None` for an unknown channel or while logged out.
#[must_use]
pub fn composer_barrier(app: &App, channel: Snowflake) -> Option<Barrier> {
    let me = app.session.user()?;
    let record = app.channels.by_id.get(&channel)?;
    let Some(guild_id) = record.guild_id else {
        if record.r#type != ChannelType::Dm {
            return None;
        }
        if record.recipients.iter().any(|user| user.id == FLUXERBOT_ID) {
            return Some(Barrier::SystemDm);
        }
        let recipient = record.recipients.first()?;
        return is_blocked(app, recipient.id).then(|| Barrier::BlockedUser {
            user_id: recipient.id,
            username: friend_name(app, recipient.id),
        });
    };
    if let Some(barrier) = timeout(app, guild_id, me.id) {
        return Some(barrier);
    }
    if is_thread(record.r#type)
        && thread_composer_notice(app, channel) == Some(ThreadNotice::Locked)
    {
        return Some(Barrier::ThreadLocked);
    }
    if app
        .guilds
        .permissions_in(me.id, record)
        .contains(Permissions::SEND_MESSAGES)
    {
        return None;
    }
    Some(if record.r#type == ChannelType::GuildAnnouncement {
        Barrier::AnnouncementFollow {
            channel_id: channel,
        }
    } else {
        Barrier::NoPermission
    })
}

/// The user's running timeout in `guild_id` (`communication_disabled_until` in the future).
fn timeout(app: &App, guild_id: Snowflake, me: Snowflake) -> Option<Barrier> {
    let until = app
        .guilds
        .by_id
        .get(&guild_id)?
        .members
        .get(&me)?
        .communication_disabled_until?;
    let left = until
        .unix_millis()
        .saturating_sub(app.notif_settings.now().unix_millis());
    let remaining_ms = u64::try_from(left).ok().filter(|left| *left > 0)?;
    Some(Barrier::TimedOut {
        until,
        remaining_ms,
    })
}

/// How the composer of a channel is set up; the UI builds its `ComposerOptions` from it
/// (Daily use 37b).
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "one flag per prop of the original's LexicalChannelTextareaContent"
)]
pub struct ComposerContext {
    pub channel_id: Snowflake,
    /// Replaces "Message #channel": a forum post's `Send a message in "{name}"`
    /// (`ThreadComposerArea.tsx:66`), else [`CANNOT_SEND_PLACEHOLDER`] while disabled
    /// (`LexicalChannelTextareaContent.tsx:988-999`: a given placeholder wins).
    pub placeholder: Option<String>,
    /// Enter sends (`submitOnEnter`); not in a forum's new-post composer.
    pub send_on_enter: bool,
    /// `/` opens the commands popup (`enableSlashCommands`).
    pub slash_commands: bool,
    /// Keystrokes announce typing (`typingEnabled`).
    pub typing: bool,
    /// The channel is a thread.
    pub thread: bool,
    /// The thread is a forum or media post.
    pub forum_post: bool,
    /// The message being edited inline.
    pub editing: Option<Snowflake>,
    /// The composer is disabled: no SEND_MESSAGES, or timed out (`ChannelTextarea.tsx`).
    pub disabled: bool,
}

/// The set-up of `channel`'s composer.
#[must_use]
pub fn composer_context(app: &App, channel: Snowflake) -> ComposerContext {
    let record = app.channels.by_id.get(&channel);
    let thread = record.is_some_and(|record| is_thread(record.r#type));
    let post = record.filter(|_| thread).filter(|record| {
        record
            .parent_id
            .and_then(|parent| app.channels.by_id.get(&parent))
            .is_some_and(|parent| {
                matches!(
                    parent.r#type,
                    ChannelType::GuildForum | ChannelType::GuildMedia
                )
            })
    });
    // A forum or media channel's own composer writes a new post (Text chat 46).
    let new_post = record.is_some_and(|record| !has_messages(record));
    let disabled = matches!(
        composer_barrier(app, channel),
        Some(Barrier::NoPermission | Barrier::TimedOut { .. })
    );
    let placeholder = match post {
        Some(post) => Some(format!(
            "Send a message in \"{}\"",
            post.name.as_deref().unwrap_or_default()
        )),
        None => disabled.then(|| CANNOT_SEND_PLACEHOLDER.to_owned()),
    };
    ComposerContext {
        channel_id: channel,
        placeholder,
        send_on_enter: !new_post,
        slash_commands: !new_post,
        typing: !new_post,
        thread,
        forum_post: post.is_some(),
        editing: app
            .chat
            .composer
            .by_channel
            .get(&channel)
            .and_then(|draft| draft.edit.as_ref())
            .map(|edit| edit.message_id),
        disabled,
    }
}

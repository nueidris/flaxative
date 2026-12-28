//! Desktop notifications: which incoming messages deserve one, and what it says.
//!
//! The store only decides; the runtime shows the [`Notification`] through
//! `flaxative-platform`. A `MESSAGE_CREATE` notifies as the original decides it
//! (`feat/ui/state/Notification.ts:187-256`, Daily use spec §3.4, §6.2), in this order:
//!
//! - desktop notifications are on ([`LocalSettings::notifications_enabled`]; on until the
//!   settings are loaded, like the default);
//! - it is a message someone else wrote (not a system message, not the user's own) or the
//!   result of a poll, in a channel the client knows;
//! - its author is not blocked, the user's chosen status is not do-not-disturb, and the
//!   message is not flagged `SUPPRESS_NOTIFICATIONS` (`1 << 12`);
//! - in a thread: the thread is not muted (by the user's membership, or its parent at any
//!   level), and the thread's level ([`notif_settings::thread_level`]) allows it — all
//!   messages, or only mentions and the message mentions the user (`@everyone` does not
//!   count in a thread the user has not joined);
//! - elsewhere: the channel is not muted at any level ([`notif_settings::is_muted`]) and its
//!   effective level ([`notif_settings::level`]) is all messages, or only mentions and
//!   [`notif_settings::mentions_me`] (a DM that is not muted always counts);
//! - the user is not looking at it: the channel is not the selected one, or the window is
//!   not focused.
//!
//! The notification carries the author's avatar as its icon ([`icon`], #54). A click on it
//! (`UserAction::NotificationClicked`, `desk/main/NotificationsIpc.ts:175-183`) raises the
//! window and goes to the message ([`on_click`], #55).
//!
//! Across accounts (multi-instance spec §7, plan Task 24): the notification is the account's
//! whose event it is (the client returns it with that account's key) and, with several
//! accounts, its title ends with `" · {label}"`, the account's group label. Its click is
//! `ClientAction::NotificationClicked`: an account being added is given up, that account comes
//! to the front, its settings close, and it goes to the message. Each account's mutes and
//! levels apply to its own messages; the machine's switches ("Enable desktop notifications",
//! streaming privacy) apply to all. The user looks at a channel only on the account in front.
//!
//! [`LocalSettings::notifications_enabled`]: crate::LocalSettings::notifications_enabled

use fluxer_proto::models::{MessageFlags, MessageNotifications};
use fluxer_proto::{Channel, ChannelType, GatewayEvent, Message, MessageType, Snowflake, UserStatus};

use crate::app::App;
use crate::channels::Channels;
use crate::chat::poll_summary;
use crate::chat::threads::is_thread;
use crate::client::{AccountKey, ClientView};
use crate::effect::{Effect, Effects, Notification, NotificationScope, WindowCommand};
use crate::event::{CoreEvent, UserAction};
use crate::media_urls::{
    AvatarSource, NOTIFICATION_ICON_SIZE, default_avatar_index, notification_avatar,
};
use crate::notif_settings;
use crate::read_state::is_own;
use crate::selectors::members::{UNKNOWN_USER_NAME, display_name};
use crate::session::{Auth, Session};
use crate::ui::UiState;

/// The longest notification body, in characters; longer ones end in an ellipsis.
pub const BODY_MAX_CHARS: usize = 200;

/// The notification `event`, applied to the account `from`, calls for, if any. Reads the
/// state the event produced, so [`App::apply`] calls it after every reducer.
///
/// Everything about the message is read from the `from` account alone (its channels, members,
/// mutes and status: two accounts can hold channels of one id, multi-instance spec §11); the
/// machine-wide switches from the view's machine. The user looks at the channel only when
/// `from` is the front account. With several accounts the title ends with `" · {label}"`,
/// the account's group label from the machine (spec §7, multi-instance plan Task 24); the
/// notification is the `from` account's, and its click comes back as
/// [`ClientAction::NotificationClicked`](crate::ClientAction::NotificationClicked).
pub(crate) fn notification_for(
    view: &ClientView<'_>,
    from: AccountKey,
    event: &CoreEvent,
) -> Option<Notification> {
    let CoreEvent::Gateway(GatewayEvent::MessageCreate(message)) = event else {
        return None;
    };
    let app = view
        .accounts
        .iter()
        .find(|(key, _)| *key == from)
        .map(|(_, app)| *app)?;
    let machine = view.machine;
    let me = app.session.user()?;
    // Streaming privacy's "Disable notifications" (Settings spec §11).
    if crate::settings::streamer::masks_in(machine).notifications {
        return None;
    }
    if machine
        .settings
        .as_ref()
        .is_some_and(|settings| !settings.notifications_enabled)
    {
        return None;
    }
    if is_own(message, me.id)
        || !matches!(
            message.r#type,
            MessageType::Default | MessageType::Reply | MessageType::PollResult
        )
    {
        return None;
    }
    // A channel the client has never loaded produces nothing (Review Focus 2).
    let channel = app.channels.by_id.get(&message.channel_id)?;
    if !should_notify(app, channel, message) {
        return None;
    }
    let looking_at_it = machine.ui.window_focused
        && view.front == Some(from)
        && machine.adding.is_none_or(|adding| adding == from)
        && app.ui.selected_channel == Some(message.channel_id);
    if looking_at_it {
        return None;
    }

    let mut title = title(app, message, channel);
    // With several accounts the title names the account's group (spec §7).
    if let Some(label) = account_label(view, from) {
        title.push_str(" · ");
        title.push_str(label);
    }
    Some(Notification {
        title,
        body: body(app, message, channel.guild_id),
        channel_id: message.channel_id,
        message_id: message.id,
        scope: Some(scope_for(channel)),
        icon: Some(icon(app, message, channel.guild_id)),
    })
}

/// What the account `from` is called when the machine lists several accounts
/// ([`Machine::accounts`](crate::Machine::accounts), the rail's group label); `None` with one
/// account, so a one-account notification reads as before.
fn account_label<'a>(view: &ClientView<'a>, from: AccountKey) -> Option<&'a str> {
    let accounts = &view.machine.accounts;
    if accounts.len() < 2 {
        return None;
    }
    accounts
        .iter()
        .find(|brief| brief.key == from)
        .map(|brief| brief.label.as_str())
        .filter(|label| !label.is_empty())
}

/// The notification's icon (`getNotificationIconURL(message.author, channel.guildId)`): the
/// author's member avatar in the channel's guild, else their avatar, else the default one,
/// as a still PNG at [`NOTIFICATION_ICON_SIZE`]. The system user's instance branding is not
/// followed (the client has no branding).
fn icon(app: &App, message: &Message, guild: Option<Snowflake>) -> AvatarSource {
    let Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        return AvatarSource::Default(default_avatar_index(message.author.id));
    };
    let member = guild.and_then(|guild_id| {
        app.guilds
            .by_id
            .get(&guild_id)
            .and_then(|record| record.members.get(&message.author.id))
            .map(|member| (guild_id, member))
    });
    notification_avatar(endpoints, &message.author, member, NOTIFICATION_ICON_SIZE)
}

fn scope_for(channel: &Channel) -> NotificationScope {
    match channel.r#type {
        ChannelType::Dm | ChannelType::GroupDm | ChannelType::DmPersonalNotes => {
            NotificationScope::DirectMessages
        }
        _ => channel
            .guild_id
            .map_or(NotificationScope::DirectMessages, NotificationScope::Guild),
    }
}

/// A click on a notification (`NotificationsIpc.ts:175-183`): the window is raised
/// (`Effect::Window(WindowCommand::Raise)`), then, while logged in, the events that go to
/// the message, for [`App::apply`] to apply after this one: the channel's guild (or the DM
/// list) when it is not the one shown, the channel, and a jump to the message (as a search
/// result's "Jump" does).
pub(crate) fn on_click(
    event: &CoreEvent,
    session: &Session,
    channels: &Channels,
    ui: &UiState,
    effects: &mut Effects<'_>,
) -> Vec<CoreEvent> {
    let CoreEvent::User(UserAction::NotificationClicked {
        channel_id,
        message_id,
        scope,
    }) = event
    else {
        return Vec::new();
    };
    effects.push(Effect::Window(WindowCommand::Raise));
    if session.user().is_none() {
        return Vec::new();
    }
    let mut follow_ups = Vec::new();
    // Prefer the account's current record. A desktop toast lasts across READY, which can
    // temporarily replace the private-channel cache. In that case the toast's original
    // scope still distinguishes a DM from an unknown channel.
    let guild = channels
        .by_id
        .get(channel_id)
        .map(scope_for)
        .or(*scope)
        .map(NotificationScope::guild);
    let guild_changes = guild.is_some_and(|guild| ui.selected_guild != guild);
    if let Some(guild) = guild.filter(|_| guild_changes) {
        follow_ups.push(UserAction::SelectGuild(guild));
    }
    if guild_changes || ui.selected_channel != Some(*channel_id) {
        follow_ups.push(UserAction::SelectChannel(*channel_id));
    }
    follow_ups.push(UserAction::JumpToMessage {
        channel_id: *channel_id,
        message_id: *message_id,
    });
    follow_ups.into_iter().map(CoreEvent::User).collect()
}

/// The original's rules (`validateNotificationData`, `shouldNotifyBasedOnSettings`), once the
/// message is known to be someone else's in a known channel.
fn should_notify(app: &App, channel: &Channel, message: &Message) -> bool {
    if notif_settings::is_blocked(app, message.author.id)
        || app.presence.me.chosen == UserStatus::Dnd
        || MessageFlags::from_bits_retain(message.flags)
            .contains(MessageFlags::SUPPRESS_NOTIFICATIONS)
        || notif_settings::is_muted(app, channel.id)
    {
        return false;
    }
    let level = if is_thread(channel.r#type) {
        notif_settings::thread_level(app, channel, message)
    } else {
        notif_settings::level(app, channel.id)
    };
    match level {
        MessageNotifications::AllMessages => true,
        MessageNotifications::NoMessages => false,
        // Only mentions; an unknown level reads as the original's fallthrough.
        _ => notif_settings::mentions_me(app, message),
    }
}

/// `<author> in #channel` for a guild channel, `<author>` for a DM.
fn title(app: &App, message: &Message, channel: &Channel) -> String {
    let author = user_name(app, message, message.author.id, channel.guild_id)
        .unwrap_or_else(|| UNKNOWN_USER_NAME.to_owned());
    match channel.name.as_deref() {
        Some(name) if channel.guild_id.is_some() && !name.is_empty() => {
            format!("{author} in #{name}")
        }
        _ => author,
    }
}

/// The message as one plain string of at most [`BODY_MAX_CHARS`] characters: the content
/// with mentions and custom emoji written as names (Markdown is kept, as the Electron
/// client does), or the poll or the first attachment's name when there is no text.
pub(crate) fn body(app: &App, message: &Message, guild: Option<Snowflake>) -> String {
    let text = plaintext(app, message, guild);
    let text = text.trim();
    if text.is_empty() {
        let preview = poll_summary(message).unwrap_or_else(|| attachment_preview(message));
        return truncate(&preview);
    }
    truncate(text)
}

fn attachment_preview(message: &Message) -> String {
    message
        .attachments
        .first()
        .map(|attachment| format!("Attachment: {}", attachment.filename))
        .unwrap_or_default()
}

fn truncate(text: &str) -> String {
    if text.chars().count() <= BODY_MAX_CHARS {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(BODY_MAX_CHARS - 1).collect();
    cut.push('…');
    cut
}

/// Replaces `<@id>`, `<@!id>`, `<@&id>`, `<#id>`, `<:name:id>` and `<a:name:id>` by the
/// names they stand for. A reference the client cannot resolve stays as it was written.
fn plaintext(app: &App, message: &Message, guild: Option<Snowflake>) -> String {
    let mut out = String::with_capacity(message.content.len());
    let mut rest = message.content.as_str();
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        let resolved = tail
            .find('>')
            .and_then(|end| resolve(app, message, guild, &tail[1..end]).map(|text| (text, end)));
        if let Some((text, end)) = resolved {
            out.push_str(&text);
            rest = &tail[end + 1..];
        } else {
            out.push('<');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

/// What the inside of a `<…>` reference reads as, or `None` if it is not one the client
/// can name.
fn resolve(app: &App, message: &Message, guild: Option<Snowflake>, token: &str) -> Option<String> {
    if let Some(role) = token.strip_prefix("@&") {
        let role = snowflake(role)?;
        let record = app.guilds.by_id.get(&guild?)?;
        return Some(format!("@{}", record.roles.get(&role)?.name));
    }
    if let Some(user) = token.strip_prefix('@') {
        let user = snowflake(user.strip_prefix('!').unwrap_or(user))?;
        return Some(format!("@{}", user_name(app, message, user, guild)?));
    }
    if let Some(channel) = token.strip_prefix('#') {
        let channel = app.channels.by_id.get(&snowflake(channel)?)?;
        let name = channel.name.as_deref().filter(|name| !name.is_empty())?;
        return Some(format!("#{name}"));
    }
    let emoji = token
        .strip_prefix("a:")
        .or_else(|| token.strip_prefix(':'))?;
    let (name, id) = emoji.split_once(':')?;
    snowflake(id)?;
    let named = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-'));
    named.then(|| format!(":{name}:"))
}

fn snowflake(digits: &str) -> Option<Snowflake> {
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().map(Snowflake)
}

/// What to call a user: as [`display_name`] does, else by the user object the message
/// itself carries (its author and its `mentions`). `None` for a user nobody has named.
fn user_name(
    app: &App,
    message: &Message,
    user_id: Snowflake,
    guild: Option<Snowflake>,
) -> Option<String> {
    let known = app.users.get(user_id).is_some()
        || guild
            .and_then(|guild| app.guilds.by_id.get(&guild))
            .is_some_and(|record| record.members.contains_key(&user_id));
    if known {
        return Some(display_name(app, user_id, guild));
    }
    std::iter::once(&message.author)
        .chain(&message.mentions)
        .find(|user| user.id == user_id)
        .and_then(|user| {
            [user.global_name.as_deref(), Some(user.username.as_str())]
                .into_iter()
                .flatten()
                .find(|name| !name.is_empty())
        })
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::test_support::{general_named, message_create, ready_with, second, two};

    #[test]
    fn notification_of_solo_view_unchanged() {
        // What `App::apply` sends for the event is what the solo view gives, and it is the
        // one-account notification: Ada in "general", the message's text.
        let app = ready_with(|_| {});
        let event = message_create();
        let solo = notification_for(&ClientView::solo(&app), AccountKey::FIRST, &event)
            .expect("a notification");
        assert_eq!(solo.title, "ada in #general");
        assert_eq!(solo.body, "hello from the gateway");

        let mut applied = app.clone();
        let sent: Vec<Notification> = applied
            .apply(event)
            .into_iter()
            .filter_map(|effect| match effect {
                Effect::Notify(notification) => Some(notification),
                _ => None,
            })
            .collect();
        assert_eq!(sent, vec![solo]);

        // An account the view does not hold gets none.
        assert!(notification_for(&ClientView::solo(&app), second(), &message_create()).is_none());
    }

    #[test]
    fn notification_reads_only_the_from_account() {
        // Both accounts hold a channel of the same id; the second calls it "elsewhere".
        let first = ready_with(|_| {});
        let other = ready_with(general_named("elsewhere"));
        let view = two(&first, &other);
        let event = message_create();
        let from_first =
            notification_for(&view, AccountKey::FIRST, &event).expect("a notification");
        let from_second = notification_for(&view, second(), &event).expect("a notification");
        assert!(
            from_first.title.ends_with("in #general"),
            "{}",
            from_first.title
        );
        assert!(
            from_second.title.ends_with("in #elsewhere"),
            "{}",
            from_second.title
        );
    }
}

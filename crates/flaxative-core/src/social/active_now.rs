//! Friends' Active Now cards, from the current account's voice states and relationships.
//!
//! Follows official `useActiveFriendVoiceStates.ts`. No separate discovery or subscription:
//! only already-known, visible rooms seeded by self or a friend sharing with this account.

use std::collections::BTreeSet;

use fluxer_proto::models::RelationshipType;
use fluxer_proto::{Channel, ChannelType, Permissions, Snowflake};

use crate::media_urls::{Avatar, default_avatar_index, member_avatar, user_avatar};
use crate::selectors::{members::display_name, sidebar::dm_name};
use crate::voice::VoiceTarget;
use crate::{App, Auth};

pub const AVATAR_SIZE: u16 = 20;
pub const MAX_AVATARS: usize = 5;

/// Account-synced privacy preference, with the canonical default (shown).
#[must_use]
pub fn shown(app: &App) -> bool {
    let queue = &app.user_settings.queue;
    !queue.prefs_unreadable()
        && queue
            .prefs()
            .is_none_or(|prefs| prefs.privacy.show_active_now_value())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomAction {
    Open,
    Join,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Participant {
    pub id: Snowflake,
    pub name: String,
    pub avatar: Avatar,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activity {
    pub target: VoiceTarget,
    pub channel_name: String,
    pub guild_name: Option<String>,
    pub participants: Vec<Participant>,
    pub streaming: bool,
    pub action: Option<RoomAction>,
}

fn room(app: &App, me: Snowflake, channel_id: Snowflake) -> Option<&Channel> {
    let channel = app.channels.by_id.get(&channel_id)?;
    match (channel.guild_id, channel.r#type) {
        (Some(guild_id), ChannelType::GuildVoice) if app.guilds.by_id.contains_key(&guild_id) => {
            app.guilds
                .permissions_in(me, channel)
                .contains(Permissions::VIEW_CHANNEL)
                .then_some(channel)
        }
        (None, ChannelType::Dm | ChannelType::GroupDm) => Some(channel),
        _ => None,
    }
}

fn belongs_to_room(channel: &Channel, me: Snowflake, user: Snowflake) -> bool {
    channel.guild_id.is_some() || user == me || channel.recipients.iter().any(|u| u.id == user)
}

fn shares(app: &App, me: Snowflake, user: Snowflake) -> bool {
    user == me
        || app.social.relationship(user).is_some_and(|relationship| {
            relationship.r#type == RelationshipType::Friend
                && relationship.friend_shares_voice_activity
        })
}

fn selected_action(app: &App, me: Snowflake, channel: &Channel) -> Option<RoomAction> {
    let target = VoiceTarget {
        guild_id: channel.guild_id,
        channel_id: channel.id,
    };
    let connection = &app.voice.connection;
    if matches!(
        connection,
        crate::voice::VoiceConnection::Connected { .. }
            | crate::voice::VoiceConnection::Reconnecting { .. }
    ) && connection.target() == Some(target)
    {
        return Some(RoomAction::Open);
    }
    if connection.target() == Some(target)
        && !matches!(connection, crate::voice::VoiceConnection::Failed { .. })
    {
        return None; // An existing join is pending.
    }
    if let Some(guild) = channel.guild_id {
        let timed_out = app
            .guilds
            .by_id
            .get(&guild)
            .and_then(|record| record.members.get(&me))
            .and_then(|member| member.communication_disabled_until)
            .is_some_and(|until| until.unix_millis() > app.notif_settings.now().unix_millis());
        if timed_out
            || !app
                .guilds
                .permissions_in(me, channel)
                .contains(Permissions::CONNECT)
        {
            return None;
        }
    }
    let peer_to_peer = app.voice.states.in_channel(channel.id).any(|state| {
        state.guild_id == channel.guild_id
            && belongs_to_room(channel, me, state.user_id)
            && state.p2p
    });
    (!peer_to_peer && !app.voice.is_full(target, &app.channels)).then_some(RoomAction::Join)
}

/// Channels revealed by already-known voice states, one card per channel.
#[must_use]
pub fn activities(app: &App) -> Vec<Activity> {
    if !shown(app) {
        return Vec::new();
    }
    let Some(me) = app.session.user().map(|user| user.id) else {
        return Vec::new();
    };
    let active = app
        .voice
        .states
        .iter()
        .filter(|state| shares(app, me, state.user_id))
        .filter_map(|state| {
            let channel = room(app, me, state.channel_id?)?;
            (state.guild_id == channel.guild_id && belongs_to_room(channel, me, state.user_id))
                .then_some(channel.id)
        })
        .collect::<BTreeSet<_>>();

    let mut cards: Vec<_> = active
        .into_iter()
        .filter_map(|id| {
            let channel = room(app, me, id)?;
            let guild = channel.guild_id.and_then(|id| app.guilds.by_id.get(&id));
            let mut people = BTreeSet::new();
            let mut streaming = false;
            for state in app.voice.states.in_channel(id) {
                if state.guild_id != channel.guild_id
                    || !belongs_to_room(channel, me, state.user_id)
                    || app
                        .social
                        .relationship(state.user_id)
                        .is_some_and(|r| r.r#type == RelationshipType::Blocked)
                {
                    continue;
                }
                streaming |= state.self_stream && shares(app, me, state.user_id);
                people.insert(state.user_id);
            }
            let mut participants: Vec<_> = people
                .into_iter()
                .filter_map(|user_id| {
                    let member = guild.and_then(|g| g.members.get(&user_id));
                    let user = super::user_of(app, user_id)
                        .or_else(|| channel.recipients.iter().find(|user| user.id == user_id))?;
                    let avatar = match &app.session.auth {
                        Auth::LoggedIn { endpoints, .. } => match channel.guild_id {
                            Some(guild_id) => member_avatar(
                                endpoints,
                                guild_id,
                                user,
                                member.and_then(|m| m.avatar.as_deref()),
                                AVATAR_SIZE,
                            ),
                            None => user_avatar(endpoints, user, AVATAR_SIZE),
                        },
                        _ => Avatar::Default(default_avatar_index(user_id)),
                    };
                    Some(Participant {
                        id: user_id,
                        name: display_name(app, user_id, channel.guild_id),
                        avatar,
                    })
                })
                .collect();
            participants.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
            Some(Activity {
                target: VoiceTarget {
                    guild_id: channel.guild_id,
                    channel_id: id,
                },
                channel_name: if channel.guild_id.is_none() {
                    dm_name(app, channel)
                } else {
                    channel.name.clone().unwrap_or_default()
                },
                guild_name: guild.map(|record| record.guild.name.clone()),
                participants,
                streaming,
                action: selected_action(app, me, channel),
            })
        })
        .collect();
    cards.sort_by_key(|card| {
        (
            std::cmp::Reverse(card.participants.len()),
            card.target.channel_id,
        )
    });
    cards
}

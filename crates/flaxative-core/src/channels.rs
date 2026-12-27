//! The channels domain: guild channels and DMs in one map, by id.
//!
//! Which guild a channel belongs to is its `guild_id` (`None` for DMs and group DMs); the
//! guild's own list of channel ids is kept by [`Guilds`](crate::Guilds).
//!
//! The recipients of a group DM follow `CHANNEL_RECIPIENT_ADD` and `CHANNEL_RECIPIENT_REMOVE`.

use std::collections::{BTreeMap, HashMap};

use fluxer_proto::{Channel, ChannelType, GatewayEvent, GuildReadyData, Snowflake};

use crate::chat::Threads;
use crate::chat::threads::is_thread;

/// The original's type label of a channel (`ChannelUtils.getName`, `ChannelUtils.tsx`): what
/// it shows in place of the name of a channel that has none (Text chat spec §18.2, #479).
#[must_use]
pub fn type_label(channel: &Channel) -> &'static str {
    let nsfw = channel.nsfw;
    match channel.r#type {
        ChannelType::GuildVoice if nsfw => "Voice (mature)",
        ChannelType::GuildVoice => "Voice",
        ChannelType::GuildCategory => "Category",
        ChannelType::GuildLink if nsfw => "Link (mature)",
        ChannelType::GuildLink => "Link",
        ChannelType::GuildAnnouncement if nsfw => "Announcement (mature)",
        ChannelType::GuildAnnouncement => "Announcement",
        ChannelType::AnnouncementThread
        | ChannelType::PublicThread
        | ChannelType::PrivateThread => "Thread",
        ChannelType::GuildForum => "Forum",
        ChannelType::GuildMedia => "Media",
        _ if nsfw => "Text (mature)",
        _ => "Text",
    }
}

/// A channel's name, or its [`type_label`] when it has none (`channel.name?.trim() ||
/// ChannelUtils.getName(channel)`).
#[must_use]
pub fn name_or_type_label(channel: &Channel) -> String {
    channel
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| type_label(channel))
        .to_owned()
}

/// Every channel the client knows: guild channels (categories included) and DMs.
#[derive(Clone, Debug, Default)]
pub struct Channels {
    pub by_id: HashMap<Snowflake, Channel>,
    account_user_id: Option<Snowflake>,
}

impl Channels {
    pub(crate) fn clear(&mut self) {
        self.by_id.clear();
        self.account_user_id = None;
    }

    pub(crate) fn reduce(&mut self, event: &GatewayEvent) {
        match event {
            GatewayEvent::Ready(ready) => {
                self.account_user_id = Some(ready.user.id);
                // READY need not list Personal Notes: keep this account's known row, with its
                // last message id. Never carry another account's row forward.
                let previous_notes = self
                    .by_id
                    .get(&ready.user.id)
                    .filter(|channel| {
                        channel.guild_id.is_none()
                            && channel.r#type == ChannelType::DmPersonalNotes
                    })
                    .cloned();
                self.by_id.clear();
                for data in &ready.guilds {
                    self.insert_guild_channels(data);
                }
                for channel in &ready.private_channels {
                    if !personal_notes_eligible(channel, Some(ready.user.id)) {
                        continue;
                    }
                    self.by_id.insert(channel.id, channel.clone());
                }
                if !self.has_personal_notes(ready.user.id)
                    && let Some(channel) = previous_notes
                {
                    self.by_id.insert(channel.id, channel);
                }
            }
            GatewayEvent::GuildCreate(data) | GatewayEvent::GuildSync(data) => {
                // An unavailable stub says nothing about the channels: keep what is known.
                if data.properties.is_some() {
                    self.remove_guild(data.id);
                    self.insert_guild_channels(data);
                }
            }
            GatewayEvent::GuildDelete { id, unavailable } => {
                if !*unavailable {
                    self.remove_guild(*id);
                }
            }
            GatewayEvent::ChannelCreate(channel) => {
                if personal_notes_eligible(channel, self.account_user_id) {
                    self.by_id.insert(channel.id, (**channel).clone());
                }
            }
            GatewayEvent::ChannelUpdate(channel) => self.update(channel),
            GatewayEvent::ChannelUpdateBulk { channels } => {
                // A reorder made anywhere (`CHANNEL_UPDATE_BULK`): each as `CHANNEL_UPDATE`.
                for channel in channels {
                    self.update(channel);
                }
            }
            GatewayEvent::ChannelDelete(channel) => {
                self.by_id.remove(&channel.id);
            }
            GatewayEvent::ChannelRecipientAdd { channel_id, user } => {
                // A channel the client does not know is not created from this: the server
                // sends the group with `CHANNEL_CREATE` to someone who joins it.
                if let Some(channel) = self.by_id.get_mut(channel_id) {
                    match channel
                        .recipients
                        .iter_mut()
                        .find(|known| known.id == user.id)
                    {
                        Some(known) => *known = user.clone(),
                        None => channel.recipients.push(user.clone()),
                    }
                }
            }
            GatewayEvent::ChannelRecipientRemove { channel_id, user } => {
                if let Some(channel) = self.by_id.get_mut(channel_id) {
                    channel.recipients.retain(|known| known.id != user.id);
                }
            }
            GatewayEvent::ChannelPinsUpdate {
                channel_id,
                last_pin_timestamp,
                ..
            } => {
                if let Some(channel) = self.by_id.get_mut(channel_id) {
                    channel.last_pin_timestamp = *last_pin_timestamp;
                }
            }
            _ => {}
        }
    }

    fn has_personal_notes(&self, user_id: Snowflake) -> bool {
        self.by_id.get(&user_id).is_some_and(|channel| {
            channel.guild_id.is_none() && channel.r#type == ChannelType::DmPersonalNotes
        })
    }

    /// Gives the account its Personal Notes channel, whose id is the user's own, or takes it
    /// away where the instance has them off (`Channels.ts` `syncPersonalNotesChannel`). The
    /// server need not list the channel; one that is already stored is left as it is.
    pub(crate) fn sync_personal_notes(&mut self, enabled: bool) {
        let Some(user_id) = self.account_user_id else {
            return;
        };
        if enabled {
            self.by_id
                .entry(user_id)
                .or_insert_with(|| personal_notes_channel(user_id));
        } else if self.has_personal_notes(user_id) {
            self.by_id.remove(&user_id);
        }
    }

    /// Makes the thread channels those of [`Threads`] (Text chat 18), which decides which
    /// threads exist. A thread's newest message is the newer of the two, as message events
    /// move it here first.
    pub(crate) fn sync_threads(&mut self, threads: &Threads) {
        self.by_id
            .retain(|id, channel| !is_thread(channel.r#type) || threads.by_id.contains_key(id));
        for (id, thread) in &threads.by_id {
            let mut thread = thread.clone();
            if let Some(known) = self.by_id.get(id) {
                thread.last_message_id = thread.last_message_id.max(known.last_message_id);
            }
            self.by_id.insert(*id, thread);
        }
    }

    /// Replaces a channel with the server's. The last message moves with message events,
    /// not channel updates: an update that leaves it out must not make a channel with
    /// messages look empty.
    fn update(&mut self, channel: &Channel) {
        if !personal_notes_eligible(channel, self.account_user_id) {
            return;
        }
        let mut channel = channel.clone();
        if channel.last_message_id.is_none() {
            channel.last_message_id = self
                .by_id
                .get(&channel.id)
                .and_then(|known| known.last_message_id);
        }
        self.by_id.insert(channel.id, channel);
    }

    fn insert_guild_channels(&mut self, data: &GuildReadyData) {
        for channel in &data.channels {
            let mut channel = channel.clone();
            // Inside a guild snapshot the guild is implied; `dm_list` relies on `guild_id`.
            channel.guild_id = Some(data.id);
            if !personal_notes_eligible(&channel, self.account_user_id) {
                continue;
            }
            self.by_id.insert(channel.id, channel);
        }
    }

    fn remove_guild(&mut self, guild_id: Snowflake) {
        self.by_id
            .retain(|_, channel| channel.guild_id != Some(guild_id));
    }
}

fn personal_notes_eligible(channel: &Channel, user_id: Option<Snowflake>) -> bool {
    channel.r#type != ChannelType::DmPersonalNotes
        || (channel.guild_id.is_none() && user_id == Some(channel.id))
}

fn personal_notes_channel(user_id: Snowflake) -> Channel {
    Channel {
        id: user_id,
        guild_id: None,
        name: None,
        topic: None,
        r#type: ChannelType::DmPersonalNotes,
        position: None,
        parent_id: None,
        last_message_id: None,
        last_pin_timestamp: None,
        permission_overwrites: Vec::new(),
        recipients: Vec::new(),
        nsfw: false,
        moderators_see_anonymous_votes: false,
        rate_limit_per_user: None,
        owner_id: None,
        icon: None,
        bitrate: None,
        user_limit: None,
        voice_connection_limit: None,
        rtc_region: None,
        thread_metadata: None,
        message_count: None,
        total_message_sent: None,
        member_count: None,
        member: None,
        nicks: BTreeMap::new(),
        url: None,
        flags: 0,
        applied_tags: Vec::new(),
        member_ids_preview: Vec::new(),
        available_tags: Vec::new(),
        default_reaction_emoji: None,
        default_sort_order: None,
        default_forum_layout: None,
        default_tag_setting: None,
        default_auto_archive_duration: None,
        default_thread_rate_limit_per_user: None,
        newly_created: false,
    }
}

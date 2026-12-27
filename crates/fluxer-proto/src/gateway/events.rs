//! Dispatches (`op` 0) as a typed [`GatewayEvent`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::ProtoError;
use super::chat::{PollOwnVotes, PollVoteEvent, PollVotesEvent, ReactionAddMany, ReactionEvent};
use super::forum::{ForumUnreads, ThreadMemberListUpdate};
use super::member_list::GuildMemberListUpdate;
use super::ready::{GuildReadyData, ReadyPayload};
use super::voice::{CallData, CallDelete, VoiceServerUpdate, VoiceState};
use crate::ChannelType;
use crate::lenient::{lenient_option, lenient_vec};
use crate::models::favorites::Item;
use crate::models::{
    Attachment, Channel, Embed, EntranceSoundPlay, FavoriteMeme, Guild, GuildEmoji, GuildMember,
    GuildNameplatesUpdate, GuildSticker, InviteMetadata, Message, Poll, Presence, ReactionEmoji,
    ReadState, Relationship, RelationshipType, Role, SavedMessage, SoundboardSound,
    SoundboardSoundDelete, ThreadListSync, ThreadMember, ThreadMembersUpdate, UserGuildSettings,
    UserPartial, UserPrivate, UserRef, UserSettings, VoiceChannelEffectSend,
};
use crate::snowflake::Snowflake;
use crate::timestamp::Timestamp;

/// Every dispatch name the Electron client registers a handler for, in the order of the fork's
/// `fluxer_app/src/features/gateway/events/EventRouter.ts` (`createHandlerRegistry`). Kept so a
/// test can prove each one is either typed here or knowingly left untyped. `RESUMED` is not in
/// the list: the fork handles it in the socket, before the router.
pub const DISPATCH_NAMES: [&str; 89] = [
    "READY",
    "AUTH_SESSION_CHANGE",
    "USER_UPDATE",
    "USER_SETTINGS_UPDATE",
    "USER_GUILD_SETTINGS_UPDATE",
    "USER_PINNED_DMS_UPDATE",
    "USER_NOTE_UPDATE",
    "OPERATOR_PASS_UPDATE",
    "USER_CONNECTIONS_UPDATE",
    "WEBAUTHN_CREDENTIALS_UPDATE",
    "GUILD_CREATE",
    "GUILD_UPDATE",
    "GUILD_DELETE",
    "GUILD_BAN_ADD",
    "GUILD_BAN_REMOVE",
    "GUILD_EMOJIS_UPDATE",
    "GUILD_STICKERS_UPDATE",
    "GUILD_SOUNDBOARD_SOUND_CREATE",
    "GUILD_SOUNDBOARD_SOUND_UPDATE",
    "GUILD_SOUNDBOARD_SOUND_DELETE",
    "GUILD_SYNC",
    "GUILD_MEMBER_ADD",
    "GUILD_MEMBER_UPDATE",
    "GUILD_MEMBER_REMOVE",
    "GUILD_MEMBERS_CHUNK",
    "GUILD_MEMBER_LIST_UPDATE",
    "GUILD_COUNTS_UPDATE",
    "GUILD_HEALTH_UPDATE",
    "CHANNEL_MEMBER_COUNTS_UPDATE",
    "GUILD_ROLE_CREATE",
    "GUILD_ROLE_UPDATE",
    "GUILD_ROLE_DELETE",
    "GUILD_ROLE_UPDATE_BULK",
    "CHANNEL_CREATE",
    "CHANNEL_UPDATE",
    "CHANNEL_UPDATE_BULK",
    "CHANNEL_DELETE",
    "THREAD_CREATE",
    "THREAD_UPDATE",
    "THREAD_DELETE",
    "THREAD_LIST_SYNC",
    "THREAD_MEMBER_UPDATE",
    "THREAD_MEMBERS_UPDATE",
    "THREAD_MEMBER_LIST_UPDATE",
    "FORUM_UNREADS",
    "PASSIVE_UPDATES",
    "CHANNEL_PINS_UPDATE",
    "CHANNEL_PINS_ACK",
    "CHANNEL_RECIPIENT_ADD",
    "CHANNEL_RECIPIENT_REMOVE",
    "MESSAGE_CREATE",
    "MESSAGE_UPDATE",
    "MESSAGE_DELETE",
    "MESSAGE_DELETE_BULK",
    "MESSAGE_ACK",
    "MESSAGE_REACTION_ADD",
    "MESSAGE_REACTION_ADD_MANY",
    "MESSAGE_REACTION_REMOVE",
    "MESSAGE_REACTION_REMOVE_ALL",
    "MESSAGE_REACTION_REMOVE_EMOJI",
    "MESSAGE_POLL_VOTE_ADD",
    "MESSAGE_POLL_VOTE_ADD_MANY",
    "MESSAGE_POLL_VOTE_REMOVE",
    "MESSAGE_POLL_VOTE_REMOVE_MANY",
    "MESSAGE_POLL_OWN_VOTES_UPDATE",
    "TYPING_START",
    "RECENT_MENTION_DELETE",
    "SAVED_MESSAGE_CREATE",
    "SAVED_MESSAGE_DELETE",
    "PRESENCE_UPDATE",
    "PRESENCE_UPDATE_BULK",
    "VOICE_STATE_UPDATE",
    "VOICE_SERVER_UPDATE",
    "VOICE_SIGNAL",
    "CALL_CREATE",
    "CALL_UPDATE",
    "CALL_DELETE",
    "ENTRANCE_SOUND_PLAY",
    "VOICE_CHANNEL_EFFECT_SEND",
    "INVITE_CREATE",
    "INVITE_DELETE",
    "RELATIONSHIP_ADD",
    "RELATIONSHIP_UPDATE",
    "RELATIONSHIP_REMOVE",
    "WEBHOOKS_UPDATE",
    "FAVORITE_MEME_CREATE",
    "FAVORITE_MEME_UPDATE",
    "FAVORITE_MEME_DELETE",
    "SESSIONS_REPLACE",
];

/// Dispatch names [`GatewayEvent::from_dispatch`] turns into a typed variant: 76 of the
/// [`DISPATCH_NAMES`], plus `RESUMED`, `READ_STATE_UPDATE` and the fork's
/// `GUILD_NAMEPLATES_UPDATE` (member cosmetics; the Electron client has no handler for it) and
/// `GUILD_TAG_UPDATE` (community tags, #1530), and the three `FAVORITE_ITEM_*` of the Favorites
/// library.
pub const TYPED_DISPATCH_NAMES: [&str; 83] = [
    "RESUMED",
    "READ_STATE_UPDATE",
    "READY",
    "USER_UPDATE",
    "USER_SETTINGS_UPDATE",
    "GUILD_CREATE",
    "GUILD_UPDATE",
    "GUILD_DELETE",
    "GUILD_SYNC",
    "GUILD_MEMBER_ADD",
    "GUILD_MEMBER_UPDATE",
    "GUILD_MEMBER_REMOVE",
    "GUILD_MEMBER_LIST_UPDATE",
    "GUILD_ROLE_CREATE",
    "GUILD_ROLE_UPDATE",
    "GUILD_ROLE_DELETE",
    "CHANNEL_CREATE",
    "CHANNEL_UPDATE",
    "CHANNEL_DELETE",
    "MESSAGE_CREATE",
    "MESSAGE_UPDATE",
    "MESSAGE_DELETE",
    "MESSAGE_DELETE_BULK",
    "MESSAGE_ACK",
    "TYPING_START",
    "PRESENCE_UPDATE",
    "VOICE_STATE_UPDATE",
    "VOICE_SERVER_UPDATE",
    "CALL_CREATE",
    "CALL_UPDATE",
    "CALL_DELETE",
    "GUILD_SOUNDBOARD_SOUND_CREATE",
    "GUILD_SOUNDBOARD_SOUND_UPDATE",
    "GUILD_SOUNDBOARD_SOUND_DELETE",
    "VOICE_CHANNEL_EFFECT_SEND",
    "ENTRANCE_SOUND_PLAY",
    "GUILD_EMOJIS_UPDATE",
    "GUILD_STICKERS_UPDATE",
    "THREAD_CREATE",
    "THREAD_UPDATE",
    "THREAD_DELETE",
    "THREAD_LIST_SYNC",
    "THREAD_MEMBER_UPDATE",
    "THREAD_MEMBERS_UPDATE",
    "FAVORITE_MEME_CREATE",
    "FAVORITE_MEME_UPDATE",
    "FAVORITE_MEME_DELETE",
    // Text chat.
    "MESSAGE_REACTION_ADD",
    "MESSAGE_REACTION_ADD_MANY",
    "MESSAGE_REACTION_REMOVE",
    "MESSAGE_REACTION_REMOVE_ALL",
    "MESSAGE_REACTION_REMOVE_EMOJI",
    "MESSAGE_POLL_VOTE_ADD",
    "MESSAGE_POLL_VOTE_ADD_MANY",
    "MESSAGE_POLL_VOTE_REMOVE",
    "MESSAGE_POLL_VOTE_REMOVE_MANY",
    "MESSAGE_POLL_OWN_VOTES_UPDATE",
    "CHANNEL_PINS_UPDATE",
    "CHANNEL_PINS_ACK",
    "CHANNEL_RECIPIENT_ADD",
    "CHANNEL_RECIPIENT_REMOVE",
    "SAVED_MESSAGE_CREATE",
    "SAVED_MESSAGE_DELETE",
    "RECENT_MENTION_DELETE",
    "RELATIONSHIP_ADD",
    "RELATIONSHIP_UPDATE",
    "RELATIONSHIP_REMOVE",
    // Text chat: channel types.
    "FORUM_UNREADS",
    "THREAD_MEMBER_LIST_UPDATE",
    // Daily use.
    "USER_GUILD_SETTINGS_UPDATE",
    "PASSIVE_UPDATES",
    "USER_NOTE_UPDATE",
    // Server administration.
    "GUILD_ROLE_UPDATE_BULK",
    "CHANNEL_UPDATE_BULK",
    "GUILD_BAN_ADD",
    "GUILD_BAN_REMOVE",
    "INVITE_CREATE",
    "INVITE_DELETE",
    // Member cosmetics.
    "GUILD_NAMEPLATES_UPDATE",
    // Community tags (#1530).
    "GUILD_TAG_UPDATE",
    // Favorites library (#9).
    "FAVORITE_ITEM_CREATE",
    "FAVORITE_ITEM_UPDATE",
    "FAVORITE_ITEM_DELETE",
];

/// The [`DISPATCH_NAMES`] the client does not model yet (the name dates from Foundation, which
/// left 62 of them; text chat typed 28 more, daily use 3, server administration 6). They arrive as
/// [`GatewayEvent::Unknown`]; the sub-project that needs one moves it to
/// [`TYPED_DISPATCH_NAMES`] with a variant and a fixture.
pub const UNTYPED_IN_FOUNDATION: [&str; 13] = [
    "AUTH_SESSION_CHANGE",
    "USER_PINNED_DMS_UPDATE",
    "OPERATOR_PASS_UPDATE",
    "USER_CONNECTIONS_UPDATE",
    "WEBAUTHN_CREDENTIALS_UPDATE",
    "GUILD_MEMBERS_CHUNK",
    "GUILD_COUNTS_UPDATE",
    "GUILD_HEALTH_UPDATE",
    "CHANNEL_MEMBER_COUNTS_UPDATE",
    "PRESENCE_UPDATE_BULK",
    "VOICE_SIGNAL",
    "WEBHOOKS_UPDATE",
    "SESSIONS_REPLACE",
];

/// `d` of `MESSAGE_UPDATE`. The server sends the whole message after an edit, but only the
/// changed members for other updates (an embed resolving, a pin), so everything except the two
/// ids is optional: `None` means "not in this update", never "cleared".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MessageUpdate {
    /// The message.
    pub id: Snowflake,
    /// The channel it is in.
    pub channel_id: Snowflake,
    /// New text, when the update carries it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// When the message was edited; absent or `null` when this update is not an edit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited_timestamp: Option<Timestamp>,
    /// New embeds, when the update carries them. Entries that do not parse are dropped.
    #[serde(
        default,
        deserialize_with = "crate::lenient::lenient_opt_vec",
        skip_serializing_if = "Option::is_none"
    )]
    pub embeds: Option<Vec<Embed>>,
    /// New attachments, when the update carries them. Entries that do not parse are dropped.
    #[serde(
        default,
        deserialize_with = "crate::lenient::lenient_opt_vec",
        skip_serializing_if = "Option::is_none"
    )]
    pub attachments: Option<Vec<Attachment>>,
    /// New pinned state, when the update carries it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
    /// New message flags, when the update carries them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flags: Option<u64>,
    /// New user mentions, when the update carries them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mentions: Option<Vec<UserPartial>>,
    /// The poll, when the update carries it. Never says how the user voted, and leaves the
    /// counts out while the poll hides them from someone.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub poll: Option<Box<Poll>>,
}

/// `d` of `PASSIVE_UPDATES` (`fork:fluxer_gateway/src/guild/guild_passive_sync.erl:211-217`):
/// what changed in a guild the session follows passively since the last one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PassiveUpdates {
    /// The guild.
    pub guild_id: Snowflake,
    /// Channel id → its new last message id, for the channels that changed. An entry whose
    /// key or value is not an id is dropped.
    #[serde(default, deserialize_with = "id_map")]
    pub channels: BTreeMap<Snowflake, Snowflake>,
    /// Voice connections that changed (`channel_id` `None`: it left). Absent when none did;
    /// an entry the client cannot read is dropped.
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub voice_states: Vec<VoiceState>,
}

/// Reads an object of id → id, dropping (with a warning) the entries that are not.
fn id_map<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<Snowflake, Snowflake>, D::Error> {
    let Value::Object(entries) = Value::deserialize(deserializer)? else {
        return Ok(BTreeMap::new());
    };
    Ok(entries
        .into_iter()
        .filter_map(|(key, value)| {
            let entry = key.parse().ok().zip(value.as_str()?.parse().ok());
            if entry.is_none() {
                tracing::warn!("skipping a passive update entry that is not an id pair");
            }
            entry
        })
        .collect())
}

/// A dispatch, by name.
///
/// Build one with [`GatewayEvent::from_dispatch`]. The `Deserialize` impl reads the
/// `{"t": name, "d": payload}` form and exists for `from_dispatch`; it rejects names it does
/// not know instead of producing [`GatewayEvent::Unknown`].
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "t", content = "d", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GatewayEvent {
    /// `READY`: the session started; the full initial state.
    Ready(Box<ReadyPayload>),
    /// `RESUMED`: a `RESUME` was accepted and missed dispatches have been replayed.
    Resumed,
    /// `MESSAGE_CREATE`.
    MessageCreate(Box<Message>),
    /// `MESSAGE_UPDATE`.
    MessageUpdate(Box<MessageUpdate>),
    /// `MESSAGE_DELETE`.
    MessageDelete {
        /// The deleted message.
        id: Snowflake,
        /// The channel it was in.
        channel_id: Snowflake,
        /// The guild, for guild channels.
        #[serde(default)]
        guild_id: Option<Snowflake>,
    },
    /// `MESSAGE_DELETE_BULK` (`MessageGatewayDispatch.ts:140-158`).
    MessageDeleteBulk {
        /// The channel they were in.
        channel_id: Snowflake,
        /// The deleted messages.
        ids: Vec<Snowflake>,
        /// The guild, for guild channels.
        #[serde(default)]
        guild_id: Option<Snowflake>,
    },
    /// `MESSAGE_ACK`: the user read a channel up to a message, here or on another device.
    MessageAck {
        /// The channel.
        channel_id: Snowflake,
        /// The last message read.
        message_id: Snowflake,
        /// Mentions still unread after it.
        #[serde(default)]
        mention_count: u32,
    },
    /// `TYPING_START`.
    TypingStart {
        /// Where.
        channel_id: Snowflake,
        /// Who.
        user_id: Snowflake,
        /// When, in Unix seconds.
        timestamp: u64,
        /// The guild, for guild channels.
        #[serde(default)]
        guild_id: Option<Snowflake>,
    },
    /// `CHANNEL_CREATE`.
    ChannelCreate(Box<Channel>),
    /// `CHANNEL_UPDATE`.
    ChannelUpdate(Box<Channel>),
    /// `CHANNEL_DELETE`. The payload may be as little as `{id, type, guild_id}`.
    ChannelDelete(Box<Channel>),
    /// `CHANNEL_UPDATE_BULK`: channels a reorder (or a permission sync) changed, whole
    /// (`ChannelOperationsService.ts:640-666`). An entry that does not parse is dropped.
    ChannelUpdateBulk {
        /// The changed channels as they are now.
        #[serde(default, deserialize_with = "lenient_vec")]
        channels: Vec<Channel>,
    },
    /// `GUILD_CREATE`: a guild became available or was joined.
    GuildCreate(Box<GuildReadyData>),
    /// `GUILD_SYNC`: the guild's state again, after an op 14 asked for it (`sync`) or made the
    /// guild active. Handled like `GUILD_CREATE`; `members` is partial.
    GuildSync(Box<GuildReadyData>),
    /// `GUILD_UPDATE`: the guild object changed (not its channels, roles or members).
    GuildUpdate(Box<Guild>),
    /// `GUILD_DELETE`.
    GuildDelete {
        /// The guild.
        id: Snowflake,
        /// `true`: an outage, the user is still a member. `false`: the user left or was removed.
        #[serde(default)]
        unavailable: bool,
    },
    /// `GUILD_MEMBER_ADD`. On the wire the member's fields sit beside `guild_id`.
    GuildMemberAdd {
        /// The guild.
        guild_id: Snowflake,
        /// The new member.
        #[serde(flatten)]
        member: Box<GuildMember>,
    },
    /// `GUILD_MEMBER_UPDATE`. Same shape as `GUILD_MEMBER_ADD`; the member replaces the old one.
    GuildMemberUpdate {
        /// The guild.
        guild_id: Snowflake,
        /// The member as it is now.
        #[serde(flatten)]
        member: Box<GuildMember>,
    },
    /// `GUILD_MEMBER_REMOVE`.
    GuildMemberRemove {
        /// The guild.
        guild_id: Snowflake,
        /// Who left. The server sends `{"id"}` only.
        user: UserRef,
    },
    /// `GUILD_MEMBER_LIST_UPDATE`: the subscribed ranges of a channel's member list, after an
    /// op 14 asked for them and whenever the list changes.
    GuildMemberListUpdate(Box<GuildMemberListUpdate>),
    /// `GUILD_ROLE_CREATE`.
    GuildRoleCreate {
        /// The guild.
        guild_id: Snowflake,
        /// The new role.
        role: Role,
    },
    /// `GUILD_ROLE_UPDATE`.
    GuildRoleUpdate {
        /// The guild.
        guild_id: Snowflake,
        /// The role as it is now.
        role: Role,
    },
    /// `GUILD_ROLE_DELETE`.
    GuildRoleDelete {
        /// The guild.
        guild_id: Snowflake,
        /// The deleted role.
        role_id: Snowflake,
    },
    /// `GUILD_ROLE_UPDATE_BULK`: several roles changed at once, after a reorder
    /// (`fluxer_api/src/api/guild/services/GuildRoleService.ts:1076-1083`).
    GuildRoleUpdateBulk {
        /// The guild (added by the gateway).
        guild_id: Snowflake,
        /// The roles that changed, as they are now; not the guild's whole list. A role that
        /// does not parse is dropped.
        #[serde(default, deserialize_with = "lenient_vec")]
        roles: Vec<Role>,
    },
    /// `PRESENCE_UPDATE`: someone else's presence. (The client's own is op 3,
    /// [`PresenceUpdate`](super::PresenceUpdate).)
    PresenceUpdate(Box<Presence>),
    /// `USER_UPDATE`: the logged-in user changed.
    UserUpdate(Box<UserPrivate>),
    /// `USER_SETTINGS_UPDATE`.
    UserSettingsUpdate(UserSettings),
    /// `READ_STATE_UPDATE`. The fork's server does not send this name today (read markers move
    /// with `MESSAGE_ACK`); the variant is reserved by the Foundation plan.
    ReadStateUpdate(ReadState),
    /// `VOICE_STATE_UPDATE`: one voice connection joined, moved, left (`channel_id` is `None`)
    /// or changed its flags. The user's own connections arrive here too.
    VoiceStateUpdate(Box<VoiceState>),
    /// `VOICE_SERVER_UPDATE`: the answer to an op 4 join, with the LiveKit endpoint and token.
    /// Sent again when the token is refreshed or the call changes region. Holds secrets: its
    /// `Debug` redacts them.
    VoiceServerUpdate(VoiceServerUpdate),
    /// `CALL_CREATE`: a call started in a DM the user is in.
    CallCreate(CallData),
    /// `CALL_UPDATE`: who is ringing or connected changed.
    CallUpdate(CallData),
    /// `CALL_DELETE`: the call ended.
    CallDelete(CallDelete),
    /// `GUILD_SOUNDBOARD_SOUND_CREATE`: a sound was uploaded to a guild's soundboard.
    GuildSoundboardSoundCreate(SoundboardSound),
    /// `GUILD_SOUNDBOARD_SOUND_UPDATE`: the sound as it is now (name, volume or emoji changed).
    GuildSoundboardSoundUpdate(SoundboardSound),
    /// `GUILD_SOUNDBOARD_SOUND_DELETE`.
    GuildSoundboardSoundDelete(SoundboardSoundDelete),
    /// `VOICE_CHANNEL_EFFECT_SEND`: someone in the user's voice channel played a soundboard
    /// sound; the sender receives it too. The client downloads `url` and plays it locally.
    VoiceChannelEffectSend(VoiceChannelEffectSend),
    /// `ENTRANCE_SOUND_PLAY`: someone who joined the user's voice channel has an entrance
    /// sound; the client downloads `url` and plays it locally.
    EntranceSoundPlay(EntranceSoundPlay),
    /// `GUILD_EMOJIS_UPDATE`: the guild's emoji, all of them.
    GuildEmojisUpdate {
        /// The guild.
        guild_id: Snowflake,
        /// The full list. Entries that do not parse are dropped.
        #[serde(deserialize_with = "lenient_vec")]
        emojis: Vec<GuildEmoji>,
    },
    /// `GUILD_STICKERS_UPDATE`: the guild's stickers, all of them.
    GuildStickersUpdate {
        /// The guild.
        guild_id: Snowflake,
        /// The full list. Entries that do not parse are dropped.
        #[serde(deserialize_with = "lenient_vec")]
        stickers: Vec<GuildSticker>,
    },
    /// `THREAD_CREATE`: a thread the user can see was created ([`Channel::newly_created`]) or
    /// became visible.
    ThreadCreate(Box<Channel>),
    /// `THREAD_UPDATE`: the thread as it is now (name, archive state, counts).
    ThreadUpdate(Box<Channel>),
    /// `THREAD_DELETE`.
    ThreadDelete {
        /// The thread.
        id: Snowflake,
        /// Its guild.
        guild_id: Snowflake,
        /// Its channel.
        #[serde(default)]
        parent_id: Option<Snowflake>,
        /// Its type.
        #[serde(rename = "type")]
        r#type: ChannelType,
    },
    /// `THREAD_LIST_SYNC`: the threads of a guild the user can see, replacing what the client
    /// had for the synced scope.
    ThreadListSync(Box<ThreadListSync>),
    /// `THREAD_MEMBER_UPDATE`: the user's own membership in a thread changed (joined, muted).
    ThreadMemberUpdate(Box<ThreadMember>),
    /// `THREAD_MEMBERS_UPDATE`: members joined or left a thread.
    ThreadMembersUpdate(Box<ThreadMembersUpdate>),
    /// `THREAD_MEMBER_LIST_UPDATE`: the members of a thread named in op 14
    /// `thread_member_lists`.
    ThreadMemberListUpdate(ThreadMemberListUpdate),
    /// `FORUM_UNREADS`: the answer to op 28, the unread counts of some forum posts.
    ForumUnreads(ForumUnreads),
    /// `FAVORITE_MEME_CREATE`: the user saved media, here or on another device.
    FavoriteMemeCreate(Box<FavoriteMeme>),
    /// `FAVORITE_MEME_UPDATE`: the saved item as it is now.
    FavoriteMemeUpdate(Box<FavoriteMeme>),
    /// `FAVORITE_MEME_DELETE`.
    FavoriteMemeDelete {
        /// The removed item.
        meme_id: Snowflake,
    },
    /// `MESSAGE_REACTION_ADD`: one reaction, when the gateway's 650 ms batch had only this one.
    #[serde(rename = "MESSAGE_REACTION_ADD")]
    ReactionAdd(ReactionEvent),
    /// `MESSAGE_REACTION_ADD_MANY`: the batched reactions added to one message.
    #[serde(rename = "MESSAGE_REACTION_ADD_MANY")]
    ReactionAddMany(ReactionAddMany),
    /// `MESSAGE_REACTION_REMOVE`: someone removed their reaction (or a moderator removed it).
    #[serde(rename = "MESSAGE_REACTION_REMOVE")]
    ReactionRemove(ReactionEvent),
    /// `MESSAGE_REACTION_REMOVE_ALL`: every reaction of a message was cleared.
    #[serde(rename = "MESSAGE_REACTION_REMOVE_ALL")]
    ReactionRemoveAll {
        /// The channel.
        channel_id: Snowflake,
        /// The message.
        message_id: Snowflake,
        /// The guild, for guild channels.
        #[serde(default)]
        guild_id: Option<Snowflake>,
    },
    /// `MESSAGE_REACTION_REMOVE_EMOJI`: every reaction with one emoji was cleared.
    #[serde(rename = "MESSAGE_REACTION_REMOVE_EMOJI")]
    ReactionRemoveEmoji {
        /// The channel.
        channel_id: Snowflake,
        /// The message.
        message_id: Snowflake,
        /// The guild, for guild channels.
        #[serde(default)]
        guild_id: Option<Snowflake>,
        /// The emoji removed.
        emoji: ReactionEmoji,
    },
    /// `MESSAGE_POLL_VOTE_ADD`: a vote was added to a poll.
    #[serde(rename = "MESSAGE_POLL_VOTE_ADD")]
    PollVoteAdd(PollVoteEvent),
    /// `MESSAGE_POLL_VOTE_ADD_MANY`: the batched votes added to one poll.
    #[serde(rename = "MESSAGE_POLL_VOTE_ADD_MANY")]
    PollVoteAddMany(PollVotesEvent),
    /// `MESSAGE_POLL_VOTE_REMOVE`: a vote was removed from a poll.
    #[serde(rename = "MESSAGE_POLL_VOTE_REMOVE")]
    PollVoteRemove(PollVoteEvent),
    /// `MESSAGE_POLL_VOTE_REMOVE_MANY`: the batched votes removed from one poll.
    #[serde(rename = "MESSAGE_POLL_VOTE_REMOVE_MANY")]
    PollVoteRemoveMany(PollVotesEvent),
    /// `MESSAGE_POLL_OWN_VOTES_UPDATE`: the user's own votes in a poll that keeps them secret.
    #[serde(rename = "MESSAGE_POLL_OWN_VOTES_UPDATE")]
    PollOwnVotesUpdate(PollOwnVotes),
    /// `CHANNEL_PINS_UPDATE`: a message was pinned or unpinned (the pin also arrives as a
    /// system `MESSAGE_CREATE` and a `MESSAGE_UPDATE` with `pinned`).
    ChannelPinsUpdate {
        /// The channel.
        channel_id: Snowflake,
        /// The guild, for guild channels.
        #[serde(default)]
        guild_id: Option<Snowflake>,
        /// The newest pin's time; `None` when no pin is left.
        #[serde(default)]
        last_pin_timestamp: Option<Timestamp>,
    },
    /// `CHANNEL_PINS_ACK`: the user saw the channel's pins, here or on another device.
    ChannelPinsAck {
        /// The channel.
        channel_id: Snowflake,
        /// When the pins were acknowledged.
        timestamp: Timestamp,
    },
    /// `CHANNEL_RECIPIENT_ADD`: someone joined a group DM the user is in.
    ChannelRecipientAdd {
        /// The group DM.
        channel_id: Snowflake,
        /// Who joined.
        user: UserPartial,
    },
    /// `CHANNEL_RECIPIENT_REMOVE`: someone left or was removed from a group DM.
    ChannelRecipientRemove {
        /// The group DM.
        channel_id: Snowflake,
        /// Who left.
        user: UserPartial,
    },
    /// `SAVED_MESSAGE_CREATE`: the user bookmarked a message. The server sends the message;
    /// it is read as its bookmark entry ([`SavedMessage::from_message`]).
    #[serde(deserialize_with = "super::chat::saved_message_from_message")]
    SavedMessageCreate(Box<SavedMessage>),
    /// `SAVED_MESSAGE_DELETE`: a bookmark was removed.
    SavedMessageDelete {
        /// The bookmarked message.
        message_id: Snowflake,
    },
    /// `RECENT_MENTION_DELETE`: a mention was removed from the user's inbox.
    RecentMentionDelete {
        /// The mentioning message.
        message_id: Snowflake,
    },
    /// `FAVORITE_ITEM_CREATE`: something was added to the user's Favorites library.
    FavoriteItemCreate {
        /// The new item.
        item: Box<Item>,
    },
    /// `FAVORITE_ITEM_UPDATE`: an item of the library changed.
    FavoriteItemUpdate {
        /// The item as it is now.
        item: Box<Item>,
    },
    /// `FAVORITE_ITEM_DELETE`: items were removed from the library.
    FavoriteItemDelete {
        /// `"message"` for bookmarks; absent for media.
        #[serde(default)]
        kind: Option<String>,
        /// The removed items.
        item_ids: Vec<Snowflake>,
        /// Messages no longer bookmarked. Empty when only an older copy of one was removed.
        #[serde(default)]
        message_ids: Vec<Snowflake>,
        /// The lists are empty and the bookmarks must be loaded again.
        #[serde(default)]
        resync: bool,
    },
    /// `RELATIONSHIP_ADD`: a friend request was sent or received, or someone was blocked.
    RelationshipAdd(Relationship),
    /// `RELATIONSHIP_UPDATE`: a request was accepted, or the nickname changed.
    RelationshipUpdate(Relationship),
    /// `RELATIONSHIP_REMOVE`: the relationship ended. The server sends only the other user's
    /// id (`UserRelationshipService.ts:742-748`).
    RelationshipRemove {
        /// The other user.
        id: Snowflake,
        /// What it was, when the server says.
        #[serde(default, rename = "type")]
        r#type: Option<RelationshipType>,
    },
    /// `USER_GUILD_SETTINGS_UPDATE`: the user's notification settings for one guild (or for
    /// DMs), whole, after a change here or on another device.
    UserGuildSettingsUpdate(UserGuildSettings),
    /// `PASSIVE_UPDATES`: every 30 s, for a guild the session is not actively subscribed to,
    /// the channels whose last message changed and the voice connections that changed.
    PassiveUpdates(PassiveUpdates),
    /// `USER_NOTE_UPDATE`: the current user's note on someone changed, here or on another
    /// device (`UserAccountUpdatePropagator.ts:35-42`). A cleared note is `""`.
    UserNoteUpdate {
        /// The user the note is about.
        id: Snowflake,
        /// The note as it is now.
        #[serde(default, deserialize_with = "crate::models::null_to_default")]
        note: String,
    },
    /// `GUILD_BAN_ADD` (`GuildModerationService.ts` `applyBan`): someone was banned. A
    /// `GUILD_MEMBER_REMOVE` follows when they were a member.
    GuildBanAdd {
        /// The guild.
        guild_id: Snowflake,
        /// Who. The server sends `{"id"}` only.
        user: UserRef,
    },
    /// `GUILD_BAN_REMOVE` (`GuildModerationService.ts` `removeBan`): a ban was revoked.
    GuildBanRemove {
        /// The guild.
        guild_id: Snowflake,
        /// Who. The server sends `{"id"}` only.
        user: UserRef,
    },
    /// `INVITE_CREATE` (`InviteService.ts` `dispatchInviteCreate`): an invite was made, with
    /// the metadata `GET /guilds/{id}/invites` lists.
    InviteCreate(Box<InviteMetadata>),
    /// `INVITE_DELETE` (`InviteService.ts` `dispatchInviteDelete`): an invite was revoked or
    /// ran out.
    InviteDelete {
        /// The invite.
        code: String,
        /// Its channel; left out when the invite has none.
        #[serde(default)]
        channel_id: Option<Snowflake>,
        /// Its guild; left out for a group DM invite.
        #[serde(default)]
        guild_id: Option<Snowflake>,
    },
    /// `GUILD_NAMEPLATES_UPDATE` (fork `CosmeticsService.ts` `dispatchGuildNameplatesUpdate`):
    /// a community's full banner list after an upload, a rename or a delete, sent to that
    /// community only.
    GuildNameplatesUpdate(GuildNameplatesUpdate),
    /// `GUILD_TAG_UPDATE` (community tags, #1530): a community's tag changed or was removed;
    /// every user the client holds who wears it takes the change.
    GuildTagUpdate(crate::models::GuildTagUpdate),
    /// A dispatch this client does not model, passed through untouched.
    #[serde(skip)]
    Unknown {
        /// The dispatch name.
        name: String,
        /// Its `d`.
        payload: Value,
    },
}

impl GatewayEvent {
    /// Turns the `t` and `d` of a dispatch frame into an event.
    ///
    /// - A `t` outside [`TYPED_DISPATCH_NAMES`] is `Ok(GatewayEvent::Unknown)`, whatever `d` is.
    /// - A typed `t` whose `d` has the wrong shape is `Err(ProtoError::Malformed)`: log it and
    ///   continue with the next frame.
    ///
    /// It never panics.
    pub fn from_dispatch(t: &str, d: Value) -> Result<GatewayEvent, ProtoError> {
        if t == "RESUMED" {
            // Carries at most connection timings; nothing the client keeps.
            return Ok(Self::Resumed);
        }
        if !TYPED_DISPATCH_NAMES.contains(&t) {
            return Ok(Self::Unknown {
                name: t.to_owned(),
                payload: d,
            });
        }
        let mut tagged = Map::with_capacity(2);
        tagged.insert("t".to_owned(), Value::String(t.to_owned()));
        tagged.insert("d".to_owned(), d);
        serde_json::from_value(Value::Object(tagged)).map_err(|source| ProtoError::Malformed {
            t: t.to_owned(),
            source,
        })
    }
}

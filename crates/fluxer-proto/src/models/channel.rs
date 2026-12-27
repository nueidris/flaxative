//! Channels (`fork:packages/schema/src/domains/channel/ChannelSchemas.ts`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{
    DefaultReaction, ForumLayout, ForumSortOrder, ForumTag, ForumTagSetting, MessageThreadMetadata,
    ThreadMember, UserPartial, is_false, null_to_default,
};
use crate::lenient::{lenient_default, lenient_option, lenient_vec};
use crate::{ChannelType, Permissions, Snowflake, Timestamp};

/// A guild channel, DM, group DM or thread (`ChannelResponse`, `ThreadChannelResponse`). Of the
/// voice settings the bitrate, user limit, connection limit and region are modelled (`rtc_p2p`
/// is not).
/// Forum (15) and media (16) channels carry the parent fields of `ThreadParentSettings.ts:
/// 196-222` (`flags`, `available_tags`, `default_*`), text and announcement channels only the
/// `default_*` that are set; a link channel (998) has its `url`. The new fields are read
/// leniently (a value that does not parse costs that field) and left out while empty.
/// A thread (types 10–12) has `parent_id` (its channel), `owner_id` (who started it) and the
/// thread fields (`ThreadChannelFields`, `S/channel/ThreadSchemas.ts:62-79`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Channel {
    pub id: Snowflake,
    /// Absent for DMs and group DMs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guild_id: Option<Snowflake>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    #[serde(rename = "type")]
    pub r#type: ChannelType,
    /// Sorting position within the guild.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<i32>,
    /// The category this channel is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<Snowflake>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_message_id: Option<Snowflake>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_pin_timestamp: Option<Timestamp>,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub permission_overwrites: Vec<PermissionOverwrite>,
    /// The other users in a DM or group DM.
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub recipients: Vec<UserPartial>,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_false"
    )]
    pub nsfw: bool,
    /// Whether members with `SEE_VOTES_ON_ANONYMOUS_POLLS` may see voters on anonymous polls
    /// sent here. Threads inherit this setting from their parent channel.
    #[serde(
        default,
        deserialize_with = "lenient_default",
        skip_serializing_if = "is_false"
    )]
    pub moderators_see_anonymous_votes: bool,
    /// Slowmode interval in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limit_per_user: Option<u32>,
    /// Group DM owner, or who started a thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<Snowflake>,
    /// Group DM icon hash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Bitrate of a voice channel in bits per second.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitrate: Option<i32>,
    /// Most users a voice channel admits (`user_limit`, `S/channel/ChannelSchemas.ts:63`).
    /// `None` when absent, `null`, `0` (no limit) or not a count this client can hold.
    #[serde(
        default,
        deserialize_with = "user_limit",
        skip_serializing_if = "Option::is_none"
    )]
    pub user_limit: Option<u16>,
    /// Active voice connections a user may hold in a voice channel (`voice_connection_limit`,
    /// `S/channel/ChannelSchemas.ts:64`). `None` when absent, `null` or not a count this
    /// client can hold.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub voice_connection_limit: Option<u16>,
    /// A voice channel's region id (`rtc_region`, `:67`); `None` is "Automatic".
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub rtc_region: Option<String>,
    /// Threads: archive state and timings.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub thread_metadata: Option<MessageThreadMetadata>,
    /// Threads: messages, without the starter and deleted ones.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub message_count: Option<u32>,
    /// Threads: messages ever sent.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub total_message_sent: Option<u32>,
    /// Threads: approximate member count, capped at 50.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub member_count: Option<u32>,
    /// Threads: the user's own membership, when the user is in it.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub member: Option<ThreadMember>,
    /// Group DM nicknames the members gave each other, by user id.
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub nicks: BTreeMap<Snowflake, String>,
    /// Link channels (998): where the channel points.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub url: Option<String>,
    /// Channel flags (see [`ChannelFlags`](super::ChannelFlags)): a forum post's `PINNED`, a
    /// forum's `REQUIRE_TAG`, a media channel's `HIDE_MEDIA_DOWNLOAD_OPTIONS`. Threads, forum
    /// and media channels carry it; others leave it out.
    #[serde(
        default,
        deserialize_with = "lenient_default",
        skip_serializing_if = "is_zero"
    )]
    pub flags: u32,
    /// Forum and media posts: the forum tags applied to the post.
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub applied_tags: Vec<Snowflake>,
    /// Forum and media posts (REST only): some of the members, for the post card.
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub member_ids_preview: Vec<Snowflake>,
    /// Forum and media channels: the tags posts can carry.
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub available_tags: Vec<ForumTag>,
    /// Forum and media channels: the reaction shown on every post.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub default_reaction_emoji: Option<DefaultReaction>,
    /// Forum and media channels: how posts are sorted unless the user picks otherwise.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub default_sort_order: Option<ForumSortOrder>,
    /// Forum channels only (media channels are always a gallery).
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub default_forum_layout: Option<ForumLayout>,
    /// Forum and media channels: how several tags filter the posts.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub default_tag_setting: Option<ForumTagSetting>,
    /// Thread parents: minutes of inactivity before a new thread is archived.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub default_auto_archive_duration: Option<u32>,
    /// Thread parents: the slowmode copied onto new threads, in seconds.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub default_thread_rate_limit_per_user: Option<u32>,
    /// `THREAD_CREATE` only: the thread was just created, rather than having become visible
    /// (`ThreadDispatch.ts:26-39`). Read, never written.
    #[serde(default, deserialize_with = "lenient_default", skip_serializing)]
    pub newly_created: bool,
}

/// A per-role or per-member permission override on a channel (`ChannelOverwriteResponse`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionOverwrite {
    /// Role id or user id, depending on `kind`.
    pub id: Snowflake,
    /// `"type"` on the wire: 0 = role, 1 = member; any other value is kept and reads as
    /// [`OverwriteType::Unknown`](super::OverwriteType::Unknown) through
    /// [`Self::overwrite_type`].
    #[serde(rename = "type")]
    pub kind: u8,
    #[serde(default, deserialize_with = "null_to_default")]
    pub allow: Permissions,
    #[serde(default, deserialize_with = "null_to_default")]
    pub deny: Permissions,
}

/// `POST /users/@me/channels` (`CreatePrivateChannelRequest`) for a one-to-one DM: the
/// server answers with the DM, the existing one if there is one. The group DM form
/// (`recipients`) is not used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateDmRequest {
    pub recipient_id: crate::Snowflake,
}

/// `POST /users/@me/channels` in its group DM form (`CreatePrivateChannelRequest`,
/// `fork:packages/schema/src/domains/user/UserRequestSchemas.ts:273-288`): the other members,
/// at most 49. The server may ask for a captcha first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateGroupDmRequest {
    pub recipients: Vec<Snowflake>,
}

/// `PATCH /channels/{id}` for a group DM (the `ChannelUpdateGroupDmRequest` branch,
/// `fork:packages/schema/src/domains/channel/ChannelRequestSchemas.ts:255-262`; the server fills
/// in `type`), as the original's edit form sends it (`fork:fluxer_app/src/features/channel/
/// components/modals/useEditGroupForm.tsx:180-192`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditChannelRequest {
    /// Always sent; `None` (`null`) clears the name.
    #[serde(default)]
    pub name: Option<String>,
    /// `None`: unchanged (left off the wire). `Some(None)`: remove the icon (`null`).
    /// `Some(Some(uri))`: the new icon as a `data:image/...;base64,` URI.
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub icon: Option<Option<String>>,
}

/// `POST /guilds/{id}/channels` (`ChannelCreateRequest`,
/// `fork:packages/schema/src/domains/channel/ChannelRequestSchemas.ts:153-158`), as the
/// original's create modals send it (`fork:fluxer_app/src/features/channel/utils/
/// ChannelCreateModalUtils.ts`, `createChannel`; `CategoryCreateModal.tsx`): every field,
/// `null` where unset. The server normalises the name (a text channel's to lower case with
/// dashes, unless the guild has `TEXT_CHANNEL_FLEXIBLE_NAMES`), answers with the [`Channel`]
/// and announces it with `CHANNEL_CREATE`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuildChannelCreate {
    /// As typed: the server normalises it.
    pub name: String,
    /// A link channel's URL; `null` for the others.
    #[serde(default)]
    pub url: Option<String>,
    #[serde(rename = "type")]
    pub r#type: ChannelType,
    /// The category it goes under; `null` at the top.
    #[serde(default)]
    pub parent_id: Option<Snowflake>,
    /// A voice channel's bitrate ([`Self::VOICE_BITRATE_DEFAULT`]); `null` for the others.
    #[serde(default)]
    pub bitrate: Option<u32>,
    /// A voice channel's user limit, `0` for none; `null` for the others.
    #[serde(default)]
    pub user_limit: Option<u16>,
    /// A voice channel's connections per user ([`Self::VOICE_CONNECTION_LIMIT_DEFAULT`]);
    /// `null` for the others.
    #[serde(default)]
    pub voice_connection_limit: Option<u16>,
    /// The overrides the channel starts with (`ChannelRequestSchemas.ts:96-99`, optional):
    /// "Duplicate channel" copies the source's (`duplicateChannel`); the create modals send
    /// none, and the key is left out while empty.
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub permission_overwrites: Vec<PermissionOverwrite>,
}

impl GuildChannelCreate {
    /// `VOICE_CHANNEL_BITRATE_DEFAULT` (`packages/constants/src/LimitConstants.ts`).
    pub const VOICE_BITRATE_DEFAULT: u32 = 64_000;
    /// `VOICE_CHANNEL_CONNECTION_LIMIT_DEFAULT`.
    pub const VOICE_CONNECTION_LIMIT_DEFAULT: u16 = 5;

    /// The request of the create-channel modal for a channel of `kind` named `name`
    /// (`createChannel`): a voice channel gets the default bitrate, no user limit and the
    /// default connection limit; a link channel its `url`.
    #[must_use]
    pub fn channel(
        kind: ChannelType,
        name: String,
        url: Option<String>,
        parent_id: Option<Snowflake>,
    ) -> Self {
        let voice = kind == ChannelType::GuildVoice;
        Self {
            name,
            url: url.filter(|_| kind == ChannelType::GuildLink),
            r#type: kind,
            parent_id,
            bitrate: voice.then_some(Self::VOICE_BITRATE_DEFAULT),
            user_limit: voice.then_some(0),
            voice_connection_limit: voice.then_some(Self::VOICE_CONNECTION_LIMIT_DEFAULT),
            permission_overwrites: Vec::new(),
        }
    }

    /// The request of the create-category modal: a category named `name` at the top.
    #[must_use]
    pub fn category(name: String) -> Self {
        Self::channel(ChannelType::GuildCategory, name, None, None)
    }
}

/// Reads `user_limit`: a positive count, or `None` for anything else (`0` means no limit).
fn user_limit<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<u16>, D::Error> {
    Ok(lenient_option::<_, u16>(deserializer)?.filter(|limit| *limit > 0))
}

/// `skip_serializing_if` for numbers the server leaves out when zero.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde calls skip_serializing_if with a reference"
)]
fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// `POST /channels/{announcement}/followers` (`ChannelFollowRequest`,
/// `S/channel/ChannelFollowSchemas.ts:6-8`): the text channel that receives the copies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowChannelRequest {
    pub webhook_channel_id: Snowflake,
}

/// Answer of [`FollowChannelRequest`] (`FollowedChannelResponse`, `:12-15`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowedChannel {
    /// The followed announcement channel.
    pub channel_id: Snowflake,
    /// The follower webhook created in the target channel.
    pub webhook_id: Snowflake,
}

/// Answer of `GET /channels/{c}/messages/{m}/crosspost-source` (`CrosspostSourceResponse`,
/// `S/message/CrosspostSourceSchemas.ts`): the community a crossposted copy came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrosspostSource {
    pub guild: CrosspostSourceGuild,
}

/// The source community of a crosspost (`CrosspostSourceGuildResponse`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrosspostSourceGuild {
    pub id: Snowflake,
    #[serde(default, deserialize_with = "null_to_default")]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub banner: Option<String>,
    /// The discovery description; `None` when the community is not listed.
    #[serde(default)]
    pub description: Option<String>,
    /// Only `VERIFIED`, `PARTNERED` and `DISCOVERABLE`.
    #[serde(default, deserialize_with = "null_to_default")]
    pub features: Vec<String>,
    /// `None` when unavailable.
    #[serde(default, deserialize_with = "lenient_option")]
    pub approximate_member_count: Option<u32>,
    /// `None` when unavailable.
    #[serde(default, deserialize_with = "lenient_option")]
    pub approximate_presence_count: Option<u32>,
    /// It can be joined through discovery.
    #[serde(default, deserialize_with = "null_to_default")]
    pub discoverable: bool,
}

/// Answer of `POST /channels/{notes}/messages/purge` (`MessagePurgeResponse`,
/// `api/channel/controllers/MessageController.ts:414-436`): how many messages of the personal
/// notes were deleted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurgeResult {
    pub deleted_count: u64,
}

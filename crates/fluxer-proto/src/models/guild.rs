//! Guilds, roles and members (`fork:packages/schema/src/domains/guild`).

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{
    Channel, GuildEmoji, GuildSticker, MemberCosmetics, MentionReplyFlags, MessageNotifications,
    NameplateFlags, UserRef, is_false, null_to_default, present,
};
use crate::lenient::{lenient_default, lenient_option, lenient_vec};
use crate::{
    ExplicitContentFilter, MfaLevel, Permissions, Snowflake, Timestamp, VerificationLevel,
};

bitflags::bitflags! {
    /// Which system messages the system channel suppresses (`SystemChannelFlags`,
    /// `C/GuildConstants.ts:45-47`); travels as an integer.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct SystemChannelFlags: u32 {
        /// No "joined the community" message.
        const SUPPRESS_JOIN_NOTIFICATIONS = 1 << 0;

        // Keep bits this client does not model instead of truncating them.
        const _ = !0;
    }
}

impl Serialize for SystemChannelFlags {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u32(self.bits())
    }
}

impl<'de> Deserialize<'de> for SystemChannelFlags {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        u32::deserialize(deserializer).map(Self::from_bits_retain)
    }
}

/// A guild (`GuildResponse`, plus the gateway-state fields of the fork's `Guild` interface).
/// Splash alignment, mature content and disabled operations are not modelled yet.
///
/// The administration fields read their default when absent, `null` or unreadable, as the
/// original's `Guild` model does (`fluxer_app/src/features/guild/models/Guild.ts`): a level
/// this client does not know is kept as `Unknown`, one that is not a level at all reads as
/// the default rather than losing the guild.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Guild {
    pub id: Snowflake,
    pub name: String,
    /// Icon hash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Banner hash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub banner: Option<String>,
    /// The banner's size in pixels, when the server knows it: the sidebar draws the banner
    /// at its own aspect (`useGuildBannerPresentation.ts`, #208).
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub banner_width: Option<u32>,
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub banner_height: Option<u32>,
    pub owner_id: Snowflake,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_channel_id: Option<Snowflake>,
    /// Splash hash (the invite background).
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub splash: Option<String>,
    /// Messages the system channel suppresses.
    #[serde(default, deserialize_with = "lenient_default")]
    pub system_channel_flags: SystemChannelFlags,
    /// The voice channel idle members are moved to.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub afk_channel_id: Option<Snowflake>,
    /// Seconds before an idle member is moved to the AFK channel (60–3600 when set); `0`
    /// when the payload has none, as the original reads it.
    #[serde(default, deserialize_with = "lenient_default")]
    pub afk_timeout: u32,
    /// The notification level of members who have not chosen one: `AllMessages` or
    /// `OnlyMentions`.
    #[serde(default = "all_messages", deserialize_with = "notifications_or_all")]
    pub default_message_notifications: MessageNotifications,
    #[serde(default, deserialize_with = "lenient_default")]
    pub verification_level: VerificationLevel,
    /// Whether moderators need two-factor authentication.
    #[serde(default, deserialize_with = "lenient_default")]
    pub mfa_level: MfaLevel,
    #[serde(default, deserialize_with = "lenient_default")]
    pub explicit_content_filter: ExplicitContentFilter,
    /// Feature names, kept as the server sent them (unknown ones included); see
    /// [`guild_features`](super::guild_features) for the known ones.
    #[serde(default, deserialize_with = "null_to_default")]
    pub features: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member_count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub online_count: Option<u64>,
    /// When the current user joined (gateway state only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joined_at: Option<Timestamp>,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_false"
    )]
    pub unavailable: bool,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub roles: Vec<Role>,
    /// Configured member-selectable role sections returned with guild data.
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub self_assignable_role_sections: Vec<SelfAssignableRoleSection>,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub channels: Vec<Channel>,
    /// Custom emoji. One that does not parse is dropped.
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub emojis: Vec<GuildEmoji>,
    /// Stickers. One that does not parse is dropped.
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub stickers: Vec<GuildSticker>,
    /// Which banners the community does not display (personal name banners spec §5.4): every
    /// bit as the server sent it, 0 when absent or unreadable. The server always sends it;
    /// written back only when not 0, so every guild without the field reads and writes as
    /// before.
    #[serde(default, skip_serializing_if = "NameplateFlags::is_empty")]
    pub nameplate_flags: NameplateFlags,
    /// The community's tag (#1530), when it has one; absent, `null` or unreadable is none.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub tag: Option<super::GuildTag>,
}

impl Guild {
    /// Whether the guild has the feature `name` (one of
    /// [`guild_features`](super::guild_features)).
    #[must_use]
    pub fn has_feature(&self, name: &str) -> bool {
        self.features.iter().any(|feature| feature == name)
    }
}

/// The server's default notification level for a guild (`ALL_MESSAGES`).
fn all_messages() -> MessageNotifications {
    MessageNotifications::AllMessages
}

/// Reads a notification level, giving `AllMessages` when it is absent, `null` or unreadable.
fn notifications_or_all<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<MessageNotifications, D::Error> {
    lenient_option(deserializer).map(|level| level.unwrap_or_else(all_messages))
}

/// A guild role (`GuildRoleResponse`). The `@everyone` role has the guild's id.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Role {
    pub id: Snowflake,
    pub name: String,
    /// Colour as `0xRRGGBB`; 0 means no colour.
    #[serde(default, deserialize_with = "null_to_default")]
    pub color: u32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub position: i32,
    /// Position in the hoisted member list, when it differs from `position`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hoist_position: Option<i32>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub permissions: Permissions,
    /// Shown as its own group in the member list.
    #[serde(default, deserialize_with = "null_to_default")]
    pub hoist: bool,
    #[serde(default, deserialize_with = "null_to_default")]
    pub mentionable: bool,
    /// Whether the server manages this role and disallows manual changes.
    #[serde(default, deserialize_with = "null_to_default")]
    pub managed: bool,
    /// Role icon hash.
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub unicode_emoji: Option<String>,
}

/// A server-configured group of roles members may select for themselves.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SelfAssignableRoleSection {
    pub id: Snowflake,
    pub content: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub roles: Vec<SelfAssignableRole>,
    #[serde(default, deserialize_with = "lenient_option")]
    pub max_roles: Option<u32>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub required_role_ids: Vec<Snowflake>,
}

/// A role choice in a self-assignable role section.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SelfAssignableRole {
    pub id: Snowflake,
    #[serde(default)]
    pub description: String,
}

/// A user's membership in a guild (`GuildMemberResponse`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GuildMember {
    /// The member's user: in full, except in `READY.guilds[].members`, where the server sends
    /// `{"id"}` only and the full user is in `READY.users`.
    pub user: UserRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nick: Option<String>,
    /// Guild-specific avatar hash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    /// Guild-specific banner hash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub banner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_color: Option<u32>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub roles: Vec<Snowflake>,
    pub joined_at: Timestamp,
    #[serde(default, deserialize_with = "null_to_default")]
    pub mute: bool,
    #[serde(default, deserialize_with = "null_to_default")]
    pub deaf: bool,
    /// Timed out until this instant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub communication_disabled_until: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_flags: Option<u32>,
    /// The member's own reply mention preference in this guild, as
    /// [`UserPrivate::mention_flags`](super::UserPrivate::mention_flags); 0 or omitted means
    /// the account's. Read both with [`GuildMember::mention_reply`].
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub mention_flags: Option<u32>,
    /// The whole preference ([`MentionReplyFlags`]), omitted at 0 and by older servers.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub mention_reply_flags: Option<u32>,
    /// The banner and name font the member wears in this guild (member cosmetics, the fork's
    /// `feature/member-cosmetics`). The server leaves the key out when neither is set; a value
    /// that does not parse reads as `None` and never costs the member.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub cosmetics: Option<MemberCosmetics>,
}

impl GuildMember {
    /// The member's own reply mention preference in this guild, without the account's.
    #[must_use]
    pub const fn mention_reply(&self) -> MentionReplyFlags {
        MentionReplyFlags::read(self.mention_reply_flags, self.mention_flags)
    }
}

/// Body of `POST /guilds` (`GuildCreateRequest`,
/// `fork:packages/schema/src/domains/guild/GuildRequestSchemas.ts:52-57`): a name of 1–100
/// characters, an optional icon as a `data:` URI and, for a community made from a template
/// (#1533), its structure, which the server builds in this one request. The answer is the new
/// [`Guild`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuildCreateRequest {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<Box<super::TemplateSerializedGuild>>,
}

/// Query of `DELETE /users/@me/guilds/{id}` (leave a community). The flag travels only when
/// true (`useLeaveGuild.tsx`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct LeaveGuildQuery {
    #[serde(skip_serializing_if = "is_false")]
    pub delete_messages: bool,
}

/// Query of `DELETE /channels/{id}` for a group DM (leave the group). Each flag travels only
/// when true (`useLeaveGroup.tsx`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct LeaveGroupQuery {
    #[serde(skip_serializing_if = "is_false")]
    pub silent: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub delete_messages: bool,
}

/// The voice fields of `PATCH /guilds/{gid}/members/{uid}` (`GuildMemberUpdateRequest`,
/// `fork:packages/schema/src/domains/guild/GuildRequestSchemas.ts:157-166`; #134): only the
/// fields that are set travel. `channel_id: Some(None)` is a `null`, which disconnects.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberVoicePatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mute: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deaf: Option<bool>,
    /// `None`: unchanged; `Some(None)`: disconnect; `Some(Some(id))`: move there.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub channel_id: Option<Option<Snowflake>>,
    /// The member's voice connection to move or disconnect (1–32 characters).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_id: Option<String>,
}

impl MemberVoicePatch {
    /// Server mute on or off: `{mute}`.
    #[must_use]
    pub fn mute(mute: bool) -> Self {
        Self {
            mute: Some(mute),
            ..Self::default()
        }
    }

    /// Server deafen on or off: `{deaf}`.
    #[must_use]
    pub fn deaf(deaf: bool) -> Self {
        Self {
            deaf: Some(deaf),
            ..Self::default()
        }
    }

    /// Move to a voice channel: `{channel_id, connection_id?}`.
    #[must_use]
    pub fn move_to(channel: Snowflake, connection_id: Option<String>) -> Self {
        Self {
            channel_id: Some(Some(channel)),
            connection_id,
            ..Self::default()
        }
    }

    /// Disconnect from voice: `{channel_id: null, connection_id?}`.
    #[must_use]
    pub fn disconnect(connection_id: Option<String>) -> Self {
        Self {
            channel_id: Some(None),
            connection_id,
            ..Self::default()
        }
    }
}

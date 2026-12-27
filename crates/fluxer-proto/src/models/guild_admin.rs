//! Community settings and roles (server administration): the guild PATCH, delete and
//! transfer bodies, the identity check's fields they carry, the role requests, and the guild
//! feature names (`fork:packages/schema/src/domains/guild/GuildRequestSchemas.ts`,
//! `S/auth/AuthSchemas.ts`, `fork:packages/constants/src/GuildConstants.ts`).
//!
//! Every body leaves out what is unset; a nullable field the server reads differently when
//! `null` (clear it) and when absent (keep it) is a double `Option`.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::{MessageNotifications, NameplateFlags, SystemChannelFlags, present};
use crate::{ExplicitContentFilter, MfaLevel, Permissions, Snowflake, VerificationLevel};

/// Guild feature names (`GuildFeatures`, `C/GuildConstants.ts:105-141`). [`Guild::features`]
/// keeps the strings as they came, unknown ones included, so a whole-list write never drops a
/// feature this client does not know.
///
/// [`Guild::features`]: super::Guild::features
pub mod guild_features {
    pub const ANIMATED_ICON: &str = "ANIMATED_ICON";
    pub const ANIMATED_BANNER: &str = "ANIMATED_BANNER";
    pub const AUDIO_BITRATE_128_KBPS: &str = "AUDIO_BITRATE_128_KBPS";
    pub const AUDIO_BITRATE_256_KBPS: &str = "AUDIO_BITRATE_256_KBPS";
    pub const AUDIO_BITRATE_384_KBPS: &str = "AUDIO_BITRATE_384_KBPS";
    pub const BANNER: &str = "BANNER";
    pub const CLONE_EMOJI_DISABLED: &str = "CLONE_EMOJI_DISABLED";
    pub const CLONE_EMOJI_ENABLED: &str = "CLONE_EMOJI_ENABLED";
    pub const CLONE_STICKER_DISABLED: &str = "CLONE_STICKER_DISABLED";
    pub const CLONE_STICKER_ENABLED: &str = "CLONE_STICKER_ENABLED";
    pub const DETACHED_BANNER: &str = "DETACHED_BANNER";
    pub const INVITE_SPLASH: &str = "INVITE_SPLASH";
    /// Invites are paused.
    pub const INVITES_DISABLED: &str = "INVITES_DISABLED";
    pub const RAID_DETECTED: &str = "RAID_DETECTED";
    pub const TEXT_CHANNEL_FLEXIBLE_NAMES: &str = "TEXT_CHANNEL_FLEXIBLE_NAMES";
    pub const HIDE_OWNER_CROWN: &str = "HIDE_OWNER_CROWN";
    pub const MORE_EMOJI: &str = "MORE_EMOJI";
    pub const MORE_STICKERS: &str = "MORE_STICKERS";
    pub const UNLIMITED_EMOJI: &str = "UNLIMITED_EMOJI";
    pub const UNLIMITED_STICKERS: &str = "UNLIMITED_STICKERS";
    pub const EXPRESSION_PURGE_ALLOWED: &str = "EXPRESSION_PURGE_ALLOWED";
    pub const VANITY_URL: &str = "VANITY_URL";
    pub const DISCOVERABLE: &str = "DISCOVERABLE";
    pub const PARTNERED: &str = "PARTNERED";
    pub const VERIFIED: &str = "VERIFIED";
    pub const VIP_VOICE: &str = "VIP_VOICE";
    pub const VOICE_E2EE: &str = "VOICE_E2EE";
    pub const UNAVAILABLE_FOR_EVERYONE: &str = "UNAVAILABLE_FOR_EVERYONE";
    pub const UNAVAILABLE_FOR_EVERYONE_BUT_STAFF: &str = "UNAVAILABLE_FOR_EVERYONE_BUT_STAFF";
    pub const UNAVAILABLE_HIDDEN: &str = "UNAVAILABLE_HIDDEN";
    pub const VISIONARY: &str = "VISIONARY";
    pub const LARGE_GUILD_OVERRIDE: &str = "LARGE_GUILD_OVERRIDE";
    pub const VERY_LARGE_GUILD: &str = "VERY_LARGE_GUILD";
    pub const ANNOUNCEMENT_CHANNELS_DISABLED: &str = "ANNOUNCEMENT_CHANNELS_DISABLED";
    pub const VISITS_ENABLED: &str = "VISITS_ENABLED";
    /// Members may not open DMs with each other from this community.
    pub const MEMBER_DMS_DISABLED: &str = "MEMBER_DMS_DISABLED";
    pub const PLANNED_JOIN_WAVES: &str = "PLANNED_JOIN_WAVES";
    /// Managers can configure self-assignable role sections.
    pub const SELF_ASSIGNABLE_ROLES: &str = "SELF_ASSIGNABLE_ROLES";
    /// Members can select roles from configured self-assignable sections.
    pub const SELF_ASSIGNABLE_ROLES_ENABLED: &str = "SELF_ASSIGNABLE_ROLES_ENABLED";

    /// Every name the server knows, in its order.
    pub const ALL: [&str; 39] = [
        ANIMATED_ICON,
        ANIMATED_BANNER,
        AUDIO_BITRATE_128_KBPS,
        AUDIO_BITRATE_256_KBPS,
        AUDIO_BITRATE_384_KBPS,
        BANNER,
        CLONE_EMOJI_DISABLED,
        CLONE_EMOJI_ENABLED,
        CLONE_STICKER_DISABLED,
        CLONE_STICKER_ENABLED,
        DETACHED_BANNER,
        INVITE_SPLASH,
        INVITES_DISABLED,
        RAID_DETECTED,
        TEXT_CHANNEL_FLEXIBLE_NAMES,
        HIDE_OWNER_CROWN,
        MORE_EMOJI,
        MORE_STICKERS,
        UNLIMITED_EMOJI,
        UNLIMITED_STICKERS,
        EXPRESSION_PURGE_ALLOWED,
        VANITY_URL,
        DISCOVERABLE,
        PARTNERED,
        VERIFIED,
        VIP_VOICE,
        VOICE_E2EE,
        UNAVAILABLE_FOR_EVERYONE,
        UNAVAILABLE_FOR_EVERYONE_BUT_STAFF,
        UNAVAILABLE_HIDDEN,
        VISIONARY,
        LARGE_GUILD_OVERRIDE,
        VERY_LARGE_GUILD,
        ANNOUNCEMENT_CHANNELS_DISABLED,
        VISITS_ENABLED,
        MEMBER_DMS_DISABLED,
        PLANNED_JOIN_WAVES,
        SELF_ASSIGNABLE_ROLES,
        SELF_ASSIGNABLE_ROLES_ENABLED,
    ];

    /// The features a community's managers may switch on and off
    /// (`USER_TOGGLEABLE_GUILD_FEATURES`,
    /// `fluxer_api/src/api/guild/services/data/GuildOperationsService.ts:160-168`). The guild
    /// PATCH carries the whole list; a difference outside these is refused with
    /// `GUILD_FEATURE_NOT_TOGGLEABLE`.
    pub const TOGGLEABLE: [&str; 7] = [
        INVITES_DISABLED,
        TEXT_CHANNEL_FLEXIBLE_NAMES,
        DETACHED_BANNER,
        CLONE_EMOJI_ENABLED,
        CLONE_STICKER_ENABLED,
        HIDE_OWNER_CROWN,
        VISITS_ENABLED,
    ];
}

/// A password or authenticator code on its way to the server. It serializes as the plain
/// string; `Debug` prints `…`, so a request that carries one can be logged without it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    /// Wraps a value typed by the user.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The value, for the request body only.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("…")
    }
}

/// How the identity check is answered with a code (`mfa_method` of
/// `SudoVerificationSchema`). Passkeys and email codes are sub-project 10's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MfaMethod {
    /// A code from an authenticator app.
    Totp,
}

/// The identity check's answer, merged into the body of the request that asked for it
/// (`SudoVerificationSchema`, `S/auth/AuthSchemas.ts:159-176`): `{password}` for an account
/// without 2FA, `{mfa_method: "totp", mfa_code}` with an authenticator. Empty on a first try;
/// then nothing is written.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SudoVerification {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<Secret>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mfa_method: Option<MfaMethod>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mfa_code: Option<Secret>,
}

impl SudoVerification {
    /// Answered with the account password.
    #[must_use]
    pub fn password(password: Secret) -> Self {
        Self {
            password: Some(password),
            ..Self::default()
        }
    }

    /// Answered with an authenticator code.
    #[must_use]
    pub fn totp(code: Secret) -> Self {
        Self {
            mfa_method: Some(MfaMethod::Totp),
            mfa_code: Some(code),
            ..Self::default()
        }
    }

    /// No answer: a first try.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.password.is_none() && self.mfa_method.is_none() && self.mfa_code.is_none()
    }
}

/// Body of `PATCH /guilds/{id}` (`GuildUpdateRequest`, `GuildRequestSchemas.ts:61-128`): only
/// the fields that changed. The answer and `GUILD_UPDATE` carry the whole guild.
///
/// `features` is the **complete** list the guild should have, never a difference: the server
/// refuses a change outside [`guild_features::TOGGLEABLE`]. Images are `data:` URIs. Changing
/// `mfa_level` makes the server ask for the identity check; the answer goes in `sudo`.
/// Splash art, mature content and the history cutoff are sub-project 10's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuildUpdateRequest {
    /// 1–100 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `Some(None)` removes the icon.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub icon: Option<Option<String>>,
    /// `Some(None)` removes the banner.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub banner: Option<Option<String>>,
    /// `Some(None)`: no system channel.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub system_channel_id: Option<Option<Snowflake>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_channel_flags: Option<SystemChannelFlags>,
    /// `Some(None)`: no AFK channel.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub afk_channel_id: Option<Option<Snowflake>>,
    /// 60–3600 seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub afk_timeout: Option<u32>,
    /// `AllMessages` or `OnlyMentions`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_message_notifications: Option<MessageNotifications>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_level: Option<VerificationLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mfa_level: Option<MfaLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explicit_content_filter: Option<ExplicitContentFilter>,
    /// The whole feature list (at most 100 names).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub features: Option<Vec<String>>,
    /// The community's banner display flags (personal name banners spec §5.4): bit 0
    /// (`HIDE_PERSONAL`) and bit 2 (`HIDE_FLAGS`, flag banners #1528). Without
    /// [`nameplate_flags_mask`](Self::nameplate_flags_mask) (a server without flag banners,
    /// and what released builds send) the value is bit 0 only, 0 or 1, and the server applies
    /// bit 0 alone. With it, only the masked bits are set here, and the server applies
    /// `stored = (stored & !mask) | (flags & mask)`. Either way the bits this client does not
    /// know survive on the server. Sent only to a server whose READY on this connection listed
    /// the feature of each switch changed; 0 is a value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nameplate_flags: Option<NameplateFlags>,
    /// Which bits of [`nameplate_flags`](Self::nameplate_flags) to apply: the switches the
    /// admin changed (bits 0 and 2 with flag banners, 3 with community tags, 1 and 4 with
    /// `nameplate_switches_external`, #1541). Sent only to a server whose READY listed one of
    /// those features; absent means bit 0 alone (the legacy rule).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nameplate_flags_mask: Option<u32>,
    /// The identity check's answer, when the server asked for it.
    #[serde(flatten)]
    pub sudo: SudoVerification,
}

/// Body of `POST /guilds/{id}/delete` (`GuildDeleteRequest`, `GuildRequestSchemas.ts:351-355`):
/// `{}` on a first try, the identity check's answer when the server asks for it. Answered by
/// `GUILD_DELETE`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuildDeleteRequest {
    #[serde(flatten)]
    pub sudo: SudoVerification,
}

/// Body of `POST /guilds/{id}/transfer-ownership`
/// (`GuildTransferOwnershipWithVerificationRequest`, `GuildRequestSchemas.ts:297-300,
/// 402-404`). The answer and `GUILD_UPDATE` carry the new `owner_id`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferOwnershipRequest {
    pub new_owner_id: Snowflake,
    #[serde(flatten)]
    pub sudo: SudoVerification,
}

/// Body of `POST /guilds/{id}/roles` (`GuildRoleCreateRequest`,
/// `GuildRequestSchemas.ts:188-207`); answered by `GUILD_ROLE_CREATE`. "Create role" sends
/// the name only; "Duplicate role" also the copied permissions and the source's icon.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleCreateRequest {
    /// 1–100 characters.
    pub name: String,
    /// `0xRRGGBB`; the server's default is 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permissions: Option<Permissions>,
    /// A role of this community whose icon the new role copies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_source_role_id: Option<Snowflake>,
}

impl RoleCreateRequest {
    /// A role with only a name: `{name}`.
    #[must_use]
    pub fn named(name: String) -> Self {
        Self {
            name,
            color: None,
            permissions: None,
            icon_source_role_id: None,
        }
    }
}

/// Body of `PATCH /guilds/{id}/roles/{role}` (`GuildRoleUpdateRequest`,
/// `GuildRequestSchemas.ts:211-221`): only the fields that changed; `permissions` as a
/// decimal string. Answered by `GUILD_ROLE_UPDATE`. For @everyone the server reads only
/// `permissions`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleUpdateRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permissions: Option<Permissions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hoist: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mentionable: Option<bool>,
}

/// One entry of the body of `PATCH /guilds/{id}/roles` (`GuildRolePositionsRequest`,
/// `GuildRequestSchemas.ts:380-385`), which is an array of them; answered 204 and by
/// `GUILD_ROLE_UPDATE_BULK`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RolePosition {
    pub id: Snowflake,
    pub position: i32,
}

/// One role choice in a replacement self-assignable role section configuration.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelfAssignableRoleUpdate {
    pub id: Snowflake,
    #[serde(default)]
    pub description: String,
}

/// One section in `PUT /guilds/{guild_id}/self-assignable-roles`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelfAssignableRoleSectionUpdate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Snowflake>,
    #[serde(default)]
    pub content: String,
    pub roles: Vec<SelfAssignableRoleUpdate>,
    /// `null` means there is no per-section limit.
    pub max_roles: Option<u32>,
    #[serde(default)]
    pub required_role_ids: Vec<Snowflake>,
}

/// Replaces all configured self-assignable role sections in display order.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelfAssignableRoleSectionsUpdateRequest {
    pub sections: Vec<SelfAssignableRoleSectionUpdate>,
}

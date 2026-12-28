//! Users (`fork:packages/schema/src/domains/user/UserResponseSchemas.ts`).

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{MentionReplyFlags, is_false, null_to_default, present};
use crate::lenient::{lenient_option, lenient_vec};
use crate::{Snowflake, Timestamp};

/// The longest display name the server takes, after sanitising (`GlobalNameType`,
/// `fork:packages/schema/src/primitives/UserValidators.ts:93-114`).
pub const GLOBAL_NAME_MAX: usize = 32;
/// The longest pronouns the server takes (`UserRequestSchemas.ts`, `pronouns`).
pub const PRONOUNS_MAX: usize = 40;
/// The longest bio the schema takes; the account's own ceiling is the `max_bio_length` limit
/// ([`crate::limits::MAX_BIO_LENGTH`]), counted in UTF-16 units as JavaScript does.
pub const BIO_MAX: usize = 320;
/// The longest username the server takes (`UsernameType`, `UserValidators.ts:77-92`).
pub const USERNAME_MAX: usize = 32;
/// The accent colour a profile shows when the user picked none (`0xRRGGBB`).
pub const DEFAULT_PROFILE_ACCENT_COLOR: u32 = 0x0046_41D9;

/// The public part of a user, as embedded in messages, members, presences and channels
/// (`UserPartialResponse`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UserPartial {
    pub id: Snowflake,
    pub username: String,
    /// Four-digit tag; a string because it can start with zeros.
    pub discriminator: String,
    /// Display name, if the user set one.
    #[serde(default)]
    pub global_name: Option<String>,
    /// Avatar hash.
    #[serde(default)]
    pub avatar: Option<String>,
    /// Dominant avatar colour as `0xRRGGBB`.
    #[serde(default)]
    pub avatar_color: Option<u32>,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_false"
    )]
    pub bot: bool,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_false"
    )]
    pub system: bool,
    /// Public user flags bitfield.
    #[serde(default, deserialize_with = "null_to_default")]
    pub flags: u64,
    /// See [`UserPartial::mention_reply`].
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub mention_flags: Option<u32>,
    /// See [`UserPartial::mention_reply`].
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub mention_reply_flags: Option<u32>,
    /// The community tag the user wears (#1530): `None` when the payload has no `tag` key
    /// (it does not say), `Some(None)` when it says none (`null`, or a value that is not a
    /// tag). See [`UserTag`](super::UserTag) and `flaxative_core::users` for how a copy without
    /// the key is merged.
    #[serde(
        default,
        deserialize_with = "super::guild_tag::user_tag_field",
        skip_serializing_if = "Option::is_none"
    )]
    pub tag: Option<Option<Box<super::UserTag>>>,
}

/// The signed-in user (`UserPrivateResponse`): the [`UserPartial`] fields plus the account
/// fields Foundation uses and the profile fields of one's own profile (Profile spec §5.5).
/// Premium and staff fields are not modelled yet.
///
/// The profile members are lenient: absent, `null` or unreadable reads as the empty value.
/// `Debug` shows the length of `bio`, `pronouns`, `avatar` and `banner`, never their content.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct UserPrivate {
    pub id: Snowflake,
    pub username: String,
    pub discriminator: String,
    #[serde(default)]
    pub global_name: Option<String>,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default)]
    pub avatar_color: Option<u32>,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_false"
    )]
    pub bot: bool,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_false"
    )]
    pub system: bool,
    #[serde(default, deserialize_with = "null_to_default")]
    pub flags: u64,
    #[serde(default)]
    pub email: Option<String>,
    /// Whether the email address is verified.
    #[serde(default, deserialize_with = "null_to_default")]
    pub verified: bool,
    #[serde(default, deserialize_with = "null_to_default")]
    pub mfa_enabled: bool,
    /// The account-wide reply mention preference without its "no warning" bit, or an older
    /// server's whole value; omitted at 0. Read both with [`UserPrivate::mention_reply`].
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
    /// Banner hash (the server hides it when the account may not have a banner,
    /// `AssetEntitlementUtils.ts`, `stripBannerForUser`).
    #[serde(default, deserialize_with = "lenient_option")]
    pub banner: Option<String>,
    /// The banner colour shown when there is no banner, `0xRRGGBB`.
    #[serde(default, deserialize_with = "lenient_option")]
    pub banner_color: Option<u32>,
    /// The bio, as the server stored it.
    #[serde(default, deserialize_with = "lenient_option")]
    pub bio: Option<String>,
    #[serde(default, deserialize_with = "lenient_option")]
    pub pronouns: Option<String>,
    /// The accent colour the user picked, `0xRRGGBB`; `None` is
    /// [`DEFAULT_PROFILE_ACCENT_COLOR`].
    #[serde(default, deserialize_with = "lenient_option")]
    pub accent_color: Option<u32>,
    /// The account's traits (`premium`, …), which select the instance's limit rules. Entries
    /// that are not strings are dropped.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub traits: Vec<String>,
    // Account members of the Settings tabs (Settings spec §8, §9; `UserResponseSchemas.ts:103-106,
    // 168-186, 219`). Absent, `null` or unreadable reads as the empty value, which is left out
    // again, so an older payload round-trips unchanged.
    /// When the password was last changed ("Last changed" on an email instance).
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub password_last_changed_at: Option<Timestamp>,
    /// The last change of the voice activity default; the next one is allowed 24 hours later.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub last_voice_activity_sharing_change_at: Option<Timestamp>,
    /// Whether the account has a password; `None` when the server does not say.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub has_password: Option<bool>,
    /// The second factors set up (`UserAuthenticatorTypes`). Unknown values are kept.
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub authenticator_types: Vec<AuthenticatorType>,
    /// A message deletion scheduled by the older delayed flow; the immediate flow never sets it.
    /// Boxed because it is rare: absent, it costs one pointer in every `UserPrivate` held
    /// inline (the session's user, READY's). `flaxative-core`'s events box the whole
    /// `UserPrivate` (`ApiResult::Me`, `ProfileSaved`, `VoiceActivitySharingSet`).
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub pending_bulk_message_deletion: Option<Box<PendingBulkMessageDeletion>>,
    /// When the account is deleted, once its deletion was asked for (official fluxer #4953);
    /// `None` when it was not, or when the server does not say.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub pending_deletion_at: Option<Timestamp>,
    /// The community tag the user wears (#1530): `None` when the payload has no `tag` key
    /// (it does not say), `Some(None)` when it says none (`null`, or a value that is not a
    /// tag). See [`UserTag`](super::UserTag) and `flaxative_core::users` for how a copy without
    /// the key is merged.
    #[serde(
        default,
        deserialize_with = "super::guild_tag::user_tag_field",
        skip_serializing_if = "Option::is_none"
    )]
    pub tag: Option<Option<Box<super::UserTag>>>,
    /// The IANA time zone the user saved for profile local time (#1094), `None` when unset;
    /// others only ever see its current UTC offset.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub timezone: Option<String>,
    /// Who may see the profile's local time ([`ProfileFieldPrivacyFlags`]); `None` when the
    /// server does not say (the web app reads it as [`PROFILE_FIELD_EVERYONE`]).
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub timezone_privacy_flags: Option<u32>,
    /// How far the account has got with setting up a way to sign in (`account_tier`:
    /// `unclaimed`, `unverified`, `verified`; #1099). `None` when the server does not say;
    /// an unknown value is kept as sent.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub account_tier: Option<String>,
    /// What the account still has to do (`verification_need`: `add_email`,
    /// `confirm_email`, `password`); `None` once verified or when the server does not say.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub verification_need: Option<String>,
    /// Messaging is paused on the account until a step sent by email is done
    /// (`account_limited`); `None` when the server does not say.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub account_limited: Option<bool>,
    /// The badge keys hidden from other people (`hidden_profile_badges`, #1095).
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub hidden_profile_badges: Vec<String>,
    /// The badge variants of Settings → Profile → "Badges" (#1095).
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_false"
    )]
    pub premium_badge_masked: bool,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_false"
    )]
    pub premium_badge_timestamp_hidden: bool,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_false"
    )]
    pub operator_pass_badge_timestamp_hidden: bool,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_false"
    )]
    pub operator_pass_badge_count_hidden: bool,
}

/// `AccountTiers` (`AccountTierConstants.ts`).
pub const ACCOUNT_TIER_UNCLAIMED: &str = "unclaimed";
pub const ACCOUNT_TIER_UNVERIFIED: &str = "unverified";
pub const ACCOUNT_TIER_VERIFIED: &str = "verified";
/// `AccountVerificationNeeds` (`AccountTierConstants.ts`).
pub const VERIFICATION_NEED_ADD_EMAIL: &str = "add_email";
pub const VERIFICATION_NEED_CONFIRM_EMAIL: &str = "confirm_email";
pub const VERIFICATION_NEED_SET_PASSWORD: &str = "password";

/// Answer of `GET /users/check-tag?username=&discriminator=` (`UserTagCheckResponse`, #1093):
/// whether that `username#discriminator` is someone's already.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserTagCheckResponse {
    pub taken: bool,
}

/// `ProfileFieldPrivacyFlags` (`packages/constants/src/UserConstants.ts:342-346`): who may
/// see a profile field such as the local time.
pub type ProfileFieldPrivacyFlags = u32;
/// Anyone who can view the full profile.
pub const PROFILE_FIELD_EVERYONE: ProfileFieldPrivacyFlags = 1 << 0;
/// Friends.
pub const PROFILE_FIELD_FRIENDS: ProfileFieldPrivacyFlags = 1 << 1;
/// Members of communities the user is in.
pub const PROFILE_FIELD_MUTUAL_GUILDS: ProfileFieldPrivacyFlags = 1 << 2;

/// One entry of [`UserPrivate::authenticator_types`] (`UserConstants.ts:30-33`), an integer
/// on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AuthenticatorType {
    /// An authenticator app (0).
    Totp,
    /// A passkey or security key (2).
    WebAuthn,
    /// A value this client does not know, kept as sent.
    Unknown(u32),
}

impl AuthenticatorType {
    /// The wire value.
    #[must_use]
    pub fn as_u32(self) -> u32 {
        match self {
            Self::Totp => 0,
            Self::WebAuthn => 2,
            Self::Unknown(value) => value,
        }
    }
}

impl From<u32> for AuthenticatorType {
    fn from(value: u32) -> Self {
        match value {
            0 => Self::Totp,
            2 => Self::WebAuthn,
            other => Self::Unknown(other),
        }
    }
}

impl Serialize for AuthenticatorType {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u32(self.as_u32())
    }
}

impl<'de> Deserialize<'de> for AuthenticatorType {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        u32::deserialize(deserializer).map(Self::from)
    }
}

/// [`UserPrivate::pending_bulk_message_deletion`]: when and how much, never the filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingBulkMessageDeletion {
    pub scheduled_at: Timestamp,
    pub channel_count: u32,
    pub message_count: u32,
}

/// `Some(n chars)`, `None`, never the text.
struct Len<'a>(&'a Option<String>);

impl fmt::Debug for Len<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(text) => write!(f, "Some(<{} chars>)", text.chars().count()),
            None => f.write_str("None"),
        }
    }
}

/// A patch member: absent, `null`, or the length of the value.
struct PatchLen<'a>(&'a Option<Option<String>>);

impl fmt::Debug for PatchLen<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(Some(text)) => write!(f, "Some(<{} chars>)", text.chars().count()),
            Some(None) => f.write_str("null"),
            None => f.write_str("absent"),
        }
    }
}

impl fmt::Debug for UserPrivate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UserPrivate")
            .field("id", &self.id)
            .field("username", &self.username)
            .field("discriminator", &self.discriminator)
            .field("global_name", &self.global_name)
            .field("avatar", &Len(&self.avatar))
            .field("avatar_color", &self.avatar_color)
            .field("bot", &self.bot)
            .field("system", &self.system)
            .field("flags", &self.flags)
            .field("email", &self.email)
            .field("verified", &self.verified)
            .field("mfa_enabled", &self.mfa_enabled)
            .field("mention_flags", &self.mention_flags)
            .field("mention_reply_flags", &self.mention_reply_flags)
            .field("banner", &Len(&self.banner))
            .field("banner_color", &self.banner_color)
            .field("bio", &Len(&self.bio))
            .field("pronouns", &Len(&self.pronouns))
            .field("accent_color", &self.accent_color)
            .field("traits", &self.traits)
            .field("password_last_changed_at", &self.password_last_changed_at)
            .field(
                "last_voice_activity_sharing_change_at",
                &self.last_voice_activity_sharing_change_at,
            )
            .field("has_password", &self.has_password)
            .field("authenticator_types", &self.authenticator_types)
            .field(
                "pending_bulk_message_deletion",
                &self.pending_bulk_message_deletion,
            )
            .field("pending_deletion_at", &self.pending_deletion_at)
            .field("tag", &self.tag)
            .field("timezone", &Len(&self.timezone))
            .field("timezone_privacy_flags", &self.timezone_privacy_flags)
            .field("account_tier", &self.account_tier)
            .field("verification_need", &self.verification_need)
            .field("account_limited", &self.account_limited)
            .field("hidden_profile_badges", &self.hidden_profile_badges.len())
            .field("premium_badge_masked", &self.premium_badge_masked)
            .field(
                "premium_badge_timestamp_hidden",
                &self.premium_badge_timestamp_hidden,
            )
            .field(
                "operator_pass_badge_timestamp_hidden",
                &self.operator_pass_badge_timestamp_hidden,
            )
            .field(
                "operator_pass_badge_count_hidden",
                &self.operator_pass_badge_count_hidden,
            )
            .finish()
    }
}

/// Body of `PATCH /users/@me` (`UserUpdateWithVerificationRequest`,
/// `fork:packages/schema/src/domains/user/UserRequestSchemas.ts:63-129`) for the fields the
/// client changes: only the fields that are set go out. The answer is the full
/// [`UserPrivate`].
///
/// The profile members other than `username` are `Option<Option<_>>`: `None` is absent
/// (unchanged), `Some(None)` is `null` (cleared or removed). The server refuses an empty
/// string, so an emptied text goes out as `null`. `avatar` and `banner` are base64, bare or as
/// a `data:` URI. A `username` change also needs the identity check's answer, which the API
/// client merges into the body. Build one with `..UserPatch::default()`.
///
/// `Debug` shows the length of every text and image member, never its content.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPatch {
    /// The whole reply mention preference: 0, 1, 2, 5 or 6 ([`MentionReplyFlags`]); anything
    /// else is refused. Requests have no `mention_reply_flags`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mention_flags: Option<u32>,
    /// The new username: 1 to [`USERNAME_MAX`] of `[a-zA-Z0-9_]`; it cannot be removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// The four-digit tag sent with a username change on an instance with tags (#1093,
    /// `FluxerTagChangeModal.tsx`): the current one, or one of the user's choice where custom
    /// tags are allowed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discriminator: Option<String>,
    /// The display name, 1 to [`GLOBAL_NAME_MAX`]; `null` clears it.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub global_name: Option<Option<String>>,
    /// 1 to [`PRONOUNS_MAX`]; `null` clears them.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub pronouns: Option<Option<String>>,
    /// 1 to the account's `max_bio_length`; `null` clears it.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub bio: Option<Option<String>>,
    /// The new avatar's bytes in base64; `null` removes the avatar.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub avatar: Option<Option<String>>,
    /// The new banner's bytes in base64; `null` removes the banner.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub banner: Option<Option<String>>,
    /// `0x000000`–`0xFFFFFF`; `null` goes back to the default.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub accent_color: Option<Option<u32>>,
    /// The IANA time zone of profile local time (#1094); `null` unsets it.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub timezone: Option<Option<String>>,
    /// Who may see the local time ([`ProfileFieldPrivacyFlags`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone_privacy_flags: Option<u32>,
    /// The whole list of badge keys hidden from other people; it replaces the stored one
    /// (#1095).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden_profile_badges: Option<Vec<String>>,
    /// The badge variants (#1095).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub premium_badge_masked: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub premium_badge_timestamp_hidden: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator_pass_badge_timestamp_hidden: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator_pass_badge_count_hidden: Option<bool>,
}

impl fmt::Debug for UserPatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UserPatch")
            .field("mention_flags", &self.mention_flags)
            .field("username", &Len(&self.username))
            .field("discriminator", &self.discriminator)
            .field("global_name", &PatchLen(&self.global_name))
            .field("pronouns", &PatchLen(&self.pronouns))
            .field("bio", &PatchLen(&self.bio))
            .field("avatar", &PatchLen(&self.avatar))
            .field("banner", &PatchLen(&self.banner))
            .field("accent_color", &self.accent_color)
            .field("timezone", &PatchLen(&self.timezone))
            .field("timezone_privacy_flags", &self.timezone_privacy_flags)
            .field(
                "hidden_profile_badges",
                &self.hidden_profile_badges.as_ref().map(Vec::len),
            )
            .field("premium_badge_masked", &self.premium_badge_masked)
            .field(
                "premium_badge_timestamp_hidden",
                &self.premium_badge_timestamp_hidden,
            )
            .field(
                "operator_pass_badge_timestamp_hidden",
                &self.operator_pass_badge_timestamp_hidden,
            )
            .field(
                "operator_pass_badge_count_hidden",
                &self.operator_pass_badge_count_hidden,
            )
            .finish()
    }
}

impl UserPartial {
    /// The tag the user wears, when the payload said one.
    #[must_use]
    pub fn worn_tag(&self) -> Option<&super::UserTag> {
        self.tag.as_ref().and_then(Option::as_deref)
    }

    /// The user's account-wide reply mention preference.
    #[must_use]
    pub const fn mention_reply(&self) -> MentionReplyFlags {
        MentionReplyFlags::read(self.mention_reply_flags, self.mention_flags)
    }
}

impl UserPrivate {
    /// The account-wide reply mention preference.
    #[must_use]
    pub const fn mention_reply(&self) -> MentionReplyFlags {
        MentionReplyFlags::read(self.mention_reply_flags, self.mention_flags)
    }

    /// The tag the user wears, when the payload said one.
    #[must_use]
    pub fn worn_tag(&self) -> Option<&super::UserTag> {
        self.tag.as_ref().and_then(Option::as_deref)
    }

    /// The public part of this user.
    #[must_use]
    pub fn partial(&self) -> UserPartial {
        UserPartial {
            id: self.id,
            username: self.username.clone(),
            discriminator: self.discriminator.clone(),
            global_name: self.global_name.clone(),
            avatar: self.avatar.clone(),
            avatar_color: self.avatar_color,
            bot: self.bot,
            system: self.system,
            flags: self.flags,
            mention_flags: self.mention_flags,
            mention_reply_flags: self.mention_reply_flags,
            tag: self.tag.clone(),
        }
    }
}

impl From<UserPrivate> for UserPartial {
    fn from(user: UserPrivate) -> Self {
        Self {
            id: user.id,
            username: user.username,
            discriminator: user.discriminator,
            global_name: user.global_name,
            avatar: user.avatar,
            avatar_color: user.avatar_color,
            bot: user.bot,
            system: user.system,
            flags: user.flags,
            mention_flags: user.mention_flags,
            mention_reply_flags: user.mention_reply_flags,
            tag: user.tag,
        }
    }
}

/// A user embedded in another object, which the server sends either in full or as a
/// reference: `{"id": "..."}` and nothing else.
///
/// `READY` sends `guilds[].members[].user` as references and the full users once, in its
/// top-level `users` list (`strip_users_from_guild_members` in the fork's
/// `session_ready_collect.erl`); a member read from anywhere else is normally full. Resolve a
/// reference through the users the client knows (`READY.users`, its user cache); a reference
/// to a user the client has never seen is legal and must not fail the payload.
///
/// On the wire it is either form; written back, it is the form it was read in. An object that
/// has an `id` but is not a readable full user (for instance a `username` of the wrong type)
/// reads as a reference, so one bad user costs that user's name, not the payload.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum UserRef {
    /// The whole public user.
    Full(UserPartial),
    /// Only the id; the user is elsewhere.
    Id {
        /// The user's id.
        id: Snowflake,
    },
}

impl UserRef {
    /// The user's id, in either form.
    #[must_use]
    pub fn id(&self) -> Snowflake {
        match self {
            Self::Full(user) => user.id,
            Self::Id { id } => *id,
        }
    }

    /// The full user, when it was sent in full.
    #[must_use]
    pub fn full(&self) -> Option<&UserPartial> {
        match self {
            Self::Full(user) => Some(user),
            Self::Id { .. } => None,
        }
    }

    /// Replaces a reference with the full user `lookup` finds for its id; a full user, or a
    /// reference `lookup` does not know, stays as it is.
    pub fn resolve(&mut self, lookup: impl FnOnce(Snowflake) -> Option<UserPartial>) {
        if let Self::Id { id } = self
            && let Some(user) = lookup(*id)
        {
            *self = Self::Full(user);
        }
    }
}

impl From<UserPartial> for UserRef {
    fn from(user: UserPartial) -> Self {
        Self::Full(user)
    }
}

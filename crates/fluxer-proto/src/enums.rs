//! Wire enums. Each one has an `Unknown` variant that carries the raw value, so a value added
//! by a newer server deserializes, can be inspected, and serializes back unchanged.
//!
//! Limits for the code that uses them:
//!
//! - [`ChannelType`], [`MessageType`], [`ForumSortOrder`] and [`ForumLayout`] travel as a
//!   `u16`. A wire value that does not fit (negative, above 65535, or not an integer) is a
//!   deserialization error for the enclosing value, not `Unknown` and not a panic.
//! - [`VerificationLevel`], [`MfaLevel`], [`ExplicitContentFilter`] and
//!   [`PollResultsVisibility`] travel as a `u8` the same way; [`Guild`](crate::models::Guild)
//!   and [`Poll`](crate::models::Poll) read one that does not fit as the default.
//! - [`UserStatus::Unknown`] and [`EmbedType::Unknown`] carry the raw `String`, so those types
//!   are `Clone` but not `Copy`, and the variant is matched as `UserStatus::Unknown(_)`.
//! - [`ForumTagSetting`] has no `Unknown`: a value it does not know reads as `match_some`, the
//!   server's default, as the original does (`ForumChannelUtils.ts:36`).

use std::fmt;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Declares an enum that travels as an integer, with an `Unknown(u16)` fallback.
macro_rules! wire_enum_u16 {
    (
        $(#[$meta:meta])*
        $name:ident { $( $(#[$vmeta:meta])* $variant:ident = $value:literal ),+ $(,)? }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name {
            $( $(#[$vmeta])* $variant, )+
            /// A value this client does not know; the raw number is kept.
            Unknown(u16),
        }

        impl From<u16> for $name {
            fn from(value: u16) -> Self {
                match value {
                    $( $value => Self::$variant, )+
                    other => Self::Unknown(other),
                }
            }
        }

        impl From<$name> for u16 {
            fn from(value: $name) -> Self {
                match value {
                    $( $name::$variant => $value, )+
                    $name::Unknown(other) => other,
                }
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_u16(u16::from(*self))
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                u16::deserialize(deserializer).map(Self::from)
            }
        }
    };
}

/// Declares an enum that travels as a small integer, with an `Unknown(u8)` fallback and the
/// first variant as its `Default`.
macro_rules! wire_enum_u8 {
    (
        $(#[$meta:meta])*
        $name:ident { $(#[$fmeta:meta])* $first:ident = $first_value:literal $(, $(#[$vmeta:meta])* $variant:ident = $value:literal )* $(,)? }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
        pub enum $name {
            #[default]
            $(#[$fmeta])*
            $first,
            $( $(#[$vmeta])* $variant, )*
            /// A value this client does not know; the raw number is kept.
            Unknown(u8),
        }

        impl From<u8> for $name {
            fn from(value: u8) -> Self {
                match value {
                    $first_value => Self::$first,
                    $( $value => Self::$variant, )*
                    other => Self::Unknown(other),
                }
            }
        }

        impl From<$name> for u8 {
            fn from(value: $name) -> Self {
                match value {
                    $name::$first => $first_value,
                    $( $name::$variant => $value, )*
                    $name::Unknown(other) => other,
                }
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_u8(u8::from(*self))
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                u8::deserialize(deserializer).map(Self::from)
            }
        }
    };
}

wire_enum_u16! {
    /// Channel kinds (`ChannelTypes` in the fork's `ChannelConstants.ts`).
    ChannelType {
        GuildText = 0,
        Dm = 1,
        GuildVoice = 2,
        GroupDm = 3,
        GuildCategory = 4,
        GuildAnnouncement = 5,
        AnnouncementThread = 10,
        PublicThread = 11,
        PrivateThread = 12,
        GuildForum = 15,
        GuildMedia = 16,
        GuildLink = 998,
        DmPersonalNotes = 999,
    }
}

wire_enum_u16! {
    /// Message kinds (`MessageTypes` in the fork's `ChannelConstants.ts`).
    MessageType {
        Default = 0,
        RecipientAdd = 1,
        RecipientRemove = 2,
        Call = 3,
        ChannelNameChange = 4,
        ChannelIconChange = 5,
        ChannelPinnedMessage = 6,
        UserJoin = 7,
        ChannelFollowAdd = 12,
        ThreadCreated = 18,
        Reply = 19,
        ThreadStarterMessage = 21,
        PollResult = 46,
        ClientSystem = 99,
    }
}

wire_enum_u16! {
    /// How a forum sorts its posts by default (`ForumSortOrderTypes`,
    /// `C/ThreadConstants.ts:103-108`).
    ForumSortOrder {
        LatestActivity = 0,
        CreationTime = 1,
    }
}

wire_enum_u16! {
    /// How a forum shows its posts by default (`ForumLayoutTypes`, `C/ThreadConstants.ts:96-101`).
    /// `Default` means no preference; the original shows a list.
    ForumLayout {
        Default = 0,
        List = 1,
        Grid = 2,
    }
}

wire_enum_u8! {
    /// What a member must have done before they can take part in a community
    /// (`GuildVerificationLevel`, `C/GuildConstants.ts:13-18`). The server reads a retired `4`
    /// as `High` on input only (`S/primitives/GuildValidators.ts:16-31`).
    VerificationLevel {
        /// Unrestricted.
        None = 0,
        /// Must have a verified email.
        Low = 1,
        /// Registered for more than 5 minutes.
        Medium = 2,
        /// Member of the community for more than 10 minutes.
        High = 3,
    }
}

wire_enum_u8! {
    /// Whether moderators need two-factor authentication (`GuildMFALevel`,
    /// `C/GuildConstants.ts:30-33`).
    MfaLevel {
        None = 0,
        /// Moderation actions need 2FA.
        Elevated = 1,
    }
}

wire_enum_u8! {
    /// Which members' media is scanned (`GuildExplicitContentFilterTypes`,
    /// `C/GuildConstants.ts:77-81`).
    ExplicitContentFilter {
        Disabled = 0,
        MembersWithoutRoles = 1,
        AllMembers = 2,
    }
}

wire_enum_u8! {
    /// When people see a poll's counts, its author included
    /// (`fluxer_docs/src/content/docs/http-api/polls.mdx`). The total is always visible.
    PollResultsVisibility {
        Always = 0,
        AfterVoting = 1,
        AfterEnd = 2,
    }
}

/// How several tags filter a forum's posts (`ForumTagSettings`, `C/ThreadConstants.ts:110-115`);
/// travels as a string. A value this client does not know reads as [`ForumTagSetting::MatchSome`],
/// the server's default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ForumTagSetting {
    /// A post matches when it has any of the tags.
    #[default]
    MatchSome,
    /// A post matches when it has all of the tags.
    MatchAll,
}

impl ForumTagSetting {
    /// The wire string.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MatchSome => "match_some",
            Self::MatchAll => "match_all",
        }
    }
}

impl Serialize for ForumTagSetting {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ForumTagSetting {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match String::deserialize(deserializer)?.as_str() {
            "match_all" => Self::MatchAll,
            _ => Self::MatchSome,
        })
    }
}

/// The kind of an embed (`MessageEmbedTypes` in the fork's `ChannelConstants.ts`); travels as a
/// lowercase string.
///
/// A missing or `null` type reads as [`EmbedType::Rich`], as the server writes it
/// (`fluxer_messages/src/shard_impl.rs`, `map_embed_child_like`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum EmbedType {
    #[default]
    Rich,
    Article,
    Link,
    Image,
    Video,
    Audio,
    Gifv,
    Bluesky,
    /// A type this client does not know; the raw string is kept.
    Unknown(String),
}

impl EmbedType {
    /// The wire string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Rich => "rich",
            Self::Article => "article",
            Self::Link => "link",
            Self::Image => "image",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Gifv => "gifv",
            Self::Bluesky => "bluesky",
            Self::Unknown(other) => other,
        }
    }
}

impl From<&str> for EmbedType {
    fn from(value: &str) -> Self {
        match value {
            "rich" => Self::Rich,
            "article" => Self::Article,
            "link" => Self::Link,
            "image" => Self::Image,
            "video" => Self::Video,
            "audio" => Self::Audio,
            "gifv" => Self::Gifv,
            "bluesky" => Self::Bluesky,
            other => Self::Unknown(other.to_owned()),
        }
    }
}

impl fmt::Display for EmbedType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for EmbedType {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for EmbedType {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Option::<String>::deserialize(deserializer)?
            .map_or_else(Self::default, |value| Self::from(value.as_str())))
    }
}

/// A user's presence status; travels as a lowercase string.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum UserStatus {
    Online,
    Idle,
    Dnd,
    Offline,
    Invisible,
    /// A status this client does not know; the raw string is kept.
    Unknown(String),
}

impl UserStatus {
    /// The wire string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Online => "online",
            Self::Idle => "idle",
            Self::Dnd => "dnd",
            Self::Offline => "offline",
            Self::Invisible => "invisible",
            Self::Unknown(other) => other,
        }
    }
}

impl From<&str> for UserStatus {
    fn from(value: &str) -> Self {
        match value {
            "online" => Self::Online,
            "idle" => Self::Idle,
            "dnd" => Self::Dnd,
            "offline" => Self::Offline,
            "invisible" => Self::Invisible,
            other => Self::Unknown(other.to_owned()),
        }
    }
}

impl fmt::Display for UserStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for UserStatus {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for UserStatus {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct StatusVisitor;

        impl Visitor<'_> for StatusVisitor {
            type Value = UserStatus;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a user status string")
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<UserStatus, E> {
                Ok(UserStatus::from(v))
            }
        }

        deserializer.deserialize_str(StatusVisitor)
    }
}

/// The colour theme of the account's settings (`theme`, `ThemeTypes` in
/// `const/UserConstants.ts:225-231`); travels as a string. A value this client does not know,
/// or no value, reads as [`Theme::Dark`], the server's default
/// (`api/models/UserSettings.ts:208`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Theme {
    /// `dark`.
    #[default]
    Dark,
    /// `dark_legacy`: the original neutral grey palette.
    DarkLegacy,
    /// `coal`.
    Coal,
    /// `light`.
    Light,
    /// `system`: follow the system's light or dark preference.
    System,
}

impl Theme {
    /// Every theme, in the order of `ThemeTypes`.
    pub const ALL: [Self; 5] = [
        Self::Dark,
        Self::DarkLegacy,
        Self::Coal,
        Self::Light,
        Self::System,
    ];

    /// The wire string.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::DarkLegacy => "dark_legacy",
            Self::Coal => "coal",
            Self::Light => "light",
            Self::System => "system",
        }
    }

    /// The theme of a wire string; anything this client does not know is [`Theme::Dark`].
    #[must_use]
    pub fn from_wire(value: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|theme| theme.as_str() == value)
            .unwrap_or_default()
    }
}

impl Serialize for Theme {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Theme {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self::from_wire(&String::deserialize(deserializer)?))
    }
}

/// Declares a closed enum that travels as a small integer. A value out of range reads as the
/// first variant, which is also the `Default` (the server's default).
macro_rules! closed_enum_u8 {
    (
        $(#[$meta:meta])*
        $name:ident { $(#[$fmeta:meta])* $first:ident = $first_value:literal $(, $(#[$vmeta:meta])* $variant:ident = $value:literal )* $(,)? }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
        pub enum $name {
            #[default]
            $(#[$fmeta])*
            $first,
            $( $(#[$vmeta])* $variant, )*
        }

        impl $name {
            /// The wire value.
            #[must_use]
            pub fn to_wire(self) -> u8 {
                match self {
                    Self::$first => $first_value,
                    $( Self::$variant => $value, )*
                }
            }

            /// The value of a wire number; out of range is the default.
            #[must_use]
            pub fn from_wire(value: u64) -> Self {
                match value {
                    $( $value => Self::$variant, )*
                    _ => Self::$first,
                }
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_u8(self.to_wire())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                u64::deserialize(deserializer).map(Self::from_wire)
            }
        }
    };
}

closed_enum_u8! {
    /// How times are written (`time_format`, `TimeFormatTypes`, `const/UserConstants.ts:235-239`).
    TimeFormat {
        /// As the locale writes them.
        Auto = 0,
        /// `9:41 PM`.
        TwelveHour = 1,
        /// `21:41`.
        TwentyFourHour = 2,
    }
}

closed_enum_u8! {
    /// How dates are written (`timestamp_format`, `TimestampFormatTypes`,
    /// `const/UserConstants.ts:249-254`).
    TimestampFormat {
        /// As the regional format writes them.
        Auto = 0,
        /// `2026-11-06 21:23`.
        Iso8601 = 1,
        /// `06/11/2026`.
        DayMonthYear = 2,
        /// `11/06/2026`.
        MonthDayYear = 3,
    }
}

closed_enum_u8! {
    /// Who sees the full profile (`profile_privacy`, `ProfilePrivacyLevels`,
    /// `const/UserConstants.ts:348-352`).
    ProfilePrivacy {
        /// Friends and members of any shared community.
        AllGuilds = 0,
        /// Friends and members of shared communities with at most 200 members.
        SmallGuildsOnly = 1,
        /// Friends only.
        FriendsOnly = 2,
    }
}

/// Declares the `Serialize`/`Deserialize` of a bit set that travels as a JSON integer. Bits
/// this client does not know are kept.
macro_rules! bits_serde_u32 {
    ($name:ident) => {
        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_u32(self.bits())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                u32::deserialize(deserializer).map(Self::from_bits_retain)
            }
        }
    };
}

bitflags::bitflags! {
    /// Who may send a friend request (`friend_source_flags`, `FriendSourceFlags`,
    /// `const/UserConstants.ts:308-312`).
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct FriendSourceFlags: u32 {
        /// Users who share a friend.
        const MUTUAL_FRIENDS = 1 << 0;
        /// Users who share a community.
        const MUTUAL_GUILDS = 1 << 1;
        /// Users with no relation.
        const NO_RELATION = 1 << 2;

        // Keep bits this client does not model.
        const _ = !0;
    }
}

impl FriendSourceFlags {
    /// The server's default: mutual friends and mutual communities, plus anyone for an adult
    /// (`api/models/UserSettings.ts:201-204`).
    #[must_use]
    pub fn server_default(adult: bool) -> Self {
        let base = Self::MUTUAL_FRIENDS | Self::MUTUAL_GUILDS;
        if adult {
            base | Self::NO_RELATION
        } else {
            base
        }
    }
}

bits_serde_u32!(FriendSourceFlags);

bitflags::bitflags! {
    /// Who may call (`incoming_call_flags`, `IncomingCallFlags`,
    /// `const/UserConstants.ts:318-325`).
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct IncomingCallFlags: u32 {
        const FRIENDS_OF_FRIENDS = 1 << 0;
        const GUILD_MEMBERS = 1 << 1;
        const EVERYONE = 1 << 2;
        const FRIENDS_ONLY = 1 << 3;
        const NOBODY = 1 << 4;
        /// Calls from everyone ring silently.
        const SILENT_EVERYONE = 1 << 5;

        // Keep bits this client does not model.
        const _ = !0;
    }
}

impl IncomingCallFlags {
    /// The server's default, friends only (`api/models/UserSettings.ts:225`).
    pub const SERVER_DEFAULT: Self = Self::FRIENDS_ONLY;
}

bits_serde_u32!(IncomingCallFlags);

bitflags::bitflags! {
    /// Who may add the user to a group chat (`group_dm_add_permission_flags`,
    /// `GroupDmAddPermissionFlags`, `const/UserConstants.ts:334-340`).
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct GroupDmAddFlags: u32 {
        const FRIENDS_OF_FRIENDS = 1 << 0;
        const GUILD_MEMBERS = 1 << 1;
        const EVERYONE = 1 << 2;
        const FRIENDS_ONLY = 1 << 3;
        const NOBODY = 1 << 4;

        // Keep bits this client does not model.
        const _ = !0;
    }
}

impl GroupDmAddFlags {
    /// The server's default, friends only (`api/models/UserSettings.ts:226`).
    pub const SERVER_DEFAULT: Self = Self::FRIENDS_ONLY;
}

bits_serde_u32!(GroupDmAddFlags);

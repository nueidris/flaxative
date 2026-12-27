//! Permission bitfield, copied from the fork's `packages/constants/src/ChannelConstants.ts`
//! (`Permissions`).

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::snowflake::DecimalU64Visitor;

bitflags::bitflags! {
    /// Guild and channel permissions.
    ///
    /// On the wire this is a decimal string (the values exceed JavaScript's safe integer
    /// range); a bare JSON integer is accepted on input. Bits this client does not know are
    /// preserved, so a value from a newer server round-trips unchanged.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct Permissions: u64 {
        const CREATE_INSTANT_INVITE = 1 << 0;
        const KICK_MEMBERS = 1 << 1;
        const BAN_MEMBERS = 1 << 2;
        const ADMINISTRATOR = 1 << 3;
        const MANAGE_CHANNELS = 1 << 4;
        const MANAGE_GUILD = 1 << 5;
        const ADD_REACTIONS = 1 << 6;
        const VIEW_AUDIT_LOG = 1 << 7;
        const PRIORITY_SPEAKER = 1 << 8;
        const STREAM = 1 << 9;
        const VIEW_CHANNEL = 1 << 10;
        const SEND_MESSAGES = 1 << 11;
        const SEND_TTS_MESSAGES = 1 << 12;
        const MANAGE_MESSAGES = 1 << 13;
        const EMBED_LINKS = 1 << 14;
        const ATTACH_FILES = 1 << 15;
        const READ_MESSAGE_HISTORY = 1 << 16;
        const MENTION_EVERYONE = 1 << 17;
        const USE_EXTERNAL_EMOJIS = 1 << 18;
        const CONNECT = 1 << 20;
        const SPEAK = 1 << 21;
        const MUTE_MEMBERS = 1 << 22;
        const DEAFEN_MEMBERS = 1 << 23;
        const MOVE_MEMBERS = 1 << 24;
        const USE_VAD = 1 << 25;
        const CHANGE_NICKNAME = 1 << 26;
        const MANAGE_NICKNAMES = 1 << 27;
        const MANAGE_ROLES = 1 << 28;
        const MANAGE_WEBHOOKS = 1 << 29;
        const MANAGE_EXPRESSIONS = 1 << 30;
        // Thread permissions live in the fork's `ThreadPermissionUtils.ts:6-11`
        // (`ThreadPermissionFlags`), not in `Permissions`.
        const MANAGE_THREADS = 1 << 34;
        const CREATE_PUBLIC_THREADS = 1 << 35;
        const CREATE_PRIVATE_THREADS = 1 << 36;
        const USE_EXTERNAL_STICKERS = 1 << 37;
        const SEND_MESSAGES_IN_THREADS = 1 << 38;
        const MODERATE_MEMBERS = 1 << 40;
        const USE_SOUNDBOARD = 1 << 42;
        const CREATE_EXPRESSIONS = 1 << 43;
        const USE_EXTERNAL_SOUNDS = 1 << 45;
        const SEND_POLLS = 1 << 49;
        const PIN_MESSAGES = 1 << 51;
        const BYPASS_SLOWMODE = 1 << 52;
        const UPDATE_RTC_REGION = 1 << 53;
        const VIEW_CHANNEL_MEMBERS = 1 << 54;
        const SEE_VOTES_ON_ANONYMOUS_POLLS = 1 << 56;

        // Keep bits this client does not model instead of truncating them.
        const _ = !0;
    }
}

/// Formats as the decimal wire value.
impl fmt::Display for Permissions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.bits(), f)
    }
}

impl Serialize for Permissions {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.bits())
    }
}

impl<'de> Deserialize<'de> for Permissions {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer
            .deserialize_any(DecimalU64Visitor(
                "a permission bitfield as a decimal string",
            ))
            .map(Self::from_bits_retain)
    }
}

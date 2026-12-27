//! Voice over the gateway: the op 4 payload the client sends, the voice dispatches it receives
//! (`VOICE_STATE_UPDATE`, `VOICE_SERVER_UPDATE`, `CALL_CREATE` / `CALL_UPDATE` / `CALL_DELETE`)
//! and the payload of a gateway error (op 12).
//!
//! Hand-written from the fork: `GatewaySocket.ts` (`GatewayVoiceStateUpdateParams`),
//! `GatewayVoiceTypes.ts`, `voice/events/*.ts`, `GatewayConstants.ts` (`GatewayErrorCodes`) and
//! the gateway's `voice_state_utils.erl` / `gateway_errors.erl`. The media itself travels over
//! LiveKit; nothing here connects to it.

use std::fmt;

use secrecy::{ExposeSecret, SecretString};
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use super::envelope::Envelope;
use super::opcodes::Opcode;
pub(crate) use crate::lenient::lenient_vec;
use crate::models::{GuildMember, null_to_default};
use crate::snowflake::Snowflake;

/// Reads an optional nested object, giving `None` when it is absent, `null` or unreadable.
fn lenient_boxed<'de, D, T>(deserializer: D) -> Result<Option<Box<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    Ok(match Value::deserialize(deserializer)? {
        Value::Null => None,
        value => serde_json::from_value(value).ok().map(Box::new),
    })
}

/// `d` of op 4 (`GatewayVoiceStateUpdateParams` in the fork): join, move, leave, or change the
/// self mute/deafen/video/stream flags of one connection.
///
/// Every member is written, `null` included, as the Electron client does. The fork's optional
/// `p2p` member is not modelled: this client never asks for a peer-to-peer call.
///
/// - Join: [`VoiceStateUpdateParams::join`]; the server assigns the `connection_id` and
///   reports it in `VOICE_SERVER_UPDATE`.
/// - Move or flag change: the same guild and `connection_id`, the new channel or flags.
/// - Leave: [`VoiceStateUpdateParams::leave`].
/// - DM call: `guild_id: None` with the DM's `channel_id`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceStateUpdateParams {
    /// The guild; `None` for a DM call.
    #[serde(default)]
    pub guild_id: Option<Snowflake>,
    /// The voice channel to be in; `None` leaves.
    #[serde(default)]
    pub channel_id: Option<Snowflake>,
    /// The user muted their own microphone.
    #[serde(default, deserialize_with = "null_to_default")]
    pub self_mute: bool,
    /// The user deafened themselves.
    #[serde(default, deserialize_with = "null_to_default")]
    pub self_deaf: bool,
    /// The camera is on.
    #[serde(default, deserialize_with = "null_to_default")]
    pub self_video: bool,
    /// A screen share is on.
    #[serde(default, deserialize_with = "null_to_default")]
    pub self_stream: bool,
    /// Stream keys of the screen shares this connection is watching.
    #[serde(default, deserialize_with = "null_to_default")]
    pub viewer_stream_keys: Vec<String>,
    /// The connection this frame is about; `None` on a fresh join.
    #[serde(default)]
    pub connection_id: Option<String>,
}

impl VoiceStateUpdateParams {
    /// A fresh join (`sendVoiceStateConnect` in the fork): no camera, no stream, nothing
    /// watched, no connection id yet.
    pub fn join(
        guild_id: Option<Snowflake>,
        channel_id: Snowflake,
        self_mute: bool,
        self_deaf: bool,
    ) -> Self {
        Self {
            guild_id,
            channel_id: Some(channel_id),
            self_mute,
            self_deaf,
            self_video: false,
            self_stream: false,
            viewer_stream_keys: Vec::new(),
            connection_id: None,
        }
    }

    /// Leaving (`sendVoiceStateDisconnect` in the fork): a null channel, muted and deafened.
    ///
    /// With `guild_id` and `connection_id` both `None` the server disconnects every voice
    /// connection of the user.
    pub fn leave(guild_id: Option<Snowflake>, connection_id: Option<String>) -> Self {
        Self {
            guild_id,
            channel_id: None,
            self_mute: true,
            self_deaf: true,
            self_video: false,
            self_stream: false,
            viewer_stream_keys: Vec::new(),
            connection_id,
        }
    }

    /// The op 4 frame carrying these parameters.
    pub fn into_envelope(self) -> Envelope {
        Envelope::new(Opcode::VoiceStateUpdate, serde_json::to_value(self).ok())
    }
}

/// One voice connection of one user: `d` of `VOICE_STATE_UPDATE` and an entry of
/// `voice_states` in `READY.guilds` / `GUILD_CREATE` (`VoiceState` in the fork's
/// `GatewayVoiceTypes.ts`).
///
/// A user has one of these per device in voice; `connection_id` tells them apart. Only
/// `user_id` and `connection_id` are required: everything else may be absent or `null` and
/// then reads as `None`, `false` or empty. The server-only members `region_id` and `server_id`
/// are not modelled.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VoiceState {
    /// The guild; `None` for a DM call.
    #[serde(default)]
    pub guild_id: Option<Snowflake>,
    /// The channel the connection is in; `None` means it left.
    #[serde(default)]
    pub channel_id: Option<Snowflake>,
    /// Whose connection.
    pub user_id: Snowflake,
    /// Identifies the connection (a word pair such as `amber-kestrel`). The LiveKit
    /// participant identity is `user_<user_id>_<connection_id>`.
    pub connection_id: String,
    /// The gateway session the connection belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The connection is from a mobile client.
    #[serde(default, deserialize_with = "null_to_default")]
    pub is_mobile: bool,
    /// Muted by a moderator.
    #[serde(default, deserialize_with = "null_to_default")]
    pub mute: bool,
    /// Deafened by a moderator.
    #[serde(default, deserialize_with = "null_to_default")]
    pub deaf: bool,
    /// The user muted their own microphone.
    #[serde(default, deserialize_with = "null_to_default")]
    pub self_mute: bool,
    /// The user deafened themselves.
    #[serde(default, deserialize_with = "null_to_default")]
    pub self_deaf: bool,
    /// The camera is on.
    #[serde(default, deserialize_with = "null_to_default")]
    pub self_video: bool,
    /// A screen share is on.
    #[serde(default, deserialize_with = "null_to_default")]
    pub self_stream: bool,
    /// Stream keys of the screen shares this connection is watching:
    /// `<guild>:<channel>:<connection>`, `dm:<channel>:<connection>` or `stream:<connection>`
    /// (parse with [`crate::stream::StreamKey`]); a sharer lists its own key too.
    ///
    /// Absent is not empty: `None` (absent or `null`) means the server did not say, and such a
    /// participant counts as a viewer of every share in codec selection (spec §3.4); `Some`
    /// of an empty list means it watches nothing. Written back as it was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewer_stream_keys: Option<Vec<String>>,
    /// The user lacks the permission to speak in the channel.
    #[serde(default, deserialize_with = "null_to_default")]
    pub suppress: bool,
    /// The guild member, when the server includes it. A member object the client cannot read
    /// is dropped rather than failing the voice state.
    #[serde(
        default,
        deserialize_with = "lenient_boxed",
        skip_serializing_if = "Option::is_none"
    )]
    pub member: Option<Box<GuildMember>>,
    /// The connection's client can take part in end-to-end encrypted voice.
    #[serde(default, deserialize_with = "null_to_default")]
    pub e2ee_capable: bool,
    /// The connection is part of a peer-to-peer call.
    #[serde(default, deserialize_with = "null_to_default")]
    pub p2p: bool,
    /// Counter the server increments on every change of this state, starting at 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<u64>,
}

/// `d` of `VOICE_SERVER_UPDATE`: where to connect for the voice connection the client asked
/// for with op 4.
///
/// It is read-only (no `Serialize`) and its `Debug` prints neither `token` nor `e2ee_key`, so
/// the secrets cannot reach a log or a recording through this type.
#[derive(Clone)]
pub enum VoiceServerUpdate {
    /// A LiveKit SFU room: connect to `endpoint` with `token`.
    Sfu {
        /// The LiveKit access token (valid for 600 s).
        token: SecretString,
        /// The LiveKit signalling URL, e.g. `wss://host/livekit`; its path must be kept.
        endpoint: String,
        /// The connection the server created; send it in every later op 4 for this call.
        connection_id: String,
        /// The guild; `None` for a DM call.
        guild_id: Option<Snowflake>,
        /// The voice channel.
        channel_id: Option<Snowflake>,
        /// Shared key of an end-to-end encrypted channel; `None` when the channel is not.
        e2ee_key: Option<SecretString>,
    },
    /// The peer-to-peer mesh form (`p2p: true`). The server only sends it to a client that
    /// asked for it in op 4, which this one never does; it is recognised so that it can be
    /// ignored, and carries nothing.
    P2p,
    /// A call on the FluxerVoice engine (`fluxer_voice: true`), which this client does not
    /// implement and never says it does in op 4. It is recognised so that its credentials are
    /// never handed to LiveKit; only what names the call is kept.
    FluxerVoice {
        /// The connection the server created, needed to give it back.
        connection_id: String,
        /// The guild; `None` for a DM call.
        guild_id: Option<Snowflake>,
        /// The voice channel.
        channel_id: Option<Snowflake>,
    },
}

impl VoiceServerUpdate {
    /// The connection id the server gave; `None` for the peer-to-peer form.
    pub fn connection_id(&self) -> Option<&str> {
        match self {
            Self::Sfu { connection_id, .. } | Self::FluxerVoice { connection_id, .. } => {
                Some(connection_id)
            }
            Self::P2p => None,
        }
    }
}

impl fmt::Debug for VoiceServerUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sfu {
                token: _,
                endpoint,
                connection_id,
                guild_id,
                channel_id,
                e2ee_key,
            } => f
                .debug_struct("Sfu")
                .field("token", &"<redacted>")
                .field("endpoint", endpoint)
                .field("connection_id", connection_id)
                .field("guild_id", guild_id)
                .field("channel_id", channel_id)
                .field("e2ee_key", &e2ee_key.as_ref().map(|_| "<redacted>"))
                .finish(),
            Self::P2p => f.write_str("P2p"),
            Self::FluxerVoice {
                connection_id,
                guild_id,
                channel_id,
            } => f
                .debug_struct("FluxerVoice")
                .field("connection_id", connection_id)
                .field("guild_id", guild_id)
                .field("channel_id", channel_id)
                .finish(),
        }
    }
}

impl PartialEq for VoiceServerUpdate {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Sfu {
                    token,
                    endpoint,
                    connection_id,
                    guild_id,
                    channel_id,
                    e2ee_key,
                },
                Self::Sfu {
                    token: other_token,
                    endpoint: other_endpoint,
                    connection_id: other_connection_id,
                    guild_id: other_guild_id,
                    channel_id: other_channel_id,
                    e2ee_key: other_e2ee_key,
                },
            ) => {
                token.expose_secret() == other_token.expose_secret()
                    && endpoint == other_endpoint
                    && connection_id == other_connection_id
                    && guild_id == other_guild_id
                    && channel_id == other_channel_id
                    && e2ee_key.as_ref().map(ExposeSecret::expose_secret)
                        == other_e2ee_key.as_ref().map(ExposeSecret::expose_secret)
            }
            (Self::P2p, Self::P2p) => true,
            (
                Self::FluxerVoice {
                    connection_id,
                    guild_id,
                    channel_id,
                },
                Self::FluxerVoice {
                    connection_id: other_connection_id,
                    guild_id: other_guild_id,
                    channel_id: other_channel_id,
                },
            ) => {
                connection_id == other_connection_id
                    && guild_id == other_guild_id
                    && channel_id == other_channel_id
            }
            _ => false,
        }
    }
}

impl<'de> Deserialize<'de> for VoiceServerUpdate {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        /// All forms at once. Deliberately without `Debug`: it holds the secrets in the clear
        /// until they are wrapped below.
        #[derive(Deserialize)]
        struct Wire {
            #[serde(default, deserialize_with = "null_to_default")]
            fluxer_voice: bool,
            #[serde(default, deserialize_with = "null_to_default")]
            p2p: bool,
            #[serde(default)]
            token: Option<String>,
            #[serde(default)]
            endpoint: Option<String>,
            #[serde(default)]
            connection_id: Option<String>,
            #[serde(default)]
            guild_id: Option<Snowflake>,
            #[serde(default)]
            channel_id: Option<Snowflake>,
            #[serde(default)]
            e2ee_key: Option<String>,
        }

        let wire = Wire::deserialize(deserializer)?;
        if wire.fluxer_voice {
            return Ok(Self::FluxerVoice {
                connection_id: wire
                    .connection_id
                    .ok_or_else(|| D::Error::missing_field("connection_id"))?,
                guild_id: wire.guild_id,
                channel_id: wire.channel_id,
            });
        }
        if wire.p2p {
            return Ok(Self::P2p);
        }
        Ok(Self::Sfu {
            token: wire
                .token
                .map(SecretString::from)
                .ok_or_else(|| D::Error::missing_field("token"))?,
            endpoint: wire
                .endpoint
                .ok_or_else(|| D::Error::missing_field("endpoint"))?,
            connection_id: wire
                .connection_id
                .ok_or_else(|| D::Error::missing_field("connection_id"))?,
            guild_id: wire.guild_id,
            channel_id: wire.channel_id,
            e2ee_key: wire.e2ee_key.map(SecretString::from),
        })
    }
}

/// A DM or group-DM call: `d` of `CALL_CREATE` and `CALL_UPDATE` (`GatewayCallData` in the
/// fork). Only `channel_id` is required.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallData {
    /// The DM channel the call is in.
    pub channel_id: Snowflake,
    /// The "call started" message in that channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<Snowflake>,
    /// The voice region the call runs in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    /// The users still being rung.
    #[serde(default, deserialize_with = "null_to_default")]
    pub ringing: Vec<Snowflake>,
    /// Who is in the call. Entries the client cannot read are dropped.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub voice_states: Vec<CallVoiceState>,
}

/// `d` of `CALL_CREATE`.
pub type CallCreate = CallData;

/// `d` of `CALL_UPDATE`: the call as it is now, replacing what `CALL_CREATE` said.
pub type CallUpdate = CallData;

/// `d` of `CALL_DELETE`: the call in this channel ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallDelete {
    /// The DM channel the call was in.
    pub channel_id: Snowflake,
}

/// A participant of a call, as listed in [`CallData::voice_states`] (`CallVoiceState` in the
/// fork). Less than a [`VoiceState`]: there is no connection id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallVoiceState {
    /// Who.
    pub user_id: Snowflake,
    /// The DM channel, when the server repeats it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_id: Option<Snowflake>,
    /// The gateway session the participant is connected from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The user muted their own microphone.
    #[serde(default, deserialize_with = "null_to_default")]
    pub self_mute: bool,
    /// The user deafened themselves.
    #[serde(default, deserialize_with = "null_to_default")]
    pub self_deaf: bool,
    /// The camera is on.
    #[serde(default, deserialize_with = "null_to_default")]
    pub self_video: bool,
    /// A screen share is on.
    #[serde(default, deserialize_with = "null_to_default")]
    pub self_stream: bool,
}

/// Declares the string-backed [`GatewayErrorCode`] with its `Unknown` fallback.
macro_rules! error_codes {
    ( $( $(#[$vmeta:meta])* $variant:ident = $wire:literal ),+ $(,)? ) => {
        /// `code` of a gateway error (op 12): why a request made over the gateway, in practice
        /// an op 4, was refused.
        ///
        /// On the wire a code is its name as a string (`"VOICE_CHANNEL_FULL"`), not a number.
        /// The list is the fork's `GatewayErrorCodes` (`GatewayConstants.ts`) plus the codes
        /// only the gateway knows (`gateway_errors.erl`). A code outside it is kept verbatim in
        /// [`GatewayErrorCode::Unknown`].
        #[derive(Clone, Debug, PartialEq, Eq, Hash)]
        pub enum GatewayErrorCode {
            $( $(#[$vmeta])* $variant, )+
            /// A code this client does not know, as the server sent it.
            Unknown(String),
        }

        impl GatewayErrorCode {
            /// The code as it travels.
            pub fn as_str(&self) -> &str {
                match self {
                    $( Self::$variant => $wire, )+
                    Self::Unknown(other) => other,
                }
            }
        }

        impl From<&str> for GatewayErrorCode {
            fn from(value: &str) -> Self {
                match value {
                    $( $wire => Self::$variant, )+
                    other => Self::Unknown(other.to_owned()),
                }
            }
        }
    };
}

error_codes! {
    /// The channel of a call is not a DM or group DM.
    DmInvalidChannelType = "DM_INVALID_CHANNEL_TYPE",
    /// The user is not a recipient of the DM.
    DmNotRecipient = "DM_NOT_RECIPIENT",
    /// Something went wrong server-side.
    UnknownError = "UNKNOWN_ERROR",
    /// The account must confirm an email address before joining voice.
    VoiceAccountVerificationRequired = "VOICE_ACCOUNT_VERIFICATION_REQUIRED",
    /// Too many users in the channel to turn a camera on.
    VoiceCameraUserLimit = "VOICE_CAMERA_USER_LIMIT",
    /// The channel's user limit is reached.
    VoiceChannelFull = "VOICE_CHANNEL_FULL",
    /// The channel does not exist.
    VoiceChannelNotFound = "VOICE_CHANNEL_NOT_FOUND",
    /// The user has too many voice connections.
    VoiceConnectionLimitReached = "VOICE_CONNECTION_LIMIT_REACHED",
    /// The `connection_id` of the op 4 is not one of the user's connections.
    VoiceConnectionNotFound = "VOICE_CONNECTION_NOT_FOUND",
    /// The channel is end-to-end encrypted and this client did not announce
    /// `e2ee_capable` in `IDENTIFY`.
    VoiceE2eeRequired = "VOICE_E2EE_REQUIRED",
    /// The op 4 needed a guild id.
    VoiceGuildIdMissing = "VOICE_GUILD_ID_MISSING",
    /// The guild does not exist or is not loaded.
    VoiceGuildNotFound = "VOICE_GUILD_NOT_FOUND",
    /// The channel id of the op 4 is not valid.
    VoiceInvalidChannelId = "VOICE_INVALID_CHANNEL_ID",
    /// The channel is not a voice channel.
    VoiceInvalidChannelType = "VOICE_INVALID_CHANNEL_TYPE",
    /// The guild id of the op 4 is not valid.
    VoiceInvalidGuildId = "VOICE_INVALID_GUILD_ID",
    /// The op 4 does not make sense in the connection's current state.
    VoiceInvalidState = "VOICE_INVALID_STATE",
    /// A user id in the request is not valid.
    VoiceInvalidUserId = "VOICE_INVALID_USER_ID",
    /// The user is not a member of the guild.
    VoiceMemberNotFound = "VOICE_MEMBER_NOT_FOUND",
    /// The member is timed out.
    VoiceMemberTimedOut = "VOICE_MEMBER_TIMED_OUT",
    /// The op 4 needed a connection id.
    VoiceMissingConnectionId = "VOICE_MISSING_CONNECTION_ID",
    /// The pending connection's token does not match the one that joined.
    VoiceNonceMismatch = "VOICE_NONCE_MISMATCH",
    /// The call is peer-to-peer and needs the user's agreement.
    VoiceP2pConsentRequired = "VOICE_P2P_CONSENT_REQUIRED",
    /// Peer-to-peer voice is not available for this join.
    VoiceP2pUnavailable = "VOICE_P2P_UNAVAILABLE",
    /// The pending connection expired before the client joined the room.
    VoicePendingExpired = "VOICE_PENDING_EXPIRED",
    /// The user may not connect to (or act in) the channel.
    VoicePermissionDenied = "VOICE_PERMISSION_DENIED",
    /// The server could not issue a LiveKit token.
    VoiceTokenFailed = "VOICE_TOKEN_FAILED",
    /// The account must be claimed before joining voice.
    VoiceUnclaimedAccount = "VOICE_UNCLAIMED_ACCOUNT",
    /// Voice state updates are being sent too fast.
    VoiceUpdateRateLimited = "VOICE_UPDATE_RATE_LIMITED",
    /// The connection belongs to another user.
    VoiceUserMismatch = "VOICE_USER_MISMATCH",
    /// The user is not in voice.
    VoiceUserNotInVoice = "VOICE_USER_NOT_IN_VOICE",
}

impl fmt::Display for GatewayErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for GatewayErrorCode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for GatewayErrorCode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        /// The server sends a string; a number is kept as its digits rather than refused.
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Wire {
            Text(String),
            Number(u64),
        }

        Ok(match Wire::deserialize(deserializer)? {
            Wire::Text(text) => Self::from(text.as_str()),
            Wire::Number(number) => Self::Unknown(number.to_string()),
        })
    }
}

/// `d` of a gateway error frame (op 12): a request the client made over the gateway failed.
/// The connection stays up.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayError {
    /// What failed.
    pub code: GatewayErrorCode,
    /// The server's English explanation.
    #[serde(default, deserialize_with = "null_to_default")]
    pub message: String,
}

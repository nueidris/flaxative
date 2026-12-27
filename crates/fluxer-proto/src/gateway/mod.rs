//! Gateway (WebSocket) wire types: the frame [`Envelope`], [`Opcode`]s and [`CloseCode`]s, the
//! payloads the client sends ([`Identify`], [`Resume`], [`PresenceUpdate`]), and the dispatches
//! it receives as a [`GatewayEvent`]. Voice (op 4, the voice and call dispatches, the op 12
//! error payload) is in [`voice`]. The soundboard and entrance-sound dispatches carry the
//! models of [`crate::models::soundboard`]; the reaction and poll vote dispatches of text chat
//! are in [`chat`]; the forum and thread-member frames of the channel types are in [`forum`].
//!
//! These types are hand-written from the fork (`packages/constants/src/GatewayConstants.ts`,
//! `fluxer_app/src/features/gateway`). They only describe data: connecting, heartbeating and
//! resuming live in `fluxer-gateway`.
//!
//! The server sends 89 dispatch names and the client models about a third of them. The rest,
//! and any name a newer server adds, arrive as [`GatewayEvent::Unknown`] with the payload
//! untouched; a dispatch is never a reason to drop the connection.

pub mod chat;
pub mod envelope;
pub mod events;
pub mod forum;
pub mod identify;
pub mod member_list;
pub mod opcodes;
pub mod ready;
pub mod voice;

pub use chat::{
    PollOwnVotes, PollVote, PollVoteEvent, PollVotesEvent, ReactionAddMany, ReactionAddManyEntry,
    ReactionEvent,
};
pub use envelope::Envelope;
pub use events::{
    DISPATCH_NAMES, GatewayEvent, MessageUpdate, PassiveUpdates, TYPED_DISPATCH_NAMES,
    UNTYPED_IN_FOUNDATION,
};
pub use forum::{
    ForumUnreadEntry, ForumUnreadRequest, ForumUnreads, RequestForumUnreads, ThreadMemberListEntry,
    ThreadMemberListUpdate,
};
pub use identify::{
    ClientProperties, Hello, IDENTIFY_FLAG_UNREAD_COUNTS, IDENTIFY_FLAGS, Identify, PresenceUpdate,
    Resume,
};
pub use member_list::{
    GuildMemberListUpdate, GuildSubscription, LazyRequest, MEMBER_LIST_MAX_RANGES,
    MEMBER_LIST_RANGE_MAX_END, MEMBER_LIST_RANGE_ROWS, MemberListGroup, MemberListGroupId,
    MemberListItem, MemberListMember, MemberListOp, MemberListPresence, MemberListRange,
};
pub use opcodes::{CloseCode, Opcode};
pub use ready::{
    GATEWAY_FEATURE_FLAG_BANNERS, GATEWAY_FEATURE_GAME_ICONS, GATEWAY_FEATURE_GUILD_TAGS,
    GATEWAY_FEATURE_MEMBER_COSMETICS, GATEWAY_FEATURE_NAMEPLATE_SWITCHES,
    GATEWAY_FEATURE_PERSONAL_NAMEPLATES, GATEWAY_FEATURE_PRESENCE_ACTIVITIES,
    GATEWAY_FEATURE_UNREAD_COUNTS, GuildReadyData, ReadyPayload,
};
pub use voice::{
    CallCreate, CallData, CallDelete, CallUpdate, CallVoiceState, GatewayError, GatewayErrorCode,
    VoiceServerUpdate, VoiceState, VoiceStateUpdateParams,
};

/// A protocol-level failure: the frame was understood but its payload was not.
#[derive(Debug, thiserror::Error)]
pub enum ProtoError {
    /// A dispatch the client models arrived with a payload of the wrong shape. The caller logs
    /// it and carries on with the next frame; it is not a reason to reconnect.
    #[error("malformed {t} dispatch: {source}")]
    Malformed {
        /// The dispatch name (`t` of the frame).
        t: String,
        /// What `serde_json` rejected.
        #[source]
        source: serde_json::Error,
    },
}

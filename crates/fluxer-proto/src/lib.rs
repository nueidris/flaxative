//! Fluxer protocol data types (REST and gateway); pure data, no I/O
//!
//! See `README.md` in this crate for what it does, how to use it and what it depends on.
//!
//! Every type here tolerates what a newer server may send: unknown enum values land in an
//! `Unknown` variant and unknown permission bits are kept, so server data never panics the
//! client and round-trips unchanged.

pub mod enums;
pub mod errors;
pub mod gateway;
mod lenient;
pub mod limits;
pub mod models;
pub mod permissions;
pub mod prefs;
pub mod rtc;
pub mod snowflake;
pub mod status;
pub mod stream;
pub mod timestamp;
pub mod update;

pub use enums::{
    ChannelType, EmbedType, ExplicitContentFilter, ForumLayout, ForumSortOrder, ForumTagSetting,
    MessageType, MfaLevel, PollResultsVisibility, UserStatus, VerificationLevel,
};
pub use enums::{
    FriendSourceFlags, GroupDmAddFlags, IncomingCallFlags, ProfilePrivacy, Theme, TimeFormat,
    TimestampFormat,
};
pub use gateway::{
    CloseCode, Envelope, GatewayEvent, GuildReadyData, Opcode, ProtoError, ReadyPayload,
};
pub use models::{
    ACCOUNT_TIER_UNCLAIMED, ACCOUNT_TIER_UNVERIFIED, ACCOUNT_TIER_VERIFIED,
    VERIFICATION_NEED_ADD_EMAIL, VERIFICATION_NEED_CONFIRM_EMAIL, VERIFICATION_NEED_SET_PASSWORD,
};
pub use models::{
    ACTIVITY_MAX_AGE, ACTIVITY_NAME_LIMIT, Activity, ActivityKind, activities_from_json,
};
pub use models::{
    Attachment, AttachmentFlags, AuthToken, CallEligibility, CallRingRequest, Channel,
    ChannelFlags, CreateDmRequest, CreateSoundboardSoundRequest, EditMessageRequest, Embed,
    EmbedAuthor, EmbedField, EmbedFooter, EmbedMedia, EmbedProvider, Endpoints, EntranceSound,
    ExperimentAssignments, ExperimentAssignmentsResponse, SelfAssignableRolesAssignment,
    EntranceSoundLibrary, EntranceSoundPlay, EntranceSoundPlayRequest, EntranceSoundRenameRequest,
    EntranceSoundScope, EntranceSoundSelection, EntranceSoundSelectionRequest,
    EntranceSoundUploadRequest, FavoriteMeme, ForgotPasswordRequest, Gif, GifCategory, GifConfig,
    GifFeatured, GifMedia, Guild, GuildEmoji, GuildMember, GuildMemberProfile, GuildSticker,
    HandoffInitiateResponse, HandoffStatusRequest, HandoffStatusResponse, LoginRequest,
    LoginResponse, MentionChannel, Message, MessageCall, MessageFlags, MessageReference,
    MessageSnapshot, MessageThread, MessageThreadMetadata, MessagesQuery, MfaTotpRequest,
    MutualGuild, PermissionOverwrite, Presence, ProfileBadge, Reaction, ReactionEmoji, ReadState,
    RecoverAccountRequest, RecoverAccountResponse, RegisterRequest, RegisterResponse,
    RegistrationMode, RegistrationPolicy, ResetPasswordRequest, Role, RtcRegion,
    SendMessageRequest, SendSoundboardSoundRequest, SoundboardSound, SoundboardSoundDelete,
    SoundboardSoundList, StickerItem, ThreadCreate, ThreadCreateFromMessage, ThreadListSync,
    ThreadMember, ThreadMembersUpdate, ThreadMetadata, ThreadMuteConfig,
    UpdateSoundboardSoundRequest, UserPartial, UserPatch, UserPrivate, UserProfile,
    UserProfileQuery, UserProfileResponse, UserRef, UserSettings, UsernameAvailabilityResponse,
    UsernameSuggestionsRequest, UsernameSuggestionsResponse, ValidateResetTokenResponse,
    VoiceChannelEffectSend, WellKnown,
};
pub use models::{
    EmailCodePurpose, EmailCodeSendRequest, EmailCodeSendResponse, EmailCodeVerifyRequest,
    EmailCodeVerifyResponse, IdentifiedAccount, IdentifiedRegistration, IdentifiedRegistrationMode,
    IdentifyRequest, IdentifyResponse, SignInMethod,
};
pub use models::{
    BIO_MAX, DEFAULT_PROFILE_ACCENT_COLOR, GLOBAL_NAME_MAX, PROFILE_FIELD_EVERYONE,
    PROFILE_FIELD_FRIENDS, PROFILE_FIELD_MUTUAL_GUILDS, PRONOUNS_MAX, ProfileFieldPrivacyFlags,
    USERNAME_MAX,
};
pub use models::{
    MEMBER_AVATAR_UNSET, MEMBER_BANNER_UNSET, MEMBER_BIO_MAX, MEMBER_PRONOUNS_MAX,
    MemberProfilePatch,
};
pub use permissions::Permissions;
pub use snowflake::{FLUXER_EPOCH, ParseSnowflakeError, Snowflake};
pub use stream::{StreamKey, StreamPreviewUploadUrl, StreamScope};
pub use timestamp::{ParseTimestampError, Timestamp, TimestampRangeError};

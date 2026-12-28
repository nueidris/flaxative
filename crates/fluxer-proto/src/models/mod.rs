//! REST wire models, hand-written from the fork's TypeScript schemas
//! (`fork:packages/schema/src/domains`).
//!
//! Rules every model here follows, so server data can never panic the client and a value
//! read from the server can be written back unchanged:
//!
//! - Unknown fields are ignored.
//! - A field the server may leave out (`.optional()` / `.nullish()` in the schema) is read
//!   from either an absent key or an explicit `null`, and is left out again when it holds
//!   its default (`None`, `false`, empty list).
//! - A field the server always sends but may set to `null` (`.nullable()`) is written back
//!   as `null`.
//! - [`Message::referenced_message`] is the one place where absent and `null` mean different
//!   things; it is a double `Option`.
//! - Payloads not interpreted yet (the bulk of user settings) are kept as raw
//!   [`serde_json::Value`].
//! - Request bodies leave out what is unset, unless the server reads an absent key
//!   differently from `null` (then the field is a double `Option`).
//! - Message content (attachments, embeds, reactions, stickers, snapshots, threads) is typed
//!   and read leniently: an entry that does not parse costs that entry, not the message.

use serde::{Deserialize, Deserializer, Serializer};

pub mod account;
pub mod activity;
pub mod attachment;
pub mod auth;
pub mod authorizations;
pub mod channel;
pub mod channel_admin;
pub mod cosmetics;
pub mod data_requests;
pub mod embed;
pub mod experiment;
pub mod expressions;
pub mod favorites;
pub mod forum;
pub mod game_icon;
pub mod gif;
pub mod guild;
pub mod guild_admin;
pub mod guild_settings;
pub mod guild_tag;
pub mod instance;
pub mod invite;
pub mod meme;
pub mod mention;
pub mod message;
pub mod moderation;
pub mod pins;
pub mod poll;
pub mod presence;
pub mod profile;
pub mod reaction;
pub mod read_state;
pub mod relationship;
pub mod report;
pub mod saved;
pub mod search;
pub mod security;
pub mod session_list;
pub mod settings;
pub mod soundboard;
pub mod status_page;
pub mod sticker;
pub mod template;
pub mod thread;
pub mod upload;
pub mod user;

pub use crate::enums::EmbedType;
pub use account::{
    AccountDeleteResponse, PASSWORD_MAX, PASSWORD_MIN, PasswordChangeRequest,
    PasswordChangeResponse, RecoveryKit, RecoveryKitStatus, VoiceActivitySharingRequest,
};
pub use activity::{
    ACTIVITY_MAX_AGE, ACTIVITY_NAME_LIMIT, Activity, ActivityKind, activities_from_json,
};
pub use attachment::{Attachment, AttachmentFlags};
pub use auth::{
    AuthToken, EmailCodePurpose, EmailCodeSendRequest, EmailCodeSendResponse,
    EmailCodeVerifyRequest, EmailCodeVerifyResponse, ForgotPasswordRequest, HANDOFF_CODE_ALPHABET,
    HANDOFF_CODE_LENGTH, HandoffInitiateResponse, HandoffStatusRequest, HandoffStatusResponse,
    IdentifiedAccount, IdentifiedRegistration, IdentifiedRegistrationMode, IdentifyRequest,
    IdentifyResponse, LoginRequest, LoginResponse, MfaTotpRequest, RecoverAccountRequest,
    RecoverAccountResponse, RegisterRequest, RegisterResponse, ResetPasswordRequest, SignInMethod,
    UsernameAvailabilityResponse, UsernameSuggestionsRequest, UsernameSuggestionsResponse,
    ValidateResetTokenResponse, format_handoff_code, parse_handoff_code,
};
pub use authorizations::{
    AuthorizedApplication, OAuth2Authorization, REVOKE_AUTHORIZATIONS_MAX,
    RevokeAuthorizationsRequest,
};
pub use channel::{
    Channel, CreateDmRequest, CreateGroupDmRequest, CrosspostSource, CrosspostSourceGuild,
    EditChannelRequest, FollowChannelRequest, FollowedChannel, GuildChannelCreate,
    PermissionOverwrite, PurgeResult,
};
pub use channel_admin::{ChannelPosition, ChannelUpdateRequest, FollowerStats, OverwriteType};
pub use cosmetics::{
    AssetHash, CatalogueLimits, CosmeticFont, CosmeticsCatalogue, EverywhereAccepted,
    FONT_ATTRIBUTION_MAX, FONT_DISPLAY_NAME_MAX, FONT_FAMILY_MAX, FONT_LICENCE_MAX,
    FONT_LICENCE_URL_MAX, FlagCode, FontFamily, FontFormat, GuildNameplatesUpdate, MemberCosmetics,
    MyGuildCosmetics, NAMEPLATE_NAME_MAX, NAMEPLATE_NAME_MIN, NameFontRef, Nameplate,
    NameplateBlocklist, NameplateCreate, NameplateFlags, NameplateRef, NameplateRename,
    PERSONAL_NAMEPLATES_CEILING, Patch, PersonalLimits, PersonalNameplate, PersonalNameplates,
    PersonalUpload, ResetCosmetics, SetCosmetics, server_text,
};
pub use data_requests::{
    BulkDeleteMyMessagesRequest, FILTER_GUILD_IDS_MAX, FilterScope, GuildFilterMode, Harvest,
    HarvestCreated, HarvestDownload, HarvestStatus, MessageFilter,
};
pub use embed::{Embed, EmbedAuthor, EmbedField, EmbedFooter, EmbedMedia, EmbedProvider};
pub use experiment::{
    ExperimentAssignments, ExperimentAssignmentsResponse, SelfAssignableRolesAssignment,
};
pub use expressions::{GuildEmoji, GuildSticker};
pub use forum::{
    ChannelFlags, DefaultReaction, ForumLayout, ForumPostCreated, ForumPostMessage, ForumSortOrder,
    ForumTag, ForumTagSetting, PostData, PostDataEntry, PostDataRequest, SortOrder, StartForumPost,
    ThreadMemberFlags, ThreadSearchQuery, ThreadSearchResponse, ThreadSearchResults, ThreadSortBy,
};
pub use game_icon::{GameIcon, IconHash, IconSource, OwnGameIcon};
pub use gif::{Gif, GifCategory, GifConfig, GifFeatured, GifMedia};
pub use guild::{
    Guild, GuildCreateRequest, GuildMember, LeaveGroupQuery, LeaveGuildQuery, MemberVoicePatch,
    Role, SelfAssignableRole, SelfAssignableRoleSection, SystemChannelFlags,
};
pub use guild_admin::{
    GuildDeleteRequest, GuildUpdateRequest, MfaMethod, RoleCreateRequest, RolePosition,
    RoleUpdateRequest, Secret, SelfAssignableRoleSectionUpdate,
    SelfAssignableRoleSectionsUpdateRequest, SelfAssignableRoleUpdate, SudoVerification,
    TransferOwnershipRequest, guild_features,
};
pub use guild_settings::{
    ChannelOverride, MessageNotifications, MuteConfig, UserGuildSettings, UserGuildSettingsPatch,
};
pub use guild_tag::{
    BADGE_NAME_MAX, GRAPHEME_CODE_POINTS_MAX, GRAPHEME_MARKS_MAX, GuildTag, GuildTagCard,
    GuildTagRequest, GuildTagUpdate, TAG_TEXT_INPUT_MAX, TAG_TEXT_MAX, TagBadge, TagTextError,
    UserTag, WearGuildTagRequest, WearGuildTagResponse, check_tag_text, clusters, composed_marks,
    is_enclosing_or_overlay, is_format_or_ignorable, is_mark, is_plausible_emoji,
};
pub use instance::{
    CommunityGuidelines, Endpoints, RegistrationMode, RegistrationPolicy, SignUpParts, WellKnown,
};
pub use invite::{
    ChannelInviteCreate, InviteChannel, InviteGuild, InviteMetadata, InviteRecipient,
    InviteResponse, InviteType,
};
pub use meme::{FavoriteMeme, SaveMemeRequest};
pub use mention::MentionReplyFlags;
pub use message::{
    AllowedMentions, EditMessageRequest, MentionChannel, MentionParse, Message, MessageCall,
    MessageFlags, MessageReference, MessageReferenceRequest, MessageSnapshot, MessageThread,
    MessageThreadMetadata, MessagesQuery, PreloadMessagesRequest, PreloadedMessages,
    ReactionUsersPage, SendMessageRequest, TypingCooldowns,
};
pub use moderation::{
    BanCreateRequest, GuildBan, JoinSourceType, MEMBER_AVATAR_UNSET, MEMBER_BANNER_UNSET,
    MEMBER_BIO_MAX, MEMBER_PRONOUNS_MAX, MemberProfilePatch, MemberSearchRequest,
    MemberSearchResponse, MemberSearchResult, MemberSearchSupplemental, MemberSort,
    MemberUpdateRequest,
};
pub use pins::{PinnedMessage, PinsPage, PinsQuery};
pub use poll::{
    Poll, PollAnswer, PollAnswerCount, PollCreate, PollCreateAnswer, PollMedia, PollQuestion,
    PollResults, PollVoteRequest, PollVoters,
};
pub use presence::{CUSTOM_STATUS_TEXT_LIMIT, CustomStatus, Presence};
pub use profile::{
    ConnectedAccount, GuildMemberProfile, MutualGuild, OwnProfileBadge, ProfileBadge,
    ProfileBadgePreview, ProfileBadgePreviewRequest, UserNote, UserNotes, UserProfile,
    UserProfileQuery, UserProfileResponse,
};
pub use reaction::{Reaction, ReactionEmoji};
pub use read_state::{
    AckBody, ReadState, ReadStateAckBulkEntry, ReadStateAckEntry, ReadStatesAck, ReadStatesAckBulk,
    UNREAD_COUNT_CAP, UnreadCountEntry, UnreadCountsRequest, UnreadCountsResponse,
};
pub use relationship::{
    FriendRequestByTag, Relationship, RelationshipNickname, RelationshipPut, RelationshipType,
};
pub use report::{
    MessageReport, ReportChecklist, ReportChecklistItem, ReportFlow, ReportNotice, ReportOption,
    ReportOutcome, ReportOutcomeType, ReportResponse, ReportScreen, ReportStep, ReportSubmission,
};
pub use saved::{MentionsQuery, SaveMessageRequest, SavedMessage, SavedMessageStatus, SavedState};
pub use search::{
    SearchHas, SearchRequest, SearchResponse, SearchResults, SearchScope, SearchSortBy,
    SearchSortOrder,
};
pub use security::{
    BackupCode, BackupCodes, BackupCodesRequest, PASSKEY_NAME_MAX, Passkey, PasskeyRenameRequest,
    SudoMethods, SudoModeRequired, TotpDisableRequest, TotpEnableRequest,
};
pub use session_list::{
    AuthSession, LOGOUT_SESSIONS_MAX, LogoutSessionsRequest, SessionClientInfo, SessionDevice,
    SessionLocation,
};
pub use settings::{
    AFK_TIMEOUT_MAX, AFK_TIMEOUT_MIN, RenderSpoilers, UserSettings, UserSettingsPatch,
};
pub use soundboard::{
    CallEligibility, CallRingRequest, CreateSoundboardSoundRequest, EntranceSound,
    EntranceSoundLibrary, EntranceSoundPlay, EntranceSoundPlayRequest, EntranceSoundRenameRequest,
    EntranceSoundScope, EntranceSoundSelection, EntranceSoundSelectionRequest,
    EntranceSoundUploadRequest, RtcRegion, SendSoundboardSoundRequest, SoundboardSound,
    SoundboardSoundDelete, SoundboardSoundList, UpdateSoundboardSoundRequest,
    VoiceChannelEffectSend,
};
pub use status_page::{
    StatusEvent, StatusEventKind, StatusEventPhase, StatusImpact, StatusPage, StatusPageFormat,
};
pub use sticker::StickerItem;
pub use template::{
    DocumentError, MAX_TEMPLATE_BYTES, OverwriteKind, SourceChannel, SourceForumTag, SourceGuild,
    SourceOverwrite, SourceRole, TemplateChannel, TemplateCode, TemplateDocument,
    TemplateFetchError, TemplateForumTag, TemplateOverwrite, TemplateReactionEmoji, TemplateRole,
    TemplateSerializedGuild,
};
pub use thread::{
    ActiveThreads, ArchivedThreads, ArchivedThreadsQuery, EditThreadRequest, ThreadCreate,
    ThreadCreateFromMessage, ThreadListSync, ThreadMember, ThreadMemberSettingsPatch,
    ThreadMembersUpdate, ThreadMetadata, ThreadMuteConfig,
};
pub use upload::{
    AttachmentPayload, AttachmentPayloadId, CompleteUpload, CompleteUploadsRequest,
    CompleteUploadsResponse, CompletedUpload, PresignItem, PresignRequest, PresignResponse,
    PresignedUpload, RefreshUrlsRequest, RefreshUrlsResponse, RefreshedUrl, UploadMode, UploadPart,
};
pub use user::{
    ACCOUNT_TIER_UNCLAIMED, ACCOUNT_TIER_UNVERIFIED, ACCOUNT_TIER_VERIFIED, AuthenticatorType,
    BIO_MAX, DEFAULT_PROFILE_ACCENT_COLOR, GLOBAL_NAME_MAX, PROFILE_FIELD_EVERYONE,
    PROFILE_FIELD_FRIENDS, PROFILE_FIELD_MUTUAL_GUILDS, PRONOUNS_MAX, PendingBulkMessageDeletion,
    ProfileFieldPrivacyFlags, USERNAME_MAX, UserPartial, UserPatch, UserPrivate, UserRef,
    UserTagCheckResponse, VERIFICATION_NEED_ADD_EMAIL, VERIFICATION_NEED_CONFIRM_EMAIL,
    VERIFICATION_NEED_SET_PASSWORD,
};

/// `skip_serializing_if` for optional booleans the server leaves out when false.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde calls skip_serializing_if with a reference"
)]
pub(crate) fn is_false(value: &bool) -> bool {
    !*value
}

/// Reads an explicit `null` as the type's default. With `#[serde(default)]` this makes
/// `null` and an absent key mean the same.
pub(crate) fn null_to_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Reads a key that is present as `Some(..)`, keeping `null` as `Some(None)`. With
/// `#[serde(default)]` an absent key stays `None`.
pub(crate) fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// A duration in seconds: the server sends an integer, so a whole number is written back as
/// one (`7`, not `7.0`).
pub(crate) mod seconds {
    use serde::Serializer;

    /// Integers up to 2^53 are exact in an `f64`.
    const EXACT: f64 = 9_007_199_254_740_992.0;

    #[expect(
        clippy::ref_option,
        reason = "serde calls serialize_with with a reference to the field"
    )]
    pub(crate) fn serialize<S: Serializer>(
        value: &Option<f64>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match *value {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "whole and within ±2^53, so the cast is exact"
            )]
            Some(seconds) if seconds.fract() == 0.0 && seconds.abs() <= EXACT => {
                serializer.serialize_i64(seconds as i64)
            }
            Some(seconds) => serializer.serialize_f64(seconds),
            None => serializer.serialize_none(),
        }
    }
}

/// An optional `u64` that travels as a decimal string (`UnsignedInt64StringType`); a bare
/// JSON integer is accepted on input.
pub(crate) mod opt_decimal_u64 {
    use serde::de::{self, Visitor};

    use super::{Deserializer, Serializer};
    use crate::snowflake::DecimalU64Visitor;

    #[expect(
        clippy::ref_option,
        reason = "serde calls serialize_with with a reference to the field"
    )]
    pub(crate) fn serialize<S: Serializer>(
        value: &Option<u64>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value {
            Some(number) => serializer.collect_str(number),
            None => serializer.serialize_none(),
        }
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<u64>, D::Error> {
        struct OptVisitor;

        impl<'de> Visitor<'de> for OptVisitor {
            type Value = Option<u64>;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("null or an unsigned 64-bit integer as a decimal string")
            }

            fn visit_none<E: de::Error>(self) -> Result<Option<u64>, E> {
                Ok(None)
            }

            fn visit_unit<E: de::Error>(self) -> Result<Option<u64>, E> {
                Ok(None)
            }

            fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Option<u64>, D::Error> {
                d.deserialize_any(DecimalU64Visitor(
                    "an unsigned 64-bit integer as a decimal string",
                ))
                .map(Some)
            }
        }

        deserializer.deserialize_option(OptVisitor)
    }
}

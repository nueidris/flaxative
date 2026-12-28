//! Tests for the `fluxer-proto` REST wire models against the hand-authored fixtures in
//! `fixtures/rest` (Foundation plan, Task 3).
//!
//! The round-trip is strict: fixture → model → JSON must be structurally equal to the fixture.
//! A field the model deliberately drops has to be listed in [`IGNORED_FIELDS`]; a field the
//! model would invent (a `null`, `false` or `[]` the fixture does not have) fails the test.

use std::collections::BTreeSet;
use std::path::PathBuf;

use fluxer_proto::errors::ApiErrorBody;
use fluxer_proto::models::OwnGameIcon;
use fluxer_proto::models::ExperimentAssignmentsResponse;
use fluxer_proto::models::PreloadedMessages;
use fluxer_proto::models::TypingCooldowns;
use fluxer_proto::models::{
    ActiveThreads, ArchivedThreads, AuthToken, CallEligibility, Channel, CompleteUploadsResponse,
    CrosspostSource, EditMessageRequest, Endpoints, EntranceSound, EntranceSoundLibrary,
    FavoriteMeme, FollowedChannel, ForumPostCreated, Gif, GifFeatured, Guild, GuildEmoji,
    GuildMember, GuildSticker, LoginRequest, LoginResponse, Message, MessageReference,
    MessagesQuery, MfaTotpRequest, PermissionOverwrite, PinsPage, PostData, Presence,
    PresignResponse, PurgeResult, ReactionUsersPage, ReadState, RefreshUrlsResponse, Relationship,
    Role, RtcRegion, SavedMessage, SavedState, SearchResponse, SendMessageRequest, SoundboardSound,
    SoundboardSoundList, ThreadSearchResponse, UploadMode, UserGuildSettings, UserPartial,
    UserPatch, UserPrivate, UserProfileResponse, UserSettings, WellKnown,
};
use fluxer_proto::models::{
    BanCreateRequest, GuildBan, MemberSearchRequest, MemberSearchResponse, MemberUpdateRequest,
};
use fluxer_proto::models::{
    ChannelPosition, ChannelUpdateRequest, FollowerStats, GuildChannelCreate,
};
use fluxer_proto::models::{
    FriendRequestByTag, InviteMetadata, InviteResponse, MemberVoicePatch, ReadStatesAck,
    ReportFlow, ReportSubmission, UserNote, UserNotes,
};
use fluxer_proto::models::{
    GuildDeleteRequest, GuildUpdateRequest, RoleCreateRequest, RolePosition, RoleUpdateRequest,
    TransferOwnershipRequest,
};
use fluxer_proto::models::{
    EmailCodePurpose, EmailCodeSendRequest, EmailCodeSendResponse, EmailCodeVerifyRequest,
    EmailCodeVerifyResponse, IdentifiedAccount, IdentifiedRegistrationMode, IdentifyRequest,
    IdentifyResponse, SignInMethod,
};
use fluxer_proto::models::{HandoffInitiateResponse, HandoffStatusRequest, HandoffStatusResponse};
use fluxer_proto::models::{
    RecoverAccountRequest, RecoverAccountResponse, ResetPasswordRequest,
    UsernameAvailabilityResponse, UsernameSuggestionsResponse, ValidateResetTokenResponse,
};
use fluxer_proto::models::{
    RegisterRequest, RegisterResponse, RegistrationMode, RegistrationPolicy,
};
use fluxer_proto::stream::StreamPreviewUploadUrl;
use fluxer_proto::{
    ChannelType, MessageType, Permissions, Snowflake, Theme, Timestamp, UserStatus,
};
use secrecy::ExposeSecret;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// Fields a fixture has and the Foundation model drops, as dotted paths from the fixture root
/// (`*` = every element of an array). Keep this small: an entry here is protocol surface the
/// client ignores. Every entry must match something, so stale entries fail the test.
const IGNORED_FIELDS: &[(&str, &[&str])] = &[
    // Server administration: the identity check takes its methods from the account
    // (`SudoModeRequiredError.ts`).
    ("error_sudo_required.json", &["has_mfa", "methods"]),
    (
        // Asked for its `saved` only.
        "message_with_saved.json",
        &[
            "channel_id",
            "author",
            "type",
            "flags",
            "content",
            "timestamp",
            "edited_timestamp",
            "pinned",
            "mention_everyone",
        ],
    ),
    (
        // The discovery document describes the whole instance; Foundation only needs the
        // code version and the endpoints the client talks to.
        "well_known.json",
        &["endpoints.admin", "captcha", "sso", "services", "push"],
    ),
    // The community of an invite used during sign-up; this client sends no invite.
    ("register_ok.json", &["entry"]),
    (
        // Premium and staff data of the private user: sub-projects 6 and 7.
        "user_me.json",
        &[
            "is_staff",
            "acls",
            "has_verified_phone",
            "premium_type",
            "nsfw_allowed",
            "required_actions",
        ],
    ),
    (
        // The same, with every profile field set (Profile Task 1); its unset time zone
        // (`null`) is left out when written (#1094).
        "user_me_profile.json",
        &[
            "is_staff",
            "acls",
            "has_verified_phone",
            "timezone",
            "premium_type",
            "nsfw_allowed",
            "required_actions",
        ],
    ),
    (
        // `GuildMember` writes the optional members it holds as `None` by leaving them out;
        // the server sends them as `null`. Connected accounts and the deprecated premium
        // fields are not in the fixture.
        "user_profile.json",
        &[
            "guild_member.avatar",
            "guild_member.accent_color",
            "guild_member.communication_disabled_until",
        ],
    ),
    (
        "message_forward.json",
        &[
            // Snapshot mentions resolve against the forwarded message's channel; not shown yet.
            "message_snapshots.*.mention_channels",
        ],
    ),
    (
        // `nsfw` is deprecated and always false; the uploader is not shown by the pickers.
        "guild_emojis.json",
        &["*.nsfw", "*.user"],
    ),
    ("guild_stickers.json", &["*.nsfw", "*.user"]),
    (
        // Content warnings are not shown yet (as for every channel fixture before these).
        "channel_forum.json",
        &[
            "nsfw_override",
            "content_warning_level",
            "content_warning_text",
        ],
    ),
    (
        "channel_media.json",
        &[
            "nsfw_override",
            "content_warning_level",
            "content_warning_text",
        ],
    ),
    (
        "channel_link.json",
        &[
            "nsfw_override",
            "content_warning_level",
            "content_warning_text",
        ],
    ),
    (
        "channel_announcement.json",
        &[
            "nsfw_override",
            "content_warning_level",
            "content_warning_text",
        ],
    ),
    (
        // The 202 body is read for `retry_after` only.
        "thread_search_not_ready.json",
        &["message", "documents_indexed"],
    ),
    (
        // `user_limit: 0` is "no limit" and reads as `None`.
        "channel_voice.json",
        &["user_limit"],
    ),
    (
        // The vanity URL and mature content: sub-project 10.
        "guild.json",
        &[
            "vanity_url_code",
            "nsfw_level",
            "nsfw",
            "channels.*.user_limit",
        ],
    ),
    (
        // Server administration: splash sizes and alignment, badges, the vanity URL, the
        // rules channel, mature content and the history cutoff are sub-project 10's.
        "guild_response_admin.json",
        &[
            "splash_width",
            "splash_height",
            "embed_splash",
            "embed_splash_width",
            "embed_splash_height",
            "splash_card_alignment",
            "badge_ids",
            "vanity_url_code",
            "rules_channel_id",
            "nsfw_level",
            "nsfw",
            "content_warning_level",
            "content_warning_text",
            "disabled_operations",
            "message_history_cutoff",
        ],
    ),
    // Daily use.
    (
        // The invite card shows the embed splash, the accept modal the splash, neither the
        // banner; the splash's sizes, the card alignment and badges are not used.
        "invite_guild.json",
        &[
            "guild.banner",
            "guild.banner_width",
            "guild.banner_height",
            "guild.splash_width",
            "guild.splash_height",
            "guild.splash_card_alignment",
            "guild.badge_ids",
        ],
    ),
    (
        "invite_metadata.json",
        &[
            "guild.banner",
            "guild.banner_width",
            "guild.banner_height",
            "guild.splash_width",
            "guild.splash_height",
            "guild.splash_card_alignment",
            "guild.badge_ids",
        ],
    ),
    (
        // Splash sizes and alignment, badges, the rules channel, mature content: sub-project 10.
        "guild_create.json",
        &[
            "banner_width",
            "banner_height",
            "splash_width",
            "splash_height",
            "embed_splash",
            "embed_splash_width",
            "embed_splash_height",
            "splash_card_alignment",
            "badge_ids",
            "vanity_url_code",
            "rules_channel_id",
            "nsfw_level",
            "nsfw",
            "content_warning_level",
            "content_warning_text",
            "disabled_operations",
            "message_history_cutoff",
        ],
    ),
];

/// Fields the server always writes, which the model reads and then writes back by leaving the
/// key out because they hold their default (`null`, `false`, `[]`, `0`): `.nullish()` fields of the
/// schema that the server's own serializer (`fork:fluxer_messages/src/types.rs`) spells out. A
/// path here is removed from the expected output only where its value is such a default, and
/// every entry must match something.
const DEFAULTED_FIELDS: &[(&str, &[&str])] = &[
    // Hand-written Foundation fixtures spell a unicode reaction emoji's id as `null`; the
    // server leaves it out (`ApiReactionEmojiResponse`).
    ("message_default.json", &["reactions.*.emoji.id"]),
    (
        "preload_messages.json",
        &["1533494601355112451.reactions.*.emoji.id"],
    ),
    (
        "message_reply.json",
        &["referenced_message.reactions.*.emoji.id"],
    ),
    (
        "messages_page.json",
        &[
            "*.reactions.*.emoji.id",
            "*.referenced_message.reactions.*.emoji.id",
        ],
    ),
    (
        "message_attachments.json",
        &[
            "edited_timestamp",
            "embeds",
            "stickers",
            "attachments.*.title",
            "attachments.*.description",
            "attachments.*.nsfw",
            "attachments.*.expires_at",
            "attachments.*.content_hash",
        ],
    ),
    (
        "message_embeds.json",
        &["edited_timestamp", "attachments", "stickers"],
    ),
    (
        "message_reactions.json",
        &["edited_timestamp", "embeds", "attachments", "stickers"],
    ),
    (
        "message_poll.json",
        &[
            "edited_timestamp",
            "embeds",
            "attachments",
            "stickers",
            "poll.answers.*.poll_media.emoji.id",
        ],
    ),
    (
        "message_poll_result.json",
        &["edited_timestamp", "attachments", "stickers"],
    ),
    (
        "message_sticker.json",
        &["edited_timestamp", "embeds", "attachments"],
    ),
    (
        "message_system_pin.json",
        &["edited_timestamp", "embeds", "attachments", "stickers"],
    ),
    (
        "message_forward.json",
        &[
            "edited_timestamp",
            "embeds",
            "attachments",
            "stickers",
            "message_snapshots.*.attachments.*.title",
            "message_snapshots.*.attachments.*.description",
            "message_snapshots.*.attachments.*.expires_at",
            "message_snapshots.*.attachments.*.content_hash",
        ],
    ),
    (
        "message_thread.json",
        &[
            "edited_timestamp",
            "embeds",
            "attachments",
            "stickers",
            "thread.last_pin_timestamp",
        ],
    ),
    (
        "thread_created.json",
        &["last_pin_timestamp", "flags", "member.mute_config"],
    ),
    (
        "pins_page.json",
        &[
            "items.*.message.edited_timestamp",
            "items.*.message.embeds",
            "items.*.message.attachments",
        ],
    ),
    (
        "search_results.json",
        &[
            "messages.*.edited_timestamp",
            "messages.*.embeds",
            "messages.*.attachments",
            "messages.*.reactions",
        ],
    ),
    (
        "saved_messages.json",
        &[
            "*.message.edited_timestamp",
            "*.message.embeds",
            "*.message.attachments",
            "*.message.reactions",
        ],
    ),
    (
        "mentions.json",
        &[
            "*.edited_timestamp",
            "*.embeds",
            "*.attachments",
            "*.reactions",
        ],
    ),
    ("group_dm.json", &["name", "icon", "last_message_id"]),
    (
        // As `thread_created.json`.
        "active_threads.json",
        &[
            "threads.*.last_pin_timestamp",
            "threads.*.flags",
            "members.*.mute_config",
        ],
    ),
    // Channel types.
    (
        "channel_forum.json",
        &[
            "last_pin_timestamp",
            "permission_overwrites",
            "nsfw",
            "default_auto_archive_duration",
        ],
    ),
    (
        "channel_media.json",
        &[
            "last_message_id",
            "last_pin_timestamp",
            "permission_overwrites",
            "topic",
            "nsfw",
            "available_tags",
            "default_reaction_emoji",
            "default_sort_order",
        ],
    ),
    ("channel_link.json", &["permission_overwrites", "nsfw"]),
    (
        "channel_announcement.json",
        &["last_pin_timestamp", "permission_overwrites", "nsfw"],
    ),
    ("channel_personal_notes.json", &["last_pin_timestamp"]),
    (
        "thread_private.json",
        &["last_pin_timestamp", "flags", "member.mute_config"],
    ),
    ("thread_announcement.json", &["last_pin_timestamp", "flags"]),
    (
        "forum_post_created.json",
        &[
            "last_pin_timestamp",
            "flags",
            "message.edited_timestamp",
            "message.embeds",
            "message.attachments",
            "message.stickers",
        ],
    ),
    (
        "thread_search.json",
        &[
            "threads.*.last_pin_timestamp",
            "threads.*.flags",
            "members.*.mute_config",
            "first_messages.*.edited_timestamp",
            "first_messages.*.embeds",
            "first_messages.*.attachments",
            "first_messages.*.stickers",
        ],
    ),
    (
        "archived_threads.json",
        &["threads.*.last_pin_timestamp", "threads.*.flags"],
    ),
    (
        "post_data.json",
        &[
            "threads.1569950000000000202.owner.communication_disabled_until",
            "threads.1569950000000000202.first_message.edited_timestamp",
            "threads.1569950000000000202.first_message.embeds",
            "threads.1569950000000000202.first_message.attachments",
            "threads.1569950000000000202.first_message.stickers",
        ],
    ),
    (
        "crosspost_message.json",
        &["edited_timestamp", "embeds", "attachments", "stickers"],
    ),
    ("crosspost_source.json", &["guild.banner"]),
    // Daily use.
    ("guild_create.json", &["banner", "splash", "afk_channel_id"]),
];

/// Keys whose values the models keep as raw `serde_json::Value`; their contents are not typed.
const OPAQUE_KEYS: &[&str] = &[
    "app_public",
    "community",
    "custom_status",
    "features",
    "nicks",
    "registration",
];

type Check = fn(&str);

/// Every fixture in `fixtures/rest` and the model it must round-trip through.
const FIXTURES: &[(&str, Check)] = &[
    ("well_known.json", roundtrip::<WellKnown>),
    ("login_ok.json", roundtrip::<LoginResponse>),
    // The second persona of the devserver's `multi` scenario (multi-instance plan, Task 2).
    ("login_ok_demo2.json", roundtrip::<LoginResponse>),
    ("ready_demo2.json", ready_frame_parses),
    ("login_mfa.json", roundtrip::<LoginResponse>),
    // A passkey as the only second factor (#1534).
    ("login_mfa_passkey.json", roundtrip::<LoginResponse>),
    // Browser sign-in (#1534).
    (
        "handoff_initiate.json",
        roundtrip::<HandoffInitiateResponse>,
    ),
    (
        "handoff_status_pending.json",
        roundtrip::<HandoffStatusResponse>,
    ),
    (
        "handoff_status_completed.json",
        roundtrip::<HandoffStatusResponse>,
    ),
    (
        "handoff_status_request.json",
        roundtrip::<HandoffStatusRequest>,
    ),
    // Identifier-first sign-in.
    ("identify_request.json", roundtrip::<IdentifyRequest>),
    (
        "identify_existing_password.json",
        roundtrip::<IdentifyResponse>,
    ),
    (
        "identify_existing_code.json",
        roundtrip::<IdentifyResponse>,
    ),
    ("identify_new.json", roundtrip::<IdentifyResponse>),
    ("email_code_sent.json", roundtrip::<EmailCodeSendResponse>),
    (
        "email_code_verify_request.json",
        roundtrip::<EmailCodeVerifyRequest>,
    ),
    ("register_request.json", roundtrip::<RegisterRequest>),
    ("register_ok.json", roundtrip::<RegisterResponse>),
    ("register_pending.json", roundtrip::<RegisterResponse>),
    ("recover_request.json", roundtrip::<RecoverAccountRequest>),
    ("recover_ok.json", roundtrip::<RecoverAccountResponse>),
    ("recover_mfa.json", roundtrip::<RecoverAccountResponse>),
    ("reset_request.json", roundtrip::<ResetPasswordRequest>),
    (
        "username_suggestions.json",
        roundtrip::<UsernameSuggestionsResponse>,
    ),
    (
        "username_availability.json",
        roundtrip::<UsernameAvailabilityResponse>,
    ),
    (
        "user_check_tag.json",
        roundtrip::<fluxer_proto::models::UserTagCheckResponse>,
    ),
    (
        "reset_token_valid.json",
        roundtrip::<ValidateResetTokenResponse>,
    ),
    ("user_me.json", roundtrip::<UserPrivate>),
    ("user_me_profile.json", roundtrip::<UserPrivate>),
    ("user_patch_profile_request.json", roundtrip::<UserPatch>),
    ("guild.json", roundtrip::<Guild>),
    ("experiment_assignments.json", roundtrip::<ExperimentAssignmentsResponse>),
    ("guild_self_assignable_roles.json", roundtrip::<Guild>),
    ("channel_text.json", roundtrip::<Channel>),
    ("channel_voice.json", roundtrip::<Channel>),
    ("channel_dm.json", roundtrip::<Channel>),
    ("member.json", roundtrip::<GuildMember>),
    ("role.json", roundtrip::<Role>),
    ("message_default.json", roundtrip::<Message>),
    ("message_reply.json", roundtrip::<Message>),
    ("messages_page.json", roundtrip::<Vec<Message>>),
    ("message_attachments.json", roundtrip::<Message>),
    ("message_embeds.json", roundtrip::<Message>),
    ("message_reactions.json", roundtrip::<Message>),
    ("message_poll.json", roundtrip::<Message>),
    ("message_poll_result.json", roundtrip::<Message>),
    ("message_sticker.json", roundtrip::<Message>),
    ("message_forward.json", roundtrip::<Message>),
    ("message_thread.json", roundtrip::<Message>),
    ("message_system_pin.json", roundtrip::<Message>),
    ("message_call.json", roundtrip::<Message>),
    ("guild_emojis.json", roundtrip::<Vec<GuildEmoji>>),
    ("guild_stickers.json", roundtrip::<Vec<GuildSticker>>),
    ("gifs_featured.json", roundtrip::<GifFeatured>),
    ("gifs_search.json", roundtrip::<Vec<Gif>>),
    ("memes.json", roundtrip::<Vec<FavoriteMeme>>),
    ("thread_created.json", roundtrip::<Channel>),
    ("soundboard_sound.json", roundtrip::<SoundboardSound>),
    ("soundboard_sounds.json", roundtrip::<SoundboardSoundList>),
    (
        "soundboard_default_sounds.json",
        roundtrip::<Vec<SoundboardSound>>,
    ),
    ("entrance_sounds.json", roundtrip::<EntranceSoundLibrary>),
    ("entrance_sound_created.json", roundtrip::<EntranceSound>),
    ("rtc_regions.json", roundtrip::<Vec<RtcRegion>>),
    ("call_eligibility.json", roundtrip::<CallEligibility>),
    // No `Serialize`: the upload URL is a credential and is never written out.
    ("stream_preview_upload_url.json", upload_url_parses),
    ("user_profile.json", roundtrip::<UserProfileResponse>),
    (
        "user_profile_charlie.json",
        roundtrip::<UserProfileResponse>,
    ),
    ("user_profile_relay.json", roundtrip::<UserProfileResponse>),
    // Text chat.
    ("pins_page.json", roundtrip::<PinsPage>),
    ("reaction_users.json", roundtrip::<ReactionUsersPage>),
    ("search_results.json", roundtrip::<SearchResponse>),
    ("search_indexing.json", roundtrip::<SearchResponse>),
    ("saved_messages.json", roundtrip::<Vec<SavedMessage>>),
    ("message_with_saved.json", roundtrip::<SavedState>),
    ("mentions.json", roundtrip::<Vec<Message>>),
    // `POST /users/@me/preload-messages` (#1259).
    ("preload_messages.json", roundtrip::<PreloadedMessages>),
    ("relationships.json", roundtrip::<Vec<Relationship>>),
    ("active_threads.json", roundtrip::<ActiveThreads>),
    ("group_dm.json", roundtrip::<Channel>),
    // No `Serialize`: the presigned URLs are credentials.
    ("presigned_uploads.json", presign_parses),
    (
        "attachments_complete.json",
        roundtrip::<CompleteUploadsResponse>,
    ),
    ("refresh_urls.json", roundtrip::<RefreshUrlsResponse>),
    // Channel types.
    ("channel_forum.json", roundtrip::<Channel>),
    ("channel_media.json", roundtrip::<Channel>),
    ("channel_link.json", roundtrip::<Channel>),
    ("channel_announcement.json", roundtrip::<Channel>),
    ("channel_personal_notes.json", roundtrip::<Channel>),
    ("thread_private.json", roundtrip::<Channel>),
    ("thread_announcement.json", roundtrip::<Channel>),
    ("forum_post_created.json", roundtrip::<ForumPostCreated>),
    ("thread_search.json", roundtrip::<ThreadSearchResponse>),
    (
        "thread_search_not_ready.json",
        roundtrip::<ThreadSearchResponse>,
    ),
    ("post_data.json", roundtrip::<PostData>),
    ("archived_threads.json", roundtrip::<ArchivedThreads>),
    ("followed_channel.json", roundtrip::<FollowedChannel>),
    ("crosspost_message.json", roundtrip::<Message>),
    ("crosspost_source.json", roundtrip::<CrosspostSource>),
    ("purge_notes.json", roundtrip::<PurgeResult>),
    // The typing answer under slowmode (#307).
    ("typing_cooldown.json", roundtrip::<TypingCooldowns>),
    // Daily use.
    ("user_guild_settings.json", roundtrip::<UserGuildSettings>),
    (
        "user_guild_settings_me.json",
        roundtrip::<UserGuildSettings>,
    ),
    ("user_settings_status.json", roundtrip::<UserSettings>),
    (
        "relationship_add_by_tag.json",
        roundtrip::<FriendRequestByTag>,
    ),
    ("relationship_errors.json", roundtrip::<Vec<ApiErrorBody>>),
    ("invite_guild.json", roundtrip::<InviteResponse>),
    ("invite_group_dm.json", roundtrip::<InviteResponse>),
    ("invite_metadata.json", roundtrip::<InviteMetadata>),
    ("invite_unknown.json", roundtrip::<ApiErrorBody>),
    ("guild_create.json", roundtrip::<Guild>),
    ("read_states_ack.json", roundtrip::<ReadStatesAck>),
    ("report_flow_message.json", roundtrip::<ReportFlow>),
    ("report_submission.json", roundtrip::<ReportSubmission>),
    ("profile_connections.json", roundtrip::<UserProfileResponse>),
    // Settings → Profile → "Badges" (#1095).
    (
        "profile_badge_preview.json",
        roundtrip::<fluxer_proto::models::ProfileBadgePreview>,
    ),
    ("user_note.json", roundtrip::<UserNote>),
    ("user_notes.json", roundtrip::<UserNotes>),
    (
        "member_voice_patch.json",
        roundtrip::<Vec<MemberVoicePatch>>,
    ),
    // Game icons: the own lookup's answer (`tests/game_icons.rs` covers its leniency).
    ("own_game_icon.json", roundtrip::<OwnGameIcon>),
    ("own_game_icon_null.json", roundtrip::<OwnGameIcon>),
    ("own_game_icon_cover.json", roundtrip::<OwnGameIcon>),
    // Server administration.
    ("guild_response_admin.json", roundtrip::<Guild>),
    ("guild_update_request.json", roundtrip::<GuildUpdateRequest>),
    ("guild_delete_sudo.json", roundtrip::<GuildDeleteRequest>),
    (
        "transfer_ownership.json",
        roundtrip::<TransferOwnershipRequest>,
    ),
    ("role_create.json", roundtrip::<RoleCreateRequest>),
    ("role_update.json", roundtrip::<RoleUpdateRequest>),
    ("role_positions.json", roundtrip::<Vec<RolePosition>>),
    (
        "member_update_nick.json",
        roundtrip::<Vec<MemberUpdateRequest>>,
    ),
    // The community profile's save and its answer (Community profiles Task 1).
    (
        "member_profile_patch_request.json",
        roundtrip::<fluxer_proto::models::MemberProfilePatch>,
    ),
    (
        "member_profile_patch_response.json",
        roundtrip::<GuildMember>,
    ),
    (
        "member_update_timeout.json",
        roundtrip::<Vec<MemberUpdateRequest>>,
    ),
    ("ban_create.json", roundtrip::<BanCreateRequest>),
    ("bans.json", roundtrip::<Vec<GuildBan>>),
    (
        "member_search_request.json",
        roundtrip::<MemberSearchRequest>,
    ),
    (
        "member_search_response.json",
        roundtrip::<MemberSearchResponse>,
    ),
    (
        "member_search_indexing.json",
        roundtrip::<MemberSearchResponse>,
    ),
    ("error_sudo_required.json", roundtrip::<ApiErrorBody>),
    ("error_sudo_invalid.json", roundtrip::<ApiErrorBody>),
    // Server administration: channels.
    (
        "channel_create_duplicate.json",
        roundtrip::<GuildChannelCreate>,
    ),
    (
        "channel_update_text.json",
        roundtrip::<ChannelUpdateRequest>,
    ),
    (
        "channel_update_voice.json",
        roundtrip::<ChannelUpdateRequest>,
    ),
    (
        "channel_update_overwrites.json",
        roundtrip::<ChannelUpdateRequest>,
    ),
    ("channel_positions.json", roundtrip::<Vec<ChannelPosition>>),
    ("follower_stats.json", roundtrip::<FollowerStats>),
    ("user_settings_full.json", roundtrip::<UserSettings>),
    (
        "user_settings_unknown_members.json",
        roundtrip::<UserSettings>,
    ),
];

const UNKNOWN_FIELD_CHECKS: &[(&str, Check)] = &[
    ("well_known.json", tolerates_unknown_fields::<WellKnown>),
    ("login_ok.json", tolerates_unknown_fields::<LoginResponse>),
    (
        "login_ok_demo2.json",
        tolerates_unknown_fields::<LoginResponse>,
    ),
    ("ready_demo2.json", ready_frame_tolerates_unknown_fields),
    ("login_mfa.json", tolerates_unknown_fields::<LoginResponse>),
    (
        "login_mfa_passkey.json",
        tolerates_unknown_fields::<LoginResponse>,
    ),
    (
        "handoff_initiate.json",
        tolerates_unknown_fields::<HandoffInitiateResponse>,
    ),
    (
        "handoff_status_pending.json",
        tolerates_unknown_fields::<HandoffStatusResponse>,
    ),
    (
        "handoff_status_completed.json",
        tolerates_unknown_fields::<HandoffStatusResponse>,
    ),
    (
        "handoff_status_request.json",
        tolerates_unknown_fields::<HandoffStatusRequest>,
    ),
    (
        "identify_request.json",
        tolerates_unknown_fields::<IdentifyRequest>,
    ),
    (
        "identify_existing_password.json",
        tolerates_unknown_fields::<IdentifyResponse>,
    ),
    (
        "identify_existing_code.json",
        tolerates_unknown_fields::<IdentifyResponse>,
    ),
    (
        "identify_new.json",
        tolerates_unknown_fields::<IdentifyResponse>,
    ),
    (
        "email_code_sent.json",
        tolerates_unknown_fields::<EmailCodeSendResponse>,
    ),
    (
        "email_code_verify_request.json",
        tolerates_unknown_fields::<EmailCodeVerifyRequest>,
    ),
    (
        "register_request.json",
        tolerates_unknown_fields::<RegisterRequest>,
    ),
    (
        "register_ok.json",
        tolerates_unknown_fields::<RegisterResponse>,
    ),
    (
        "register_pending.json",
        tolerates_unknown_fields::<RegisterResponse>,
    ),
    (
        "recover_request.json",
        tolerates_unknown_fields::<RecoverAccountRequest>,
    ),
    (
        "recover_ok.json",
        tolerates_unknown_fields::<RecoverAccountResponse>,
    ),
    (
        "recover_mfa.json",
        tolerates_unknown_fields::<RecoverAccountResponse>,
    ),
    (
        "username_suggestions.json",
        tolerates_unknown_fields::<UsernameSuggestionsResponse>,
    ),
    (
        "username_availability.json",
        tolerates_unknown_fields::<UsernameAvailabilityResponse>,
    ),
    (
        "user_check_tag.json",
        tolerates_unknown_fields::<fluxer_proto::models::UserTagCheckResponse>,
    ),
    (
        "reset_request.json",
        tolerates_unknown_fields::<ResetPasswordRequest>,
    ),
    (
        "reset_token_valid.json",
        tolerates_unknown_fields::<ValidateResetTokenResponse>,
    ),
    ("user_me.json", tolerates_unknown_fields::<UserPrivate>),
    (
        "user_me_profile.json",
        tolerates_unknown_fields::<UserPrivate>,
    ),
    (
        "user_patch_profile_request.json",
        tolerates_unknown_fields::<UserPatch>,
    ),
    ("guild.json", tolerates_unknown_fields::<Guild>),
    ("experiment_assignments.json", tolerates_unknown_fields::<ExperimentAssignmentsResponse>),
    ("guild_self_assignable_roles.json", tolerates_unknown_fields::<Guild>),
    ("channel_text.json", tolerates_unknown_fields::<Channel>),
    ("channel_voice.json", tolerates_unknown_fields::<Channel>),
    ("channel_dm.json", tolerates_unknown_fields::<Channel>),
    ("member.json", tolerates_unknown_fields::<GuildMember>),
    ("role.json", tolerates_unknown_fields::<Role>),
    ("message_default.json", tolerates_unknown_fields::<Message>),
    ("message_reply.json", tolerates_unknown_fields::<Message>),
    (
        "messages_page.json",
        tolerates_unknown_fields::<Vec<Message>>,
    ),
    (
        "message_attachments.json",
        tolerates_unknown_fields::<Message>,
    ),
    ("message_embeds.json", tolerates_unknown_fields::<Message>),
    (
        "message_reactions.json",
        tolerates_unknown_fields::<Message>,
    ),
    ("message_poll.json", tolerates_unknown_fields::<Message>),
    (
        "message_poll_result.json",
        tolerates_unknown_fields::<Message>,
    ),
    ("message_sticker.json", tolerates_unknown_fields::<Message>),
    ("message_forward.json", tolerates_unknown_fields::<Message>),
    ("message_thread.json", tolerates_unknown_fields::<Message>),
    (
        "message_system_pin.json",
        tolerates_unknown_fields::<Message>,
    ),
    ("message_call.json", tolerates_unknown_fields::<Message>),
    (
        "guild_emojis.json",
        tolerates_unknown_fields::<Vec<GuildEmoji>>,
    ),
    (
        "guild_stickers.json",
        tolerates_unknown_fields::<Vec<GuildSticker>>,
    ),
    (
        "gifs_featured.json",
        tolerates_unknown_fields::<GifFeatured>,
    ),
    ("gifs_search.json", tolerates_unknown_fields::<Vec<Gif>>),
    ("memes.json", tolerates_unknown_fields::<Vec<FavoriteMeme>>),
    ("thread_created.json", tolerates_unknown_fields::<Channel>),
    (
        "soundboard_sound.json",
        tolerates_unknown_fields::<SoundboardSound>,
    ),
    (
        "soundboard_sounds.json",
        tolerates_unknown_fields::<SoundboardSoundList>,
    ),
    (
        "soundboard_default_sounds.json",
        tolerates_unknown_fields::<Vec<SoundboardSound>>,
    ),
    (
        "entrance_sounds.json",
        tolerates_unknown_fields::<EntranceSoundLibrary>,
    ),
    (
        "entrance_sound_created.json",
        tolerates_unknown_fields::<EntranceSound>,
    ),
    (
        "rtc_regions.json",
        tolerates_unknown_fields::<Vec<RtcRegion>>,
    ),
    (
        "call_eligibility.json",
        tolerates_unknown_fields::<CallEligibility>,
    ),
    (
        "stream_preview_upload_url.json",
        upload_url_tolerates_unknown_fields,
    ),
    (
        "user_profile.json",
        tolerates_unknown_fields::<UserProfileResponse>,
    ),
    (
        "user_profile_charlie.json",
        tolerates_unknown_fields::<UserProfileResponse>,
    ),
    (
        "user_profile_relay.json",
        tolerates_unknown_fields::<UserProfileResponse>,
    ),
    ("pins_page.json", tolerates_unknown_fields::<PinsPage>),
    (
        "active_threads.json",
        tolerates_unknown_fields::<ActiveThreads>,
    ),
    (
        "reaction_users.json",
        tolerates_unknown_fields::<ReactionUsersPage>,
    ),
    (
        "search_results.json",
        tolerates_unknown_fields::<SearchResponse>,
    ),
    (
        "search_indexing.json",
        tolerates_unknown_fields::<SearchResponse>,
    ),
    (
        "saved_messages.json",
        tolerates_unknown_fields::<Vec<SavedMessage>>,
    ),
    (
        "message_with_saved.json",
        tolerates_unknown_fields::<SavedState>,
    ),
    ("mentions.json", tolerates_unknown_fields::<Vec<Message>>),
    (
        "preload_messages.json",
        tolerates_unknown_fields::<PreloadedMessages>,
    ),
    (
        "relationships.json",
        tolerates_unknown_fields::<Vec<Relationship>>,
    ),
    ("group_dm.json", tolerates_unknown_fields::<Channel>),
    ("presigned_uploads.json", presign_tolerates_unknown_fields),
    (
        "attachments_complete.json",
        tolerates_unknown_fields::<CompleteUploadsResponse>,
    ),
    (
        "refresh_urls.json",
        tolerates_unknown_fields::<RefreshUrlsResponse>,
    ),
    ("channel_forum.json", tolerates_unknown_fields::<Channel>),
    ("channel_media.json", tolerates_unknown_fields::<Channel>),
    ("channel_link.json", tolerates_unknown_fields::<Channel>),
    (
        "channel_announcement.json",
        tolerates_unknown_fields::<Channel>,
    ),
    (
        "channel_personal_notes.json",
        tolerates_unknown_fields::<Channel>,
    ),
    ("thread_private.json", tolerates_unknown_fields::<Channel>),
    (
        "thread_announcement.json",
        tolerates_unknown_fields::<Channel>,
    ),
    (
        "forum_post_created.json",
        tolerates_unknown_fields::<ForumPostCreated>,
    ),
    (
        "thread_search.json",
        tolerates_unknown_fields::<ThreadSearchResponse>,
    ),
    (
        "thread_search_not_ready.json",
        tolerates_unknown_fields::<ThreadSearchResponse>,
    ),
    ("post_data.json", tolerates_unknown_fields::<PostData>),
    (
        "archived_threads.json",
        tolerates_unknown_fields::<ArchivedThreads>,
    ),
    (
        "followed_channel.json",
        tolerates_unknown_fields::<FollowedChannel>,
    ),
    (
        "crosspost_message.json",
        tolerates_unknown_fields::<Message>,
    ),
    (
        "crosspost_source.json",
        tolerates_unknown_fields::<CrosspostSource>,
    ),
    ("purge_notes.json", tolerates_unknown_fields::<PurgeResult>),
    (
        "typing_cooldown.json",
        tolerates_unknown_fields::<TypingCooldowns>,
    ),
    // Daily use.
    (
        "user_guild_settings.json",
        tolerates_unknown_fields::<UserGuildSettings>,
    ),
    (
        "user_guild_settings_me.json",
        tolerates_unknown_fields::<UserGuildSettings>,
    ),
    // Kept as raw JSON: unknown fields are kept too, so the check is the round trip.
    ("user_settings_status.json", roundtrip::<UserSettings>),
    (
        "relationship_add_by_tag.json",
        tolerates_unknown_fields::<FriendRequestByTag>,
    ),
    (
        "relationship_errors.json",
        tolerates_unknown_fields::<Vec<ApiErrorBody>>,
    ),
    (
        "invite_guild.json",
        tolerates_unknown_fields::<InviteResponse>,
    ),
    (
        "invite_group_dm.json",
        tolerates_unknown_fields::<InviteResponse>,
    ),
    (
        "invite_metadata.json",
        tolerates_unknown_fields::<InviteMetadata>,
    ),
    (
        "invite_unknown.json",
        tolerates_unknown_fields::<ApiErrorBody>,
    ),
    ("guild_create.json", tolerates_unknown_fields::<Guild>),
    (
        "read_states_ack.json",
        tolerates_unknown_fields::<ReadStatesAck>,
    ),
    (
        "report_flow_message.json",
        tolerates_unknown_fields::<ReportFlow>,
    ),
    (
        "report_submission.json",
        tolerates_unknown_fields::<ReportSubmission>,
    ),
    (
        "profile_connections.json",
        tolerates_unknown_fields::<UserProfileResponse>,
    ),
    (
        "profile_badge_preview.json",
        tolerates_unknown_fields::<fluxer_proto::models::ProfileBadgePreview>,
    ),
    ("user_note.json", tolerates_unknown_fields::<UserNote>),
    // A map keyed by user id: every key is an entry, there is no field to add.
    ("user_notes.json", roundtrip::<UserNotes>),
    (
        "member_voice_patch.json",
        tolerates_unknown_fields::<Vec<MemberVoicePatch>>,
    ),
    (
        "own_game_icon.json",
        tolerates_unknown_fields::<OwnGameIcon>,
    ),
    (
        "own_game_icon_null.json",
        tolerates_unknown_fields::<OwnGameIcon>,
    ),
    (
        "own_game_icon_cover.json",
        tolerates_unknown_fields::<OwnGameIcon>,
    ),
    // Server administration.
    (
        "guild_response_admin.json",
        tolerates_unknown_fields::<Guild>,
    ),
    (
        "guild_update_request.json",
        tolerates_unknown_fields::<GuildUpdateRequest>,
    ),
    (
        "guild_delete_sudo.json",
        tolerates_unknown_fields::<GuildDeleteRequest>,
    ),
    (
        "transfer_ownership.json",
        tolerates_unknown_fields::<TransferOwnershipRequest>,
    ),
    (
        "role_create.json",
        tolerates_unknown_fields::<RoleCreateRequest>,
    ),
    (
        "role_update.json",
        tolerates_unknown_fields::<RoleUpdateRequest>,
    ),
    (
        "role_positions.json",
        tolerates_unknown_fields::<Vec<RolePosition>>,
    ),
    (
        "member_update_nick.json",
        tolerates_unknown_fields::<Vec<MemberUpdateRequest>>,
    ),
    (
        "member_profile_patch_request.json",
        tolerates_unknown_fields::<fluxer_proto::models::MemberProfilePatch>,
    ),
    (
        "member_profile_patch_response.json",
        tolerates_unknown_fields::<GuildMember>,
    ),
    (
        "member_update_timeout.json",
        tolerates_unknown_fields::<Vec<MemberUpdateRequest>>,
    ),
    (
        "ban_create.json",
        tolerates_unknown_fields::<BanCreateRequest>,
    ),
    ("bans.json", tolerates_unknown_fields::<Vec<GuildBan>>),
    (
        "member_search_request.json",
        tolerates_unknown_fields::<MemberSearchRequest>,
    ),
    (
        "member_search_response.json",
        tolerates_unknown_fields::<MemberSearchResponse>,
    ),
    (
        "member_search_indexing.json",
        tolerates_unknown_fields::<MemberSearchResponse>,
    ),
    (
        "error_sudo_required.json",
        tolerates_unknown_fields::<ApiErrorBody>,
    ),
    (
        "error_sudo_invalid.json",
        tolerates_unknown_fields::<ApiErrorBody>,
    ),
    // Server administration: channels.
    (
        "channel_create_duplicate.json",
        tolerates_unknown_fields::<GuildChannelCreate>,
    ),
    (
        "channel_update_text.json",
        tolerates_unknown_fields::<ChannelUpdateRequest>,
    ),
    (
        "channel_update_voice.json",
        tolerates_unknown_fields::<ChannelUpdateRequest>,
    ),
    (
        "channel_update_overwrites.json",
        tolerates_unknown_fields::<ChannelUpdateRequest>,
    ),
    (
        "channel_positions.json",
        tolerates_unknown_fields::<Vec<ChannelPosition>>,
    ),
    (
        "follower_stats.json",
        tolerates_unknown_fields::<FollowerStats>,
    ),
    // Unknown members are kept, not ignored: the plain round trip is the check.
    ("user_settings_full.json", roundtrip::<UserSettings>),
    // Unknown members are kept, not ignored: the plain round trip is the check.
    (
        "user_settings_unknown_members.json",
        roundtrip::<UserSettings>,
    ),
];

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/rest")
}

fn fixture(name: &str) -> Value {
    let path = fixtures_dir().join(name);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("cannot read fixture {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("fixture {name} is not JSON: {e}"))
}

fn parse<T: DeserializeOwned>(name: &str, value: Value) -> T {
    serde_json::from_value(value)
        .unwrap_or_else(|e| panic!("{name} does not deserialize into its model: {e}"))
}

fn ignored(name: &str) -> &'static [&'static str] {
    IGNORED_FIELDS
        .iter()
        .find(|(fixture, _)| *fixture == name)
        .map_or(&[], |(_, paths)| paths)
}

/// Removes the field at a dotted `path` (`*` = every array element); returns how many were
/// removed.
fn remove_path(value: &mut Value, path: &str) -> usize {
    match path.split_once('.') {
        None => match value {
            Value::Object(map) => usize::from(map.remove(path).is_some()),
            _ => 0,
        },
        Some(("*", rest)) => match value {
            Value::Array(items) => items.iter_mut().map(|v| remove_path(v, rest)).sum(),
            _ => 0,
        },
        Some((head, rest)) => value
            .get_mut(head)
            .map_or(0, |child| remove_path(child, rest)),
    }
}

fn defaulted(name: &str) -> &'static [&'static str] {
    DEFAULTED_FIELDS
        .iter()
        .find(|(fixture, _)| *fixture == name)
        .map_or(&[], |(_, paths)| paths)
}

fn is_default(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Bool(flag) => !flag,
        Value::Array(items) => items.is_empty(),
        // Bitfields such as a channel's `flags` are left out when zero.
        Value::Number(number) => number.as_u64() == Some(0),
        _ => false,
    }
}

/// Like [`remove_path`], but only removes a field that holds a default; returns how many were
/// removed.
fn remove_default_path(value: &mut Value, path: &str) -> usize {
    match path.split_once('.') {
        None => match value {
            Value::Object(map) if map.get(path).is_some_and(is_default) => {
                map.remove(path);
                1
            }
            _ => 0,
        },
        Some(("*", rest)) => match value {
            Value::Array(items) => items.iter_mut().map(|v| remove_default_path(v, rest)).sum(),
            _ => 0,
        },
        Some((head, rest)) => value
            .get_mut(head)
            .map_or(0, |child| remove_default_path(child, rest)),
    }
}

/// The fixture as the model is expected to write it back: without the ignored fields, and
/// without the defaulted fields where they hold their default.
fn expected_output(name: &str) -> Value {
    let mut expected = fixture(name);
    for path in ignored(name) {
        assert!(
            remove_path(&mut expected, path) > 0,
            "{name}: IGNORED_FIELDS entry {path:?} matches nothing in the fixture; remove it"
        );
    }
    for path in defaulted(name) {
        assert!(
            remove_default_path(&mut expected, path) > 0,
            "{name}: DEFAULTED_FIELDS entry {path:?} matches no default in the fixture; remove it"
        );
    }
    expected
}

#[test]
fn message_webhook_id_is_optional_and_round_trips() {
    let fixture = fixture("crosspost_message.json");
    let parsed: Message = parse("crosspost_message.json", fixture.clone());
    assert_eq!(parsed.webhook_id, Some(Snowflake(1_569_950_000_000_000_801)));

    let mut absent = fixture.clone();
    absent.as_object_mut().expect("object").remove("webhook_id");
    let parsed: Message = parse("message without webhook_id", absent);
    assert_eq!(parsed.webhook_id, None);
    assert!(serde_json::to_value(&parsed).unwrap().get("webhook_id").is_none());

    let mut null = fixture;
    null["webhook_id"] = Value::Null;
    let parsed: Message = parse("message with null webhook_id", null);
    assert_eq!(parsed.webhook_id, None);
}

fn roundtrip<T: DeserializeOwned + Serialize>(name: &str) {
    let model: T = parse(name, fixture(name));
    let actual = serde_json::to_value(&model).unwrap();
    let expected = expected_output(name);
    assert_eq!(
        actual,
        expected,
        "{name} does not round-trip.\n--- model wrote ---\n{}\n--- fixture (minus IGNORED_FIELDS) ---\n{}",
        serde_json::to_string_pretty(&actual).unwrap(),
        serde_json::to_string_pretty(&expected).unwrap(),
    );
}

/// Adds a field no model knows to every typed object in `value`.
fn inject_unknown_fields(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, child) in map.iter_mut() {
                if !OPAQUE_KEYS.contains(&key.as_str()) {
                    inject_unknown_fields(child);
                }
            }
            map.insert(
                "x_field_from_the_future".to_owned(),
                json!({"nested": [1, 2, 3]}),
            );
        }
        Value::Array(items) => items.iter_mut().for_each(inject_unknown_fields),
        _ => {}
    }
}

fn tolerates_unknown_fields<T: DeserializeOwned + Serialize>(name: &str) {
    let mut noisy = fixture(name);
    inject_unknown_fields(&mut noisy);
    let model: T = parse(name, noisy);
    assert_eq!(
        serde_json::to_value(&model).unwrap(),
        expected_output(name),
        "{name}: unknown fields changed what the model holds"
    );
}

/// What a [`StreamPreviewUploadUrl`] holds, as JSON, for comparing with the fixture.
fn upload_url_as_json(upload: &StreamPreviewUploadUrl) -> Value {
    json!({
        "upload_url": upload.upload_url.expose_secret(),
        "method": upload.method,
        "content_type": upload.content_type,
        "expires_at": upload.expires_at,
        "expires_in": upload.expires_in,
        "max_bytes": upload.max_bytes,
    })
}

fn upload_url_parses(name: &str) {
    let upload: StreamPreviewUploadUrl = parse(name, fixture(name));
    assert_eq!(upload_url_as_json(&upload), expected_output(name), "{name}");
}

fn upload_url_tolerates_unknown_fields(name: &str) {
    let mut noisy = fixture(name);
    inject_unknown_fields(&mut noisy);
    let upload: StreamPreviewUploadUrl = parse(name, noisy);
    assert_eq!(upload_url_as_json(&upload), expected_output(name), "{name}");
}

/// What a [`PresignResponse`] holds, as JSON, for comparing with the fixture.
fn presign_as_json(response: &PresignResponse) -> Value {
    let items: Vec<Value> = response
        .attachments
        .iter()
        .map(|upload| match &upload.upload_mode {
            UploadMode::Singlepart { upload_url } => json!({
                "id": upload.id,
                "upload_filename": upload.upload_filename,
                "content_type": upload.content_type,
                "upload_mode": "singlepart",
                "upload_url": upload_url.expose_secret(),
            }),
            UploadMode::Multipart {
                upload_id,
                part_size,
                parts,
            } => json!({
                "id": upload.id,
                "upload_filename": upload.upload_filename,
                "content_type": upload.content_type,
                "upload_mode": "multipart",
                "upload_id": upload_id,
                "part_size": part_size,
                "parts": parts.iter().map(|part| json!({
                    "part_number": part.part_number,
                    "upload_url": part.upload_url.expose_secret(),
                })).collect::<Vec<_>>(),
            }),
        })
        .collect();
    json!({ "attachments": items })
}

/// The fixture without the echo of the request (`filename`, `file_size`): the client already
/// has those. `content_type` is kept: the server derives it and the `PUT` must send it.
fn presign_expected(name: &str) -> Value {
    let mut expected = fixture(name);
    for item in expected["attachments"].as_array_mut().expect("attachments") {
        let map = item.as_object_mut().expect("item");
        for echo in ["filename", "file_size"] {
            assert!(map.remove(echo).is_some(), "{name}: no {echo} to drop");
        }
    }
    expected
}

/// A gateway `READY` frame kept under `fixtures/rest` (the devserver's `demo2`): its `d`
/// parses into the client's `ReadyPayload` and is the persona `demo2` signs in.
fn ready_frame_parses(name: &str) {
    let frame = fixture(name);
    assert_eq!(frame["t"], json!("READY"), "{name}");
    let ready: fluxer_proto::ReadyPayload = parse(name, frame["d"].clone());
    assert!(!ready.guilds.is_empty(), "{name}: no guild");
}

fn ready_frame_tolerates_unknown_fields(name: &str) {
    let mut d = fixture(name)["d"].clone();
    inject_unknown_fields(&mut d);
    let ready: fluxer_proto::ReadyPayload = parse(name, d);
    assert!(!ready.guilds.is_empty(), "{name}: no guild");
}

fn presign_parses(name: &str) {
    let response: PresignResponse = parse(name, fixture(name));
    assert_eq!(presign_as_json(&response), presign_expected(name), "{name}");
}

fn presign_tolerates_unknown_fields(name: &str) {
    let mut noisy = fixture(name);
    inject_unknown_fields(&mut noisy);
    let response: PresignResponse = parse(name, noisy);
    assert_eq!(presign_as_json(&response), presign_expected(name), "{name}");
}

#[test]
fn every_rest_fixture_roundtrips() {
    for (name, check) in FIXTURES {
        check(name);
    }
}

#[test]
fn every_fixture_file_is_covered() {
    let on_disk: BTreeSet<String> = std::fs::read_dir(fixtures_dir())
        .expect("fixtures/rest exists")
        .map(Result::unwrap)
        // Subdirectories (`account/`, `mention/`) are covered by their own tests
        // (`tests/account_types.rs`, `tests/profile.rs`).
        .filter(|entry| entry.file_type().unwrap().is_file())
        .map(|entry| entry.file_name().into_string().unwrap())
        .collect();
    let tested: BTreeSet<String> = FIXTURES
        .iter()
        .map(|(name, _)| (*name).to_owned())
        .collect();
    assert_eq!(
        on_disk, tested,
        "fixtures/rest and the FIXTURES table disagree"
    );
    for (name, _) in DEFAULTED_FIELDS {
        assert!(
            tested.contains(*name),
            "DEFAULTED_FIELDS names unknown fixture {name}"
        );
    }
    for (name, _) in IGNORED_FIELDS {
        assert!(
            tested.contains(*name),
            "IGNORED_FIELDS names unknown fixture {name}"
        );
    }
}

#[test]
fn unknown_fields_are_ignored() {
    for (name, check) in UNKNOWN_FIELD_CHECKS {
        check(name);
    }
    assert_eq!(UNKNOWN_FIELD_CHECKS.len(), FIXTURES.len());
}

#[test]
fn message_referenced_message_absent_vs_null() {
    // Absent: the message has no default reference.
    let plain: Message = parse("message_default.json", fixture("message_default.json"));
    assert_eq!(plain.referenced_message, None);
    assert!(
        serde_json::to_value(&plain)
            .unwrap()
            .get("referenced_message")
            .is_none()
    );

    // Present and populated: the reply target resolved.
    let reply: Message = parse("message_reply.json", fixture("message_reply.json"));
    let target = reply
        .referenced_message
        .as_ref()
        .expect("field present")
        .as_ref()
        .expect("target resolved");
    assert_eq!(reply.r#type, MessageType::Reply);
    assert_eq!(
        reply.message_reference.as_ref().unwrap().message_id,
        Some(target.id)
    );

    // Present and null: the reply target is gone. Must survive a round-trip as null.
    let mut gone = fixture("message_reply.json");
    gone["referenced_message"] = Value::Null;
    let deleted: Message = parse("message_reply.json", gone.clone());
    assert_eq!(deleted.referenced_message, Some(None));
    assert_eq!(serde_json::to_value(&deleted).unwrap(), gone);
    assert_ne!(deleted.referenced_message, plain.referenced_message);
}

#[test]
fn fixtures_parse_into_the_expected_values() {
    let me: UserPrivate = parse("user_me.json", fixture("user_me.json"));
    assert_eq!(me.username, "charles");
    assert!(me.verified);
    assert!(me.mfa_enabled);
    assert!(!me.bot);
    let partial: UserPartial = me.partial();
    assert_eq!(partial.id, me.id);
    assert_eq!(partial.global_name, me.global_name);

    let text: Channel = parse("channel_text.json", fixture("channel_text.json"));
    assert_eq!(text.r#type, ChannelType::GuildText);
    let overwrite: &PermissionOverwrite = &text.permission_overwrites[0];
    assert_eq!(overwrite.kind, 0);
    assert!(overwrite.deny.contains(Permissions::SEND_MESSAGES));

    let voice: Channel = parse("channel_voice.json", fixture("channel_voice.json"));
    assert_eq!(voice.r#type, ChannelType::GuildVoice);
    assert_eq!(voice.last_message_id, None);

    let dm: Channel = parse("channel_dm.json", fixture("channel_dm.json"));
    assert_eq!(dm.r#type, ChannelType::Dm);
    assert_eq!(dm.guild_id, None);
    assert_eq!(dm.recipients.len(), 1);

    let guild: Guild = parse("guild.json", fixture("guild.json"));
    assert_eq!(
        guild.roles[0].id, guild.id,
        "@everyone role has the guild id"
    );
    assert!(guild.channels.iter().all(|c| c.guild_id == Some(guild.id)));
    assert!(!guild.unavailable);

    let member: GuildMember = parse("member.json", fixture("member.json"));
    assert!(!member.roles.is_empty());
    assert!(member.joined_at > Timestamp::UNIX_EPOCH);

    let role: Role = parse("role.json", fixture("role.json"));
    assert!(role.permissions.contains(Permissions::VIEW_CHANNEL));

    let page: Vec<Message> = parse("messages_page.json", fixture("messages_page.json"));
    assert!(page.len() >= 3);
    assert!(
        page.windows(2).all(|w| w[0].id > w[1].id),
        "the server returns newest first"
    );
}

#[test]
fn login_response_picks_the_right_variant() {
    match parse::<LoginResponse>("login_ok.json", fixture("login_ok.json")) {
        LoginResponse::Ok(AuthToken {
            token,
            user_id,
            user,
        }) => {
            assert!(token.starts_with("flx_"));
            assert_eq!(user.id, user_id);
        }
        other @ LoginResponse::Mfa { .. } => panic!("expected Ok, got {other:?}"),
    }

    match parse::<LoginResponse>("login_mfa.json", fixture("login_mfa.json")) {
        LoginResponse::Mfa {
            mfa,
            ticket,
            allowed_methods,
            totp,
            webauthn,
            backup_codes,
        } => {
            assert!(mfa);
            assert!(!ticket.is_empty());
            assert_eq!(allowed_methods, ["totp", "backup_codes"]);
            assert!(totp);
            assert!(!webauthn);
            assert!(backup_codes);
        }
        other @ LoginResponse::Ok(_) => panic!("expected Mfa, got {other:?}"),
    }

    // Neither shape (for example a captcha error body) is an error, not a panic.
    assert!(serde_json::from_value::<LoginResponse>(json!({"code": "CAPTCHA_REQUIRED"})).is_err());
}

#[test]
fn secrets_are_not_in_debug_output() {
    let ok: LoginResponse = parse("login_ok.json", fixture("login_ok.json"));
    let LoginResponse::Ok(auth) = &ok else {
        panic!("expected Ok");
    };
    assert!(!format!("{ok:?}").contains(&auth.token));
    assert!(!format!("{auth:?}").contains(&auth.token));

    let request = LoginRequest {
        login: "charles@example.test".to_owned(),
        password: "correct horse battery staple".to_owned(),
    };
    let debug = format!("{request:?}");
    assert!(debug.contains("charles@example.test"));
    assert!(!debug.contains("correct horse"));
}

#[test]
fn register_response_picks_the_right_variant() {
    match parse::<RegisterResponse>("register_ok.json", fixture("register_ok.json")) {
        RegisterResponse::Ok(session) => {
            let AuthToken {
                token,
                user_id,
                user,
            } = *session;
            assert!(token.starts_with("flx_"));
            assert_eq!(user.id, user_id);
        }
        other @ RegisterResponse::PendingApproval { .. } => panic!("expected Ok, got {other:?}"),
    }
    match parse::<RegisterResponse>("register_pending.json", fixture("register_pending.json")) {
        RegisterResponse::PendingApproval {
            registration_pending_approval,
            user_id,
        } => {
            assert!(registration_pending_approval);
            assert_eq!(user_id.to_string(), "1533492756723935786");
        }
        other @ RegisterResponse::Ok(_) => panic!("expected PendingApproval, got {other:?}"),
    }
    // An error body, or anything else, is an error, not a panic.
    for odd in [
        json!({"code": "REGISTRATION_CLOSED"}),
        json!({"token": 7}),
        json!(null),
        json!([]),
    ] {
        assert!(serde_json::from_value::<RegisterResponse>(odd).is_err());
    }
}

#[test]
fn register_request_leaves_out_what_the_form_does_not_send() {
    let request = RegisterRequest {
        email: None,
        username: None,
        global_name: Some("Ada".to_owned()),
        password: Some("pw".to_owned()),
        date_of_birth: None,
        consent: true,
        registration_url_code: None,
    };
    assert_eq!(
        serde_json::to_value(&request).unwrap(),
        json!({"global_name": "Ada", "password": "pw", "consent": true})
    );
    // #1550: an admin's registration link's code goes as `registration_url_code`, and `Debug`
    // hides it.
    let linked = RegisterRequest {
        registration_url_code: Some("admin-link-code".to_owned()),
        ..request
    };
    assert_eq!(
        serde_json::to_value(&linked).unwrap()["registration_url_code"],
        json!("admin-link-code")
    );
    assert!(!format!("{linked:?}").contains("admin-link-code"));
}

#[test]
fn register_request_debug_hides_the_password_and_the_email() {
    let request: RegisterRequest = parse("register_request.json", fixture("register_request.json"));
    let debug = format!("{request:?}");
    assert!(debug.contains("ada_l"), "{debug}");
    assert!(!debug.contains("correct horse"), "{debug}");
    assert!(!debug.contains("ada@example.com"), "{debug}");
    assert!(!debug.contains("1990"), "{debug}");
    let ok: RegisterResponse = parse("register_ok.json", fixture("register_ok.json"));
    assert!(!format!("{ok:?}").contains("REGISTER"));
}

#[test]
fn identify_types_hide_the_address_the_tickets_and_the_code_in_debug() {
    let request: IdentifyRequest = parse("identify_request.json", fixture("identify_request.json"));
    assert!(!format!("{request:?}").contains("ada@example.com"));
    let by_login = IdentifyRequest {
        email: None,
        login: request.email.clone(),
    };
    assert!(by_login.login.is_some());
    assert!(!format!("{by_login:?}").contains("ada@example.com"));
    let answer: IdentifyResponse = parse("identify_new.json", fixture("identify_new.json"));
    let send = EmailCodeSendRequest {
        ticket: answer.ticket.clone(),
    };
    let verify: EmailCodeVerifyRequest = parse(
        "email_code_verify_request.json",
        fixture("email_code_verify_request.json"),
    );
    for debug in [
        format!("{answer:?}"),
        format!("{send:?}"),
        format!("{verify:?}"),
    ] {
        assert!(!debug.contains("fixture-identify-ticket"), "{debug}");
        assert!(!debug.contains("123456"), "{debug}");
    }
    let challenge: LoginResponse = parse("login_mfa.json", fixture("login_mfa.json"));
    let debug = format!("{challenge:?}");
    assert!(!debug.contains("fixture-mfa-ticket-0001"), "{debug}");
    assert!(debug.contains("totp"), "{debug}");
}

#[test]
fn identify_answers_tolerate_values_of_a_newer_server() {
    let odd: IdentifyResponse = serde_json::from_value(json!({
        "ticket": "t",
        "account": "suspended",
        "sign_in_method": "carrier_pigeon",
        "registration": {
            "mode": "lottery",
            "consent_required": false,
            "requires_password": false,
        },
    }))
    .expect("unknown values are not an error");
    assert_eq!(odd.account, IdentifiedAccount::Unknown);
    assert_eq!(odd.sign_in_method, Some(SignInMethod::Unknown));
    assert_eq!(
        odd.registration.expect("registration").mode,
        IdentifiedRegistrationMode::Unknown
    );
    let mut sent = fixture("email_code_sent.json");
    sent["purpose"] = json!("step_up");
    let sent: EmailCodeSendResponse = parse("email_code_sent.json", sent);
    assert_eq!(sent.purpose, EmailCodePurpose::Unknown);
}

#[test]
fn email_code_verify_response_picks_the_right_variant() {
    let verify = |name: &str| parse::<EmailCodeVerifyResponse>(name, fixture(name));
    assert!(matches!(
        verify("login_ok.json"),
        EmailCodeVerifyResponse::Login(answer) if matches!(*answer, LoginResponse::Ok(_))
    ));
    assert!(matches!(
        verify("login_mfa.json"),
        EmailCodeVerifyResponse::Login(answer)
            if matches!(*answer, LoginResponse::Mfa { totp: true, .. })
    ));
    assert!(matches!(
        verify("register_pending.json"),
        EmailCodeVerifyResponse::PendingApproval {
            registration_pending_approval: true,
            ..
        }
    ));
    for odd in [
        json!({"code": "INVALID_SIGN_IN_CODE"}),
        json!(null),
        json!([]),
    ] {
        assert!(serde_json::from_value::<EmailCodeVerifyResponse>(odd).is_err());
    }
}

#[test]
fn email_code_verify_request_leaves_out_what_a_sign_in_does_not_send() {
    let request = EmailCodeVerifyRequest {
        ticket: "t".to_owned(),
        code: "123456".to_owned(),
        consent: None,
        global_name: None,
    };
    assert_eq!(
        serde_json::to_value(&request).unwrap(),
        json!({"ticket": "t", "code": "123456"})
    );
}

/// Only an explicit `true` turns the identifier-first routes on.
#[test]
fn well_known_identifier_first_capabilities() {
    let with = |features: Value| {
        let mut value = fixture("well_known.json");
        value["features"] = features;
        let doc = parse::<WellKnown>("well_known.json", value);
        (doc.identifier_first(), doc.email_codes())
    };
    assert_eq!(
        with(json!({"identifier_first": true, "email_codes": true})),
        (true, true)
    );
    assert_eq!(with(json!({"identifier_first": true})), (true, false));
    assert_eq!(
        with(json!({"identifier_first": "true", "email_codes": 1})),
        (false, false)
    );
    assert_eq!(with(json!({})), (false, false));
    assert_eq!(with(json!(null)), (false, false));
}

/// The community guidelines of "Create a community" (#604): `app_public.legal.guidelines_url`,
/// an http(s) URL only, with `app_public.branding.product_name`.
#[test]
fn well_known_community_guidelines() {
    let doc: WellKnown = parse("well_known.json", fixture("well_known.json"));
    assert_eq!(doc.community_guidelines(), None);
    let with = |app_public: Value| {
        let mut value = fixture("well_known.json");
        value["app_public"] = app_public;
        parse::<WellKnown>("well_known.json", value).community_guidelines()
    };
    assert_eq!(
        with(json!({
            "branding": {"product_name": "Forked"},
            "legal": {"guidelines_url": " https://forked.io/guidelines "}
        })),
        Some(fluxer_proto::models::CommunityGuidelines {
            product_name: "Forked".to_owned(),
            url: "https://forked.io/guidelines".to_owned(),
        })
    );
    // Without a product name: "Fluxer".
    assert_eq!(
        with(json!({"legal": {"guidelines_url": "http://example.org/g"}}))
            .map(|guidelines| guidelines.product_name),
        Some("Fluxer".to_owned())
    );
    assert_eq!(
        with(json!({"legal": {"guidelines_url": "javascript:alert(1)"}})),
        None
    );
    assert_eq!(with(json!({"legal": {"guidelines_url": null}})), None);
    assert_eq!(with(json!(null)), None);
}

/// `community.personal_notes_enabled`: only an explicit `false` turns Personal Notes off.
#[test]
fn well_known_personal_notes_policy() {
    let with = |community: Value| {
        let mut value = fixture("well_known.json");
        value["community"] = community;
        serde_json::from_value::<WellKnown>(value)
            .expect("discovery document")
            .personal_notes_enabled()
    };
    assert!(!with(json!({"personal_notes_enabled": false})));
    assert!(with(json!({"personal_notes_enabled": true})));
    assert!(with(json!({"personal_notes_enabled": "false"})));
    assert!(with(json!({})));
    assert!(with(json!(null)));
}

#[test]
fn well_known_registration_policy() {
    let doc: WellKnown = parse("well_known.json", fixture("well_known.json"));
    assert_eq!(
        doc.registration(),
        RegistrationPolicy {
            mode: RegistrationMode::Open,
            admin_registration_urls_enabled: true,
            collect_date_of_birth: false,
            terms_url: None,
            privacy_url: None,
        }
    );

    let with = |registration: Value, app_public: Value, features: Value| {
        let mut value = fixture("well_known.json");
        value["registration"] = registration;
        value["app_public"] = app_public;
        value["features"] = features;
        parse::<WellKnown>("well_known.json", value).registration()
    };
    let closed = with(
        json!({"mode": "closed", "admin_registration_urls_enabled": false}),
        json!({"registration": {"collect_date_of_birth": true}}),
        json!({}),
    );
    assert_eq!(closed.mode, RegistrationMode::Closed);
    assert!(!closed.admin_registration_urls_enabled);
    assert!(closed.collect_date_of_birth);
    let approval = with(json!({"mode": "approval"}), json!(null), json!(null));
    assert_eq!(approval.mode, RegistrationMode::Approval);
    assert!(!approval.collect_date_of_birth);
    // The date of birth is asked after sign-up instead.
    let later = with(
        json!({"mode": "open"}),
        json!({"registration": {"collect_date_of_birth": true}}),
        json!({"date_of_birth_step": true}),
    );
    assert!(!later.collect_date_of_birth);
    // Odd values never fail the document: they read as the defaults (a self-hosted
    // instance's, which has no marketing site's legal pages).
    let self_hosted = json!({"self_hosted": true});
    let odd = with(
        json!({"mode": 3, "admin_registration_urls_enabled": "yes"}),
        json!({"registration": []}),
        self_hosted.clone(),
    );
    assert_eq!(odd, RegistrationPolicy::default());
    let missing = with(json!(null), json!(null), self_hosted.clone());
    assert_eq!(missing, RegistrationPolicy::default());

    // The legal links the form shows, when they are web addresses.
    let legal = with(
        json!({"mode": "open"}),
        json!({"legal": {
            "terms_url": "https://example.com/terms",
            "privacy_url": "javascript:alert(1)",
            "guidelines_url": null,
        }}),
        json!({}),
    );
    assert_eq!(
        legal.terms_url.as_deref(),
        Some("https://example.com/terms")
    );
    // Named but not a web address: dropped, not replaced (`??` takes only a missing one).
    assert_eq!(legal.privacy_url, None);

    // A hosted instance that names no legal page has its marketing site's (#1352,
    // `getRegistrationLegalConsentConfig`); a self-hosted one has none.
    let hosted = with(json!(null), json!(null), json!({"self_hosted": false}));
    assert_eq!(
        hosted.terms_url.as_deref(),
        Some("https://fluxer.forked.io/marketing/terms")
    );
    assert_eq!(
        hosted.privacy_url.as_deref(),
        Some("https://fluxer.forked.io/marketing/privacy")
    );
    // Without `features` the instance is not self-hosted either.
    let unsaid = with(
        json!(null),
        json!({"legal": {"terms_url": null}}),
        json!(null),
    );
    assert_eq!(
        unsaid.terms_url.as_deref(),
        Some("https://fluxer.forked.io/marketing/terms")
    );
    let own = with(
        json!(null),
        json!({"legal": {"privacy_url": "https://example.com/privacy"}}),
        json!({}),
    );
    assert_eq!(
        own.terms_url.as_deref(),
        Some("https://fluxer.forked.io/marketing/terms")
    );
    assert_eq!(
        own.privacy_url.as_deref(),
        Some("https://example.com/privacy")
    );
    let self_hosted = with(json!(null), json!(null), self_hosted);
    assert_eq!(self_hosted.terms_url, None);
    assert_eq!(self_hosted.privacy_url, None);
}

#[test]
fn well_known_code_version_is_a_number_on_the_wire() {
    let doc: WellKnown = parse("well_known.json", fixture("well_known.json"));
    assert_eq!(doc.api_code_version, "1");
    let Endpoints {
        api,
        gateway,
        marketing,
        gift,
        ..
    } = &doc.endpoints;
    assert_eq!(api, "https://fluxer.forked.io/api");
    // The trusted-domain list takes these two too (#578).
    assert_eq!(
        marketing.as_deref(),
        Some("https://fluxer.forked.io/marketing")
    );
    assert_eq!(gift.as_deref(), Some("https://fluxer.forked.io/gift"));
    assert!(gateway.starts_with("wss://"));
    assert_eq!(serde_json::to_value(&doc).unwrap()["api_code_version"], 1);

    // A server that sends the version as a string is accepted and written back as it came.
    let mut stringly = expected_output("well_known.json");
    stringly["api_code_version"] = json!("2026.11-fork");
    let doc: WellKnown = parse("well_known.json", stringly.clone());
    assert_eq!(doc.api_code_version, "2026.11-fork");
    assert_eq!(serde_json::to_value(&doc).unwrap(), stringly);
}

#[test]
fn explicit_nulls_mean_the_same_as_absent() {
    // The server writes `null` for many optional fields; the models must take either form.
    let channel: Channel = serde_json::from_value(json!({
        "id": "1554245914976059392",
        "type": 0,
        "guild_id": "1554245914976059000",
        "name": null,
        "topic": null,
        "icon": null,
        "owner_id": null,
        "parent_id": null,
        "last_message_id": null,
        "last_pin_timestamp": null,
        "permission_overwrites": null,
        "recipients": null,
        "nsfw": null,
        "rate_limit_per_user": null
    }))
    .unwrap();
    let bare: Channel = serde_json::from_value(json!({
        "id": "1554245914976059392",
        "type": 0,
        "guild_id": "1554245914976059000"
    }))
    .unwrap();
    assert_eq!(channel, bare);

    let mut message = fixture("message_default.json");
    for key in [
        "edited_timestamp",
        "attachments",
        "embeds",
        "reactions",
        "message_reference",
        "nonce",
    ] {
        message[key] = Value::Null;
    }
    let with_nulls: Message = parse("message_default.json", message);
    let mut message = fixture("message_default.json");
    for key in ["attachments", "embeds", "reactions", "nonce"] {
        message.as_object_mut().unwrap().remove(key);
    }
    let without: Message = parse("message_default.json", message);
    assert_eq!(with_nulls.attachments, without.attachments);
    assert_eq!(with_nulls.message_reference, None);
    assert_eq!(with_nulls.referenced_message, None);
}

#[test]
fn unknown_enum_values_do_not_break_models() {
    let channel: Channel =
        serde_json::from_value(json!({"id": "1554245914976059392", "type": 777})).unwrap();
    assert_eq!(channel.r#type, ChannelType::Unknown(777));
    assert_eq!(serde_json::to_value(&channel).unwrap()["type"], 777);

    let mut message = fixture("message_default.json");
    message["type"] = json!(4242);
    let message: Message = parse("message_default.json", message);
    assert_eq!(message.r#type, MessageType::Unknown(4242));
}

#[test]
fn malformed_models_are_errors_not_panics() {
    assert!(serde_json::from_value::<Message>(json!({"id": "not-a-snowflake"})).is_err());
    assert!(serde_json::from_value::<Guild>(json!([])).is_err());
    assert!(serde_json::from_value::<Channel>(json!({"id": "1", "type": "text"})).is_err());
    assert!(serde_json::from_value::<UserPartial>(json!(null)).is_err());
}

#[test]
fn read_state_and_presence_roundtrip() {
    let wire = json!({
        "id": "1554245914976059392",
        "mention_count": 2,
        "last_message_id": "1554245999999999999",
        "last_pin_timestamp": null,
        "version": "18446744073709551615"
    });
    let state: ReadState = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(state.mention_count, 2);
    assert_eq!(state.version, Some(u64::MAX));
    assert_eq!(serde_json::to_value(&state).unwrap(), wire);

    let never_read: ReadState = serde_json::from_value(json!({
        "id": "1554245914976059392",
        "mention_count": 0,
        "last_message_id": null,
        "last_pin_timestamp": null
    }))
    .unwrap();
    assert_eq!(never_read.last_message_id, None);
    assert_eq!(never_read.version, None);

    let user = json!({
        "id": "1554245914976059392",
        "username": "charles",
        "discriminator": "0001",
        "global_name": null,
        "avatar": null,
        "avatar_color": null,
        "flags": 0
    });
    let wire = json!({
        "guild_id": "1554245914976059000",
        "user": user,
        "status": "dnd",
        "mobile": true,
        "custom_status": {"text": "afk for lunch", "emoji_name": "🍜"}
    });
    let presence: Presence = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(presence.status, UserStatus::Dnd);
    assert!(presence.mobile);
    assert!(!presence.afk);
    assert_eq!(serde_json::to_value(&presence).unwrap(), wire);

    // The app treats a missing or null status as offline; a new status string is kept.
    let silent: Presence = serde_json::from_value(json!({"user": user, "status": null})).unwrap();
    assert_eq!(silent.status, UserStatus::Offline);
    let missing: Presence = serde_json::from_value(json!({"user": user})).unwrap();
    assert_eq!(missing.status, UserStatus::Offline);
    let odd: Presence =
        serde_json::from_value(json!({"user": user, "status": "streaming"})).unwrap();
    assert_eq!(odd.status, UserStatus::Unknown("streaming".to_owned()));
}

#[test]
fn user_settings_typed_accessors() {
    let settings: UserSettings = serde_json::from_value(json!({
        "theme": "dark",
        "locale": "en-US",
        "gif_auto_play": false,
        "guild_positions": ["1554245914976059000", "not-an-id", "1554245914976059001"],
        "something_new": {"kept": true}
    }))
    .unwrap();
    assert_eq!(settings.theme(), Theme::Dark);
    assert!(!settings.gif_auto_play());
    assert_eq!(
        settings.guild_positions(),
        [
            Snowflake(1_554_245_914_976_059_000),
            Snowflake(1_554_245_914_976_059_001)
        ]
    );
    // Untyped settings are kept as they came.
    assert_eq!(
        serde_json::to_value(&settings).unwrap()["something_new"]["kept"],
        true
    );

    // Anything else the server may send: empty answers, never a panic.
    for odd in [
        json!(null),
        json!([]),
        json!({"theme": 3, "guild_positions": "x"}),
    ] {
        let settings: UserSettings = serde_json::from_value(odd).unwrap();
        assert_eq!(settings.theme(), Theme::Dark);
        assert!(settings.guild_positions().is_empty());
        assert!(settings.gif_auto_play());
    }
}

#[test]
fn requests_serialize_as_the_server_expects() {
    assert_eq!(
        serde_json::to_value(LoginRequest {
            login: "charles@example.test".to_owned(),
            password: "hunter2".to_owned(),
        })
        .unwrap(),
        json!({"login": "charles@example.test", "password": "hunter2"})
    );
    assert_eq!(
        serde_json::to_value(MfaTotpRequest {
            code: "123456".to_owned(),
            ticket: "ticket".to_owned(),
        })
        .unwrap(),
        json!({"code": "123456", "ticket": "ticket"})
    );
    assert_eq!(
        serde_json::to_value(SendMessageRequest {
            content: "hello".to_owned(),
            nonce: "1554245914976059392".to_owned(),
            ..SendMessageRequest::default()
        })
        .unwrap(),
        json!({"content": "hello", "nonce": "1554245914976059392"})
    );
    assert_eq!(
        serde_json::to_value(EditMessageRequest {
            content: Some("edited".to_owned()),
            ..EditMessageRequest::default()
        })
        .unwrap(),
        json!({"content": "edited"})
    );

    // Only the cursors that are set are sent; ids go out as decimal strings.
    assert_eq!(
        serde_json::to_value(MessagesQuery {
            limit: 50,
            before: Some(Snowflake(1_554_245_914_976_059_392)),
            after: None,
            around: None,
        })
        .unwrap(),
        json!({"limit": 50, "before": "1554245914976059392"})
    );

    let reference = MessageReference {
        channel_id: Snowflake(1),
        message_id: Some(Snowflake(2)),
        guild_id: None,
        r#type: 0,
    };
    assert_eq!(
        serde_json::to_value(&reference).unwrap(),
        json!({"channel_id": "1", "message_id": "2", "type": 0})
    );
}

#[test]
fn recover_response_carries_the_login_answer_and_the_new_key() {
    let ok: RecoverAccountResponse = parse("recover_ok.json", fixture("recover_ok.json"));
    match &ok.login {
        LoginResponse::Ok(token) => assert_eq!(token.user.username, "charles"),
        other @ LoginResponse::Mfa { .. } => panic!("expected a session, got {other:?}"),
    }
    assert_eq!(ok.recovery_key, "RKQB-TEST-BBBB-CCCC-DDDD-EEEE-FFFF-0002");
    let mfa: RecoverAccountResponse = parse("recover_mfa.json", fixture("recover_mfa.json"));
    match &mfa.login {
        LoginResponse::Mfa { ticket, totp, .. } => {
            assert_eq!(ticket, "fixture-mfa-ticket-0001");
            assert!(totp);
        }
        other @ LoginResponse::Ok(_) => panic!("expected a challenge, got {other:?}"),
    }
    // A login answer without the key, an error body: errors, not panics.
    for odd in [
        fixture("login_ok.json"),
        json!({"code": "INVALID_FORM_BODY"}),
        json!(null),
    ] {
        assert!(serde_json::from_value::<RecoverAccountResponse>(odd).is_err());
    }
}

#[test]
fn recovery_debug_hides_keys_passwords_and_tokens() {
    let request: RecoverAccountRequest =
        parse("recover_request.json", fixture("recover_request.json"));
    let debug = format!("{request:?}");
    assert!(debug.contains("charles"), "{debug}");
    assert!(!debug.contains("RKQA"), "{debug}");
    assert!(!debug.contains("correct horse"), "{debug}");
    let ok: RecoverAccountResponse = parse("recover_ok.json", fixture("recover_ok.json"));
    let debug = format!("{ok:?}");
    assert!(!debug.contains("RKQB"), "{debug}");
    assert!(!debug.contains("flx_"), "{debug}");
    let reset: ResetPasswordRequest = parse("reset_request.json", fixture("reset_request.json"));
    let debug = format!("{reset:?}");
    assert!(!debug.contains("FixtureReset"), "{debug}");
    assert!(!debug.contains("correct horse"), "{debug}");
}

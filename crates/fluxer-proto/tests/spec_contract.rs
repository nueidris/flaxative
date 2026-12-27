//! Contract check of the hand-written REST models against the vendored OpenAPI document
//! (`crates/fluxer-proto/spec/openapi.json`, Foundation plan Task 5). Run on its own with
//! `cargo xtask spec-check`.
//!
//! The models are not generated from the document (see "OpenAPI contract" in the crate
//! README for the spike that decided so), so this test is what keeps them honest when the
//! document is re-vendored with `cargo xtask vendor-spec --from <path-or-url>`:
//!
//! - every serde field of a model is a property of its schema, or is listed in
//!   [`Contract::not_in_spec`];
//! - every `required` property of the schema is a field of the model, or is listed in
//!   [`Contract::not_modelled`];
//! - a required property that cannot be `null` is not an `Option` on the model (checked
//!   through serde: fed a `null`, the model either rejects it or still writes a value back),
//!   and a required property that can be `null` is accepted as `null`.
//!
//! Both lists must stay exact: an entry that no longer applies fails the test.

use std::collections::BTreeSet;
use std::path::PathBuf;

use fluxer_proto::ChannelType;
use fluxer_proto::errors::ApiErrorBody;
use fluxer_proto::models::{
    AckBody, ChannelInviteCreate, ConnectedAccount, FriendRequestByTag, GuildChannelCreate,
    GuildCreateRequest, InviteChannel, InviteGuild, InviteMetadata, InviteResponse,
    LeaveGroupQuery, LeaveGuildQuery, MemberVoicePatch, ReadStateAckEntry, ReadStatesAck,
    ReadStatesAckBulk, RelationshipNickname, RelationshipPut, ReportChecklist, ReportChecklistItem,
    ReportFlow, ReportNotice, ReportOption, ReportOutcome, ReportResponse, ReportScreen,
    ReportStep, ReportSubmission, UserNote,
};
use fluxer_proto::models::{
    AllowedMentions, ArchivedThreads, ArchivedThreadsQuery, AttachmentPayload, AttachmentPayloadId,
    CallEligibility, Channel, CompleteUpload, CompleteUploadsRequest, CreateGroupDmRequest,
    CrosspostSource, CrosspostSourceGuild, DefaultReaction, EditChannelRequest, EditMessageRequest,
    EditThreadRequest, EntranceSound, EntranceSoundLibrary, FollowChannelRequest, FollowedChannel,
    ForumPostMessage, ForumTag, ForumTagSetting, Guild, GuildMember, MentionParse, Message,
    MessageReferenceRequest, PinnedMessage, PinsPage, PostData, PostDataEntry, PostDataRequest,
    PresignItem, PresignRequest, PresignResponse, ProfileBadge, PurgeResult, ReactionUsersPage,
    Relationship, RenderSpoilers, Role, RtcRegion, SaveMemeRequest, SavedMessage, SearchHas,
    SearchRequest, SearchResults, SearchScope, SearchSortBy, SearchSortOrder, SendMessageRequest,
    SortOrder, SoundboardSound, SoundboardSoundList, StartForumPost, ThreadMemberSettingsPatch,
    ThreadMuteConfig, ThreadSearchQuery, ThreadSearchResults, ThreadSortBy, UserPartial, UserPatch,
    UserProfileResponse, UserSettingsPatch,
};
use fluxer_proto::models::{
    ChannelOverride, CustomStatus, MessageNotifications, MuteConfig, UserGuildSettings,
    UserGuildSettingsPatch,
};
use fluxer_proto::models::{HandoffInitiateResponse, HandoffStatusRequest, HandoffStatusResponse};
use fluxer_proto::stream::StreamPreviewUploadUrl;
use serde::de::{DeserializeOwned, Deserializer, Visitor};
use serde::{Serialize, forward_to_deserialize_any};
use serde_json::Value;

/// One hand-written model and the schema of the vendored document it mirrors.
struct Contract {
    /// Rust type name, for messages.
    model: &'static str,
    /// Key in `components.schemas`.
    schema: &'static str,
    /// The model's serde field names, as they appear on the wire.
    fields: fn() -> &'static [&'static str],
    /// JSON → model → JSON.
    roundtrip: fn(Value) -> Result<Value, String>,
    /// A valid instance: fixture file in `fixtures/rest` and a JSON pointer into it.
    fixture: (&'static str, &'static str),
    /// `required` properties of the schema the model deliberately does not carry. An entry
    /// here is protocol surface Foundation ignores.
    not_modelled: &'static [&'static str],
    /// Model fields the schema does not have (they come from the gateway, not from REST).
    not_in_spec: &'static [&'static str],
}

macro_rules! contract {
    ($model:ty => $schema:literal, fixture: ($file:literal, $pointer:literal),
     not_modelled: $not_modelled:expr, not_in_spec: $not_in_spec:expr $(,)?) => {
        Contract {
            model: stringify!($model),
            schema: $schema,
            fields: model_fields::<$model>,
            roundtrip: roundtrip::<$model>,
            fixture: ($file, $pointer),
            not_modelled: $not_modelled,
            not_in_spec: $not_in_spec,
        }
    };
}

/// The plan names the message schema `MessageResponse`; the document calls it
/// `MessageResponseSchema`. The other names match.
const CONTRACTS: &[Contract] = &[
    contract!(UserPartial => "UserPartialResponse",
        fixture: ("message_default.json", "/author"),
        // Newer than the vendored document (fluxerapp/fluxer PR 4643).
        not_modelled: &[], not_in_spec: &["mention_reply_flags"]),
    // Browser sign-in (#1534).
    contract!(HandoffInitiateResponse => "HandoffInitiateResponse",
        fixture: ("handoff_initiate.json", ""),
        not_modelled: &[], not_in_spec: &[]),
    contract!(HandoffStatusRequest => "HandoffStatusRequest",
        fixture: ("handoff_status_request.json", ""),
        not_modelled: &[], not_in_spec: &[]),
    contract!(HandoffStatusResponse => "HandoffStatusResponse",
        fixture: ("handoff_status_completed.json", ""),
        not_modelled: &[], not_in_spec: &[]),
    contract!(Guild => "GuildResponse",
        fixture: ("guild.json", ""),
        // Splash alignment, badges, mature content and disabled operations: sub-project 10
        // or not shown (server administration spec §16).
        not_modelled: &[
            "splash_card_alignment",
            "badge_ids",
            "nsfw_level",
            "nsfw",
            "content_warning_level",
            "disabled_operations",
        ],
        // Gateway state of the fork's `Guild` interface (READY / GUILD_CREATE).
        not_in_spec: &["joined_at", "unavailable"]),
    contract!(Channel => "ChannelResponse",
        fixture: ("channel_text.json", ""),
        // `THREAD_CREATE` only (`ThreadDispatch.ts:26-39`); never written.
        not_modelled: &[], not_in_spec: &["newly_created"]),
    contract!(Message => "MessageResponseSchema",
        fixture: ("message_default.json", ""),
        // Newer than the vendored document (fluxerapp/fluxer PR 1129).
        not_modelled: &[], not_in_spec: &["poll"]),
    contract!(Role => "GuildRoleResponse",
        fixture: ("role.json", ""),
        not_modelled: &[], not_in_spec: &[]),
    contract!(GuildMember => "GuildMemberResponse",
        fixture: ("member.json", ""),
        // Newer than the vendored document (fluxerapp/fluxer PR 4643).
        not_modelled: &[], not_in_spec: &["mention_reply_flags"]),
    // Voice (sub-project 2): soundboard, entrance sounds, DM calls.
    contract!(SoundboardSound => "SoundboardSoundResponse",
        fixture: ("soundboard_sound.json", ""),
        not_modelled: &[], not_in_spec: &[]),
    contract!(SoundboardSoundList => "SoundboardSoundListResponse",
        fixture: ("soundboard_sounds.json", ""),
        not_modelled: &[], not_in_spec: &[]),
    contract!(EntranceSound => "EntranceSoundResponse",
        fixture: ("entrance_sounds.json", "/sounds/0"),
        not_modelled: &[], not_in_spec: &[]),
    contract!(EntranceSoundLibrary => "EntranceSoundLibraryResponse",
        fixture: ("entrance_sounds.json", ""),
        not_modelled: &[], not_in_spec: &[]),
    contract!(RtcRegion => "RtcRegionResponse",
        fixture: ("rtc_regions.json", "/0"),
        not_modelled: &[], not_in_spec: &[]),
    contract!(CallEligibility => "CallEligibilityResponse",
        fixture: ("call_eligibility.json", ""),
        not_modelled: &[], not_in_spec: &[]),
    // The profile popout.
    contract!(UserProfileResponse => "UserProfileFullResponse",
        fixture: ("user_profile.json", ""),
        not_modelled: &[], not_in_spec: &[]),
    contract!(ProfileBadge => "ProfileBadgeResponse",
        fixture: ("user_profile.json", "/profile_badges/0"),
        not_modelled: &[], not_in_spec: &[]),
    // Text chat.
    contract!(PinsPage => "ChannelPinsResponse",
        fixture: ("pins_page.json", ""),
        not_modelled: &[], not_in_spec: &[]),
    contract!(PinnedMessage => "ChannelPinResponse",
        fixture: ("pins_page.json", "/items/0"),
        not_modelled: &[], not_in_spec: &[]),
    contract!(ReactionUsersPage => "ReactionUsersPageResponse",
        fixture: ("reaction_users.json", ""),
        not_modelled: &[], not_in_spec: &[]),
    contract!(SavedMessage => "SavedMessageEntryResponse",
        fixture: ("saved_messages.json", "/0"),
        not_modelled: &[], not_in_spec: &[]),
    contract!(SearchResults => "MessageSearchResultsResponse",
        fixture: ("search_results.json", ""),
        not_modelled: &[], not_in_spec: &[]),
    // Channel types (spec §18.3).
    contract!(Channel => "ChannelResponse",
        fixture: ("channel_forum.json", ""),
        not_modelled: &[], not_in_spec: &["newly_created"]),
    contract!(Channel => "ThreadChannelResponse",
        fixture: ("thread_private.json", ""),
        not_modelled: &[], not_in_spec: &["newly_created"]),
    contract!(ForumTag => "ForumTagResponse",
        fixture: ("channel_forum.json", "/available_tags/0"),
        not_modelled: &[], not_in_spec: &[]),
    contract!(DefaultReaction => "DefaultReactionEmojiResponse",
        fixture: ("channel_forum.json", "/default_reaction_emoji"),
        not_modelled: &[], not_in_spec: &[]),
    contract!(ThreadSearchResults => "ThreadSearchResponse",
        fixture: ("thread_search.json", ""),
        not_modelled: &[], not_in_spec: &[]),
    contract!(PostData => "ThreadPostDataResponse",
        fixture: ("post_data.json", ""),
        not_modelled: &[], not_in_spec: &[]),
    contract!(PostDataEntry => "ThreadPostDataEntryResponse",
        fixture: ("post_data.json", "/threads/1569950000000000202"),
        not_modelled: &[], not_in_spec: &[]),
    contract!(ArchivedThreads => "ArchivedThreadsResponse",
        fixture: ("archived_threads.json", ""),
        not_modelled: &[], not_in_spec: &[]),
    contract!(FollowedChannel => "FollowedChannelResponse",
        fixture: ("followed_channel.json", ""),
        not_modelled: &[], not_in_spec: &[]),
    contract!(CrosspostSource => "CrosspostSourceResponse",
        fixture: ("crosspost_source.json", ""),
        not_modelled: &[], not_in_spec: &[]),
    contract!(CrosspostSourceGuild => "CrosspostSourceGuildResponse",
        fixture: ("crosspost_source.json", "/guild"),
        // Custom community badges: the crosspost header draws none.
        not_modelled: &["badge_ids"], not_in_spec: &[]),
    contract!(PurgeResult => "MessagePurgeResponse",
        fixture: ("purge_notes.json", ""),
        not_modelled: &[], not_in_spec: &[]),
    // Daily use.
    contract!(ApiErrorBody => "Error",
        fixture: ("invite_unknown.json", ""),
        not_modelled: &[], not_in_spec: &[]),
    contract!(InviteGuild => "GuildPartialResponse",
        fixture: ("invite_guild.json", "/guild"),
        // The invite card draws no badges and centres the card.
        not_modelled: &["splash_card_alignment", "badge_ids"], not_in_spec: &[]),
    contract!(InviteChannel => "ChannelPartialResponse",
        fixture: ("invite_guild.json", "/channel"),
        // Reserved for a group DM icon; the server's partial channel has none today.
        not_modelled: &[], not_in_spec: &["icon"]),
    contract!(ReportFlow => "ReportFlowResponse",
        fixture: ("report_flow_message.json", ""),
        not_modelled: &[], not_in_spec: &[]),
    contract!(ReportScreen => "ReportFlowScreen",
        fixture: ("report_flow_message.json", "/screens/0"),
        not_modelled: &[], not_in_spec: &[]),
    contract!(ReportOption => "ReportFlowOption",
        fixture: ("report_flow_message.json", "/screens/0/options/0"),
        not_modelled: &[], not_in_spec: &[]),
    contract!(ReportOutcome => "ReportFlowOutcome",
        fixture: ("report_flow_message.json", "/screens/0/options/0/outcome"),
        not_modelled: &[], not_in_spec: &[]),
    contract!(ReportChecklist => "ReportFlowChecklist",
        fixture: ("report_flow_message.json", "/screens/1/checklist"),
        not_modelled: &[], not_in_spec: &[]),
    contract!(ReportChecklistItem => "ReportFlowChecklistItem",
        fixture: ("report_flow_message.json", "/screens/1/checklist/items/0"),
        not_modelled: &[], not_in_spec: &[]),
    contract!(ReportNotice => "ReportFlowNotice",
        fixture: ("report_flow_message.json", "/notices/0"),
        not_modelled: &[], not_in_spec: &[]),
    contract!(ConnectedAccount => "ConnectionResponse",
        fixture: ("profile_connections.json", "/connected_accounts/0"),
        // OAuth provider connections and account links, newer than the profile card's model.
        not_modelled: &["provider_id", "url"], not_in_spec: &[]),
    contract!(UserProfileResponse => "UserProfileFullResponse",
        fixture: ("profile_connections.json", ""),
        not_modelled: &[], not_in_spec: &[]),
];

#[test]
fn hand_written_models_match_spec_schemas() {
    let spec = load_spec();
    let mut problems = Vec::new();
    for contract in CONTRACTS {
        check(&spec, contract, &mut problems);
    }
    assert!(
        problems.is_empty(),
        "the hand-written models disagree with spec/openapi.json:\n  {}",
        problems.join("\n  ")
    );
}

/// The stream preview upload URL has no `Serialize` (the URL is a credential), so it cannot be
/// one of [`CONTRACTS`]: its fields are checked against the schema here, both ways, and the
/// fixture must parse.
#[test]
fn stream_preview_upload_url_matches_spec() {
    let spec = load_spec();
    let definition = &spec["components"]["schemas"]["StreamPreviewUploadUrlResponseSchema"];
    let properties: BTreeSet<&str> = definition["properties"]
        .as_object()
        .expect("schema properties")
        .keys()
        .map(String::as_str)
        .collect();
    let required: BTreeSet<&str> = definition["required"]
        .as_array()
        .expect("schema required")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let fields: BTreeSet<&str> = model_fields::<StreamPreviewUploadUrl>()
        .iter()
        .copied()
        .collect();
    assert_eq!(fields, properties, "fields vs schema properties");
    assert_eq!(fields, required, "every property is required");

    let instance = fixture(("stream_preview_upload_url.json", ""));
    serde_json::from_value::<StreamPreviewUploadUrl>(instance.clone()).expect("fixture parses");
    for name in &required {
        let mut with_null = instance.clone();
        with_null[*name] = Value::Null;
        assert!(
            serde_json::from_value::<StreamPreviewUploadUrl>(with_null).is_err(),
            "{name} is required and never null"
        );
    }
}

/// A relationship's `user` is required in `RelationshipResponse`, but `READY` sends the same
/// object without it (the gateway strips it, `session_ready_collect.erl`), so the model holds an
/// `Option` and cannot be one of [`CONTRACTS`]. Its fields are checked against the schema here.
#[test]
fn relationship_matches_spec() {
    let spec = load_spec();
    let definition = &spec["components"]["schemas"]["RelationshipResponse"];
    let properties = schema_properties(definition);
    let fields: BTreeSet<&str> = model_fields::<Relationship>().iter().copied().collect();
    let stray: Vec<_> = fields.difference(&properties).collect();
    assert!(stray.is_empty(), "not in RelationshipResponse: {stray:?}");
    let required: BTreeSet<&str> = definition["required"]
        .as_array()
        .expect("required")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    // Daily use models the voice-activity sharing flags too: nothing required is left out.
    let missing: Vec<_> = required.difference(&fields).collect();
    assert!(missing.is_empty(), "required and not modelled: {missing:?}");
    let instance = fixture(("relationships.json", "/0"));
    serde_json::from_value::<Relationship>(instance).expect("fixture parses");
}

/// The presigned upload answer has no `Serialize` (its URLs are credentials): its fields are
/// checked against both item schemas here.
#[test]
fn presigned_upload_response_matches_spec() {
    let spec = load_spec();
    let schemas = &spec["components"]["schemas"];
    let single = schema_properties(&schemas["SinglepartPresignedAttachmentUploadResponseItem"]);
    let multi = schema_properties(&schemas["MultipartPresignedAttachmentUploadResponseItem"]);
    for name in ["id", "upload_filename", "upload_mode", "upload_url"] {
        assert!(single.contains(name), "singlepart has no {name}");
    }
    for name in [
        "id",
        "upload_filename",
        "upload_mode",
        "upload_id",
        "part_size",
        "parts",
    ] {
        assert!(multi.contains(name), "multipart has no {name}");
    }
    let response: PresignResponse =
        serde_json::from_value(fixture(("presigned_uploads.json", ""))).expect("fixture parses");
    assert_eq!(response.attachments.len(), 2);
}

/// Every request body the client sends, fully populated, uses only properties of the request
/// schema the server validates it with; nested objects are checked against their own schemas.
#[test]
fn spec_contract_new_request_types() {
    let spec = load_spec();
    let id = |n: u64| fluxer_proto::Snowflake(n);
    let payload = AttachmentPayload {
        id: AttachmentPayloadId::Index(0),
        filename: "a.png".to_owned(),
        upload_filename: Some("k".to_owned()),
        file_size: Some(1),
        content_type: Some("image/png".to_owned()),
        title: Some("a.png".to_owned()),
        description: Some("alt".to_owned()),
        flags: 8,
        duration: Some(3),
        waveform: Some("AAECAw==".to_owned()),
    };
    let reference = MessageReferenceRequest {
        message_id: id(1),
        channel_id: id(2),
        guild_id: Some(id(3)),
        r#type: 1,
        attachment_ids: Vec::new(),
        embed_indices: Vec::new(),
    };
    let mentions = AllowedMentions {
        parse: vec![MentionParse::Users],
        users: vec![id(4)],
        roles: vec![id(5)],
        replied_user: true,
    };
    let send = SendMessageRequest {
        content: "c".to_owned(),
        nonce: "n".to_owned(),
        message_reference: Some(reference.clone()),
        allowed_mentions: Some(mentions.clone()),
        flags: Some(4),
        attachments: vec![payload.clone()],
        sticker_ids: vec![id(6)],
        favorite_meme_id: Some(id(7)),
        tts: true,
        // The spec copy has no polls; `chat_requests.rs` checks this one.
        poll: None,
    };
    let edit = EditMessageRequest {
        content: Some("c".to_owned()),
        flags: Some(4),
        attachments: Some(vec![payload.clone()]),
        allowed_mentions: Some(mentions.clone()),
    };
    let presign = PresignRequest {
        attachments: vec![PresignItem {
            id: 0,
            filename: "a".to_owned(),
            file_size: 1,
            content_type: "image/png".to_owned(),
        }],
    };
    let complete = CompleteUploadsRequest {
        uploads: vec![CompleteUpload {
            upload_filename: "k".to_owned(),
            upload_id: "u".to_owned(),
        }],
    };
    let search = SearchRequest {
        hits_per_page: Some(25),
        page: Some(1),
        max_id: Some(id(1)),
        min_id: Some(id(1)),
        content: Some("c".to_owned()),
        contents: vec!["c".to_owned()],
        exact_phrases: vec!["c d".to_owned()],
        channel_id: vec![id(1)],
        exclude_channel_id: vec![id(1)],
        author_type: vec!["user".to_owned()],
        exclude_author_type: vec!["bot".to_owned()],
        author_id: vec![id(1)],
        exclude_author_id: vec![id(1)],
        mentions: vec![id(1)],
        exclude_mentions: vec![id(1)],
        mention_everyone: Some(true),
        pinned: Some(true),
        has: vec![SearchHas::Image],
        exclude_has: vec![SearchHas::Poll],
        embed_type: vec!["image".to_owned()],
        exclude_embed_type: vec!["video".to_owned()],
        embed_provider: vec!["YouTube".to_owned()],
        exclude_embed_provider: vec!["Tenor".to_owned()],
        link_hostname: vec!["example.com".to_owned()],
        exclude_link_hostname: vec!["example.org".to_owned()],
        attachment_filename: vec!["a.png".to_owned()],
        exclude_attachment_filename: vec!["b.png".to_owned()],
        attachment_extension: vec!["png".to_owned()],
        exclude_attachment_extension: vec!["gif".to_owned()],
        sort_by: Some(SearchSortBy::Timestamp),
        sort_order: Some(SearchSortOrder::Desc),
        include_nsfw: Some(false),
        scope: Some(SearchScope::Current),
        context_channel_id: Some(id(1)),
        context_guild_id: Some(id(1)),
        channel_ids: vec![id(1)],
    };
    let patch = UserSettingsPatch {
        inline_attachment_media: Some(true),
        inline_embed_media: Some(true),
        gif_auto_play: Some(true),
        render_embeds: Some(true),
        render_reactions: Some(true),
        animate_emoji: Some(true),
        animate_stickers: Some(0),
        render_spoilers: Some(RenderSpoilers::OnClick),
        message_display_compact: Some(false),
        synced_preferences: Some(Some(String::new())),
        synced_preferences_base_hash: Some("0".repeat(64)),
        status: Some(fluxer_proto::UserStatus::Dnd),
        status_resets_at: Some(Some("2026-11-14T19:00:00Z".parse().expect("timestamp"))),
        status_resets_to: Some(Some(fluxer_proto::UserStatus::Online)),
        custom_status: Some(Some(CustomStatus {
            text: Some("t".to_owned()),
            expires_at: Some("2026-11-15T18:00:00Z".parse().expect("timestamp")),
            emoji_id: Some(id(1)),
            emoji_name: None,
            emoji_animated: false,
        })),
        trusted_domains: Some(vec!["example.com".to_owned()]),
        default_hide_muted_channels: Some(true),
        afk_timeout: Some(600),
        theme: Some(fluxer_proto::Theme::Coal),
        time_format: Some(fluxer_proto::TimeFormat::TwelveHour),
        timestamp_format: Some(fluxer_proto::TimestampFormat::Iso8601),
        developer_mode: Some(true),
        profile_privacy: Some(fluxer_proto::ProfilePrivacy::FriendsOnly),
        friend_source_flags: Some(fluxer_proto::FriendSourceFlags::MUTUAL_FRIENDS),
        incoming_call_flags: Some(fluxer_proto::IncomingCallFlags::FRIENDS_ONLY),
        group_dm_add_permission_flags: Some(fluxer_proto::GroupDmAddFlags::FRIENDS_ONLY),
        default_guilds_restricted: Some(true),
        bot_default_guilds_restricted: Some(false),
        restricted_guilds: Some(vec![id(1)]),
        bot_restricted_guilds: Some(vec![id(2)]),
    };

    let mut problems = Vec::new();
    let mut check = |model: &str, schema: &Value, value: Value| {
        let properties = schema_properties(schema);
        assert!(!properties.is_empty(), "{model}: schema has no properties");
        let Value::Object(map) = value else {
            panic!("{model} does not serialize to an object")
        };
        for key in map.keys() {
            if !properties.contains(key.as_str()) {
                problems.push(format!("{model}.{key} is not a request property"));
            }
        }
    };
    let schemas = &spec["components"]["schemas"];
    let to = |value: &dyn erased::Ser| value.to_json();
    check(
        "SendMessageRequest",
        &schemas["MessageRequestSchema"],
        to(&send),
    );
    check(
        "EditMessageRequest",
        &schemas["MessageUpdateRequestSchema"],
        to(&edit),
    );
    check(
        "MessageReferenceRequest",
        &schemas["MessageReferenceRequest"],
        to(&reference),
    );
    check(
        "AllowedMentions",
        &schemas["AllowedMentionsRequest"],
        to(&mentions),
    );
    check(
        "AttachmentPayload (presigned)",
        &schemas["ClientUploadedAttachmentRequest"],
        to(&payload),
    );
    let multipart = AttachmentPayload {
        upload_filename: None,
        file_size: None,
        ..payload.clone()
    };
    check(
        "AttachmentPayload (multipart)",
        &schemas["ClientAttachmentRequest"],
        to(&multipart),
    );
    check(
        "PresignRequest",
        &schemas["PresignedAttachmentUploadRequest"],
        to(&presign),
    );
    check(
        "PresignItem",
        &schemas["PresignedAttachmentUploadRequestItem"],
        to(&presign.attachments[0]),
    );
    check(
        "CompleteUploadsRequest",
        &schemas["CompleteMultipartAttachmentUploadRequest"],
        to(&complete),
    );
    check(
        "CompleteUpload",
        &schemas["CompleteMultipartAttachmentUploadItem"],
        to(&complete.uploads[0]),
    );
    check(
        "SearchRequest",
        &schemas["GlobalSearchMessagesRequest"],
        to(&search),
    );
    check(
        "CreateGroupDmRequest",
        &schemas["CreatePrivateChannelRequest"],
        to(&CreateGroupDmRequest {
            recipients: vec![id(1)],
        }),
    );
    // The group DM branch of the channel update union.
    let group_dm_branch = schemas["ChannelUpdateRequestBody"]["anyOf"]
        .as_array()
        .expect("anyOf")
        .iter()
        .find(|branch| {
            branch["properties"]["name"]["description"]
                .as_str()
                .is_some_and(|text| text.contains("group DM"))
        })
        .expect("group DM branch");
    check(
        "EditChannelRequest",
        group_dm_branch,
        to(&EditChannelRequest {
            name: Some("g".to_owned()),
            icon: Some(Some("data:image/png;base64,AA==".to_owned())),
        }),
    );
    // `timestamp_format` is in the document since the re-vendor at the member cosmetics
    // branch (Member cosmetics 16).
    let patch_json = to(&patch);
    check(
        "UserSettingsPatch",
        &schemas["UserSettingsUpdateRequest"],
        patch_json,
    );
    check(
        "UserPatch",
        &schemas["UserUpdateWithVerificationRequest"],
        to(&UserPatch {
            mention_flags: Some(2),
            ..UserPatch::default()
        }),
    );
    // Every member of the profile patch, set (Profile Task 1).
    check(
        "UserPatch (profile)",
        &schemas["UserUpdateWithVerificationRequest"],
        to(&UserPatch {
            mention_flags: Some(2),
            username: Some("new_name".to_owned()),
            discriminator: Some("0042".to_owned()),
            global_name: Some(Some("Name".to_owned())),
            pronouns: Some(Some("they/them".to_owned())),
            bio: Some(Some("bio".to_owned())),
            avatar: Some(Some("data:image/png;base64,AA==".to_owned())),
            banner: Some(Some("data:image/png;base64,AA==".to_owned())),
            accent_color: Some(Some(0x0046_41D9)),
            timezone: Some(Some("Europe/Paris".to_owned())),
            timezone_privacy_flags: Some(3),
            hidden_profile_badges: Some(vec!["staff".to_owned()]),
            premium_badge_masked: Some(true),
            premium_badge_timestamp_hidden: Some(true),
            operator_pass_badge_timestamp_hidden: Some(true),
            operator_pass_badge_count_hidden: Some(true),
        }),
    );
    // The badge preview's request (#1095).
    check(
        "ProfileBadgePreviewRequest",
        &schemas["ProfileBadgePreviewRequest"],
        to(&fluxer_proto::models::ProfileBadgePreviewRequest {
            hidden_profile_badges: vec!["premium".to_owned()],
            premium_badge_masked: true,
            ..Default::default()
        }),
    );
    // And every removable member, removed.
    check(
        "UserPatch (profile, null)",
        &schemas["UserUpdateWithVerificationRequest"],
        to(&UserPatch {
            global_name: Some(None),
            pronouns: Some(None),
            bio: Some(None),
            avatar: Some(None),
            banner: Some(None),
            accent_color: Some(None),
            timezone: Some(None),
            ..UserPatch::default()
        }),
    );
    check(
        "SaveMemeRequest",
        &schemas["CreateFavoriteMemeBodySchema"],
        to(&SaveMemeRequest {
            name: "m".to_owned(),
            alt_text: Some("a".to_owned()),
            tags: vec!["t".to_owned()],
            attachment_id: Some(id(1)),
            embed_index: Some(0),
        }),
    );
    assert!(problems.is_empty(), "{}", problems.join("\n"));

    // And every property the full send carries was really written.
    assert_eq!(to(&send).as_object().map(serde_json::Map::len), Some(9));
}

/// The channel-type requests (spec §18.3), fully populated, use only properties of the schema
/// the server validates them with, and the query strings only parameters of their operation.
#[test]
fn spec_contract_channel_type_requests() {
    let spec = load_spec();
    let schemas = &spec["components"]["schemas"];
    let id = fluxer_proto::Snowflake;
    let payload = AttachmentPayload {
        id: AttachmentPayloadId::Index(0),
        filename: "a.png".to_owned(),
        upload_filename: Some("k".to_owned()),
        file_size: Some(1),
        content_type: Some("image/png".to_owned()),
        title: Some("a.png".to_owned()),
        description: Some("alt".to_owned()),
        flags: 8,
        duration: None,
        waveform: None,
    };
    let post = StartForumPost {
        name: "n".to_owned(),
        auto_archive_duration: Some(4320),
        rate_limit_per_user: Some(5),
        applied_tags: vec![id(1)],
        message: ForumPostMessage {
            content: "c".to_owned(),
            flags: Some(4),
            attachments: vec![payload],
            sticker_ids: vec![id(2)],
        },
    };
    let edit = EditThreadRequest {
        name: Some("n".to_owned()),
        archived: Some(true),
        locked: Some(true),
        invitable: Some(true),
        auto_archive_duration: Some(60),
        rate_limit_per_user: Some(5),
        applied_tags: Some(vec![id(1)]),
        flags: Some(2),
    };
    let settings = ThreadMemberSettingsPatch {
        flags: Some(2),
        muted: Some(true),
        mute_config: Some(Some(ThreadMuteConfig {
            end_time: None,
            selected_time_window: 3600,
        })),
    };

    let mut problems = Vec::new();
    let mut check = |model: &str, properties: &BTreeSet<&str>, value: Value| {
        assert!(!properties.is_empty(), "{model}: schema has no properties");
        let Value::Object(map) = value else {
            panic!("{model} does not serialize to an object")
        };
        for key in map.keys() {
            if !properties.contains(key.as_str()) {
                problems.push(format!("{model}.{key} is not a request property"));
            }
        }
    };
    let to = |value: &dyn erased::Ser| value.to_json();
    check(
        "StartForumPost",
        &schema_properties(&schemas["StartForumThreadRequest"]),
        to(&post),
    );
    check(
        "ForumPostMessage",
        &schema_properties(&schemas["ForumThreadMessageRequest"]),
        to(&post.message),
    );
    // Public and private thread edits share the type; each field is in one of the bodies.
    let thread_bodies: BTreeSet<&str> =
        schema_properties(&schemas["ChannelUpdatePublicThreadRequestBody"])
            .union(&schema_properties(
                &schemas["ChannelUpdatePrivateThreadRequestBody"],
            ))
            .copied()
            .collect();
    check("EditThreadRequest", &thread_bodies, to(&edit));
    check(
        "ThreadMemberSettingsPatch",
        &schema_properties(&schemas["ThreadMemberSettingsRequest"]),
        to(&settings),
    );
    check(
        "FollowChannelRequest",
        &schema_properties(&schemas["ChannelFollowRequest"]),
        to(&FollowChannelRequest {
            webhook_channel_id: id(1),
        }),
    );
    check(
        "PostDataRequest",
        &schema_properties(&schemas["ThreadPostDataRequest"]),
        to(&PostDataRequest {
            thread_ids: vec![id(1)],
        }),
    );

    // Query strings against the operations' parameters.
    let query_parameters = |operation: &str| -> BTreeSet<String> {
        spec["paths"]
            .as_object()
            .expect("paths")
            .values()
            .flat_map(|item| item.as_object().into_iter().flat_map(|ops| ops.values()))
            .find(|op| op["operationId"] == operation)
            .unwrap_or_else(|| panic!("no operation {operation}"))["parameters"]
            .as_array()
            .expect("parameters")
            .iter()
            .filter(|parameter| parameter["in"] == "query")
            .filter_map(|parameter| parameter["name"].as_str().map(str::to_owned))
            .collect()
    };
    let search = ThreadSearchQuery {
        name: Some("n".to_owned()),
        tags: vec![id(1), id(2)],
        tag_setting: ForumTagSetting::MatchAll,
        archived: Some(true),
        sort_by: ThreadSortBy::Relevance,
        sort_order: SortOrder::Asc,
        limit: 10,
        offset: 10,
    };
    let search_parameters = query_parameters("search_threads");
    for (key, _) in search.to_query() {
        if !search_parameters.contains(key) {
            problems.push(format!("ThreadSearchQuery: `{key}` is not a parameter"));
        }
    }
    let archived = ArchivedThreadsQuery {
        before: Some("2026-11-08T10:00:00.000Z".parse().expect("timestamp")),
        limit: 25,
    };
    let archived_parameters = query_parameters("list_public_archived_threads");
    for (key, _) in archived.to_query() {
        if !archived_parameters.contains(key) {
            problems.push(format!("ArchivedThreadsQuery: `{key}` is not a parameter"));
        }
    }
    // The enums' wire strings are the schema's.
    let enum_values = |name: &str| -> Vec<String> {
        schemas[name]["enum"]
            .as_array()
            .unwrap_or_else(|| panic!("{name} has no enum"))
            .iter()
            .filter_map(|value| value.as_str().map(str::to_owned))
            .collect()
    };
    assert_eq!(
        enum_values("ThreadSearchSortBySchema"),
        [
            ThreadSortBy::LastMessageTime,
            ThreadSortBy::ArchiveTime,
            ThreadSortBy::Relevance,
            ThreadSortBy::CreationTime,
        ]
        .map(|sort| sort.as_str().to_owned())
    );
    assert_eq!(
        enum_values("ThreadSearchSortOrderSchema"),
        [SortOrder::Asc, SortOrder::Desc].map(|order| order.as_str().to_owned())
    );
    assert_eq!(
        enum_values("ForumTagSettingSchema"),
        [ForumTagSetting::MatchSome, ForumTagSetting::MatchAll]
            .map(|setting| setting.as_str().to_owned())
    );
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// The entrance-sound library requests (Text chat 55) write exactly the properties of their
/// request schemas, every required one included; a cleared selection writes `sound_id: null`,
/// which the schema allows, and every scope id matches the schema's pattern.
#[test]
fn spec_contract_entrance_requests() {
    use fluxer_proto::models::soundboard::{
        EntranceSoundRenameRequest, EntranceSoundScope, EntranceSoundSelectionRequest,
        EntranceSoundUploadRequest,
    };

    let spec = load_spec();
    let schemas = &spec["components"]["schemas"];
    let required = |schema: &Value| -> BTreeSet<String> {
        schema["required"]
            .as_array()
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut problems = Vec::new();
    let mut check = |model: &str, schema: &Value, value: &Value| {
        let properties = schema_properties(schema);
        assert!(!properties.is_empty(), "{model}: schema has no properties");
        let map = value.as_object().expect("an object");
        for key in map.keys() {
            if !properties.contains(key.as_str()) {
                problems.push(format!("{model}.{key} is not a request property"));
            }
        }
        for key in required(schema) {
            if !map.contains_key(&key) {
                problems.push(format!("{model} does not write required {key}"));
            }
        }
    };

    let upload = serde_json::to_value(EntranceSoundUploadRequest {
        name: "Door".to_owned(),
        audio: "AAAA".to_owned(),
    })
    .expect("serializes");
    check(
        "EntranceSoundUploadRequest",
        &schemas["EntranceSoundUploadRequest"],
        &upload,
    );
    let rename = serde_json::to_value(EntranceSoundRenameRequest {
        name: "Door".to_owned(),
    })
    .expect("serializes");
    check(
        "EntranceSoundRenameRequest",
        &schemas["EntranceSoundRenameRequest"],
        &rename,
    );
    let selection_schema = &schemas["EntranceSoundSelectionRequest"];
    let clear = serde_json::to_value(EntranceSoundSelectionRequest {
        scope_id: "dms".to_owned(),
        sound_id: None,
    })
    .expect("serializes");
    check("EntranceSoundSelectionRequest", selection_schema, &clear);
    assert_eq!(clear["sound_id"], Value::Null);
    assert!(
        is_nullable(&spec, &selection_schema["properties"]["sound_id"]),
        "the schema must accept a null sound_id"
    );
    assert!(problems.is_empty(), "{}", problems.join("\n"));

    // `^(global|guilds|dms|guild:\d{1,20})$`, max 32 characters.
    let pattern = selection_schema["properties"]["scope_id"]["pattern"]
        .as_str()
        .expect("pattern");
    assert_eq!(pattern, "^(global|guilds|dms|guild:\\d{1,20})$");
    let max = selection_schema["properties"]["scope_id"]["maxLength"]
        .as_u64()
        .expect("maxLength");
    for scope in [
        EntranceSoundScope::Global,
        EntranceSoundScope::Guilds,
        EntranceSoundScope::Dms,
        EntranceSoundScope::Guild(fluxer_proto::Snowflake(u64::MAX)),
        EntranceSoundScope::Guild(fluxer_proto::Snowflake(1)),
    ] {
        let id = scope.id();
        let fixed = matches!(id.as_str(), "global" | "guilds" | "dms");
        let guild = id.strip_prefix("guild:").is_some_and(|digits| {
            (1..=20).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit())
        });
        assert!(fixed || guild, "{id} does not match {pattern}");
        assert!(id.len() as u64 <= max, "{id} is longer than {max}");
    }
}

/// Object-safe `Serialize` for the check above.
mod erased {
    pub trait Ser {
        fn to_json(&self) -> serde_json::Value;
    }

    impl<T: serde::Serialize> Ser for T {
        fn to_json(&self) -> serde_json::Value {
            serde_json::to_value(self).expect("serializes")
        }
    }
}

/// The notification-settings and custom-status types of Daily use (spec §5), fully populated,
/// write only properties of the schema they mirror, and the response types write every
/// property the schema requires.
#[test]
fn spec_contract_new_types() {
    let spec = load_spec();
    let schemas = &spec["components"]["schemas"];
    let id = |n: u64| fluxer_proto::Snowflake(n);
    let mute = MuteConfig {
        end_time: Some("2026-11-14T19:00:00Z".parse().expect("timestamp")),
        selected_time_window: 3_600_000,
    };
    let channel_override = ChannelOverride {
        collapsed: true,
        message_notifications: MessageNotifications::OnlyMentions,
        muted: true,
        mute_config: Some(mute),
        unread_badges: Some(MessageNotifications::AllMessages),
        flags: Some(1 << 13),
    };
    let settings = UserGuildSettings {
        guild_id: Some(id(1)),
        channel_overrides: [(id(2), channel_override.clone())].into(),
        mute_config: Some(mute),
        unread_badges: Some(MessageNotifications::NoMessages),
        version: Some(3),
        ..UserGuildSettings::default()
    };
    let patch = UserGuildSettingsPatch {
        message_notifications: Some(MessageNotifications::NoMessages),
        muted: Some(true),
        mute_config: Some(Some(mute)),
        mobile_push: Some(true),
        suppress_everyone: Some(true),
        suppress_roles: Some(true),
        hide_muted_channels: Some(true),
        channel_overrides: Some(Some([(id(2), channel_override.clone())].into())),
    };
    let status = CustomStatus {
        text: Some("t".to_owned()),
        expires_at: Some("2026-11-15T18:00:00Z".parse().expect("timestamp")),
        emoji_id: Some(id(4)),
        emoji_name: Some("🍜".to_owned()),
        emoji_animated: true,
    };

    let response_override = &schemas["UserGuildSettingsResponse"]["properties"]["channel_overrides"]
        ["anyOf"][0]["additionalProperties"];
    let request_override = &schemas["UserGuildSettingsUpdateRequest"]["properties"]["channel_overrides"]
        ["anyOf"][0]["additionalProperties"];
    let response_mute = &response_override["properties"]["mute_config"]["anyOf"][0];
    let mut problems = Vec::new();
    let mut check = |model: &str, schema: &Value, value: Value, required: bool| {
        let properties = schema_properties(schema);
        assert!(!properties.is_empty(), "{model}: schema has no properties");
        let Value::Object(map) = value else {
            panic!("{model} does not serialize to an object")
        };
        for key in map.keys() {
            if !properties.contains(key.as_str()) {
                problems.push(format!("{model}.{key} is not a property"));
            }
        }
        if required {
            for name in schema["required"].as_array().into_iter().flatten() {
                let name = name.as_str().unwrap_or_default();
                if !map.contains_key(name) {
                    problems.push(format!("{model} does not write required `{name}`"));
                }
            }
        }
    };
    let json = |value: &dyn erased::Ser| value.to_json();
    check(
        "UserGuildSettings",
        &schemas["UserGuildSettingsResponse"],
        json(&settings),
        true,
    );
    check(
        "ChannelOverride (response)",
        response_override,
        json(&channel_override),
        true,
    );
    check(
        "ChannelOverride (request)",
        request_override,
        json(&channel_override),
        true,
    );
    check("MuteConfig", response_mute, json(&mute), true);
    check(
        "UserGuildSettingsPatch",
        &schemas["UserGuildSettingsUpdateRequest"],
        json(&patch),
        false,
    );
    check(
        "CustomStatus (response)",
        &schemas["CustomStatusResponse"],
        json(&status),
        true,
    );
    let request_status = CustomStatus {
        emoji_animated: false,
        ..status
    };
    check(
        "CustomStatus (request)",
        &schemas["CustomStatusPayload"],
        json(&request_status),
        false,
    );
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    assert_eq!(json(&patch).as_object().map(serde_json::Map::len), Some(8));

    // The fixtures are instances of the response schemas: every required property is there.
    for (file, schema) in [
        ("user_guild_settings.json", "UserGuildSettingsResponse"),
        ("user_guild_settings_me.json", "UserGuildSettingsResponse"),
        ("user_settings_status.json", "UserSettingsResponse"),
    ] {
        let instance = fixture((file, ""));
        for name in schemas[schema]["required"].as_array().into_iter().flatten() {
            let name = name.as_str().unwrap_or_default();
            assert!(
                instance.get(name).is_some(),
                "{file} lacks required `{name}`"
            );
        }
    }
}

/// Daily use (Task 2): the request bodies, fully populated, write only properties of the
/// schema the server validates them with, every required one included; the invite answer
/// (a union in the document) reads only properties of its two branches; the leave queries use
/// only parameters of their operations.
#[test]
fn spec_contract_daily_use_types() {
    let spec = load_spec();
    let schemas = &spec["components"]["schemas"];
    let id = fluxer_proto::Snowflake;
    let mut problems = Vec::new();
    let mut check = |model: &str, schema: &Value, value: Value| {
        let properties = schema_properties(schema);
        assert!(!properties.is_empty(), "{model}: schema has no properties");
        let Value::Object(map) = value else {
            panic!("{model} does not serialize to an object")
        };
        for key in map.keys() {
            if !properties.contains(key.as_str()) {
                problems.push(format!("{model}.{key} is not a request property"));
            }
        }
        for required in schema["required"].as_array().into_iter().flatten() {
            let required = required.as_str().expect("name");
            if !map.contains_key(required) {
                problems.push(format!("{model} does not write required `{required}`"));
            }
        }
    };
    let to = |value: &dyn erased::Ser| value.to_json();
    check(
        "FriendRequestByTag",
        &schemas["FriendRequestByTagRequest"],
        to(&FriendRequestByTag {
            username: "bob".to_owned(),
            discriminator: "0042".to_owned(),
        }),
    );
    check(
        "RelationshipPut",
        &schemas["RelationshipTypePutRequest"],
        to(&RelationshipPut::block()),
    );
    check(
        "RelationshipNickname",
        &schemas["RelationshipNicknameUpdateRequest"],
        to(&RelationshipNickname { nickname: None }),
    );
    check(
        "ChannelInviteCreate",
        &schemas["ChannelInviteCreateRequest"],
        to(&ChannelInviteCreate {
            unique: true,
            ..ChannelInviteCreate::default()
        }),
    );
    check(
        "GuildCreateRequest",
        &schemas["GuildCreateRequest"],
        to(&GuildCreateRequest {
            name: "g".to_owned(),
            icon: Some("data:image/png;base64,AA==".to_owned()),
            template: None,
        }),
    );
    // A community from a template (#1533): every field the client can send, at each level.
    let template = fluxer_proto::models::TemplateSerializedGuild {
        name: "Study Group".to_owned(),
        description: Some("d".to_owned()),
        verification_level: Some(1),
        default_message_notifications: Some(1),
        explicit_content_filter: Some(2),
        system_channel_id: Some("2".to_owned()),
        afk_timeout: Some(300),
        system_channel_flags: Some(1),
        roles: vec![fluxer_proto::models::TemplateRole {
            id: "1".to_owned(),
            name: "Tutor".to_owned(),
            permissions: Some("8192".to_owned()),
            color: Some(0xF1_C40F),
            hoist: Some(true),
            mentionable: Some(true),
            unicode_emoji: Some("\u{1F4DA}".to_owned()),
        }],
        channels: vec![fluxer_proto::models::TemplateChannel {
            id: "2".to_owned(),
            kind: 15,
            name: "help".to_owned(),
            topic: Some("t".to_owned()),
            position: 1,
            parent_id: Some("1".to_owned()),
            bitrate: Some(64_000),
            user_limit: Some(4),
            nsfw: Some(true),
            rate_limit_per_user: Some(5),
            permission_overwrites: vec![fluxer_proto::models::TemplateOverwrite {
                id: "1".to_owned(),
                kind: 0,
                allow: "1024".to_owned(),
                deny: "0".to_owned(),
            }],
            available_tags: vec![fluxer_proto::models::TemplateForumTag {
                name: "Solved".to_owned(),
                moderated: Some(true),
                emoji_name: Some("\u{2705}".to_owned()),
            }],
            default_reaction_emoji: Some(fluxer_proto::models::TemplateReactionEmoji {
                emoji_name: "\u{1F44D}".to_owned(),
            }),
            default_sort_order: Some(0),
            default_forum_layout: Some(1),
            default_tag_setting: Some("match_some".to_owned()),
            default_thread_rate_limit_per_user: Some(0),
            default_auto_archive_duration: Some(1440),
            flags: Some(0),
        }],
    };
    check(
        "GuildCreateRequest (template)",
        &schemas["GuildCreateRequest"],
        to(&GuildCreateRequest {
            name: "g".to_owned(),
            icon: None,
            template: Some(Box::new(template.clone())),
        }),
    );
    check(
        "TemplateSerializedGuild",
        &schemas["TemplateSerializedGuild"],
        to(&template),
    );
    check(
        "TemplateRole",
        &schemas["TemplateRole"],
        to(&template.roles[0]),
    );
    check(
        "TemplateChannel",
        &schemas["TemplateChannel"],
        to(&template.channels[0]),
    );
    // `POST /guilds/{id}/channels` (#663): each branch the create modals send.
    for (schema, request) in [
        (
            "GuildTextChannelCreateRequest",
            GuildChannelCreate::channel(ChannelType::GuildText, "a".to_owned(), None, Some(id(4))),
        ),
        (
            "GuildVoiceChannelCreateRequest",
            GuildChannelCreate::channel(ChannelType::GuildVoice, "a".to_owned(), None, None),
        ),
        (
            "GuildAnnouncementChannelCreateRequest",
            GuildChannelCreate::channel(ChannelType::GuildAnnouncement, "a".to_owned(), None, None),
        ),
        (
            "GuildLinkChannelCreateRequest",
            GuildChannelCreate::channel(
                ChannelType::GuildLink,
                "a".to_owned(),
                Some("https://example.com".to_owned()),
                None,
            ),
        ),
        (
            "GuildForumChannelCreateRequest",
            GuildChannelCreate::channel(ChannelType::GuildForum, "a".to_owned(), None, None),
        ),
        (
            "GuildMediaChannelCreateRequest",
            GuildChannelCreate::channel(ChannelType::GuildMedia, "a".to_owned(), None, None),
        ),
        (
            "GuildCategoryChannelCreateRequest",
            GuildChannelCreate::category("a".to_owned()),
        ),
        // "Duplicate channel" (Server administration 16) adds the source's overrides.
        (
            "GuildTextChannelCreateRequest",
            GuildChannelCreate {
                permission_overwrites: vec![fluxer_proto::models::PermissionOverwrite {
                    id: id(5),
                    kind: 1,
                    allow: fluxer_proto::Permissions::SEND_MESSAGES,
                    deny: fluxer_proto::Permissions::empty(),
                }],
                ..GuildChannelCreate::channel(ChannelType::GuildText, "a".to_owned(), None, None)
            },
        ),
    ] {
        check(
            &format!("GuildChannelCreate ({schema})"),
            &schemas[schema],
            to(&request),
        );
    }
    let entry = ReadStateAckEntry {
        channel_id: id(1),
        message_id: id(2),
        mention_count: Some(1),
        manual: true,
    };
    check(
        "ReadStatesAck",
        &schemas["ReadStateAckRequest"],
        to(&ReadStatesAck {
            read_states: vec![entry],
        }),
    );
    check(
        "ReadStateAckEntry",
        &schemas["ReadStateAckRequest"]["properties"]["read_states"]["items"],
        to(&entry),
    );
    // The legacy fallback's bulk body keeps only the automatic entries' ids (#623).
    let bulk = ReadStatesAckBulk::automatic(&ReadStatesAck {
        read_states: vec![
            entry,
            ReadStateAckEntry {
                channel_id: id(3),
                message_id: id(4),
                mention_count: None,
                manual: false,
            },
        ],
    });
    assert_eq!(bulk.read_states.len(), 1);
    assert_eq!(bulk.read_states[0].channel_id, id(3));
    check(
        "ReadStatesAckBulk",
        &schemas["ReadStateAckBulkRequest"],
        to(&bulk),
    );
    check(
        "AckBody",
        &schemas["MessageAckRequest"],
        to(&AckBody {
            manual: true,
            mention_count: Some(0),
        }),
    );
    check(
        "MemberVoicePatch",
        &schemas["GuildMemberUpdateRequest"],
        to(&MemberVoicePatch {
            mute: Some(true),
            deaf: Some(true),
            channel_id: Some(Some(id(3))),
            connection_id: Some("c".to_owned()),
        }),
    );
    let step = ReportStep {
        screen_id: "s".to_owned(),
        option_id: Some("o".to_owned()),
        item_ids: Some(vec!["i".to_owned()]),
    };
    check("ReportStep", &schemas["ReportFlowStep"], to(&step));
    check(
        "ReportSubmission",
        &schemas["ReportFlowMessageSubmissionRequest"],
        to(&ReportSubmission {
            channel_id: id(1),
            message_id: id(2),
            revision_hash: "h".to_owned(),
            locale: Some("en-US".to_owned()),
            steps: vec![step],
        }),
    );
    check(
        "UserNote (request)",
        &schemas["UserNoteUpdateRequest"],
        to(&UserNote {
            note: Some("n".to_owned()),
        }),
    );
    check(
        "UserNote (answer)",
        &schemas["UserNoteResponse"],
        to(&UserNote {
            note: Some("n".to_owned()),
        }),
    );
    check(
        "ReportResponse",
        &schemas["ReportResponse"],
        to(&ReportResponse {
            report_id: id(1),
            status: "pending".to_owned(),
            reported_at: "2026-11-14T09:30:00.000Z".to_owned(),
        }),
    );
    check(
        "MessageReferenceRequest (one attachment)",
        &schemas["MessageReferenceRequest"],
        to(&MessageReferenceRequest {
            message_id: id(1),
            channel_id: id(2),
            guild_id: Some(id(3)),
            r#type: 1,
            attachment_ids: vec![id(4)],
            embed_indices: vec![0],
        }),
    );

    // The invite union: every field is a property of a branch; each branch's required
    // properties are fields.
    let invite_fields: BTreeSet<&str> = model_fields::<InviteResponse>().iter().copied().collect();
    let guild_branch = schema_properties(&schemas["GuildInviteResponse"]);
    let group_branch = schema_properties(&schemas["GroupDmInviteResponse"]);
    for field in &invite_fields {
        if !guild_branch.contains(field) && !group_branch.contains(field) {
            problems.push(format!("InviteResponse.{field} is in neither branch"));
        }
    }
    for branch in ["GuildInviteResponse", "GroupDmInviteResponse"] {
        for required in schemas[branch]["required"].as_array().into_iter().flatten() {
            let required = required.as_str().expect("name");
            if !invite_fields.contains(required) {
                problems.push(format!("InviteResponse lacks `{required}` of {branch}"));
            }
        }
    }
    // The metadata adds exactly the metadata branch's properties.
    let metadata = schema_properties(&schemas["GuildInviteMetadataResponse"]);
    let written = to(&serde_json::from_value::<InviteMetadata>(fixture((
        "invite_metadata.json",
        "",
    )))
    .expect("metadata"));
    for key in written.as_object().expect("object").keys() {
        if !metadata.contains(key.as_str()) {
            problems.push(format!("InviteMetadata.{key} is not a property"));
        }
    }

    // The leave queries.
    let query_parameters = |operation: &str| -> BTreeSet<String> {
        spec["paths"]
            .as_object()
            .expect("paths")
            .values()
            .flat_map(|item| item.as_object().into_iter().flat_map(|ops| ops.values()))
            .find(|op| op["operationId"] == operation)
            .unwrap_or_else(|| panic!("no operation {operation}"))["parameters"]
            .as_array()
            .expect("parameters")
            .iter()
            .filter(|parameter| parameter["in"] == "query")
            .filter_map(|parameter| parameter["name"].as_str().map(str::to_owned))
            .collect()
    };
    let leave_guild = query_parameters("leave_guild");
    for key in to(&LeaveGuildQuery {
        delete_messages: true,
    })
    .as_object()
    .expect("object")
    .keys()
    {
        if !leave_guild.contains(key) {
            problems.push(format!("LeaveGuildQuery: `{key}` is not a parameter"));
        }
    }
    let leave_group = query_parameters("delete_channel");
    for key in to(&LeaveGroupQuery {
        silent: true,
        delete_messages: true,
    })
    .as_object()
    .expect("object")
    .keys()
    {
        if !leave_group.contains(key) {
            problems.push(format!("LeaveGroupQuery: `{key}` is not a parameter"));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Server administration, Task 1: the community and role requests, fully populated, write
/// only properties of their schema and every property it requires; the guild's levels and
/// feature names are the schema's.
#[test]
fn spec_contract_guild_admin_types() {
    use fluxer_proto::models::{
        GuildDeleteRequest, GuildUpdateRequest, RoleCreateRequest, RolePosition, RoleUpdateRequest,
        Secret, SudoVerification, SystemChannelFlags, TransferOwnershipRequest, guild_features,
    };
    use fluxer_proto::{ExplicitContentFilter, MfaLevel, Permissions, VerificationLevel};

    let spec = load_spec();
    let schemas = &spec["components"]["schemas"];
    let id = fluxer_proto::Snowflake;
    let mut problems = Vec::new();
    let mut check = |model: &str, schema: &Value, value: Value| {
        let properties = schema_properties(schema);
        assert!(!properties.is_empty(), "{model}: schema has no properties");
        let Value::Object(map) = value else {
            panic!("{model} does not serialize to an object")
        };
        for key in map.keys() {
            if !properties.contains(key.as_str()) {
                problems.push(format!("{model}.{key} is not a request property"));
            }
        }
        for required in schema["required"].as_array().into_iter().flatten() {
            let required = required.as_str().expect("name");
            if !map.contains_key(required) {
                problems.push(format!("{model} does not write required `{required}`"));
            }
        }
    };
    let to = |value: &dyn erased::Ser| value.to_json();
    let password = SudoVerification::password(Secret::new("p"));
    let totp = SudoVerification::totp(Secret::new("123456"));
    check(
        "SudoVerification (password)",
        &schemas["SudoVerificationSchema"],
        to(&password),
    );
    check(
        "SudoVerification (totp)",
        &schemas["SudoVerificationSchema"],
        to(&totp),
    );
    check(
        "GuildUpdateRequest",
        &schemas["GuildUpdateRequest"],
        to(&GuildUpdateRequest {
            name: Some("g".to_owned()),
            icon: Some(Some("data:image/png;base64,AA==".to_owned())),
            banner: Some(None),
            system_channel_id: Some(Some(id(1))),
            system_channel_flags: Some(SystemChannelFlags::SUPPRESS_JOIN_NOTIFICATIONS),
            afk_channel_id: Some(Some(id(2))),
            afk_timeout: Some(300),
            default_message_notifications: Some(MessageNotifications::OnlyMentions),
            verification_level: Some(VerificationLevel::High),
            mfa_level: Some(MfaLevel::Elevated),
            explicit_content_filter: Some(ExplicitContentFilter::AllMembers),
            features: Some(vec![guild_features::INVITES_DISABLED.to_owned()]),
            sudo: totp.clone(),
            nameplate_flags: None,
            nameplate_flags_mask: None,
        }),
    );
    check(
        "GuildDeleteRequest",
        &schemas["GuildDeleteRequest"],
        to(&GuildDeleteRequest {
            sudo: password.clone(),
        }),
    );
    check(
        "TransferOwnershipRequest",
        &schemas["GuildTransferOwnershipWithVerificationRequest"],
        to(&TransferOwnershipRequest {
            new_owner_id: id(3),
            sudo: totp,
        }),
    );
    check(
        "RoleCreateRequest",
        &schemas["GuildRoleCreateRequest"],
        to(&RoleCreateRequest {
            name: "r".to_owned(),
            color: Some(1),
            permissions: Some(Permissions::ADMINISTRATOR),
            icon_source_role_id: Some(id(4)),
        }),
    );
    check(
        "RoleCreateRequest (minimal)",
        &schemas["GuildRoleCreateRequest"],
        to(&RoleCreateRequest::named("New role".to_owned())),
    );
    check(
        "RoleUpdateRequest",
        &schemas["GuildRoleUpdateRequest"],
        to(&RoleUpdateRequest {
            name: Some("r".to_owned()),
            color: Some(1),
            permissions: Some(Permissions::ADMINISTRATOR),
            hoist: Some(true),
            mentionable: Some(true),
        }),
    );
    let positions = &schemas["GuildRolePositionsRequest"];
    assert_eq!(positions["type"], "array", "GuildRolePositionsRequest");
    check(
        "RolePosition",
        &positions["items"],
        to(&RolePosition {
            id: id(5),
            position: 1,
        }),
    );

    // The levels the guild carries are the schema's enums, value for value.
    let values = |schema: &str| -> Vec<u64> {
        schemas[schema]["enum"]
            .as_array()
            .unwrap_or_else(|| panic!("{schema} has no enum"))
            .iter()
            .filter_map(Value::as_u64)
            .collect()
    };
    let wire = |value: &dyn erased::Ser| value.to_json().as_u64().expect("an integer");
    let levels: Vec<u64> = [
        VerificationLevel::None,
        VerificationLevel::Low,
        VerificationLevel::Medium,
        VerificationLevel::High,
    ]
    .iter()
    .map(|level| wire(level))
    .collect();
    assert_eq!(levels, values("GuildVerificationLevel"));
    let mfa: Vec<u64> = [MfaLevel::None, MfaLevel::Elevated]
        .iter()
        .map(|level| wire(level))
        .collect();
    assert_eq!(mfa, values("GuildMFALevel"));
    let filters: Vec<u64> = [
        ExplicitContentFilter::Disabled,
        ExplicitContentFilter::MembersWithoutRoles,
        ExplicitContentFilter::AllMembers,
    ]
    .iter()
    .map(|level| wire(level))
    .collect();
    assert_eq!(filters, values("GuildExplicitContentFilter"));
    let flags = schemas["SystemChannelFlags"]["x-bitflagValues"]
        .as_array()
        .expect("bitflag values");
    assert_eq!(flags.len(), 1, "SystemChannelFlags gained a flag");
    assert_eq!(flags[0]["name"], "SUPPRESS_JOIN_NOTIFICATIONS");
    assert_eq!(
        flags[0]["value"],
        SystemChannelFlags::SUPPRESS_JOIN_NOTIFICATIONS
            .bits()
            .to_string()
    );

    // Every feature name the schema knows has its constant, and nothing more.
    let known: BTreeSet<&str> = schemas["GuildFeatureSchema"]["x-enumNames"]
        .as_array()
        .expect("feature names")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let ours: BTreeSet<&str> = guild_features::ALL.iter().copied().collect();
    assert_eq!(ours.len(), guild_features::ALL.len(), "a duplicate feature");
    assert_eq!(ours, known, "guild_features::ALL and GuildFeatureSchema");
    for feature in guild_features::TOGGLEABLE {
        assert!(
            known.contains(feature),
            "toggleable {feature} is not a feature"
        );
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

fn schema_properties(definition: &Value) -> BTreeSet<&str> {
    definition["properties"]
        .as_object()
        .map(|map| map.keys().map(String::as_str).collect())
        .unwrap_or_default()
}

#[test]
fn vendored_spec_records_its_source() {
    let spec = load_spec();
    let version = spec["openapi"].as_str().unwrap_or_default();
    assert!(
        version.starts_with("3.1"),
        "expected an OpenAPI 3.1 document, got {version:?}"
    );

    let path = spec_dir().join("SOURCE");
    let source = std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("read {}: {err}", path.display()));
    // The first line is the record `cargo xtask vendor-spec` writes; lines after it that
    // start with `#` are notes written by hand (an unmerged branch head to re-vendor).
    let mut lines = source.lines();
    let record = lines.next().unwrap_or_default();
    assert!(
        lines.all(|line| line.trim().is_empty() || line.starts_with('#')),
        "SOURCE holds a line that is neither its record nor a `#` note: {source:?}"
    );
    let words: Vec<&str> = record.split_whitespace().collect();
    let recorded = match words.as_slice() {
        ["fork", "commit", sha] => {
            let sha = sha.strip_suffix("-dirty").unwrap_or(sha);
            sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit())
        }
        ["url" | "file", _location, date] => date.len() == 10,
        _ => false,
    };
    assert!(
        recorded,
        "SOURCE must be `fork commit <sha>`, `url <url> <date>` or `file <path> <date>`, got {source:?}"
    );
}

fn check(spec: &Value, contract: &Contract, problems: &mut Vec<String>) {
    let Contract { model, schema, .. } = *contract;
    let Some(definition) = spec["components"]["schemas"].get(schema) else {
        problems.push(format!("{model}: the spec has no schema `{schema}`"));
        return;
    };
    let properties: BTreeSet<&str> = definition["properties"]
        .as_object()
        .map(|map| map.keys().map(String::as_str).collect())
        .unwrap_or_default();
    let required: BTreeSet<&str> = definition["required"]
        .as_array()
        .map(|list| list.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let fields: BTreeSet<&str> = (contract.fields)().iter().copied().collect();
    let not_modelled: BTreeSet<&str> = contract.not_modelled.iter().copied().collect();
    let not_in_spec: BTreeSet<&str> = contract.not_in_spec.iter().copied().collect();

    if properties.is_empty() || fields.is_empty() {
        problems.push(format!(
            "{model}: `{schema}` has {} properties and the model has {} fields; \
             both must be plain objects",
            properties.len(),
            fields.len()
        ));
        return;
    }

    for field in fields.difference(&properties) {
        if !not_in_spec.contains(field) {
            problems.push(format!(
                "{model}.{field}: not a property of `{schema}` (rename it, or list it in not_in_spec)"
            ));
        }
    }
    for stale in &not_in_spec {
        if !fields.contains(stale) || properties.contains(stale) {
            problems.push(format!("{model}: stale not_in_spec entry `{stale}`"));
        }
    }
    for stale in &not_modelled {
        if !required.contains(stale) || fields.contains(stale) {
            problems.push(format!("{model}: stale not_modelled entry `{stale}`"));
        }
    }

    let instance = fixture(contract.fixture);
    if let Err(err) = (contract.roundtrip)(instance.clone()) {
        problems.push(format!(
            "{model}: fixture {:?} does not parse: {err}",
            contract.fixture
        ));
        return;
    }
    for name in &required {
        if !fields.contains(name) {
            if !not_modelled.contains(name) {
                problems.push(format!(
                    "{model}: `{schema}` requires `{name}` and the model has no such field \
                     (add it, or list it in not_modelled)"
                ));
            }
            continue;
        }
        let mut with_null = instance.clone();
        with_null[*name] = Value::Null;
        let outcome = (contract.roundtrip)(with_null);
        if is_nullable(spec, &definition["properties"][*name]) {
            if let Err(err) = outcome {
                problems.push(format!(
                    "{model}.{name}: `{schema}` allows null here and the model rejects it: {err}"
                ));
            }
        } else if let Ok(written) = outcome
            && written.get(*name).is_none_or(Value::is_null)
        {
            // The model read a null and has no value to write back: the field is an Option,
            // or it is skipped when it holds its default.
            problems.push(format!(
                "{model}.{name}: required and never null in `{schema}`, so the model must \
                 always hold and write a value (no Option, no skip_serializing_if)"
            ));
        }
    }
}

/// Whether a property schema admits `null`: `type: "null"`, `type: [.., "null"]`, a nullable
/// `anyOf`/`oneOf` branch, or a `$ref` to a schema that does.
fn is_nullable(spec: &Value, schema: &Value) -> bool {
    let type_is_null = match &schema["type"] {
        Value::String(name) => name == "null",
        Value::Array(names) => names.iter().any(|name| name == "null"),
        _ => false,
    };
    if type_is_null {
        return true;
    }
    for keyword in ["anyOf", "oneOf"] {
        if let Some(branches) = schema[keyword].as_array()
            && branches.iter().any(|branch| is_nullable(spec, branch))
        {
            return true;
        }
    }
    schema["$ref"]
        .as_str()
        .and_then(|reference| reference.strip_prefix("#/components/schemas/"))
        .is_some_and(|name| is_nullable(spec, &spec["components"]["schemas"][name]))
}

fn roundtrip<T: Serialize + DeserializeOwned>(value: Value) -> Result<Value, String> {
    let model: T = serde_json::from_value(value).map_err(|err| err.to_string())?;
    serde_json::to_value(&model).map_err(|err| err.to_string())
}

/// The serde field names of a derived struct, read from the field list `Deserialize` hands
/// to the deserializer. Empty for anything that is not a plain struct.
fn model_fields<T: DeserializeOwned>() -> &'static [&'static str] {
    let mut fields: &'static [&'static str] = &[];
    // Always an error: the recorder stops as soon as it has the names.
    let _ = T::deserialize(FieldRecorder(&mut fields));
    fields
}

struct FieldRecorder<'a>(&'a mut &'static [&'static str]);

impl<'de> Deserializer<'de> for FieldRecorder<'_> {
    type Error = serde::de::value::Error;

    fn deserialize_any<V: Visitor<'de>>(self, _visitor: V) -> Result<V::Value, Self::Error> {
        Err(serde::de::Error::custom("not a struct"))
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        fields: &'static [&'static str],
        _visitor: V,
    ) -> Result<V::Value, Self::Error> {
        *self.0 = fields;
        Err(serde::de::Error::custom("fields recorded"))
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
        option unit unit_struct newtype_struct seq tuple tuple_struct map enum identifier
        ignored_any
    }
}

fn spec_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("spec")
}

fn load_spec() -> Value {
    let path = spec_dir().join("openapi.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|err| {
        panic!(
            "read {}: {err} (vendor it with `cargo xtask vendor-spec --from <path-or-url>`)",
            path.display()
        )
    });
    serde_json::from_str(&text).unwrap_or_else(|err| panic!("parse {}: {err}", path.display()))
}

fn fixture((file, pointer): (&str, &str)) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/rest")
        .join(file);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("read {}: {err}", path.display()));
    let root: Value =
        serde_json::from_str(&text).unwrap_or_else(|err| panic!("parse {}: {err}", path.display()));
    root.pointer(pointer)
        .unwrap_or_else(|| panic!("{file} has nothing at {pointer:?}"))
        .clone()
}

/// Server administration Task 3 (spec §5): the member, ban and member-search models against
/// their schemas. Answers through [`check`] (fields both ways, required, nullability); request
/// bodies, fully populated, write only properties of their schema.
#[test]
fn spec_contract_moderation_types() {
    use fluxer_proto::models::{
        BanCreateRequest, GuildBan, JoinSourceType, MemberSearchRequest, MemberSearchResponse,
        MemberSearchResult, MemberSearchSupplemental, MemberSort, MemberUpdateRequest,
    };

    let spec = load_spec();
    let schemas = &spec["components"]["schemas"];
    let mut problems = Vec::new();
    for contract in [
        contract!(GuildBan => "GuildBanResponse",
            fixture: ("bans.json", "/1"),
            not_modelled: &[], not_in_spec: &[]),
        contract!(MemberSearchResponse => "GuildMemberSearchResponse",
            fixture: ("member_search_response.json", ""),
            not_modelled: &[], not_in_spec: &[]),
        contract!(MemberSearchResult => "GuildMemberSearchResult",
            fixture: ("member_search_response.json", "/members/1"),
            not_modelled: &[], not_in_spec: &[]),
    ] {
        check(&spec, &contract, &mut problems);
    }
    // The supplemental object is inline in the result's schema.
    let supplemental = &schemas["GuildMemberSearchResult"]["properties"]["supplemental"];
    let properties = schema_properties(supplemental);
    for field in model_fields::<MemberSearchSupplemental>() {
        if !properties.contains(field) {
            problems.push(format!(
                "MemberSearchSupplemental.{field} is not a property"
            ));
        }
    }
    for required in supplemental["required"].as_array().into_iter().flatten() {
        let required = required.as_str().expect("name");
        if !model_fields::<MemberSearchSupplemental>().contains(&required) {
            problems.push(format!("MemberSearchSupplemental lacks `{required}`"));
        }
    }

    let mut request = |model: &str, schema: &str, value: Value| {
        let properties = schema_properties(&schemas[schema]);
        assert!(!properties.is_empty(), "{schema} has no properties");
        for key in value.as_object().expect("object").keys() {
            if !properties.contains(key.as_str()) {
                problems.push(format!("{model}.{key} is not a property of {schema}"));
            }
        }
        for required in schemas[schema]["required"].as_array().into_iter().flatten() {
            let required = required.as_str().expect("name");
            if value.get(required).is_none() {
                problems.push(format!("{model} does not write required `{required}`"));
            }
        }
    };
    let id = fluxer_proto::Snowflake;
    let member = MemberUpdateRequest {
        nick: Some(Some("Ada".to_owned())),
        roles: Some(vec![id(1)]),
        communication_disabled_until: Some(Some(
            "2026-11-15T13:00:00.000Z".parse().expect("timestamp"),
        )),
        timeout_reason: Some("r".to_owned()),
    };
    let to = |value: &dyn erased::Ser| value.to_json();
    request(
        "MemberUpdateRequest",
        "GuildMemberUpdateRequest",
        to(&member),
    );
    // `PATCH …/members/@me` takes the same body without `roles`.
    request(
        "MemberUpdateRequest (@me)",
        "MyGuildMemberUpdateRequest",
        to(&MemberUpdateRequest {
            roles: None,
            ..member
        }),
    );
    // The community profile's save (Community profiles Task 1): every member set, then every
    // member `null`.
    request(
        "MemberProfilePatch",
        "MyGuildMemberUpdateRequest",
        to(&fluxer_proto::models::MemberProfilePatch {
            nick: Some(Some("Ada".to_owned())),
            avatar: Some(Some("data:image/png;base64,AA==".to_owned())),
            banner: Some(Some("data:image/png;base64,AA==".to_owned())),
            bio: Some(Some("bio".to_owned())),
            pronouns: Some(Some("she/her".to_owned())),
            accent_color: Some(Some(0x0046_41D9)),
            profile_flags: Some(Some(3)),
        }),
    );
    request(
        "MemberProfilePatch (null)",
        "MyGuildMemberUpdateRequest",
        to(&fluxer_proto::models::MemberProfilePatch {
            nick: Some(None),
            avatar: Some(None),
            banner: Some(None),
            bio: Some(None),
            pronouns: Some(None),
            accent_color: Some(None),
            profile_flags: Some(None),
        }),
    );
    request(
        "BanCreateRequest",
        "GuildBanCreateRequest",
        to(&BanCreateRequest {
            delete_message_seconds: 3600,
            reason: Some("r".to_owned()),
            ban_duration_seconds: 3600,
        }),
    );
    request(
        "MemberSearchRequest",
        "GuildMemberSearchRequest",
        to(&MemberSearchRequest {
            query: Some("q".to_owned()),
            limit: 25,
            offset: 0,
            role_ids: vec![id(1)],
            joined_at_gte: Some(1),
            joined_at_lte: Some(2),
            user_created_at_gte: Some(1),
            user_created_at_lte: Some(2),
            join_source_type: vec![JoinSourceType::Creator],
            source_invite_code: vec!["c".to_owned()],
            sort_by: MemberSort::JoinedAt,
            sort_order: SortOrder::Desc,
        }),
    );
    // The enums are the schema's.
    let sort_by: Vec<&str> = schemas["GuildMemberSearchRequest"]["properties"]["sort_by"]["enum"]
        .as_array()
        .expect("sort_by enum")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for sort in [MemberSort::JoinedAt, MemberSort::Relevance] {
        let wire = to(&sort);
        if !sort_by.contains(&wire.as_str().unwrap_or_default()) {
            problems.push(format!("MemberSort {wire} is not in {sort_by:?}"));
        }
    }
    let join_sources: Vec<i64> = schemas["JoinSourceType"]["enum"]
        .as_array()
        .expect("JoinSourceType enum")
        .iter()
        .filter_map(Value::as_i64)
        .collect();
    for value in &join_sources {
        let known = JoinSourceType::from(i32::try_from(*value).expect("int32"));
        if matches!(known, JoinSourceType::Unknown(_)) {
            problems.push(format!("JoinSourceType {value} is not named"));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Channel administration (Server administration Task 2): the guild-channel `PATCH
/// /channels/{id}` body fits a branch of `ChannelUpdateRequestBody`, the one-element reorder an
/// item of `ChannelPositionUpdateRequest`, and the follower count is
/// `ChannelFollowerStatsResponse`.
#[test]
fn spec_contract_channel_admin_types() {
    use fluxer_proto::models::{
        ChannelPosition, ChannelUpdateRequest, FollowerStats, PermissionOverwrite,
    };
    use fluxer_proto::{Permissions, Snowflake};

    let spec = load_spec();
    let schemas = &spec["components"]["schemas"];
    let mut problems = Vec::new();
    let mut check = |model: &str, schema: &Value, value: &Value| {
        let properties = schema_properties(schema);
        assert!(!properties.is_empty(), "{model}: schema has no properties");
        let map = value.as_object().expect("an object");
        for key in map.keys() {
            if !properties.contains(key.as_str()) {
                problems.push(format!("{model}.{key} is not a property"));
            }
        }
        for required in schema["required"].as_array().into_iter().flatten() {
            let required = required.as_str().expect("name");
            if !map.contains_key(required) {
                problems.push(format!("{model} does not write required `{required}`"));
            }
        }
    };
    let to = |value: &dyn erased::Ser| value.to_json();
    let overwrite = PermissionOverwrite::role(
        Snowflake(1),
        Permissions::VIEW_CHANNEL,
        Permissions::SEND_MESSAGES,
    );

    // The update body is a union; each body the settings screen sends must fit one branch whole.
    let mut unfit = Vec::new();
    let branches = schemas["ChannelUpdateRequestBody"]["anyOf"]
        .as_array()
        .expect("ChannelUpdateRequestBody is a union");
    let text = ChannelUpdateRequest {
        name: Some("a".to_owned()),
        topic: Some(None),
        rate_limit_per_user: Some(5),
        r#type: Some(ChannelType::GuildText),
        ..ChannelUpdateRequest::default()
    };
    let voice = ChannelUpdateRequest {
        name: Some("a".to_owned()),
        bitrate: Some(64_000),
        user_limit: Some(0),
        voice_connection_limit: Some(5),
        rtc_region: Some(Some("r".to_owned())),
        ..ChannelUpdateRequest::default()
    };
    let link = ChannelUpdateRequest {
        name: Some("a".to_owned()),
        url: Some("https://example.com".to_owned()),
        ..ChannelUpdateRequest::default()
    };
    let overrides = ChannelUpdateRequest {
        permission_overwrites: Some(vec![overwrite.clone()]),
        ..ChannelUpdateRequest::default()
    };
    let everything = ChannelUpdateRequest {
        name: Some("a".to_owned()),
        topic: Some(Some("t".to_owned())),
        rate_limit_per_user: Some(5),
        r#type: Some(ChannelType::GuildAnnouncement),
        url: Some("https://example.com".to_owned()),
        bitrate: Some(64_000),
        user_limit: Some(0),
        voice_connection_limit: Some(5),
        rtc_region: Some(None),
        permission_overwrites: Some(vec![overwrite.clone()]),
    };
    for (model, request) in [
        ("text", &text),
        ("voice", &voice),
        ("link", &link),
        ("overrides", &overrides),
        ("everything", &everything),
    ] {
        let body = to(request);
        let keys: Vec<&str> = body
            .as_object()
            .expect("object")
            .keys()
            .map(String::as_str)
            .collect();
        let fits = branches.iter().any(|branch| {
            let properties = schema_properties(branch);
            keys.iter().all(|key| properties.contains(key))
        });
        if !fits {
            unfit.push(format!(
                "ChannelUpdateRequest ({model}) fits no branch: {keys:?}"
            ));
        }
    }
    let with_overwrites = branches
        .iter()
        .find(|branch| !branch["properties"]["permission_overwrites"].is_null())
        .expect("a branch with permission_overwrites");
    check(
        "PermissionOverwrite (request)",
        &with_overwrites["properties"]["permission_overwrites"]["items"],
        &to(&overwrite),
    );
    check(
        "PermissionOverwrite (answer)",
        &schemas["ChannelOverwriteResponse"],
        &to(&overwrite),
    );

    let position = &schemas["ChannelPositionUpdateRequest"]["items"];
    check(
        "ChannelPosition",
        position,
        &to(&ChannelPosition::moved(
            Snowflake(1),
            Some(Snowflake(2)),
            Some(Snowflake(3)),
            4,
        )),
    );
    check(
        "ChannelPosition (top)",
        position,
        &to(&ChannelPosition::moved(Snowflake(1), None, None, 0)),
    );
    check(
        "FollowerStats",
        &schemas["ChannelFollowerStatsResponse"],
        &to(&FollowerStats {
            channel_count: 1,
            guild_count: 1,
        }),
    );
    problems.extend(unfit);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// `POST /users/@me/preload-messages` (#1259): the body is the schema's, with its limit, and
/// the answer maps channel ids to a message or `null`.
#[test]
fn spec_contract_preload_messages() {
    use fluxer_proto::Snowflake;
    use fluxer_proto::models::{PreloadMessagesRequest, PreloadedMessages};

    let spec = load_spec();
    let schemas = &spec["components"]["schemas"];
    let route = &spec["paths"]["/users/@me/preload-messages"]["post"];
    assert_eq!(
        route["requestBody"]["content"]["application/json"]["schema"]["$ref"],
        "#/components/schemas/PreloadMessagesRequest"
    );
    let request = &schemas["PreloadMessagesRequest"];
    assert_eq!(schema_properties(request), BTreeSet::from(["channels"]));
    assert_eq!(request["required"], serde_json::json!(["channels"]));
    assert_eq!(
        request["properties"]["channels"]["maxItems"],
        serde_json::json!(PreloadMessagesRequest::MAX_CHANNELS)
    );
    let body = PreloadMessagesRequest {
        channels: vec![Snowflake(1), Snowflake(2)],
    };
    assert_eq!(
        serde_json::to_value(&body).unwrap(),
        serde_json::json!({"channels": ["1", "2"]})
    );

    let answer = &schemas["PreloadMessagesResponse"];
    assert_eq!(answer["type"], "object");
    let values = answer["additionalProperties"]["anyOf"]
        .as_array()
        .expect("a message or null");
    assert!(
        values
            .iter()
            .any(|value| value["$ref"] == "#/components/schemas/MessageResponseSchema")
    );
    assert!(values.iter().any(|value| value["type"] == "null"));
    // One unreadable entry costs only itself.
    let read: PreloadedMessages = serde_json::from_value(serde_json::json!({
        "5": null,
        "not-an-id": null,
        "6": {"id": "x"},
    }))
    .unwrap();
    assert_eq!(
        read.0.into_iter().collect::<Vec<_>>(),
        vec![(Snowflake(5), None)]
    );
}

/// Member cosmetics (Member cosmetics Task 16): the answers against their response schemas,
/// the request bodies, fully populated, against the schemas the server validates them with,
/// and every cosmetics route of spec §5.4 the client calls is in the document.
#[test]
fn spec_contract_cosmetics_types() {
    use fluxer_proto::models::{
        CosmeticFont, CosmeticsCatalogue, EverywhereAccepted, MemberCosmetics, Nameplate,
        NameplateBlocklist, NameplateCreate, NameplateRename, Patch, ResetCosmetics, SetCosmetics,
    };

    fn to(value: &impl Serialize) -> Value {
        serde_json::to_value(value).expect("serialise")
    }

    let spec = load_spec();
    let schemas = &spec["components"]["schemas"];
    let mut problems = Vec::new();
    for contract in [
        contract!(Nameplate => "NameplateResponse",
            fixture: ("../cosmetics/guild_nameplates.json", "/0"),
            not_modelled: &[], not_in_spec: &[]),
        contract!(CosmeticFont => "CosmeticFontResponse",
            fixture: ("../cosmetics/catalogue.json", "/fonts/0"),
            not_modelled: &[], not_in_spec: &[]),
        contract!(CosmeticsCatalogue => "CosmeticsCatalogueResponse",
            fixture: ("../cosmetics/catalogue.json", ""),
            not_modelled: &[], not_in_spec: &[]),
        contract!(MemberCosmetics => "MemberCosmeticsResponse",
            fixture: ("../cosmetics/member_with_cosmetics.json", "/cosmetics"),
            not_modelled: &[], not_in_spec: &[]),
        contract!(EverywhereAccepted => "CosmeticsEverywhereResponse",
            fixture: ("../cosmetics/personal/everywhere_answer.json", ""),
            not_modelled: &[], not_in_spec: &[]),
        contract!(NameplateBlocklist => "NameplateBlocklistResponse",
            fixture: ("../cosmetics/blocklist.json", ""),
            not_modelled: &[], not_in_spec: &[]),
    ] {
        check(&spec, &contract, &mut problems);
    }
    // `GuildMember.cosmetics` is the schema's optional `cosmetics`.
    if !schema_properties(&schemas["GuildMemberResponse"]).contains("cosmetics") {
        problems.push("GuildMemberResponse has no `cosmetics`".to_owned());
    }

    let mut request = |model: &str, schema: &str, value: Value| {
        let properties = schema_properties(&schemas[schema]);
        assert!(!properties.is_empty(), "{schema} has no properties");
        for key in value.as_object().expect("object").keys() {
            if !properties.contains(key.as_str()) {
                problems.push(format!("{model}.{key} is not a property of {schema}"));
            }
        }
        for required in schemas[schema]["required"].as_array().into_iter().flatten() {
            let required = required.as_str().expect("name");
            if value.get(required).is_none() {
                problems.push(format!("{model} does not write required `{required}`"));
            }
        }
    };
    let id = fluxer_proto::Snowflake(1_560_000_000_000_000_101);
    request(
        "SetCosmetics",
        "MemberCosmeticsUpdateRequest",
        to(&SetCosmetics {
            nameplate_id: Patch::Set(id),
            name_font_id: Patch::Clear,
            personal_nameplate_id: Patch::Keep,
            flag: fluxer_proto::models::Patch::Keep,
        }),
    );
    request(
        "ResetCosmetics",
        "MemberCosmeticsResetRequest",
        to(&ResetCosmetics {
            nameplate: true,
            name_font: true,
            personal_nameplate: false,
            flag: false,
        }),
    );
    request(
        "NameplateBlocklist",
        "NameplateBlocklistRequest",
        to(&NameplateBlocklist {
            nameplate_ids: vec![id],
        }),
    );
    request(
        "NameplateCreate",
        "NameplateCreateRequest",
        to(&NameplateCreate {
            name: "Harbour lights".to_owned(),
            image: "data:image/png;base64,AA==".to_owned(),
        }),
    );
    request(
        "NameplateRename",
        "NameplateUpdateRequest",
        to(&NameplateRename {
            name: "Lights".to_owned(),
        }),
    );
    // The moderator reset's parts are `const: true`: the model never writes `false`.
    for part in ["nameplate", "name_font"] {
        let property = &schemas["MemberCosmeticsResetRequest"]["properties"][part];
        if property["const"] != Value::Bool(true) {
            problems.push(format!(
                "MemberCosmeticsResetRequest.{part} is not `const: true`"
            ));
        }
    }
    // A blocklist `PUT` holds at most `NameplateBlocklist::MAX_IDS` ids.
    let max =
        schemas["NameplateBlocklistRequest"]["properties"]["nameplate_ids"]["maxItems"].as_u64();
    if max != Some(NameplateBlocklist::MAX_IDS as u64) {
        problems.push(format!(
            "NameplateBlocklistRequest.nameplate_ids maxItems is {max:?}"
        ));
    }

    // Spec §5.4's client routes.
    for (path, method) in [
        ("/cosmetics/catalogue", "get"),
        ("/guilds/{guild_id}/nameplates", "get"),
        ("/guilds/{guild_id}/nameplates", "post"),
        ("/guilds/{guild_id}/nameplates/{nameplate_id}", "patch"),
        ("/guilds/{guild_id}/nameplates/{nameplate_id}", "delete"),
        ("/guilds/{guild_id}/members/@me/cosmetics", "put"),
        ("/users/@me/cosmetics/everywhere", "put"),
        ("/guilds/{guild_id}/members/{user_id}/cosmetics", "delete"),
        ("/guilds/{guild_id}/nameplate-blocklist", "get"),
        ("/guilds/{guild_id}/nameplate-blocklist", "put"),
    ] {
        if spec["paths"][path].get(method).is_none() {
            problems.push(format!(
                "{} {path} is not in the document",
                method.to_uppercase()
            ));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Game icons (game icons spec §5, §6.7; client plan Task 9): the own lookup's route, its
/// request and answer, the icon reference a presence carries, and the discovery flag, as the
/// fork's document (`main`, server PR 28) describes them.
#[test]
fn spec_contract_game_icons() {
    use fluxer_proto::models::{GameIcon, IconHash, OwnGameIcon, WellKnown};
    use serde_json::json;

    let spec = load_spec();
    let schemas = &spec["components"]["schemas"];
    let mut problems = Vec::new();

    // `POST /game-icons/steam/lookup` with `OwnGameIconLookupRequest`, answering
    // `OwnGameIconResponse`.
    let lookup = &spec["paths"]["/game-icons/steam/lookup"]["post"];
    if lookup.is_null() {
        problems.push("POST /game-icons/steam/lookup is not in the document".to_owned());
    }
    let body = &lookup["requestBody"]["content"]["application/json"]["schema"]["$ref"];
    if body != "#/components/schemas/OwnGameIconLookupRequest" {
        problems.push(format!("the lookup's body is {body}"));
    }
    let answer = &lookup["responses"]["200"]["content"]["application/json"]["schema"]["$ref"];
    if answer != "#/components/schemas/OwnGameIconResponse" {
        problems.push(format!("the lookup's answer is {answer}"));
    }
    // The body `fluxer_api::ApiClient::own_game_icon` writes (`crates/fluxer-api/tests/
    // game_icons.rs` pins it byte for byte): `{"app_id": <integer>}`, the id's whole range.
    let request = &schemas["OwnGameIconLookupRequest"];
    if schema_properties(request) != BTreeSet::from(["app_id"]) {
        problems.push(format!(
            "OwnGameIconLookupRequest has {:?}",
            schema_properties(request)
        ));
    }
    if request["required"] != json!(["app_id"]) {
        problems.push("OwnGameIconLookupRequest.app_id is not required".to_owned());
    }
    let app_id = &request["properties"]["app_id"];
    if app_id["type"] != "integer"
        || app_id["minimum"] != json!(1)
        || app_id["maximum"] != json!(u32::MAX)
    {
        problems.push(format!("app_id is {app_id}"));
    }

    // The answer: `{icon: GameIconRef | null}`, read by `OwnGameIcon::from_json`.
    let response = &schemas["OwnGameIconResponse"];
    if schema_properties(response) != BTreeSet::from(["icon"]) {
        problems.push(format!(
            "OwnGameIconResponse has {:?}",
            schema_properties(response)
        ));
    }
    let icon = &response["properties"]["icon"];
    if !(icon
        .to_string()
        .contains("#/components/schemas/GameIconRef")
        && is_nullable(&spec, icon))
    {
        problems.push(format!("OwnGameIconResponse.icon is {icon}"));
    }
    for (fixture, expected) in [
        ("own_game_icon.json", true),
        ("own_game_icon_null.json", false),
    ] {
        let value = self::fixture((fixture, ""));
        if OwnGameIcon::from_json(&value).icon.is_some() != expected {
            problems.push(format!("{fixture} does not read as the document says"));
        }
    }

    // The icon a presence carries: `{source: "steam", hash: ^[0-9a-f]{16}$, cover?:
    // ^[0-9a-f]{16}$}` (the cover since #1523), which `GameIcon::from_json` and
    // `IconHash::parse` accept exactly.
    let reference = &schemas["GameIconRef"];
    if schema_properties(reference) != BTreeSet::from(["source", "hash", "cover"]) {
        problems.push(format!(
            "GameIconRef has {:?}",
            schema_properties(reference)
        ));
    }
    if reference["properties"]["source"]["const"] != "steam" {
        problems.push("GameIconRef.source is not `const: steam`".to_owned());
    }
    if reference["properties"]["cover"]["pattern"] != "^[0-9a-f]{16}$"
        || reference["required"] != json!(["source", "hash"])
    {
        problems.push(format!(
            "GameIconRef.cover is {} (required {})",
            reference["properties"]["cover"], reference["required"]
        ));
    }
    let with_cover = GameIcon::from_json(
        &json!({"source": "steam", "hash": "3f9c0a7d12e4b8a6", "cover": "6a1e5c3b9d07f24e"}),
    );
    if with_cover.and_then(|icon| icon.cover).is_none() {
        problems.push("GameIcon::from_json drops a well-formed cover".to_owned());
    }
    if reference["properties"]["hash"]["pattern"] != "^[0-9a-f]{16}$" {
        problems.push(format!(
            "GameIconRef.hash pattern is {}",
            reference["properties"]["hash"]["pattern"]
        ));
    }
    for (hash, matches) in [
        ("3f9c0a7d12e4b8a6", true),
        ("0000000000000000", true),
        ("3F9C0A7D12E4B8A6", false),
        ("3f9c0a7d12e4b8a", false),
        ("3f9c0a7d12e4b8a6f", false),
        ("../../x", false),
    ] {
        if IconHash::parse(hash).is_some() != matches {
            problems.push(format!(
                "IconHash::parse({hash:?}) disagrees with the pattern"
            ));
        }
        let read = GameIcon::from_json(&json!({"source": "steam", "hash": hash}));
        if read.is_some() != matches {
            problems.push(format!("GameIcon::from_json with {hash:?} disagrees"));
        }
    }

    // The capability: `features.game_icons`, a boolean, missing meaning false.
    let feature = &schemas["InstanceFeaturesSchema"]["properties"]["game_icons"];
    if feature["type"] != "boolean" {
        problems.push(format!("features.game_icons is {feature}"));
    }
    let doc: WellKnown = serde_json::from_value(self::fixture((
        "../instance/well_known_game_icons.json",
        "",
    )))
    .expect("discovery");
    if !doc.game_icons() {
        problems.push("well_known_game_icons.json does not read as game icons".to_owned());
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Personal name banners (spec §5; client plan Task 10): the slot routes, their answers and
/// upload body, the personal fields of the member cosmetics requests and answers,
/// `nameplate_flags` on the guild and its PATCH, and the discovery flag, as the fork's document
/// on `feat-personal-nameplates` (server PR 29, not merged) describes them.
#[test]
fn spec_contract_personal_nameplates() {
    use fluxer_proto::models::{
        GuildUpdateRequest, MyGuildCosmetics, NameplateFlags, NameplateRef, Patch, PersonalLimits,
        PersonalNameplate, PersonalNameplates, PersonalUpload, ResetCosmetics, SetCosmetics,
        WellKnown,
    };

    fn to(value: &impl Serialize) -> Value {
        serde_json::to_value(value).expect("serialise")
    }

    let spec = load_spec();
    let schemas = &spec["components"]["schemas"];
    let mut problems = Vec::new();
    for contract in [
        contract!(PersonalNameplate => "PersonalNameplateResponse",
            fixture: ("../cosmetics/personal/my_nameplates.json", "/nameplates/0"),
            not_modelled: &[], not_in_spec: &[]),
        contract!(PersonalNameplates => "PersonalNameplateListResponse",
            fixture: ("../cosmetics/personal/my_nameplates.json", ""),
            not_modelled: &[], not_in_spec: &[]),
        contract!(MyGuildCosmetics => "MyGuildCosmeticsResponse",
            fixture: ("../cosmetics/personal/my_guild_cosmetics.json", ""),
            not_modelled: &[], not_in_spec: &[]),
    ] {
        check(&spec, &contract, &mut problems);
    }

    // `limits` is an inline object of the list answer: the same names both ways.
    let limits = &schemas["PersonalNameplateListResponse"]["properties"]["limits"];
    let fields: BTreeSet<&str> = model_fields::<PersonalLimits>().iter().copied().collect();
    if schema_properties(limits) != fields {
        problems.push(format!(
            "PersonalLimits has {fields:?}, the document's limits {:?}",
            schema_properties(limits)
        ));
    }

    // The banner a member wears: `personal` is `const: true`, so the model writes it only
    // when true, and a community banner's ref is written as before.
    let reference = &schemas["MemberCosmeticsResponse"]["properties"]["nameplate"]["anyOf"][0];
    if schema_properties(reference) != BTreeSet::from(["id", "asset", "personal"]) {
        problems.push(format!(
            "the member's nameplate has {:?}",
            schema_properties(reference)
        ));
    }
    if reference["properties"]["personal"]["const"] != Value::Bool(true) {
        problems.push("nameplate.personal is not `const: true`".to_owned());
    }
    let member = fixture(("../cosmetics/personal/member_with_personal.json", ""));
    let worn: NameplateRef =
        serde_json::from_value(member["cosmetics"]["nameplate"].clone()).expect("a ref");
    if !worn.personal || to(&worn)["personal"] != Value::Bool(true) {
        problems.push("member_with_personal.json does not round-trip `personal`".to_owned());
    }
    let community = NameplateRef {
        personal: false,
        ..worn
    };
    if to(&community).get("personal").is_some() {
        problems.push("a community banner's ref writes `personal`".to_owned());
    }

    let mut request = |model: &str, schema: &str, value: Value| {
        let properties = schema_properties(&schemas[schema]);
        assert!(!properties.is_empty(), "{schema} has no properties");
        for key in value.as_object().expect("object").keys() {
            if !properties.contains(key.as_str()) {
                problems.push(format!("{model}.{key} is not a property of {schema}"));
            }
        }
        for required in schemas[schema]["required"].as_array().into_iter().flatten() {
            let required = required.as_str().expect("name");
            if value.get(required).is_none() {
                problems.push(format!("{model} does not write required `{required}`"));
            }
        }
    };
    let id = fluxer_proto::Snowflake(1_445_000_000_000_000_001);
    request(
        "PersonalUpload",
        "PersonalNameplateUploadRequest",
        to(&PersonalUpload {
            image: "data:image/png;base64,AA==".to_owned(),
        }),
    );
    // The sheet's save and "Use in all my communities" share `MemberCosmeticsUpdateRequest`.
    request(
        "SetCosmetics",
        "MemberCosmeticsUpdateRequest",
        to(&SetCosmetics {
            nameplate_id: Patch::Set(id),
            name_font_id: Patch::Keep,
            personal_nameplate_id: Patch::Set(id),
            flag: fluxer_proto::models::Patch::Keep,
        }),
    );
    request(
        "ResetCosmetics",
        "MemberCosmeticsResetRequest",
        to(&ResetCosmetics {
            nameplate: false,
            name_font: false,
            personal_nameplate: true,
            flag: false,
        }),
    );
    request(
        "GuildUpdateRequest",
        "GuildUpdateRequest",
        to(&GuildUpdateRequest {
            nameplate_flags: Some(NameplateFlags::default().with_hide_personal(true)),
            ..GuildUpdateRequest::default()
        }),
    );
    if schemas["MemberCosmeticsResetRequest"]["properties"]["personal_nameplate"]["const"]
        != Value::Bool(true)
    {
        problems.push("MemberCosmeticsResetRequest.personal_nameplate is not `const: true`".into());
    }
    let personal_id =
        &schemas["MemberCosmeticsUpdateRequest"]["properties"]["personal_nameplate_id"];
    if !is_nullable(&spec, personal_id) {
        problems.push("personal_nameplate_id does not take null (Patch::Clear)".to_owned());
    }

    // `nameplate_flags`: an integer on the guild (any bits, kept by the client) and on its
    // PATCH (bit 0 only; the server keeps the others, Decision 2 as amended).
    for schema in ["GuildResponse", "GuildUpdateRequest"] {
        let flags = &schemas[schema]["properties"]["nameplate_flags"];
        if flags["type"] != "integer" || flags["minimum"] != serde_json::json!(0) {
            problems.push(format!("{schema}.nameplate_flags is {flags}"));
        }
    }

    // The routes, by slot (lesson b): no banner id in a path.
    for (path, method) in [
        ("/users/@me/nameplates", "get"),
        ("/users/@me/nameplates", "post"),
        ("/users/@me/nameplates/{slot}", "put"),
        ("/users/@me/nameplates/{slot}", "delete"),
        ("/guilds/{guild_id}/members/@me/cosmetics", "get"),
    ] {
        if spec["paths"][path].get(method).is_none() {
            problems.push(format!(
                "{} {path} is not in the document",
                method.to_uppercase()
            ));
        }
    }
    for path in spec["paths"].as_object().expect("paths").keys() {
        if path.starts_with("/users/@me/nameplates/") && path != "/users/@me/nameplates/{slot}" {
            problems.push(format!("{path}: a personal route that is not by slot"));
        }
    }

    // The error the client maps to "MaxPersonal".
    let codes = schemas["APIErrorCode"]["enum"]
        .as_array()
        .expect("APIErrorCode enum");
    if !codes.iter().any(|code| code == "MAX_PERSONAL_NAMEPLATES") {
        problems.push("MAX_PERSONAL_NAMEPLATES is not an APIErrorCode".to_owned());
    }

    // The capability: `features.personal_nameplates`, a boolean, missing meaning false.
    let feature = &schemas["InstanceFeaturesSchema"]["properties"]["personal_nameplates"];
    if feature["type"] != "boolean" {
        problems.push(format!("features.personal_nameplates is {feature}"));
    }
    let doc: WellKnown = serde_json::from_value(fixture((
        "../instance/well_known_personal_nameplates.json",
        "",
    )))
    .expect("discovery");
    if !doc.personal_nameplates() {
        problems.push("well_known_personal_nameplates.json does not read as the flag".to_owned());
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

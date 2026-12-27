//! Text chat requests and REST answers (Text chat plan, Task 2): what the client sends must be
//! the wire form the original sends (`fork:fluxer_app/src/features/messaging/utils/
//! MessageRequestUtils.ts`, `MessageAttachmentUtils.ts`, `upload/AttachmentUploadPlan.ts`), and
//! what the server answers (fixtures in `fixtures/rest`) must parse.

use std::path::PathBuf;

use fluxer_proto::models::{
    AllowedMentions, AttachmentPayload, AttachmentPayloadId, Channel, CompleteUpload,
    CompleteUploadsRequest, CreateGroupDmRequest, EditChannelRequest, EditMessageRequest,
    MentionParse, MentionsQuery, Message, MessageReferenceRequest, PinsPage, PinsQuery, PollCreate,
    PollCreateAnswer, PollMedia, PollQuestion, PollVoteRequest, PresignItem, PresignRequest,
    PresignResponse, ReactionEmoji, ReactionUsersPage, Relationship, RelationshipType,
    RenderSpoilers, SavedMessage, SavedMessageStatus, SavedState, SearchHas, SearchRequest,
    SearchResponse, SearchScope, SearchSortBy, SearchSortOrder, SendMessageRequest, UploadMode,
    UserSettings, UserSettingsPatch,
};
use fluxer_proto::{PollResultsVisibility, Snowflake, Timestamp};
use secrecy::ExposeSecret;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

fn fixture_value(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/rest")
        .join(format!("{name}.json"));
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {name}: {e}"))
}

fn fixture<T: DeserializeOwned>(name: &str) -> T {
    serde_json::from_value(fixture_value(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn sf(id: &str) -> Snowflake {
    id.parse().expect("snowflake")
}

fn ts(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

#[test]
fn plain_send_serialises_like_before() {
    let request = SendMessageRequest {
        content: "hello".to_owned(),
        nonce: "1554245914976059392".to_owned(),
        ..SendMessageRequest::default()
    };
    // Byte for byte what Foundation sent: the new optional fields stay off the wire.
    assert_eq!(
        serde_json::to_string(&request).unwrap(),
        r#"{"content":"hello","nonce":"1554245914976059392"}"#
    );
}

#[test]
fn reply_and_forward_reference_shapes() {
    // A reply (`MessageSubmitUtils.ts:67-72`, `MessageRequestUtils.ts:143-148`): the reference
    // with `type: 0` and the reply-mention toggle as `allowed_mentions.replied_user`.
    let reply = SendMessageRequest {
        content: "yes".to_owned(),
        nonce: "7".to_owned(),
        message_reference: Some(MessageReferenceRequest {
            message_id: sf("1554250000000000002"),
            channel_id: sf("1554245923565993984"),
            guild_id: None,
            r#type: 0,
            attachment_ids: Vec::new(),
            embed_indices: Vec::new(),
        }),
        allowed_mentions: Some(AllowedMentions {
            replied_user: false,
            ..AllowedMentions::default()
        }),
        flags: Some(0),
        ..SendMessageRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&reply).unwrap(),
        json!({
            "content": "yes",
            "nonce": "7",
            "message_reference": {
                "message_id": "1554250000000000002",
                "channel_id": "1554245923565993984",
                "type": 0
            },
            "allowed_mentions": {"replied_user": false},
            "flags": 0
        })
    );

    // A forward (`MessageCommands.tsx:1074-1087`): no content (the original sends `''`, which
    // `buildMessageCreateRequest` drops), the guild, `type: 1`.
    let forward = SendMessageRequest {
        nonce: "8".to_owned(),
        message_reference: Some(MessageReferenceRequest {
            message_id: sf("1554250000000000002"),
            channel_id: sf("1554245923565993984"),
            guild_id: Some(sf("1554245914976059392")),
            r#type: 1,
            attachment_ids: Vec::new(),
            embed_indices: Vec::new(),
        }),
        flags: Some(0),
        ..SendMessageRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&forward).unwrap(),
        json!({
            "nonce": "8",
            "message_reference": {
                "message_id": "1554250000000000002",
                "channel_id": "1554245923565993984",
                "guild_id": "1554245914976059392",
                "type": 1
            },
            "flags": 0
        })
    );

    // Stickers, a saved meme and TTS go out only when set.
    let sticker = SendMessageRequest {
        nonce: "9".to_owned(),
        sticker_ids: vec![sf("1554260000000000020")],
        favorite_meme_id: Some(sf("1554260000000000030")),
        tts: true,
        ..SendMessageRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&sticker).unwrap(),
        json!({
            "nonce": "9",
            "sticker_ids": ["1554260000000000020"],
            "favorite_meme_id": "1554260000000000030",
            "tts": true
        })
    );
}

#[test]
fn poll_send_and_vote_shapes() {
    // `fluxer_docs/src/content/docs/http-api/polls.mdx`, "Poll create object".
    let request = SendMessageRequest {
        nonce: "11".to_owned(),
        poll: Some(PollCreate {
            question: PollQuestion {
                text: "Lunch?".to_owned(),
            },
            answers: vec![
                PollCreateAnswer {
                    poll_media: PollMedia {
                        text: "Pizza".to_owned(),
                        emoji: Some(ReactionEmoji {
                            id: None,
                            name: "🍕".to_owned(),
                            animated: false,
                        }),
                    },
                },
                PollCreateAnswer {
                    poll_media: PollMedia {
                        text: "Sushi".to_owned(),
                        emoji: None,
                    },
                },
            ],
            duration: PollCreate::DEFAULT_DURATION_HOURS,
            allow_multiselect: true,
            anonymous_voting: false,
            results_visibility: PollResultsVisibility::Always,
        }),
        ..SendMessageRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&request).unwrap(),
        json!({
            "nonce": "11",
            "poll": {
                "question": {"text": "Lunch?"},
                "answers": [
                    {"poll_media": {"text": "Pizza", "emoji": {"name": "🍕"}}},
                    {"poll_media": {"text": "Sushi"}}
                ],
                "duration": 24,
                "allow_multiselect": true,
                "results_visibility": 0
            }
        })
    );
    // Removing the votes sends an empty list, not an empty body.
    assert_eq!(
        serde_json::to_value(PollVoteRequest { answer_ids: vec![] }).unwrap(),
        json!({"answer_ids": []})
    );
}

#[test]
fn allowed_mentions_shape() {
    // The original only ever sends `{replied_user}`; `parse` absent means "parse everything"
    // to the server (`MessageMentionService.ts:219-227`), so empty lists stay off the wire.
    assert_eq!(
        serde_json::to_value(AllowedMentions {
            replied_user: true,
            ..AllowedMentions::default()
        })
        .unwrap(),
        json!({"replied_user": true})
    );
    assert_eq!(
        serde_json::to_value(AllowedMentions {
            parse: vec![
                MentionParse::Users,
                MentionParse::Roles,
                MentionParse::Everyone
            ],
            users: vec![],
            roles: vec![],
            replied_user: false,
        })
        .unwrap(),
        json!({"parse": ["users", "roles", "everyone"], "replied_user": false})
    );
    assert_eq!(
        serde_json::to_value(AllowedMentions {
            parse: vec![],
            users: vec![sf("1554240000000000002")],
            roles: vec![sf("1554240000000000099")],
            replied_user: true,
        })
        .unwrap(),
        json!({"users": ["1554240000000000002"], "roles": ["1554240000000000099"], "replied_user": true})
    );
}

#[test]
fn multipart_payload_ids_are_indices() {
    // `MessageAttachmentUtils.ts:29-38`: `id: String(index)`, `title: filename`, `flags`.
    let request = SendMessageRequest {
        content: "two files".to_owned(),
        nonce: "10".to_owned(),
        attachments: vec![
            AttachmentPayload {
                id: AttachmentPayloadId::Index(0),
                filename: "cat.png".to_owned(),
                upload_filename: None,
                file_size: None,
                content_type: None,
                title: Some("cat.png".to_owned()),
                description: None,
                flags: 0,
                duration: None,
                waveform: None,
            },
            AttachmentPayload {
                id: AttachmentPayloadId::Index(1),
                filename: "spoiler.png".to_owned(),
                upload_filename: None,
                file_size: None,
                content_type: None,
                title: Some("spoiler.png".to_owned()),
                description: Some("a cat in a box".to_owned()),
                flags: 8,
                duration: None,
                waveform: None,
            },
        ],
        ..SendMessageRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&request).unwrap()["attachments"],
        json!([
            {"id": "0", "filename": "cat.png", "title": "cat.png", "flags": 0},
            {"id": "1", "filename": "spoiler.png", "title": "spoiler.png", "description": "a cat in a box", "flags": 8}
        ])
    );

    // The server coerces both forms (`AttachmentSchemas.ts:31-32,49-51`); so does the client.
    for (wire, id) in [
        (json!("0"), AttachmentPayloadId::Index(0)),
        (json!(3), AttachmentPayloadId::Index(3)),
        (
            json!("1554250000000000077"),
            AttachmentPayloadId::Snowflake(sf("1554250000000000077")),
        ),
    ] {
        let parsed: AttachmentPayloadId = serde_json::from_value(wire.clone()).expect("id");
        assert_eq!(parsed, id, "{wire}");
    }
    // An edit keeps an existing attachment by its snowflake.
    assert_eq!(
        serde_json::to_value(AttachmentPayloadId::Snowflake(sf("1554250000000000077"))).unwrap(),
        json!("1554250000000000077")
    );
}

/// A voice message's attachment carries its whole seconds and waveform
/// (`MessageAttachmentUtils.ts:36-37`); others leave both out (#298).
#[test]
fn voice_message_payload_has_duration_and_waveform() {
    let payload = AttachmentPayload {
        id: AttachmentPayloadId::Index(0),
        filename: "voice-message.ogg".to_owned(),
        upload_filename: None,
        file_size: None,
        content_type: None,
        title: Some("voice-message.ogg".to_owned()),
        description: None,
        flags: 0,
        duration: Some(4),
        waveform: Some("AAECAw==".to_owned()),
    };
    let value = serde_json::to_value(&payload).unwrap();
    assert_eq!(value["duration"], json!(4));
    assert_eq!(value["waveform"], json!("AAECAw=="));
    let back: AttachmentPayload = serde_json::from_value(value).unwrap();
    assert_eq!(back, payload);
}

#[test]
fn presigned_payload_has_upload_filename() {
    // `MessageQueue.tsx:691-699`: the multipart metadata plus the presigned upload's key.
    let payload = AttachmentPayload {
        id: AttachmentPayloadId::Index(0),
        filename: "cat.png".to_owned(),
        upload_filename: Some("attachments/uploads/1/8a1f3c/cat.png".to_owned()),
        file_size: Some(48_213),
        content_type: Some("image/png".to_owned()),
        title: Some("cat.png".to_owned()),
        description: None,
        flags: 0,
        duration: None,
        waveform: None,
    };
    assert_eq!(
        serde_json::to_value(&payload).unwrap(),
        json!({
            "id": "0",
            "filename": "cat.png",
            "upload_filename": "attachments/uploads/1/8a1f3c/cat.png",
            "file_size": 48213,
            "content_type": "image/png",
            "title": "cat.png",
            "flags": 0
        })
    );

    // `AttachmentUploadPlan.ts:81-88`.
    let presign = PresignRequest {
        attachments: vec![PresignItem {
            id: 0,
            filename: "cat.png".to_owned(),
            file_size: 48_213,
            content_type: "image/png".to_owned(),
        }],
    };
    assert_eq!(
        serde_json::to_value(&presign).unwrap(),
        json!({"attachments": [{"id": "0", "filename": "cat.png", "file_size": 48213, "content_type": "image/png"}]})
    );

    // `AttachmentUploadSchemas.ts:74-89`.
    let complete = CompleteUploadsRequest {
        uploads: vec![CompleteUpload {
            upload_filename: "attachments/uploads/1/9b2e4d/talk.mp4".to_owned(),
            upload_id: "2~mUlTiPaRtUpLoAdId".to_owned(),
        }],
    };
    assert_eq!(
        serde_json::to_value(&complete).unwrap(),
        json!({"uploads": [{"upload_filename": "attachments/uploads/1/9b2e4d/talk.mp4", "upload_id": "2~mUlTiPaRtUpLoAdId"}]})
    );
}

#[test]
fn edit_request_sends_only_what_changes() {
    let content = EditMessageRequest {
        content: Some("edited".to_owned()),
        ..EditMessageRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&content).unwrap(),
        json!({"content": "edited"})
    );
    // Suppressing embeds is a flags-only edit; removing an attachment sends the ones kept.
    let suppress = EditMessageRequest {
        flags: Some(4),
        attachments: Some(vec![AttachmentPayload {
            id: AttachmentPayloadId::Snowflake(sf("1554250000000000077")),
            filename: "cat.png".to_owned(),
            upload_filename: None,
            file_size: None,
            content_type: None,
            title: None,
            description: None,
            flags: 0,
            duration: None,
            waveform: None,
        }]),
        ..EditMessageRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&suppress).unwrap(),
        json!({"flags": 4, "attachments": [{"id": "1554250000000000077", "filename": "cat.png", "flags": 0}]})
    );
    // Removing every attachment is an empty list, not an absent key.
    let none_left = EditMessageRequest {
        attachments: Some(vec![]),
        ..EditMessageRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&none_left).unwrap(),
        json!({"attachments": []})
    );
    // An edit carries `allowed_mentions` when set (`buildMessageEditRequest`,
    // `MessageRequestUtils.ts:164-180`), e.g. the reply-mention toggle kept from the send.
    let mentions = EditMessageRequest {
        content: Some("edited".to_owned()),
        allowed_mentions: Some(AllowedMentions {
            replied_user: false,
            ..AllowedMentions::default()
        }),
        ..EditMessageRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&mentions).unwrap(),
        json!({"content": "edited", "allowed_mentions": {"replied_user": false}})
    );
}

#[test]
fn presign_response_both_modes_and_debug_hides_urls() {
    let response: PresignResponse = fixture("presigned_uploads");
    assert_eq!(response.attachments.len(), 2);

    let single = &response.attachments[0];
    assert_eq!(single.id, 0);
    assert_eq!(
        single.upload_filename,
        "attachments/uploads/1554245923565993984/8a1f3c/cat.png"
    );
    let UploadMode::Singlepart { upload_url } = &single.upload_mode else {
        panic!("singlepart: {single:?}")
    };
    assert!(
        upload_url
            .expose_secret()
            .ends_with("X-Amz-Signature=deadbeef")
    );

    let multi = &response.attachments[1];
    assert_eq!(multi.id, 1);
    let UploadMode::Multipart {
        upload_id,
        part_size,
        parts,
    } = &multi.upload_mode
    else {
        panic!("multipart: {multi:?}")
    };
    assert_eq!(upload_id, "2~mUlTiPaRtUpLoAdId");
    assert_eq!(*part_size, 10_485_760);
    assert_eq!(
        parts
            .iter()
            .map(|part| part.part_number)
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert!(parts[1].upload_url.expose_secret().contains("partNumber=2"));

    // The presigned URLs are credentials: no Debug output carries them.
    let debug = format!("{response:?} {single:?} {multi:?} {:?}", parts[0]);
    assert!(!debug.contains("X-Amz-Signature"), "{debug}");
    assert!(!debug.contains("s3.example.invalid"), "{debug}");
    assert!(debug.contains("upload_filename"), "{debug}");

    // An unknown upload mode is an error, not a panic.
    let unknown = json!({"attachments": [{"upload_mode": "carrier-pigeon", "id": 0, "filename": "a", "upload_filename": "k"}]});
    assert!(serde_json::from_value::<PresignResponse>(unknown).is_err());
}

#[test]
fn search_indexing_200_parses_as_indexing() {
    // `MessageResponseSchemas.ts:229-233`: a 200 with `{indexing: true}`, not an error status.
    let response: SearchResponse = fixture("search_indexing");
    assert_eq!(response, SearchResponse::Indexing);
    assert_eq!(
        serde_json::to_value(&response).unwrap(),
        json!({"indexing": true})
    );
}

#[test]
fn search_results_parse() {
    let SearchResponse::Results(results) = fixture::<SearchResponse>("search_results") else {
        panic!("results")
    };
    assert_eq!(results.total, 31);
    assert_eq!((results.hits_per_page, results.page), (25, 1));
    assert_eq!(results.messages.len(), 1);
    assert_eq!(
        results.messages[0].content,
        "the release checklist is pinned"
    );
    assert_eq!(results.channels.len(), 1);
    assert_eq!(results.channels[0].name.as_deref(), Some("general"));
    assert!(results.threads.is_empty() && results.members.is_empty());

    // A message the client cannot read costs that message, not the page.
    let mut broken = fixture_value("search_results");
    broken["messages"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "not a snowflake"}));
    let SearchResponse::Results(results) =
        serde_json::from_value::<SearchResponse>(broken).expect("lenient")
    else {
        panic!("results")
    };
    assert_eq!(results.messages.len(), 1);
}

#[test]
fn search_request_sends_only_set_filters() {
    let request = SearchRequest {
        content: Some("checklist".to_owned()),
        channel_id: vec![sf("1554245923565993984")],
        author_id: vec![sf("1554240000000000002")],
        has: vec![SearchHas::Image, SearchHas::Link],
        exclude_has: vec![SearchHas::Sticker],
        pinned: Some(true),
        sort_by: Some(SearchSortBy::Relevance),
        sort_order: Some(SearchSortOrder::Asc),
        scope: Some(SearchScope::OpenDmsAndAllGuilds),
        context_guild_id: Some(sf("1554245914976059392")),
        hits_per_page: Some(25),
        page: Some(2),
        ..SearchRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&request).unwrap(),
        json!({
            "hits_per_page": 25,
            "page": 2,
            "content": "checklist",
            "channel_id": ["1554245923565993984"],
            "author_id": ["1554240000000000002"],
            "has": ["image", "link"],
            "exclude_has": ["sticker"],
            "pinned": true,
            "sort_by": "relevance",
            "sort_order": "asc",
            "scope": "open_dms_and_all_guilds",
            "context_guild_id": "1554245914976059392"
        })
    );
    assert_eq!(
        serde_json::to_value(SearchRequest::default()).unwrap(),
        json!({})
    );
}

#[test]
fn pins_page_before_is_iso_timestamp() {
    // `MessageRequestSchemas.ts:461-470`: `before` is a date, not a snowflake.
    let query = PinsQuery {
        limit: 50,
        before: Some(ts("2026-11-12T09:41:00.000Z")),
    };
    assert_eq!(
        serde_json::to_value(query).unwrap(),
        json!({"limit": 50, "before": "2026-11-12T09:41:00.000Z"})
    );
    assert_eq!(
        serde_json::to_value(PinsQuery {
            limit: 25,
            before: None
        })
        .unwrap(),
        json!({"limit": 25})
    );

    let page: PinsPage = fixture("pins_page");
    assert!(page.has_more);
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].pinned_at, ts("2026-11-12T09:41:00.000Z"));
    assert!(page.items[0].message.pinned);
    // The next page starts before the oldest pin of this one.
    let next = PinsQuery {
        limit: 50,
        before: Some(page.items[0].pinned_at),
    };
    assert_eq!(
        serde_json::to_value(next).unwrap()["before"],
        json!("2026-11-12T09:41:00.000Z")
    );
}

#[test]
fn reaction_users_page_parses() {
    let page: ReactionUsersPage = fixture("reaction_users");
    assert_eq!(page.items.len(), 2);
    assert!(page.has_more);
    assert_eq!(page.next_after, Some(sf("1554240000000000003")));
    let last: ReactionUsersPage =
        serde_json::from_value(json!({"items": [], "has_more": false, "next_after": null}))
            .expect("last page");
    assert_eq!(last.next_after, None);
    // `next_after` is nullable, not optional: it is written back as `null`.
    assert_eq!(
        serde_json::to_value(&last).unwrap()["next_after"],
        Value::Null
    );
}

#[test]
fn saved_messages_and_mentions_parse() {
    let saved: Vec<SavedMessage> = fixture("saved_messages");
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[0].status, SavedMessageStatus::Available);
    assert_eq!(saved[0].id, saved[0].message_id);
    assert_eq!(
        saved[0].message.as_ref().map(|m| m.content.as_str()),
        Some("save this for later")
    );
    assert_eq!(saved[1].status, SavedMessageStatus::MissingPermissions);
    assert!(saved[1].message.is_none());

    // One message asked for `with_saved=true`; without the field, or with one that is no
    // boolean, the state is not known.
    let mut message = fixture_value("message_with_saved");
    let state = |message: &Value| -> SavedState {
        serde_json::from_value(message.clone()).expect("saved state")
    };
    assert_eq!(state(&message).id, sf("1554250000000000002"));
    assert_eq!(state(&message).saved, Some(true));
    message["saved"] = json!("yes");
    assert_eq!(state(&message).saved, None);
    message.as_object_mut().expect("message").remove("saved");
    assert_eq!(state(&message).saved, None);

    let mentions: Vec<Message> = fixture("mentions");
    assert_eq!(mentions.len(), 1);
    assert_eq!(mentions[0].mentions[0].id, sf("1554240000000000001"));

    // `UserRequestSchemas.ts:628-637`: the filters the server defaults to true go out only
    // when set.
    let query = MentionsQuery {
        limit: 25,
        before: Some(sf("1554250000000000003")),
        roles: None,
        everyone: Some(false),
        guilds: None,
    };
    assert_eq!(
        serde_json::to_value(query).unwrap(),
        json!({"limit": 25, "before": "1554250000000000003", "everyone": false})
    );
}

#[test]
fn relationships_parse_with_and_without_user() {
    let list: Vec<Relationship> = fixture("relationships");
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].r#type, RelationshipType::Friend);
    assert_eq!(list[0].nickname.as_deref(), Some("Ada"));
    assert!(list[0].since.is_some());
    assert_eq!(
        list[0].user.as_ref().map(|u| u.username.as_str()),
        Some("ada")
    );
    assert_eq!(list[1].r#type, RelationshipType::OutgoingRequest);
    assert!(list[1].since.is_none());

    // In READY the user is left out (`session_ready_collect:strip_user_from_relationships`).
    let ready: Relationship =
        serde_json::from_value(json!({"id": "1554240000000000002", "type": 2, "nickname": null}))
            .expect("ready form");
    assert_eq!(ready.r#type, RelationshipType::Blocked);
    assert!(ready.user.is_none());
    let future: Relationship =
        serde_json::from_value(json!({"id": "1", "type": 9, "nickname": null})).expect("future");
    assert_eq!(future.r#type, RelationshipType::Unknown(9));
    assert_eq!(serde_json::to_value(&future).unwrap()["type"], json!(9));
}

#[test]
fn group_dm_requests_and_nicks() {
    // `UserRequestSchemas.ts:273-288`: the group form of `POST /users/@me/channels`.
    assert_eq!(
        serde_json::to_value(CreateGroupDmRequest {
            recipients: vec![sf("1554240000000000002"), sf("1554240000000000003")],
        })
        .unwrap(),
        json!({"recipients": ["1554240000000000002", "1554240000000000003"]})
    );

    // `useEditGroupForm.tsx:180-192`: the name always (null clears it), the icon only when it
    // changed (null removes it).
    assert_eq!(
        serde_json::to_value(EditChannelRequest {
            name: Some("Weekend plans".to_owned()),
            icon: None,
        })
        .unwrap(),
        json!({"name": "Weekend plans"})
    );
    assert_eq!(
        serde_json::to_value(EditChannelRequest {
            name: None,
            icon: Some(None),
        })
        .unwrap(),
        json!({"name": null, "icon": null})
    );
    assert_eq!(
        serde_json::to_value(EditChannelRequest {
            name: Some("g".to_owned()),
            icon: Some(Some("data:image/png;base64,iVBORw0KGgo=".to_owned())),
        })
        .unwrap(),
        json!({"name": "g", "icon": "data:image/png;base64,iVBORw0KGgo="})
    );

    let group: Channel = fixture("group_dm");
    assert_eq!(group.recipients.len(), 2);
    assert_eq!(
        group
            .nicks
            .get(&sf("1554240000000000003"))
            .map(String::as_str),
        Some("Bobby")
    );
}

#[test]
fn user_settings_accessor_defaults() {
    // The original's defaults (`fluxer_app/src/features/user/state/UserSettings.ts:309-316`).
    let empty = UserSettings::from(json!({}));
    assert!(empty.render_embeds());
    assert!(empty.inline_attachment_media());
    assert!(empty.inline_embed_media());
    assert!(empty.render_reactions());
    assert_eq!(empty.render_spoilers(), RenderSpoilers::OnClick);
    assert_eq!(empty.synced_preferences(), None);

    let set = UserSettings::from(json!({
        "render_embeds": false,
        "inline_attachment_media": false,
        "inline_embed_media": false,
        "render_reactions": false,
        "render_spoilers": 0,
        "synced_preferences": "CgIIAQ=="
    }));
    assert!(!set.render_embeds());
    assert!(!set.inline_attachment_media());
    assert!(!set.inline_embed_media());
    assert!(!set.render_reactions());
    assert_eq!(set.render_spoilers(), RenderSpoilers::Always);
    assert_eq!(set.synced_preferences(), Some("CgIIAQ=="));

    // Values of the wrong type or out of range read as the default, never panic.
    let odd = UserSettings::from(
        json!({"render_embeds": "yes", "render_spoilers": 7, "synced_preferences": 3}),
    );
    assert!(odd.render_embeds());
    assert_eq!(odd.render_spoilers(), RenderSpoilers::OnClick);
    assert_eq!(odd.synced_preferences(), None);
    assert_eq!(
        UserSettings::from(json!({"render_spoilers": 2})).render_spoilers(),
        RenderSpoilers::IfModerator
    );
}

#[test]
fn user_settings_patch_sends_only_set_fields() {
    assert_eq!(
        serde_json::to_value(UserSettingsPatch::default()).unwrap(),
        json!({})
    );
    let patch = UserSettingsPatch {
        render_embeds: Some(false),
        render_spoilers: Some(RenderSpoilers::IfModerator),
        synced_preferences: Some(Some("CgIIAQ==".to_owned())),
        synced_preferences_base_hash: Some(
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".to_owned(),
        ),
        ..UserSettingsPatch::default()
    };
    assert_eq!(
        serde_json::to_value(&patch).unwrap(),
        json!({
            "render_embeds": false,
            "render_spoilers": 2,
            "synced_preferences": "CgIIAQ==",
            "synced_preferences_base_hash": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        })
    );
}

/// The empty snapshot goes out as `null`, as the original sends it
/// (`fork:fluxer_app/src/features/user/state/UserSettings.ts:1097-1098`), and reads back the
/// same way; a patch without the member says nothing about it (#1212).
#[test]
fn user_settings_patch_sends_null_for_the_empty_snapshot() {
    let patch = UserSettingsPatch {
        synced_preferences: Some(None),
        synced_preferences_base_hash: Some("0".repeat(64)),
        ..UserSettingsPatch::default()
    };
    let wire = serde_json::to_value(&patch).unwrap();
    assert_eq!(
        wire,
        json!({"synced_preferences": null, "synced_preferences_base_hash": "0".repeat(64)})
    );
    let back: UserSettingsPatch = serde_json::from_value(wire).unwrap();
    assert_eq!(back.synced_preferences, Some(None));
    let absent: UserSettingsPatch = serde_json::from_value(json!({})).unwrap();
    assert_eq!(absent.synced_preferences, None);
    // An answer with `null` has the (empty) snapshot; one without the member says nothing.
    let null = fluxer_proto::UserSettings::from(json!({"synced_preferences": null}));
    assert!(null.has_synced_preferences());
    assert_eq!(null.synced_preferences(), None);
    assert!(!fluxer_proto::UserSettings::from(json!({})).has_synced_preferences());
    assert!(
        !fluxer_proto::UserSettings::from(json!({"synced_preferences": 3}))
            .has_synced_preferences()
    );
}

/// Voice messages (sub-project 15): the limit the recorder falls back to
/// (`VoiceMessageRecorder.tsx:164-167`, `LimitConstants.ts:74`).
#[test]
fn voice_message_limit_default() {
    use fluxer_proto::limits::{MAX_VOICE_MESSAGE_DURATION, default_limit};
    assert_eq!(MAX_VOICE_MESSAGE_DURATION, "max_voice_message_duration");
    assert_eq!(default_limit(MAX_VOICE_MESSAGE_DURATION), Some(1200.0));
}

/// A voice message's send as the original builds it (`VoiceMessageSendUtils.ts:20-68`,
/// `MessageQueue.tsx:500-508`): flag 8192, no content (an empty `content` is left out, as
/// for any send with files only), one attachment titled with its name, with `duration` and
/// `waveform`; on the presigned path also `upload_filename`, `file_size` and
/// `content_type: audio/mp4` (Review Focus 3).
#[test]
fn request_fixture_matches_the_original_shape() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/textchat/voice_message_request.json");
    let fixture: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let name = "voice-message-1764806400000.m4a";
    let attachment = AttachmentPayload {
        id: AttachmentPayloadId::Index(0),
        filename: name.to_owned(),
        upload_filename: None,
        file_size: None,
        content_type: None,
        title: Some(name.to_owned()),
        description: None,
        flags: 0,
        duration: Some(3),
        waveform: Some("AAAA".to_owned()),
    };
    let request = |attachment: AttachmentPayload| SendMessageRequest {
        content: String::new(),
        nonce: "1764806400000".to_owned(),
        flags: Some(8192),
        attachments: vec![attachment],
        ..SendMessageRequest::default()
    };
    let multipart = request(attachment.clone());
    assert_eq!(
        serde_json::to_value(&multipart).unwrap(),
        fixture["multipart"]
    );
    assert_eq!(
        serde_json::to_string(&multipart).unwrap(),
        r#"{"nonce":"1764806400000","flags":8192,"attachments":[{"id":"0","filename":"voice-message-1764806400000.m4a","title":"voice-message-1764806400000.m4a","flags":0,"duration":3,"waveform":"AAAA"}]}"#
    );
    let presigned = request(AttachmentPayload {
        upload_filename: Some(format!(
            "attachments/uploads/1554245923565993984/7a2b/{name}"
        )),
        file_size: Some(48_213),
        content_type: Some("audio/mp4".to_owned()),
        ..attachment
    });
    assert_eq!(
        serde_json::to_value(&presigned).unwrap(),
        fixture["presigned"]
    );
}

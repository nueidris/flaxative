//! Channel types (spec §18.3): forum, media, link, announcement and personal-notes channels,
//! thread administration, and their gateway frames, against the fixtures shaped from the fork's
//! server (`api/channel/ChannelMappers.ts`, `ThreadParentSettings.ts`, `ThreadMappers.ts`,
//! `S/channel/ForumRequestSchemas.ts`, `ThreadDispatch.ts`, `gw/guild/
//! guild_request_forum_unreads.erl`, `gw/guild/guild_thread_subscriptions.erl`).

use std::path::PathBuf;

use fluxer_proto::gateway::{
    Envelope, ForumUnreadRequest, ForumUnreads, GatewayEvent, GuildSubscription, LazyRequest,
    Opcode, RequestForumUnreads, ThreadMemberListUpdate,
};
use fluxer_proto::models::forum::{
    FORUM_TOPIC_MAX, FORUM_UNREAD_COUNT_CAP, FORUM_UNREADS_MAX_THREADS, MAX_APPLIED_TAGS,
    MAX_TAGS_PER_CHANNEL, POST_DATA_MAX_IDS, TAG_NAME_MAX, THREAD_SEARCH_LIMIT_MAX,
    THREAD_SEARCH_OFFSET_MAX,
};
use fluxer_proto::models::{
    ArchivedThreads, ArchivedThreadsQuery, AttachmentPayload, AttachmentPayloadId, Channel,
    ChannelFlags, CrosspostSource, DefaultReaction, EditThreadRequest, FollowChannelRequest,
    FollowedChannel, ForumLayout, ForumPostCreated, ForumPostMessage, ForumSortOrder, ForumTag,
    ForumTagSetting, Message, MessageFlags, PostData, PostDataRequest, PurgeResult, ReactionEmoji,
    SortOrder, StartForumPost, ThreadMemberSettingsPatch, ThreadMuteConfig, ThreadSearchQuery,
    ThreadSearchResponse, ThreadSortBy,
};
use fluxer_proto::{ChannelType, Snowflake, Timestamp, UserStatus};
use proptest::prelude::*;
use serde_json::{Value, json};

const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);
const FORUM: Snowflake = Snowflake(1_569_950_000_000_000_001);
const POST: Snowflake = Snowflake(1_569_950_000_000_000_201);
const OTHER_POST: Snowflake = Snowflake(1_569_950_000_000_000_202);
const PRIVATE_THREAD: Snowflake = Snowflake(1_569_950_000_000_000_301);
const ME: Snowflake = Snowflake(1_533_492_756_723_935_786);
const MAYA: Snowflake = Snowflake(1_533_771_692_336_222_210);
const BUG_TAG: Snowflake = Snowflake(1_569_950_000_000_000_101);
const FEATURE_TAG: Snowflake = Snowflake(1_569_950_000_000_000_102);

fn read(dir: &str, name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(dir)
        .join(name);
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

fn rest(name: &str) -> Value {
    read("rest", name)
}

fn channel(name: &str) -> Channel {
    serde_json::from_value(rest(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn dispatch(name: &str) -> GatewayEvent {
    let frame: Envelope = serde_json::from_value(read("gateway", name)).expect("envelope");
    let t = frame.t.clone().expect("t");
    GatewayEvent::from_dispatch(&t, frame.d.expect("d")).expect("typed dispatch")
}

/// Removes every `null` and empty list, as the models leave them out on write.
fn without_defaults(value: &mut Value) {
    if let Value::Object(map) = value {
        map.retain(|_, v| !(v.is_null() || v.as_array().is_some_and(Vec::is_empty)));
        map.values_mut().for_each(without_defaults);
    }
}

#[test]
fn forum_channel_fixture_parses_every_parent_field() {
    let forum = channel("channel_forum.json");
    assert_eq!(forum.r#type, ChannelType::GuildForum);
    assert_eq!(forum.flags, 16);
    assert_eq!(forum.channel_flags(), ChannelFlags::REQUIRE_TAG);
    assert!(forum.url.is_none());
    assert_eq!(forum.default_auto_archive_duration, None);
    assert_eq!(forum.default_thread_rate_limit_per_user, Some(0));
    assert_eq!(forum.default_sort_order, Some(ForumSortOrder::CreationTime));
    assert_eq!(forum.default_forum_layout, Some(ForumLayout::Grid));
    assert_eq!(forum.default_tag_setting, Some(ForumTagSetting::MatchSome));
    assert_eq!(
        forum.topic.as_deref(),
        Some("One idea per post. Tag it so others can find it.")
    );

    let reaction = forum.default_reaction_emoji.as_ref().expect("reaction");
    assert_eq!(
        reaction,
        &DefaultReaction {
            emoji_id: None,
            emoji_name: Some("👍".to_owned()),
        }
    );
    assert_eq!(
        reaction.as_reaction_emoji(),
        Some(ReactionEmoji {
            id: None,
            name: "👍".to_owned(),
            animated: false,
        })
    );

    let tags = &forum.available_tags;
    assert_eq!(tags.len(), 3);
    assert_eq!(
        tags[0],
        ForumTag {
            id: BUG_TAG,
            name: "Bug".to_owned(),
            moderated: false,
            emoji_id: None,
            emoji_name: Some("🐛".to_owned()),
        }
    );
    assert_eq!(
        tags[0].emoji().map(|emoji| (emoji.id, emoji.name)),
        Some((None, "🐛".to_owned()))
    );
    // A custom emoji: the id is what identifies it.
    assert_eq!(
        tags[1].emoji().map(|emoji| emoji.id),
        Some(Some(Snowflake(1_533_510_000_000_000_001)))
    );
    // No emoji at all.
    assert!(tags[2].moderated);
    assert_eq!(tags[2].emoji(), None);

    // Thread fields are absent on a parent.
    assert!(forum.applied_tags.is_empty() && forum.member_ids_preview.is_empty());
    assert!(!forum.newly_created);

    // Written back: every parent field the server sent that is not a default.
    let written = serde_json::to_value(&forum).expect("serialize");
    for key in [
        "flags",
        "default_thread_rate_limit_per_user",
        "available_tags",
        "default_reaction_emoji",
        "default_sort_order",
        "default_tag_setting",
        "default_forum_layout",
    ] {
        assert_eq!(written[key], rest("channel_forum.json")[key], "{key}");
    }
    // A tag's nullable emoji fields are always written, as the server does.
    assert_eq!(written["available_tags"][2]["emoji_id"], Value::Null);
    assert!(written["available_tags"][2].get("emoji_name").is_some());
}

#[test]
fn media_channel_has_no_layout() {
    let media = channel("channel_media.json");
    assert_eq!(media.r#type, ChannelType::GuildMedia);
    assert_eq!(media.default_forum_layout, None);
    assert_eq!(
        media.channel_flags(),
        ChannelFlags::REQUIRE_TAG | ChannelFlags::HIDE_MEDIA_DOWNLOAD_OPTIONS
    );
    assert!(
        media
            .channel_flags()
            .contains(ChannelFlags::HIDE_MEDIA_DOWNLOAD_OPTIONS)
    );
    assert_eq!(media.default_tag_setting, Some(ForumTagSetting::MatchAll));
    assert_eq!(media.default_auto_archive_duration, Some(10080));
    assert_eq!(media.default_thread_rate_limit_per_user, Some(30));
    assert_eq!(media.default_reaction_emoji, None);
    assert_eq!(media.default_sort_order, None);
    assert!(media.available_tags.is_empty());
    let written = serde_json::to_value(&media).expect("serialize");
    assert!(written.get("default_forum_layout").is_none());
}

#[test]
fn text_parent_only_set_defaults() {
    // An announcement channel is a text parent: only the defaults that are set, nothing of the
    // forum fields (`mapThreadParentFields`, `ThreadParentSettings.ts:184-194`).
    let releases = channel("channel_announcement.json");
    assert_eq!(releases.r#type, ChannelType::GuildAnnouncement);
    assert_eq!(releases.default_auto_archive_duration, Some(1440));
    assert_eq!(releases.default_thread_rate_limit_per_user, None);
    assert_eq!(releases.flags, 0);
    assert!(releases.available_tags.is_empty());
    assert_eq!(releases.default_tag_setting, None);
    assert_eq!(releases.default_reaction_emoji, None);
    assert_eq!(releases.default_sort_order, None);
    assert_eq!(releases.default_forum_layout, None);

    let written = serde_json::to_value(&releases).expect("serialize");
    for key in [
        "flags",
        "available_tags",
        "default_tag_setting",
        "default_thread_rate_limit_per_user",
        "default_forum_layout",
        "url",
    ] {
        assert!(
            written.get(key).is_none(),
            "{key} written for a text parent"
        );
    }
    assert_eq!(written["default_auto_archive_duration"], 1440);
}

#[test]
fn link_channel_url() {
    let docs = channel("channel_link.json");
    assert_eq!(docs.r#type, ChannelType::GuildLink);
    assert_eq!(
        docs.url.as_deref(),
        Some("https://example.org/handbook/getting-started")
    );
    assert_eq!(docs.last_message_id, None);
    let written = serde_json::to_value(&docs).expect("serialize");
    assert_eq!(
        written["url"],
        "https://example.org/handbook/getting-started"
    );
    // A malformed url costs the url, not the channel.
    let mut odd = rest("channel_link.json");
    odd["url"] = json!(42);
    let odd: Channel = serde_json::from_value(odd).expect("lenient");
    assert_eq!(odd.url, None);
}

#[test]
fn personal_notes_channel_parses() {
    let notes = channel("channel_personal_notes.json");
    assert_eq!(notes.r#type, ChannelType::DmPersonalNotes);
    // Its id is the user's id.
    assert_eq!(notes.id, ME);
    assert_eq!(notes.guild_id, None);
    assert!(notes.recipients.is_empty());
    assert_eq!(
        notes.last_message_id,
        Some(Snowflake(1_569_950_000_000_000_601))
    );
}

#[test]
fn private_thread_invitable_and_post_applied_tags() {
    let private = channel("thread_private.json");
    assert_eq!(private.id, PRIVATE_THREAD);
    assert_eq!(private.r#type, ChannelType::PrivateThread);
    let meta = private.thread_metadata.as_ref().expect("metadata");
    assert_eq!(meta.invitable, Some(false));
    assert!(private.applied_tags.is_empty() && private.member_ids_preview.is_empty());

    // Public and announcement threads carry no `invitable`.
    let announcement = channel("thread_announcement.json");
    assert_eq!(announcement.r#type, ChannelType::AnnouncementThread);
    let meta = announcement.thread_metadata.as_ref().expect("metadata");
    assert_eq!(meta.invitable, None);
    assert!(meta.archived && meta.locked);

    // A forum post carries its tags and the member preview.
    let created: ForumPostCreated =
        serde_json::from_value(rest("forum_post_created.json")).expect("post");
    assert_eq!(created.thread.applied_tags, [FEATURE_TAG]);
    assert_eq!(created.thread.member_ids_preview, [ME]);
    assert_eq!(
        created
            .thread
            .thread_metadata
            .as_ref()
            .and_then(|meta| meta.invitable),
        None
    );
}

#[test]
fn old_channel_fixtures_round_trip_unchanged() {
    // The new fields are left out while they hold nothing, so what the client writes for the
    // channels it already knew is byte for byte what it wrote before.
    for name in [
        "channel_text.json",
        "channel_voice.json",
        "channel_dm.json",
        "group_dm.json",
    ] {
        let fixture = rest(name);
        let model: Channel = serde_json::from_value(fixture.clone()).expect(name);
        let written = serde_json::to_value(&model).expect(name);
        for key in [
            "url",
            "flags",
            "applied_tags",
            "member_ids_preview",
            "available_tags",
            "default_reaction_emoji",
            "default_sort_order",
            "default_forum_layout",
            "default_tag_setting",
            "default_auto_archive_duration",
            "default_thread_rate_limit_per_user",
            "newly_created",
        ] {
            assert!(written.get(key).is_none(), "{name}: {key} invented");
        }
        let again: Channel = serde_json::from_value(written).expect(name);
        assert_eq!(again, model, "{name}");
    }

    // `THREAD_CREATE`'s `newly_created` is read but never written.
    let mut created = read("gateway", "thread_create.json")["d"].clone();
    let thread: Channel = serde_json::from_value(created.clone()).expect("thread");
    assert!(thread.newly_created);
    let written = serde_json::to_value(&thread).expect("serialize");
    assert!(written.get("newly_created").is_none());
    created
        .as_object_mut()
        .expect("object")
        .remove("newly_created");
    created.as_object_mut().expect("object").remove("flags");
    without_defaults(&mut created);
    assert_eq!(written, created);
}

#[test]
fn start_forum_post_shape_has_no_nonce_or_type() {
    let post = StartForumPost {
        name: "Drag and drop between channels".to_owned(),
        auto_archive_duration: Some(4320),
        rate_limit_per_user: None,
        applied_tags: vec![FEATURE_TAG],
        message: ForumPostMessage {
            content: "It would be great".to_owned(),
            flags: None,
            attachments: vec![],
            sticker_ids: vec![],
        },
    };
    assert_eq!(
        serde_json::to_value(&post).unwrap(),
        json!({
            "name": "Drag and drop between channels",
            "auto_archive_duration": 4320,
            "applied_tags": ["1569950000000000102"],
            "message": {"content": "It would be great"},
        })
    );

    // With files, flags and stickers; no tags, no archive duration.
    let with_files = StartForumPost {
        name: "Sunset".to_owned(),
        auto_archive_duration: None,
        rate_limit_per_user: Some(10),
        applied_tags: vec![],
        message: ForumPostMessage {
            content: String::new(),
            flags: Some(4),
            attachments: vec![AttachmentPayload {
                id: AttachmentPayloadId::Index(0),
                filename: "sunset.png".to_owned(),
                upload_filename: None,
                file_size: None,
                content_type: None,
                title: Some("sunset.png".to_owned()),
                description: None,
                flags: 0,
                duration: None,
                waveform: None,
            }],
            sticker_ids: vec![Snowflake(7)],
        },
    };
    let value = serde_json::to_value(&with_files).unwrap();
    assert_eq!(value["rate_limit_per_user"], 10);
    assert!(value.get("applied_tags").is_none());
    assert!(value.get("auto_archive_duration").is_none());
    let message = value["message"].as_object().expect("message");
    assert_eq!(message["content"], "");
    assert_eq!(message["flags"], 4);
    assert_eq!(message["attachments"][0]["id"], "0");
    assert_eq!(message["sticker_ids"], json!(["7"]));
    for key in [
        "nonce",
        "type",
        "message_reference",
        "favorite_meme_id",
        "tts",
    ] {
        assert!(value.get(key).is_none(), "{key} on the post");
        assert!(message.get(key).is_none(), "{key} on the message");
    }
}

#[test]
fn forum_post_created_flattens_thread_and_message() {
    let fixture = rest("forum_post_created.json");
    let created: ForumPostCreated = serde_json::from_value(fixture.clone()).expect("created");
    assert_eq!(created.thread.id, POST);
    assert_eq!(created.thread.parent_id, Some(FORUM));
    assert_eq!(created.thread.r#type, ChannelType::PublicThread);
    let message = created.message.as_ref().expect("starter");
    // The starter's id is the post's id.
    assert_eq!(message.id, created.thread.id);
    assert_eq!(message.channel_id, POST);

    // Written back flat, as the server sent it: the thread's fields beside `message`.
    let written = serde_json::to_value(&created).expect("serialize");
    assert!(written.get("thread").is_none());
    for key in [
        "id",
        "type",
        "parent_id",
        "name",
        "applied_tags",
        "member_ids_preview",
    ] {
        assert_eq!(written[key], fixture[key], "{key}");
    }
    assert_eq!(written["message"]["id"], fixture["message"]["id"]);
    let again: ForumPostCreated = serde_json::from_value(written).expect("reads back");
    assert_eq!(again, created);

    // Without `message` (the server's schema makes it optional).
    let mut bare = rest("forum_post_created.json");
    bare.as_object_mut().expect("object").remove("message");
    let bare: ForumPostCreated = serde_json::from_value(bare).expect("no message");
    assert!(bare.message.is_none());
    assert_eq!(bare.thread.id, POST);
}

#[test]
fn thread_search_query_repeats_tag_and_defaults() {
    let defaults = ThreadSearchQuery::default();
    assert_eq!(defaults.sort_by, ThreadSortBy::LastMessageTime);
    assert_eq!(defaults.sort_order, SortOrder::Desc);
    assert_eq!(defaults.limit, THREAD_SEARCH_LIMIT_MAX);
    assert_eq!(defaults.offset, 0);
    assert_eq!(
        defaults.to_query(),
        [
            ("sort_by", "last_message_time".to_owned()),
            ("sort_order", "desc".to_owned()),
            ("limit", "25".to_owned()),
            ("offset", "0".to_owned()),
        ]
    );

    // As `ForumPosts.ts:138-159` builds it: name, each tag, the setting only with several
    // tags, archived, then sort, order, limit and offset.
    let archived = ThreadSearchQuery {
        name: Some("dark mode".to_owned()),
        tags: vec![BUG_TAG, FEATURE_TAG],
        tag_setting: ForumTagSetting::MatchAll,
        archived: Some(true),
        sort_by: ThreadSortBy::Relevance,
        offset: 50,
        ..ThreadSearchQuery::default()
    };
    assert_eq!(
        archived.to_query(),
        [
            ("name", "dark mode".to_owned()),
            ("tag", "1569950000000000101".to_owned()),
            ("tag", "1569950000000000102".to_owned()),
            ("tag_setting", "match_all".to_owned()),
            ("archived", "true".to_owned()),
            ("sort_by", "relevance".to_owned()),
            ("sort_order", "desc".to_owned()),
            ("limit", "25".to_owned()),
            ("offset", "50".to_owned()),
        ]
    );

    // One tag: no setting. Out-of-range limit and offset are clamped to the server's range.
    let one = ThreadSearchQuery {
        name: Some(String::new()),
        tags: vec![BUG_TAG],
        tag_setting: ForumTagSetting::MatchAll,
        sort_by: ThreadSortBy::CreationTime,
        sort_order: SortOrder::Asc,
        limit: 0,
        offset: 20_000,
        ..ThreadSearchQuery::default()
    };
    assert_eq!(
        one.to_query(),
        [
            ("tag", "1569950000000000101".to_owned()),
            ("sort_by", "creation_time".to_owned()),
            ("sort_order", "asc".to_owned()),
            ("limit", "1".to_owned()),
            ("offset", THREAD_SEARCH_OFFSET_MAX.to_string()),
        ]
    );
    assert_eq!(ThreadSortBy::ArchiveTime.as_str(), "archive_time");
}

#[test]
fn thread_search_202_is_not_ready() {
    let response: ThreadSearchResponse =
        serde_json::from_value(rest("thread_search_not_ready.json")).expect("not ready");
    assert_eq!(
        response,
        ThreadSearchResponse::NotReady { retry_after_s: 2.0 }
    );

    // A fractional or missing `retry_after` (the original falls back to one second).
    let half: ThreadSearchResponse = serde_json::from_value(
        json!({"code": "SEARCH_INDEX_NOT_READY", "message": "m", "retry_after": 0.5}),
    )
    .expect("fraction");
    assert_eq!(half, ThreadSearchResponse::NotReady { retry_after_s: 0.5 });
    let missing: ThreadSearchResponse =
        serde_json::from_value(json!({"code": "SEARCH_INDEX_NOT_READY"})).expect("missing");
    assert_eq!(
        missing,
        ThreadSearchResponse::NotReady { retry_after_s: 1.0 }
    );

    // Written back in the server's shape.
    let written = serde_json::to_value(&response).expect("serialize");
    assert_eq!(written["code"], "SEARCH_INDEX_NOT_READY");
    assert_eq!(written["retry_after"], 2);
}

#[test]
fn thread_search_results_with_first_messages() {
    let response: ThreadSearchResponse =
        serde_json::from_value(rest("thread_search.json")).expect("results");
    let ThreadSearchResponse::Results(results) = response else {
        panic!("not results: {response:?}");
    };
    assert!(results.has_more);
    assert_eq!(results.total_results, 27);
    let ids: Vec<_> = results.threads.iter().map(|thread| thread.id).collect();
    assert_eq!(ids, [POST, OTHER_POST]);
    assert_eq!(results.threads[1].applied_tags, [BUG_TAG, FEATURE_TAG]);
    assert_eq!(results.members.len(), 1);
    assert_eq!(results.members[0].id, Some(OTHER_POST));
    let firsts: Vec<_> = results.first_messages.iter().map(|m| m.id).collect();
    assert_eq!(firsts, [POST, OTHER_POST]);

    // A text parent's search has no `first_messages`; an unreadable thread costs that thread.
    let mut text = rest("thread_search.json");
    text.as_object_mut()
        .expect("object")
        .remove("first_messages");
    text["threads"][1] = json!({"id": "nope"});
    let ThreadSearchResponse::Results(text) = serde_json::from_value(text).expect("text parent")
    else {
        panic!("not results");
    };
    assert!(text.first_messages.is_empty());
    assert_eq!(text.threads.len(), 1);
}

#[test]
fn post_data_map_with_null_owner() {
    let data: PostData = serde_json::from_value(rest("post_data.json")).expect("post data");
    assert_eq!(data.threads.len(), 2);
    let known = &data.threads[&OTHER_POST];
    assert_eq!(
        known.owner.as_ref().map(|owner| owner.user.id()),
        Some(MAYA)
    );
    assert_eq!(known.first_message.as_ref().map(|m| m.id), Some(OTHER_POST));
    let gone = &data.threads[&Snowflake(1_569_950_000_000_000_203)];
    assert!(gone.owner.is_none() && gone.first_message.is_none());

    // The nullable members are written as `null`.
    let written = serde_json::to_value(&data).expect("serialize");
    assert_eq!(
        written["threads"]["1569950000000000203"],
        json!({"owner": null, "first_message": null})
    );

    let request = PostDataRequest {
        thread_ids: vec![POST, OTHER_POST],
    };
    assert_eq!(
        serde_json::to_value(&request).unwrap(),
        json!({"thread_ids": ["1569950000000000201", "1569950000000000202"]})
    );
}

#[test]
fn archived_threads_before_is_iso() {
    let before: Timestamp = "2026-11-08T10:00:00.000Z".parse().expect("timestamp");
    let query = ArchivedThreadsQuery {
        before: Some(before),
        limit: 25,
    };
    assert_eq!(
        query.to_query(),
        [
            ("before", "2026-11-08T10:00:00.000Z".to_owned()),
            ("limit", "25".to_owned()),
        ]
    );
    // The first page has no `before`; the limit is kept within 2–100.
    let first = ArchivedThreadsQuery {
        before: None,
        limit: 1,
    };
    assert_eq!(first.to_query(), [("limit", "2".to_owned())]);
    let many = ArchivedThreadsQuery {
        before: None,
        limit: 200,
    };
    assert_eq!(many.to_query(), [("limit", "100".to_owned())]);

    let page: ArchivedThreads =
        serde_json::from_value(rest("archived_threads.json")).expect("archived");
    assert!(!page.has_more);
    assert_eq!(page.threads.len(), 1);
    assert_eq!(page.threads[0].r#type, ChannelType::AnnouncementThread);
    assert!(page.members.is_empty());
}

#[test]
fn edit_thread_only_set_fields() {
    assert_eq!(
        serde_json::to_value(EditThreadRequest::default()).unwrap(),
        json!({})
    );
    let close = EditThreadRequest {
        archived: Some(true),
        ..EditThreadRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&close).unwrap(),
        json!({"archived": true})
    );
    let everything = EditThreadRequest {
        name: Some("Renamed".to_owned()),
        archived: Some(false),
        locked: Some(true),
        invitable: Some(false),
        auto_archive_duration: Some(10080),
        rate_limit_per_user: Some(30),
        applied_tags: Some(vec![]),
        flags: Some(ChannelFlags::PINNED.bits()),
    };
    assert_eq!(
        serde_json::to_value(&everything).unwrap(),
        json!({
            "name": "Renamed",
            "archived": false,
            "locked": true,
            "invitable": false,
            "auto_archive_duration": 10080,
            "rate_limit_per_user": 30,
            "applied_tags": [],
            "flags": 2,
        })
    );

    // Thread member settings: `mute_config` set, cleared (`null`) or left alone.
    let notify = ThreadMemberSettingsPatch {
        flags: Some(4),
        ..ThreadMemberSettingsPatch::default()
    };
    assert_eq!(serde_json::to_value(&notify).unwrap(), json!({"flags": 4}));
    let mute = ThreadMemberSettingsPatch {
        flags: None,
        muted: Some(true),
        mute_config: Some(Some(ThreadMuteConfig {
            end_time: None,
            selected_time_window: 0,
        })),
    };
    assert_eq!(
        serde_json::to_value(&mute).unwrap(),
        json!({"muted": true, "mute_config": {"end_time": null, "selected_time_window": 0}})
    );
    let unmute = ThreadMemberSettingsPatch {
        flags: None,
        muted: Some(false),
        mute_config: Some(None),
    };
    assert_eq!(
        serde_json::to_value(&unmute).unwrap(),
        json!({"muted": false, "mute_config": null})
    );
}

#[test]
fn follow_and_crosspost_shapes() {
    let request = FollowChannelRequest {
        webhook_channel_id: Snowflake(1_533_494_601_355_112_451),
    };
    assert_eq!(
        serde_json::to_value(request).unwrap(),
        json!({"webhook_channel_id": "1533494601355112451"})
    );
    let followed: FollowedChannel =
        serde_json::from_value(rest("followed_channel.json")).expect("followed");
    assert_eq!(followed.channel_id, Snowflake(1_569_950_000_000_000_004));
    assert_eq!(followed.webhook_id, Snowflake(1_569_950_000_000_000_801));

    let source: CrosspostSource =
        serde_json::from_value(rest("crosspost_source.json")).expect("source");
    let guild = &source.guild;
    assert_eq!(guild.id, Snowflake(1_569_950_000_000_000_900));
    assert_eq!(guild.name, "Fluxer HQ");
    assert_eq!(guild.approximate_presence_count, Some(312));
    assert!(guild.discoverable);
    assert_eq!(guild.features, ["VERIFIED", "DISCOVERABLE"]);
    assert_eq!(guild.banner, None);
    // Unavailable counts and no discovery description are `null`, written back as such.
    let mut unlisted = rest("crosspost_source.json");
    unlisted["guild"]["description"] = Value::Null;
    unlisted["guild"]["approximate_member_count"] = Value::Null;
    let unlisted: CrosspostSource = serde_json::from_value(unlisted).expect("unlisted");
    let written = serde_json::to_value(&unlisted).unwrap();
    assert_eq!(written["guild"]["description"], Value::Null);
    assert_eq!(written["guild"]["approximate_member_count"], Value::Null);

    // A copy in a following channel: `IS_CROSSPOST`, pointing at the source message.
    let copy: Message = serde_json::from_value(rest("crosspost_message.json")).expect("copy");
    assert!(MessageFlags::from_bits_retain(copy.flags).contains(MessageFlags::IS_CROSSPOST));
    let reference = copy.message_reference.as_ref().expect("reference");
    assert_eq!(
        reference.message_id,
        Some(Snowflake(1_569_950_000_000_000_902))
    );
    assert_eq!(
        reference.guild_id,
        Some(Snowflake(1_569_950_000_000_000_900))
    );
}

#[test]
fn purge_result_parses() {
    let purged: PurgeResult = serde_json::from_value(rest("purge_notes.json")).expect("purge");
    assert_eq!(purged.deleted_count, 14);
    let empty: PurgeResult = serde_json::from_value(json!({"deleted_count": 0})).expect("empty");
    assert_eq!(empty.deleted_count, 0);
}

#[test]
fn lazy_request_threads_fields_and_old_frames_identical() {
    let frame = read("gateway", "lazy_request_threads.json");
    let request: LazyRequest = serde_json::from_value(frame["d"].clone()).expect("op 14");
    let subscription = &request.subscriptions[&GUILD];
    assert_eq!(subscription.threads, Some(true));
    assert_eq!(subscription.thread_member_lists, Some(vec![PRIVATE_THREAD]));
    let envelope = LazyRequest::guild(GUILD, subscription.clone()).into_envelope();
    assert_eq!(serde_json::to_value(&envelope).unwrap(), frame);

    // Turning threads off sends an empty member-list set too (`ThreadSubscriptions.ts`).
    let off = GuildSubscription {
        threads: Some(false),
        thread_member_lists: Some(vec![]),
        ..GuildSubscription::default()
    };
    assert_eq!(
        serde_json::to_value(&off).unwrap(),
        json!({"threads": false, "thread_member_lists": []})
    );

    // Frames that do not say anything about threads are what they were before.
    let old = GuildSubscription {
        active: Some(true),
        sync: Some(true),
        typing: Some(true),
        ..GuildSubscription::default()
    };
    assert_eq!(
        serde_json::to_string(&LazyRequest::guild(GUILD, old).into_envelope()).unwrap(),
        r#"{"op":14,"d":{"subscriptions":{"1533494601170563073":{"active":true,"sync":true,"typing":true}}}}"#
    );
}

#[test]
fn request_forum_unreads_envelope_op_28() {
    let request = RequestForumUnreads {
        guild_id: GUILD,
        channel_id: FORUM,
        threads: vec![
            ForumUnreadRequest {
                thread_id: POST,
                ack_message_id: Some(Snowflake(1_569_950_000_000_000_210)),
            },
            ForumUnreadRequest {
                thread_id: OTHER_POST,
                ack_message_id: None,
            },
        ],
    };
    let envelope = request.into_envelope();
    assert_eq!(envelope.op, Opcode::RequestForumUnreads);
    assert_eq!(u8::from(envelope.op), 28);
    assert_eq!(
        serde_json::to_value(&envelope).unwrap(),
        json!({
            "op": 28,
            "d": {
                "guild_id": "1533494601170563073",
                "channel_id": "1569950000000000001",
                "threads": [
                    {"thread_id": "1569950000000000201", "ack_message_id": "1569950000000000210"},
                    {"thread_id": "1569950000000000202"},
                ],
            },
        })
    );
    assert_eq!(FORUM_UNREADS_MAX_THREADS, 40);
}

#[test]
fn forum_unreads_count_and_missing() {
    let GatewayEvent::ForumUnreads(unreads) = dispatch("forum_unreads.json") else {
        panic!("not FORUM_UNREADS");
    };
    let ForumUnreads {
        guild_id,
        channel_id,
        threads,
    } = unreads;
    assert_eq!((guild_id, channel_id), (GUILD, FORUM));
    let entries: Vec<_> = threads
        .iter()
        .map(|entry| (entry.thread_id, entry.count, entry.missing))
        .collect();
    assert_eq!(
        entries,
        [
            (POST, Some(3), false),
            (OTHER_POST, Some(FORUM_UNREAD_COUNT_CAP), false),
            (Snowflake(1_569_950_000_000_000_203), None, true),
            (Snowflake(1_569_950_000_000_000_204), Some(0), false),
        ]
    );
    // An unreadable entry costs that entry.
    let event = GatewayEvent::from_dispatch(
        "FORUM_UNREADS",
        json!({"guild_id": "1", "channel_id": "2", "threads": [{"count": 1}, {"thread_id": "3", "count": 2}]}),
    )
    .expect("typed");
    let GatewayEvent::ForumUnreads(partial) = event else {
        panic!("not FORUM_UNREADS");
    };
    assert_eq!(partial.threads.len(), 1);
}

#[test]
fn thread_member_list_update_parses() {
    let GatewayEvent::ThreadMemberListUpdate(update) = dispatch("thread_member_list_update.json")
    else {
        panic!("not THREAD_MEMBER_LIST_UPDATE");
    };
    let ThreadMemberListUpdate {
        guild_id,
        thread_id,
        members,
    } = update;
    assert_eq!((guild_id, thread_id), (GUILD, PRIVATE_THREAD));
    assert_eq!(members.len(), 2);
    let me = &members[0];
    assert_eq!(me.user_id, ME);
    assert_eq!(me.flags, 2);
    assert!(me.join_timestamp.is_some());
    assert_eq!(me.member.as_ref().map(|m| m.user.id()), Some(ME));
    assert_eq!(
        me.presence.as_ref().map(|p| p.status.clone()),
        Some(UserStatus::Online)
    );
    // Someone who left the guild: no member, the offline presence.
    let maya = &members[1];
    assert_eq!(maya.user_id, MAYA);
    assert!(maya.member.is_none());
    assert_eq!(
        maya.presence.as_ref().map(|p| p.status.clone()),
        Some(UserStatus::Offline)
    );
}

#[test]
fn thread_create_newly_created() {
    let GatewayEvent::ThreadCreate(post) = dispatch("thread_create_forum_post.json") else {
        panic!("not THREAD_CREATE");
    };
    assert!(post.newly_created);
    assert_eq!(post.parent_id, Some(FORUM));
    assert_eq!(post.applied_tags, [FEATURE_TAG]);
    assert!(post.member_ids_preview.is_empty());
    assert_eq!(post.member.as_ref().and_then(|m| m.user_id), Some(ME));

    // A thread that became visible (no `newly_created`).
    let mut visible = read("gateway", "thread_create_forum_post.json")["d"].clone();
    visible
        .as_object_mut()
        .expect("object")
        .remove("newly_created");
    let GatewayEvent::ThreadCreate(visible) =
        GatewayEvent::from_dispatch("THREAD_CREATE", visible).expect("typed")
    else {
        panic!("not THREAD_CREATE");
    };
    assert!(!visible.newly_created);
}

#[test]
fn unknown_layout_and_sort_kept() {
    let mut forum = rest("channel_forum.json");
    forum["default_forum_layout"] = json!(7);
    forum["default_sort_order"] = json!(9);
    forum["default_tag_setting"] = json!("match_most");
    let parsed: Channel = serde_json::from_value(forum).expect("forum");
    assert_eq!(parsed.default_forum_layout, Some(ForumLayout::Unknown(7)));
    assert_eq!(parsed.default_sort_order, Some(ForumSortOrder::Unknown(9)));
    // An unknown tag setting reads as the server's default.
    assert_eq!(parsed.default_tag_setting, Some(ForumTagSetting::MatchSome));
    let written = serde_json::to_value(&parsed).unwrap();
    assert_eq!(written["default_forum_layout"], 7);
    assert_eq!(written["default_sort_order"], 9);
    assert_eq!(u16::from(ForumLayout::List), 1);
    assert_eq!(u16::from(ForumSortOrder::LatestActivity), 0);
    assert_eq!(ForumLayout::from(0), ForumLayout::Default);

    // Limits of `C/ThreadConstants.ts:134-148`.
    assert_eq!(MAX_TAGS_PER_CHANNEL, 20);
    assert_eq!(MAX_APPLIED_TAGS, 5);
    assert_eq!(TAG_NAME_MAX, 50);
    assert_eq!(FORUM_TOPIC_MAX, 4096);
    assert_eq!(THREAD_SEARCH_LIMIT_MAX, 25);
    assert_eq!(THREAD_SEARCH_OFFSET_MAX, 9975);
    assert_eq!(POST_DATA_MAX_IDS, 100);
    assert_eq!(FORUM_UNREAD_COUNT_CAP, 25);
}

/// Values any parent field might hold on a newer or misbehaving server.
fn arbitrary_json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        any::<i64>().prop_map(Value::from),
        any::<u64>().prop_map(Value::from),
        any::<f64>().prop_map(Value::from),
        ".{0,12}".prop_map(Value::from),
        Just(json!("match_all")),
        Just(json!("1569950000000000101")),
    ];
    leaf.prop_recursive(3, 16, 4, |inner| {
        prop_oneof![
            proptest::collection::vec(inner.clone(), 0..4).prop_map(Value::from),
            proptest::collection::btree_map(
                prop_oneof![
                    Just("id".to_owned()),
                    Just("name".to_owned()),
                    Just("moderated".to_owned()),
                    Just("emoji_id".to_owned()),
                    Just("emoji_name".to_owned()),
                    ".{0,6}".prop_map(String::from),
                ],
                inner,
                0..5,
            )
            .prop_map(|map| Value::Object(map.into_iter().collect())),
        ]
    })
}

const PARENT_FIELDS: [&str; 13] = [
    "url",
    "flags",
    "applied_tags",
    "member_ids_preview",
    "available_tags",
    "default_reaction_emoji",
    "default_sort_order",
    "default_forum_layout",
    "default_tag_setting",
    "default_auto_archive_duration",
    "default_thread_rate_limit_per_user",
    "newly_created",
    "topic",
];

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn arbitrary_parent_fields_never_panic(
        values in proptest::collection::vec(arbitrary_json(), PARENT_FIELDS.len()),
        mask in any::<u16>(),
    ) {
        let mut forum = rest("channel_forum.json");
        for (index, (key, value)) in PARENT_FIELDS.iter().zip(values).enumerate() {
            // `topic` is not one of the lenient fields: it stays a string.
            if *key == "topic" {
                continue;
            }
            if mask & (1 << index) != 0 {
                forum[*key] = value;
            }
        }
        let parsed: Channel = serde_json::from_value(forum)
            .expect("parent fields never cost the channel");
        prop_assert_eq!(parsed.id, FORUM);
        // And it writes back something it reads again.
        let written = serde_json::to_value(&parsed).expect("serialize");
        let again: Channel = serde_json::from_value(written).expect("reads back");
        prop_assert_eq!(again.available_tags, parsed.available_tags);
    }
}

#[test]
fn moderator_anonymous_poll_setting_is_read_leniently_and_defaults_off() {
    let mut value = json!({"id": "42", "type": 0});
    let missing: Channel = serde_json::from_value(value.clone()).expect("old channel");
    assert!(!missing.moderators_see_anonymous_votes);

    value["moderators_see_anonymous_votes"] = json!(true);
    let channel: Channel = serde_json::from_value(value).expect("setting");
    assert!(channel.moderators_see_anonymous_votes);
    let roundtrip: Channel = serde_json::from_value(
        serde_json::to_value(&channel).expect("write setting"),
    )
    .expect("read setting");
    assert!(roundtrip.moderators_see_anonymous_votes);
}

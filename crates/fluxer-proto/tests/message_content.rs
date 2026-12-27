//! Typed message content (Text chat plan, Task 1): attachments, embeds, reactions, stickers,
//! forwards, threads and channel mentions, against fixtures shaped like the server's
//! serializer (`fork:fluxer_messages/src/types.rs`, `ApiMessage*Response`) and schema
//! (`fork:packages/schema/src/domains/message/MessageResponseSchemas.ts`).

use std::path::PathBuf;

use fluxer_proto::models::{
    Attachment, AttachmentFlags, Embed, EmbedType, Message, MessageCall, MessageFlags, PollResults,
    Reaction, ReactionEmoji,
};
use fluxer_proto::{
    ChannelType, MessageType, Permissions, PollResultsVisibility, Snowflake, Timestamp,
};
use proptest::prelude::*;
use serde_json::{Value, json};

fn fixture_at(dir: &str, name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(dir)
        .join(name);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("cannot read fixture {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("fixture {name} is not JSON: {e}"))
}

fn rest(name: &str) -> Value {
    fixture_at("rest", name)
}

fn parse_message(value: Value) -> Message {
    serde_json::from_value(value).unwrap_or_else(|e| panic!("message does not parse: {e}"))
}

fn sf(id: &str) -> Snowflake {
    id.parse().expect("snowflake")
}

fn ts(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

#[test]
fn attachment_fixture_parses_every_field() {
    // Shape: `S/message/MessageResponseSchemas.ts:23-47`, serialized by
    // `fluxer_messages/src/types.rs` `ApiMessageAttachmentResponse`.
    let message = parse_message(rest("message_attachments.json"));
    assert_eq!(message.attachments.len(), 3);

    let image: &Attachment = &message.attachments[0];
    assert_eq!(image.id, sf("1569899999000000001"));
    assert_eq!(image.filename, "settings-panel.png");
    assert_eq!(image.title.as_deref(), Some("Settings panel"));
    assert_eq!(
        image.description.as_deref(),
        Some("The native settings panel next to the Electron one")
    );
    assert_eq!(image.content_type.as_deref(), Some("image/png"));
    assert_eq!(image.size, 482_113);
    assert!(
        image
            .url
            .starts_with("https://fluxer.forked.io/media/attachments/")
    );
    assert_eq!(image.proxy_url, image.url);
    assert_eq!((image.width, image.height), (Some(1920), Some(1080)));
    assert_eq!(
        image.placeholder.as_deref(),
        Some("3OcRJYB4d3h/iIeHeEh3eIhw+j2w")
    );
    assert_eq!(image.flags, 0);
    assert!(!image.nsfw);
    assert_eq!(image.duration, None);
    assert_eq!(image.waveform, None);
    assert_eq!(image.expires_at, Some(ts("2026-12-12T09:30:11.204Z")));
    assert!(!image.expired);
    assert!(!image.is_spoiler());
    assert!(!image.is_animated());

    let gif = &message.attachments[1];
    assert_eq!(gif.title, None);
    assert_eq!(gif.description, None);
    assert_eq!(gif.expires_at, None);
    assert_eq!(
        gif.flags,
        AttachmentFlags::IS_SPOILER.bits() | AttachmentFlags::IS_ANIMATED.bits()
    );
    assert!(gif.is_spoiler());
    assert!(gif.is_animated());

    let voice = &message.attachments[2];
    assert_eq!(voice.content_type.as_deref(), Some("audio/ogg"));
    assert_eq!((voice.width, voice.height), (None, None));
    assert_eq!(voice.duration, Some(7.0));
    assert!(voice.waveform.as_deref().is_some_and(|w| !w.is_empty()));
    assert!(voice.expired);

    // Duration is written back as the integer the server sent.
    let written = serde_json::to_value(voice).unwrap();
    assert_eq!(written["duration"], json!(7));
}

#[test]
fn embed_kinds_parse_and_unknown_type_is_kept() {
    let message = parse_message(rest("message_embeds.json"));
    let kinds: Vec<EmbedType> = message.embeds.iter().map(|e| e.r#type.clone()).collect();
    assert_eq!(
        kinds,
        [
            EmbedType::Rich,
            EmbedType::Article,
            EmbedType::Video,
            EmbedType::Gifv,
            EmbedType::Image,
            EmbedType::Audio,
            EmbedType::Bluesky,
        ]
    );

    let rich: &Embed = &message.embeds[0];
    assert_eq!(rich.title.as_deref(), Some("Build finished"));
    assert_eq!(rich.color, Some(3_066_993));
    assert_eq!(rich.timestamp, Some(ts("2026-11-12T09:30:00.000Z")));
    let author = rich.author.as_ref().expect("author");
    assert_eq!(author.name, "Forgejo Actions");
    assert!(author.proxy_icon_url.is_some());
    assert_eq!(rich.fields.len(), 3);
    assert!(rich.fields[0].inline);
    assert!(!rich.fields[2].inline);
    assert_eq!(
        rich.footer.as_ref().map(|f| f.text.as_str()),
        Some("fluxer-native")
    );
    let thumb = rich.thumbnail.as_ref().expect("thumbnail");
    assert_eq!((thumb.width, thumb.height), (Some(128), Some(128)));
    assert!(thumb.proxy_url.is_some());

    let video = &message.embeds[2];
    assert_eq!(
        video.provider.as_ref().map(|p| p.name.as_str()),
        Some("YouTube")
    );
    assert_eq!(video.video.as_ref().and_then(|v| v.duration), Some(213.0));

    let gifv = &message.embeds[3];
    assert_eq!(
        gifv.video.as_ref().map(|v| v.flags),
        Some(AttachmentFlags::IS_ANIMATED.bits())
    );

    let bluesky = &message.embeds[6];
    assert_eq!(bluesky.children.len(), 1);
    assert_eq!(bluesky.children[0].r#type, EmbedType::Bluesky);

    // A type this client does not know is kept verbatim and written back unchanged.
    let unknown: Embed =
        serde_json::from_value(json!({"type": "poll_result", "title": "Poll ended"})).unwrap();
    assert_eq!(unknown.r#type, EmbedType::Unknown("poll_result".to_owned()));
    assert_eq!(
        serde_json::to_value(&unknown).unwrap(),
        json!({"type": "poll_result", "title": "Poll ended"})
    );
    for (wire, kind) in [
        ("rich", EmbedType::Rich),
        ("article", EmbedType::Article),
        ("link", EmbedType::Link),
        ("image", EmbedType::Image),
        ("video", EmbedType::Video),
        ("audio", EmbedType::Audio),
        ("gifv", EmbedType::Gifv),
        ("bluesky", EmbedType::Bluesky),
    ] {
        assert_eq!(EmbedType::from(wire), kind);
        assert_eq!(kind.as_str(), wire);
    }
    // The server writes a missing type as "rich" (`fluxer_messages/src/shard_impl.rs`).
    let typeless: Embed = serde_json::from_value(json!({"title": "x"})).unwrap();
    assert_eq!(typeless.r#type, EmbedType::Rich);
}

#[test]
fn embed_with_nulls_and_missing_media_parses() {
    let embed: Embed = serde_json::from_value(json!({
        "type": "link",
        "url": null,
        "title": null,
        "description": null,
        "color": null,
        "timestamp": null,
        "author": null,
        "provider": null,
        "thumbnail": null,
        "image": {"url": "https://example.test/a.png"},
        "video": null,
        "audio": null,
        "footer": null,
        "fields": null,
        "nsfw": null,
        "children": null
    }))
    .expect("nulls parse");
    assert_eq!(embed.r#type, EmbedType::Link);
    assert_eq!(embed.title, None);
    assert!(embed.fields.is_empty());
    assert!(embed.children.is_empty());
    let image = embed.image.as_ref().expect("image with only a url");
    assert_eq!(image.url, "https://example.test/a.png");
    assert_eq!(image.proxy_url, None);
    assert_eq!((image.width, image.height), (None, None));
    assert_eq!(image.flags, 0);

    // Zero-size media, out-of-range numbers and a bad timestamp: kept or dropped per field, never
    // the whole embed.
    let odd: Embed = serde_json::from_value(json!({
        "type": "image",
        "color": -5,
        "timestamp": "yesterday",
        "thumbnail": {"url": "u", "width": 0, "height": -1, "duration": "long"}
    }))
    .expect("odd values parse");
    assert_eq!(odd.color, None);
    assert_eq!(odd.timestamp, None);
    let thumb = odd.thumbnail.as_ref().expect("thumbnail kept");
    assert_eq!(thumb.width, Some(0));
    assert_eq!(thumb.height, None);
    assert_eq!(thumb.duration, None);

    // A media object without its required url is dropped, not the embed.
    let no_url: Embed =
        serde_json::from_value(json!({"type": "rich", "image": {"width": 10}})).expect("parses");
    assert_eq!(no_url.image, None);
}

#[test]
fn reaction_key_and_path_segment() {
    let message = parse_message(rest("message_reactions.json"));
    let reactions: &[Reaction] = &message.reactions;
    assert_eq!(reactions.len(), 4);
    assert_eq!(reactions[0].count, 3);
    assert!(reactions[0].me);
    assert!(!reactions[1].me);
    assert!(reactions[3].emoji.animated);

    let party = &reactions[0].emoji;
    assert_eq!(party.id, None);
    assert_eq!(party.key(), "🎉");
    assert_eq!(party.path_segment(), "%F0%9F%8E%89");

    // ZWJ sequence: every byte encoded, as `encodeURIComponent` does
    // (`feat/messaging/commands/ReactionCommands.tsx:163`).
    let coder = &reactions[1].emoji;
    assert_eq!(coder.key(), "👩\u{200d}💻");
    assert_eq!(coder.path_segment(), "%F0%9F%91%A9%E2%80%8D%F0%9F%92%BB");

    let custom = &reactions[2].emoji;
    assert_eq!(custom.id, Some(sf("1555000000000000201")));
    assert_eq!(custom.key(), "fluxer:1555000000000000201");
    assert_eq!(custom.path_segment(), "fluxer%3A1555000000000000201");

    // encodeURIComponent leaves A-Z a-z 0-9 - _ . ! ~ * ' ( ) alone.
    let odd = ReactionEmoji {
        id: None,
        name: "a-b_c.d!e~f*g'h(i)j k/l?m&n#o".to_owned(),
        animated: false,
    };
    assert_eq!(
        odd.path_segment(),
        "a-b_c.d!e~f*g'h(i)j%20k%2Fl%3Fm%26n%23o"
    );

    // A unicode emoji writes no id and no animated flag (`ApiReactionEmojiResponse`).
    assert_eq!(serde_json::to_value(party).unwrap(), json!({"name": "🎉"}));
}

#[test]
fn poll_tells_hidden_counts_and_own_votes_apart() {
    let message = parse_message(rest("message_poll.json"));
    let poll = message.poll.as_deref().expect("poll");
    assert_eq!(poll.results_visibility, PollResultsVisibility::Always);
    let results = poll.results.as_ref().expect("results");
    assert_eq!(results.own_votes(), Some(vec![1]));

    let own = |results: Value| {
        serde_json::from_value::<PollResults>(results)
            .expect("results")
            .own_votes()
    };
    // Hidden counts made for the viewer; an event's payload, which is for everyone; no votes.
    assert_eq!(own(json!({"me_answer_ids": [2]})), Some(vec![2]));
    assert_eq!(own(json!({"total_votes": 4})), None);
    assert_eq!(own(json!({"answer_counts": [{"id": 1, "count": 2}]})), None);
    assert_eq!(own(json!({"answer_counts": []})), Some(vec![]));

    let result = parse_message(rest("message_poll_result.json"));
    assert_eq!(result.r#type, MessageType::PollResult);

    // An answer that does not parse costs the answer, a poll without its expiry the poll.
    let mut odd = rest("message_poll.json");
    odd["poll"]["answers"][0]["answer_id"] = json!("one");
    odd["poll"]["results_visibility"] = json!(9);
    let odd = parse_message(odd).poll.expect("poll");
    assert_eq!(odd.answers.len(), 1);
    assert_eq!(odd.results_visibility, PollResultsVisibility::Unknown(9));
    let mut broken = rest("message_poll.json");
    broken["poll"]["expiry"] = json!("soon");
    assert_eq!(parse_message(broken).poll, None);
}

#[test]
fn forward_snapshot_parses() {
    let message = parse_message(rest("message_forward.json"));
    let reference = message.message_reference.as_ref().expect("reference");
    assert_eq!(reference.r#type, 1, "forward");
    assert_eq!(message.message_snapshots.len(), 1);
    let snapshot = &message.message_snapshots[0];
    assert_eq!(
        snapshot.content,
        "Release notes are up, see <#1533494601355112451>"
    );
    assert_eq!(snapshot.timestamp, ts("2026-11-11T18:02:44.310Z"));
    assert_eq!(
        snapshot.edited_timestamp,
        Some(ts("2026-11-11T18:05:01.000Z"))
    );
    assert_eq!(snapshot.r#type, MessageType::Default);
    assert_eq!(snapshot.flags, 0);
    assert_eq!(snapshot.attachments[0].filename, "changelog.txt");
    assert_eq!(snapshot.embeds[0].r#type, EmbedType::Link);
    assert_eq!(snapshot.sticker_items[0].name, "wave");

    assert_eq!(message.mention_channels.len(), 1);
    let channel = &message.mention_channels[0];
    assert_eq!(channel.id, sf("1533494601355112451"));
    assert_eq!(channel.name, "general");
    assert_eq!(channel.r#type, ChannelType::GuildText);

    let sticker = parse_message(rest("message_sticker.json"));
    assert_eq!(sticker.sticker_items.len(), 1);
    assert_eq!(sticker.sticker_items[0].id, sf("1555000000000000101"));
    assert!(sticker.sticker_items[0].animated);
    // The wire key is `stickers`.
    let written = serde_json::to_value(&sticker).unwrap();
    assert_eq!(written["stickers"][0]["name"], "wave");
    assert!(written.get("sticker_items").is_none());

    let pin = parse_message(rest("message_system_pin.json"));
    assert_eq!(pin.r#type, MessageType::ChannelPinnedMessage);
    assert_eq!(
        pin.message_reference.as_ref().and_then(|r| r.message_id),
        Some(sf("1569900000000000001"))
    );
}

#[test]
fn thread_object_parses() {
    let message = parse_message(rest("message_thread.json"));
    assert_ne!(message.flags & MessageFlags::HAS_THREAD.bits(), 0);
    let thread = message.thread.as_ref().expect("thread");
    assert_eq!(thread.id, message.id);
    assert_eq!(thread.r#type, ChannelType::PublicThread);
    assert_eq!(thread.parent_id, Some(message.channel_id));
    assert_eq!(thread.name.as_deref(), Some("Text chat rollout"));
    assert_eq!(thread.message_count, Some(12));
    assert_eq!(thread.total_message_sent, Some(14));
    assert_eq!(thread.member_count, Some(3));
    let meta = thread.thread_metadata.as_ref().expect("metadata");
    assert!(!meta.archived);
    assert!(!meta.locked);
    assert_eq!(meta.auto_archive_duration, 4320);
    assert_eq!(meta.invitable, None);

    // A thread object that does not parse costs the thread, not the message.
    let mut broken = rest("message_thread.json");
    broken["thread"] = json!({"name": 7});
    assert_eq!(parse_message(broken).thread, None);
}

#[test]
fn flags_constants_match_server() {
    // `C/ChannelConstants.ts:116-138`, `C/ThreadConstants.ts:39`.
    assert_eq!(MessageFlags::CROSSPOSTED.bits(), 1);
    assert_eq!(MessageFlags::IS_CROSSPOST.bits(), 2);
    assert_eq!(MessageFlags::SUPPRESS_EMBEDS.bits(), 4);
    assert_eq!(MessageFlags::SOURCE_MESSAGE_DELETED.bits(), 8);
    assert_eq!(MessageFlags::HAS_THREAD.bits(), 32);
    assert_eq!(MessageFlags::SUPPRESS_NOTIFICATIONS.bits(), 4096);
    assert_eq!(MessageFlags::VOICE_MESSAGE.bits(), 8192);
    assert_eq!(AttachmentFlags::IS_SPOILER.bits(), 8);
    assert_eq!(AttachmentFlags::CONTAINS_EXPLICIT_MEDIA.bits(), 16);
    assert_eq!(AttachmentFlags::IS_ANIMATED.bits(), 32);
    // Unknown bits are kept.
    assert_eq!(MessageFlags::from_bits_retain(1 << 40).bits(), 1 << 40);

    // `C/ChannelConstants.ts:172-211`.
    for (permission, bit) in [
        (Permissions::ADD_REACTIONS, 6),
        (Permissions::MANAGE_MESSAGES, 13),
        (Permissions::EMBED_LINKS, 14),
        (Permissions::ATTACH_FILES, 15),
        (Permissions::READ_MESSAGE_HISTORY, 16),
        (Permissions::MENTION_EVERYONE, 17),
        (Permissions::USE_EXTERNAL_EMOJIS, 18),
        (Permissions::MANAGE_THREADS, 34),
        (Permissions::CREATE_PUBLIC_THREADS, 35),
        (Permissions::CREATE_PRIVATE_THREADS, 36),
        (Permissions::USE_EXTERNAL_STICKERS, 37),
        (Permissions::SEND_MESSAGES_IN_THREADS, 38),
        (Permissions::PIN_MESSAGES, 51),
        (Permissions::BYPASS_SLOWMODE, 52),
    ] {
        assert_eq!(permission.bits(), 1u64 << bit, "{permission:?}");
    }
}

#[test]
fn old_message_fixtures_still_parse() {
    let default = parse_message(rest("message_default.json"));
    assert_eq!(default.reactions.len(), 1);
    assert_eq!(default.reactions[0].emoji.name, "🎉");
    assert_eq!(default.reactions[0].emoji.id, None);
    assert_eq!(default.reactions[0].count, 2);
    assert!(default.reactions[0].me);
    assert!(default.sticker_items.is_empty());
    assert!(default.message_snapshots.is_empty());
    assert!(default.thread.is_none());
    assert!(default.mention_channels.is_empty());

    let reply = parse_message(rest("message_reply.json"));
    assert_eq!(reply.attachments.len(), 1);
    assert_eq!(reply.attachments[0].filename, "native-client.png");
    assert_eq!(reply.attachments[0].width, Some(1280));
    assert_eq!(reply.attachments[0].proxy_url, "");

    let page: Vec<Message> = serde_json::from_value(rest("messages_page.json")).unwrap();
    let embed = page
        .iter()
        .flat_map(|m| &m.embeds)
        .next()
        .expect("one embed in the page");
    assert_eq!(embed.r#type, EmbedType::Rich);
    assert_eq!(embed.title.as_deref(), Some("Now playing"));
    assert_eq!(embed.color, Some(15_105_570));

    for name in ["message_create.json", "message_update.json"] {
        let frame = fixture_at("gateway", name);
        let parsed = parse_message(frame["d"].clone());
        assert!(parsed.attachments.is_empty() && parsed.embeds.is_empty());
    }
}

#[test]
fn one_malformed_entry_costs_that_entry_only() {
    let mut value = rest("message_reactions.json");
    value["reactions"][1] = json!({"emoji": "not an object", "count": 1});
    value["attachments"] = json!([{"id": "nope"}, 5]);
    value["embeds"] = json!("not a list");
    value["stickers"] = Value::Null;
    let parsed = parse_message(value);
    assert_eq!(parsed.reactions.len(), 3);
    assert!(parsed.attachments.is_empty());
    assert!(parsed.embeds.is_empty());
    assert!(parsed.sticker_items.is_empty());
}

fn arb_json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        any::<i64>().prop_map(Value::from),
        any::<f64>()
            .prop_map(|f| serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number)),
        ".{0,12}".prop_map(Value::from),
        "[0-9]{1,20}".prop_map(Value::from),
    ];
    leaf.prop_recursive(4, 48, 6, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..5).prop_map(Value::Array),
            prop::collection::btree_map(
                prop_oneof![
                    Just("id".to_owned()),
                    Just("url".to_owned()),
                    Just("name".to_owned()),
                    Just("type".to_owned()),
                    Just("width".to_owned()),
                    Just("emoji".to_owned()),
                    Just("children".to_owned()),
                    Just("thread_metadata".to_owned()),
                    "[a-z_]{1,10}",
                ],
                inner,
                0..6
            )
            .prop_map(|m| Value::Object(m.into_iter().collect())),
        ]
    })
}

/// The `call` of a `CALL` message (#375): who took part and when it ended; absent, `null`
/// or unreadable reads as none, an ongoing call has no end, an id that does not parse is
/// dropped and participants that are not a list read as none.
#[test]
fn call_message_carries_its_call() {
    let message = parse_message(rest("message_call.json"));
    assert_eq!(message.r#type, MessageType::Call);
    let call = message.call.clone().expect("the call");
    assert_eq!(
        call.participants,
        [
            Snowflake(1_554_240_000_000_000_002),
            Snowflake(1_554_240_000_000_000_001)
        ]
    );
    assert_eq!(
        call.ended_timestamp,
        Some(
            "2026-11-10T21:26:30.000Z"
                .parse::<Timestamp>()
                .expect("a time")
        )
    );
    let back = serde_json::to_value(&message).expect("serializes");
    assert_eq!(parse_message(back), message);

    let mut ongoing = rest("message_call.json");
    ongoing["call"] =
        json!({"participants": ["1554240000000000002", "nope"], "ended_timestamp": null});
    let call = parse_message(ongoing).call.expect("the call");
    assert_eq!(call.participants, [Snowflake(1_554_240_000_000_000_002)]);
    assert_eq!(call.ended_timestamp, None);

    let mut odd = rest("message_call.json");
    odd["call"] = json!({"participants": 3});
    assert_eq!(parse_message(odd).call, Some(MessageCall::default()));
    for value in [Value::Null, json!("a call"), json!(7)] {
        let mut other = rest("message_call.json");
        other["call"] = value.clone();
        assert_eq!(parse_message(other).call, None, "{value}");
    }
    let mut absent = rest("message_call.json");
    absent.as_object_mut().expect("an object").remove("call");
    assert_eq!(parse_message(absent).call, None);
}

const CONTENT_FIELDS: [&str; 9] = [
    "attachments",
    "embeds",
    "reactions",
    "stickers",
    "message_snapshots",
    "thread",
    "mention_channels",
    "message_reference",
    "call",
];

proptest! {
    /// Review Focus 7: whatever the server puts in a content field, the message still parses.
    #[test]
    fn arbitrary_json_values_in_content_fields_never_panic(
        field in 0..CONTENT_FIELDS.len(),
        nested in any::<bool>(),
        value in arb_json(),
    ) {
        let mut base = rest("message_embeds.json");
        let key = CONTENT_FIELDS[field];
        if nested && key != "thread" && key != "message_reference" && key != "call" {
            // Inside a list entry: replace one member of a valid entry.
            let entry = match key {
                "attachments" => rest("message_attachments.json")["attachments"][0].clone(),
                "reactions" => rest("message_reactions.json")["reactions"][2].clone(),
                "message_snapshots" => rest("message_forward.json")["message_snapshots"][0].clone(),
                "stickers" => rest("message_sticker.json")["stickers"][0].clone(),
                "mention_channels" => rest("message_forward.json")["mention_channels"][0].clone(),
                _ => base["embeds"][0].clone(),
            };
            let mut entry = entry;
            if let Value::Object(map) = &mut entry {
                let member = map.keys().nth(field % map.len().max(1)).cloned();
                if let Some(member) = member {
                    map.insert(member, value);
                }
            }
            base[key] = json!([entry]);
        } else {
            base[key] = value;
        }
        let parsed: Result<Message, _> = serde_json::from_value(base);
        prop_assert!(parsed.is_ok(), "{:?}", parsed.err());
        let _ = serde_json::to_value(parsed.unwrap()).unwrap();
    }
}

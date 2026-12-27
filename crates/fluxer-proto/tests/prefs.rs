//! The synced-preferences codec (`fluxer_proto::prefs`) against `fixtures/prefs`, a snapshot
//! produced by the fork's own protobuf-es encoder (see `fixtures/prefs/README.md`).
//!
//! The rule under test (textchat Review Focus 3): preferences are never clobbered. Decoding and
//! encoding again gives the same string byte for byte, and changing a picker field leaves every
//! other top-level field, known or not, exactly as it was.

use std::path::PathBuf;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use fluxer_proto::prefs::{
    FavoriteCategory, FavoriteChannel, FavoritesState, PrefsError, SyncedPreferences, UsageStat,
    wire,
};
use proptest::prelude::*;

fn fixture() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/prefs/synced_preferences.b64");
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
        .trim()
        .to_owned()
}

fn bytes(encoded: &str) -> Vec<u8> {
    STANDARD.decode(encoded).expect("standard base64")
}

/// The top-level fields of a snapshot as `(field number, whole chunk)`, in wire order.
fn chunks(encoded: &str) -> Vec<(u32, Vec<u8>)> {
    let raw = bytes(encoded);
    wire::fields(&raw)
        .expect("well-formed snapshot")
        .into_iter()
        .map(|field| (field.number, field.bytes.to_vec()))
        .collect()
}

fn stat(prefs_usage: Option<&UsageStat>) -> (u32, i64) {
    let stat = prefs_usage.expect("usage entry");
    (stat.count, stat.last_used_ms)
}

#[test]
fn prefs_decode_reads_picker_fields() {
    let prefs = SyncedPreferences::decode(&fixture()).expect("fixture decodes");

    let emoji = &prefs.emoji_picker;
    assert_eq!(emoji.usage.len(), 3);
    assert_eq!(stat(emoji.usage.get("thumbsup")), (12, 1_762_900_000_000));
    assert_eq!(
        stat(emoji.usage.get("1234567890123456789")),
        (3, 1_762_950_000_000)
    );
    assert_eq!(stat(emoji.usage.get("red_heart")), (7, 1_762_800_000_000));
    assert_eq!(emoji.favorite_emoji_ids, ["1234567890123456789", "fire"]);
    assert_eq!(emoji.collapsed_category_ids, ["nature"]);

    let stickers = &prefs.sticker_picker;
    assert_eq!(
        stat(stickers.usage.get("1300000000000000001")),
        (2, 1_762_700_000_000)
    );
    assert_eq!(stickers.favorite_sticker_ids, ["1300000000000000001"]);
    assert!(stickers.collapsed_category_ids.is_empty());

    let memes = &prefs.memes_picker;
    assert_eq!(
        stat(memes.usage.get("1300000000000000002")),
        (1, 1_762_600_000_000)
    );
    assert_eq!(memes.favorite_meme_ids, ["1300000000000000002"]);
    assert_eq!(memes.collapsed_category_ids, ["recent"]);

    assert_eq!(prefs.skin_tone, "\u{1F3FD}");

    let gifs = &prefs.favorite_gifs;
    assert!(gifs.save_as_saved_media);
    assert!(gifs.seen_first_time_prompt);
    assert_eq!(gifs.entries.len(), 1);
    let entry = &gifs.entries[0];
    assert_eq!(entry.url, "https://klipy.com/gifs/cat-wave");
    assert_eq!(
        entry.proxy_url,
        "https://media.example.invalid/external/abc/cat.mp4"
    );
    assert_eq!((entry.width, entry.height), (498, 280));
    assert_eq!(entry.content_type, "video/mp4");
    assert_eq!(entry.placeholder, "mAgKBQB3eHiAeIeAeHiAeHiAeA==");
    assert_eq!(entry.media.len(), 2);
    let webp = &entry.media["webp"];
    assert_eq!(webp.src, "https://static.klipy.com/cat.webp");
    assert_eq!((webp.width, webp.height), (249, 140));

    assert_eq!(
        prefs.soundboard_favorites,
        ["default:1", "1300000000000000003"]
    );
    assert!(prefs.sanitize_urls);
}

#[test]
fn prefs_round_trip_is_byte_identical() {
    let encoded = fixture();
    let prefs = SyncedPreferences::decode(&encoded).expect("fixture decodes");
    assert_eq!(prefs.encode(), encoded);

    // Re-reading what was written changes nothing either.
    let again = SyncedPreferences::decode(&prefs.encode()).expect("re-decodes");
    assert_eq!(again, prefs);
    assert_eq!(again.encode(), encoded);
}

#[test]
fn prefs_changing_frecency_keeps_other_fields_identical() {
    let encoded = fixture();
    let mut prefs = SyncedPreferences::decode(&encoded).expect("fixture decodes");
    let thumbs = prefs
        .emoji_picker
        .usage
        .get_mut("thumbsup")
        .expect("thumbsup");
    thumbs.count += 1;
    thumbs.last_used_ms = 1_763_000_000_000;
    prefs.emoji_picker.usage.insert(
        "fire".to_owned(),
        UsageStat {
            count: 1,
            last_used_ms: 1_763_000_000_001,
            ..UsageStat::default()
        },
    );
    let written = prefs.encode();
    assert_ne!(written, encoded);

    let before = chunks(&encoded);
    let after = chunks(&written);
    let numbers = |list: &[(u32, Vec<u8>)]| list.iter().map(|(n, _)| *n).collect::<Vec<_>>();
    assert_eq!(numbers(&before), numbers(&after), "field order changed");
    for ((number, old), (_, new)) in before.iter().zip(&after) {
        if *number == 20 {
            assert_ne!(old, new, "the emoji picker was not rewritten");
        } else {
            assert_eq!(
                old, new,
                "field {number} changed although only frecency did"
            );
        }
    }

    let reread = SyncedPreferences::decode(&written).expect("written snapshot decodes");
    assert_eq!(reread.emoji_picker.usage, prefs.emoji_picker.usage);
    assert_eq!(
        reread.emoji_picker.favorite_emoji_ids,
        ["1234567890123456789", "fire"]
    );
    // The field a newer client added inside `EmojiPickerState` (9 = 5) survives the rewrite.
    let original = SyncedPreferences::decode(&encoded).expect("fixture decodes");
    assert!(!original.emoji_picker.unknown.is_empty());
    assert_eq!(reread.emoji_picker.unknown, original.emoji_picker.unknown);
    assert_eq!(reread.sticker_picker, original.sticker_picker);
    assert_eq!(reread.favorite_gifs, original.favorite_gifs);
}

#[test]
fn prefs_changing_each_picker_field_touches_only_its_field() {
    let encoded = fixture();
    type Change = fn(&mut SyncedPreferences);
    let cases: [(u32, Change); 7] = [
        (21, |p| p.sticker_picker.favorite_sticker_ids.clear()),
        (22, |p| {
            p.memes_picker
                .collapsed_category_ids
                .push("gifs".to_owned());
        }),
        (23, |p| p.skin_tone = "\u{1F3FB}".to_owned()),
        (25, |p| p.favorite_gifs.seen_first_time_prompt = false),
        (26, |p| p.soundboard_favorites.push("default:2".to_owned())),
        (82, |p| p.sanitize_urls = false),
        (20, |p| p.emoji_picker.collapsed_category_ids.clear()),
    ];
    let before = chunks(&encoded);
    for (field, change) in cases {
        let mut prefs = SyncedPreferences::decode(&encoded).expect("fixture decodes");
        change(&mut prefs);
        let after = chunks(&prefs.encode());
        let others = |list: &[(u32, Vec<u8>)]| {
            list.iter()
                .filter(|(n, _)| *n != field)
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(others(&before), others(&after), "changing field {field}");
    }
}

#[test]
fn favorite_channels_round_trip_and_only_rewrite_field_40() {
    let mut prefs = SyncedPreferences::default();
    prefs.favorites = FavoritesState {
        channels: vec![FavoriteChannel {
            channel_id: "channel-1".into(),
            guild_id: "guild-1".into(),
            parent_id: Some("category-1".into()),
            position: 3,
            nickname: Some("Hangout".into()),
            ..FavoriteChannel::default()
        }],
        categories: vec![FavoriteCategory {
            id: "category-1".into(),
            name: "Friends".into(),
            position: 0,
            ..FavoriteCategory::default()
        }],
        collapsed_category_ids: vec!["category-1".into()],
        hide_muted_channels: true,
        muted: false,
        ..FavoritesState::default()
    };

    let encoded = prefs.encode();
    let decoded = SyncedPreferences::decode(&encoded).expect("favorites decode");
    assert_eq!(decoded.favorites, prefs.favorites);
    assert_eq!(decoded.encode(), encoded);

    let original = fixture();
    let mut prefs = SyncedPreferences::decode(&original).expect("fixture");
    prefs.favorites.channels.push(FavoriteChannel {
        channel_id: "channel-2".into(),
        guild_id: "guild-1".into(),
        position: 0,
        ..FavoriteChannel::default()
    });
    let changed = prefs.encode();
    let before = chunks(&original);
    let after = chunks(&changed);
    let unrelated = |chunks: &[(u32, Vec<u8>)]| {
        chunks
            .iter()
            .filter(|(number, _)| *number != 40)
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(unrelated(&before), unrelated(&after));
    assert!(after.iter().any(|(number, _)| *number == 40));
    assert_eq!(
        SyncedPreferences::decode(&changed).expect("changed snapshot").favorites.channels
            .last().expect("added channel").channel_id,
        "channel-2"
    );
}

#[test]
fn unknown_fields_inside_favorite_entries_survive_edits() {
    // Field 40: one channel with fields 1, 2 and unknown varint 99 = 7.
    let raw = b"\xC2\x02\x19\x0A\x17\x0A\x09channel-1\x12\x07guild-1\x98\x06\x07".to_vec();

    let mut prefs = SyncedPreferences::from_bytes(raw).expect("state");
    prefs.favorites.channels[0].nickname = Some("Desk".into());
    let encoded = STANDARD.encode(prefs.to_bytes());
    let reread = SyncedPreferences::decode(&encoded).expect("reread");
    assert_eq!(reread.favorites.channels[0].nickname.as_deref(), Some("Desk"));
    let encoded_bytes = reread.to_bytes();
    let outer = wire::fields(&encoded_bytes).expect("outer fields");
    assert_eq!(outer[0].number, 40);
    let inner = match outer[0].value {
        wire::WireValue::Len(value) => value,
        _ => panic!("favorites is a message"),
    };
    let channel = match wire::fields(inner).expect("favorite state")[0].value {
        wire::WireValue::Len(value) => value,
        _ => panic!("channel is a message"),
    };
    assert!(wire::fields(channel).expect("channel fields").iter().any(|field| field.number == 99));
}

#[test]
fn prefs_unknown_field_numbers_survive() {
    let encoded = fixture();
    // The fixture already carries field 999 (from the fork's encoder); add one more, length
    // delimited, after it.
    let mut raw = bytes(&encoded);
    raw.extend_from_slice(&[0xc2, 0x3e, 0x03, b'n', b'e', b'w']); // field 1000, "new"
    let with_extra = STANDARD.encode(&raw);

    let mut prefs = SyncedPreferences::decode(&with_extra).expect("decodes");
    assert_eq!(prefs.encode(), with_extra, "untouched round trip");

    prefs.sanitize_urls = false;
    prefs.skin_tone.clear();
    prefs.favorite_gifs.entries.clear();
    let written = prefs.encode();
    let after = chunks(&written);
    let unknown: Vec<_> = after.iter().filter(|(n, _)| *n >= 999).cloned().collect();
    assert_eq!(
        unknown,
        [
            (999, vec![0xb8, 0x3e, 0x2a]),
            (1000, vec![0xc2, 0x3e, 0x03, b'n', b'e', b'w']),
        ]
    );
    // A field set back to its default is left out, as the fork's encoder does.
    assert!(after.iter().all(|(n, _)| *n != 82));
    assert!(after.iter().all(|(n, _)| *n != 23));
}

#[test]
fn prefs_empty_string_is_default() {
    let prefs = SyncedPreferences::decode("").expect("empty decodes");
    assert_eq!(prefs, SyncedPreferences::default());
    assert!(prefs.emoji_picker.usage.is_empty());
    assert!(prefs.skin_tone.is_empty());
    assert!(!prefs.sanitize_urls);
    assert_eq!(prefs.encode(), "");
    assert_eq!(SyncedPreferences::default().encode(), "");

    // Fields set on an empty snapshot are written in field-number order and read back.
    let mut prefs = prefs;
    prefs.sanitize_urls = true;
    prefs.skin_tone = "\u{1F3FF}".to_owned();
    prefs.soundboard_favorites = vec!["default:3".to_owned()];
    let written = prefs.encode();
    let numbers: Vec<u32> = chunks(&written).into_iter().map(|(n, _)| n).collect();
    assert_eq!(numbers, [23, 26, 82]);
    let reread = SyncedPreferences::decode(&written).expect("decodes");
    assert_eq!(reread.skin_tone, "\u{1F3FF}");
    assert_eq!(reread.soundboard_favorites, ["default:3"]);
    assert!(reread.sanitize_urls);
}

#[test]
fn prefs_accepts_url_safe_and_unpadded_base64() {
    let encoded = fixture();
    let raw = bytes(&encoded);
    let url_safe = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&raw);
    let prefs = SyncedPreferences::decode(&url_safe).expect("url-safe decodes");
    // Written back the way the server stores it: standard alphabet, padded.
    assert_eq!(prefs.encode(), encoded);
}

#[test]
fn prefs_malformed_input_is_an_error() {
    let cases: [&[u8]; 6] = [
        &[0xa2],                         // field 20, LEN, then nothing
        &[0xa2, 0x01, 0x05, 0x00],       // length runs past the end
        &[0x80],                         // truncated tag varint
        &[0x0f, 0x00],                   // wire type 7
        &[0x00, 0x00],                   // field number 0
        &[0xa2, 0x01, 0x02, 0x0a, 0x09], // emoji picker whose map entry runs past its end
    ];
    for raw in cases {
        let result = SyncedPreferences::decode(&STANDARD.encode(raw));
        assert!(
            matches!(result, Err(PrefsError::Malformed { .. })),
            "{raw:02x?}: {result:?}"
        );
    }
    assert!(matches!(
        SyncedPreferences::decode("not base64!"),
        Err(PrefsError::Base64(_))
    ));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn prefs_garbage_is_error_not_panic(raw in proptest::collection::vec(any::<u8>(), 0..256)) {
        let encoded = STANDARD.encode(&raw);
        if let Ok(prefs) = SyncedPreferences::decode(&encoded) {
            // Whatever decodes is written back unchanged.
            prop_assert_eq!(prefs.encode(), encoded);
        }
    }

    #[test]
    fn prefs_garbage_text_never_panics(text in ".{0,64}") {
        let _ = SyncedPreferences::decode(&text);
    }

    #[test]
    fn prefs_fixture_with_a_flipped_byte_never_panics(index in 0usize..4096, value in any::<u8>()) {
        let mut raw = bytes(&fixture());
        let at = index % raw.len();
        raw[at] = value;
        let encoded = STANDARD.encode(&raw);
        if let Ok(mut prefs) = SyncedPreferences::decode(&encoded) {
            prop_assert_eq!(prefs.encode(), encoded);
            prefs.emoji_picker.favorite_emoji_ids.push("x".to_owned());
            let written = prefs.encode();
            prop_assert!(SyncedPreferences::decode(&written).is_ok());
        }
    }
}

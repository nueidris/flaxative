//! The `accessibility` (1) and `privacy` (80) blocks of the synced preferences
//! (`fluxer_proto::prefs::{accessibility, privacy}`) against `fixtures/prefs/accessibility_full.b64`,
//! a snapshot encoded by hand from `accessibility.proto` and `preferences.proto` and checked with
//! `protoc --decode` (see `fixtures/prefs/README.md`).
//!
//! The rule under test (settings Review Focus 3): unknown members survive. Decoding and encoding
//! again gives the same bytes, and changing one member of a block leaves every other member of
//! that block, and every other top-level field, exactly as it was.

use std::path::PathBuf;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use fluxer_proto::prefs::{
    AccessibilityPrefs, AccessibilityValues, ChannelTypingIndicatorMode, ChannelTypingMode,
    DmMessagePreviewMode, DmPreview, PrefsError, PrivacyPrefs, SyncedPreferences, wire,
};
use proptest::prelude::*;

fn fixture() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/prefs/accessibility_full.b64");
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
        .trim()
        .to_owned()
}

fn bytes(encoded: &str) -> Vec<u8> {
    STANDARD.decode(encoded).expect("standard base64")
}

/// A message's fields as `(field number, whole occurrence)`, in wire order.
fn chunks(raw: &[u8]) -> Vec<(u32, Vec<u8>)> {
    wire::fields(raw)
        .expect("well-formed message")
        .into_iter()
        .map(|field| (field.number, field.bytes.to_vec()))
        .collect()
}

/// The payload of top-level field `number` (the first occurrence), empty when absent.
fn block(encoded: &str, number: u32) -> Vec<u8> {
    let raw = bytes(encoded);
    wire::fields(&raw)
        .expect("well-formed snapshot")
        .into_iter()
        .find(|field| field.number == number)
        .map(|field| match field.value {
            wire::WireValue::Len(payload) => payload.to_vec(),
            other => panic!("field {number} is not length-delimited: {other:?}"),
        })
        .unwrap_or_default()
}

fn decode(encoded: &str) -> SyncedPreferences {
    SyncedPreferences::decode(encoded).expect("snapshot decodes")
}

fn snapshot(raw: &[u8]) -> String {
    STANDARD.encode(raw)
}

/// A length-delimited top-level field.
fn len_field(number: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut tag = (number << 3) | 2;
    while tag >= 0x80 {
        out.push(u8::try_from(tag & 0x7f).expect("seven bits") | 0x80);
        tag >>= 7;
    }
    out.push(u8::try_from(tag).expect("below 0x80"));
    out.push(u8::try_from(payload.len()).expect("short payload"));
    out.extend_from_slice(payload);
    out
}

#[test]
fn decode_reads_every_owned_member() {
    let prefs = decode(&fixture());
    let a = &prefs.accessibility;
    assert_eq!(a.saturation_factor, Some(0.5));
    assert!(a.always_underline_links);
    assert_eq!(a.show_textarea_focus_ring, Some(false));
    assert!(a.hide_keyboard_hints);
    assert_eq!(a.message_group_spacing, Some(8.0));
    assert_eq!(a.font_size, Some(18.0));
    assert_eq!(a.show_user_avatars_in_compact_mode, Some(true));
    assert_eq!(a.voice_channel_join_requires_double_click, Some(true));
    assert_eq!(a.dm_message_preview_mode, DmMessagePreviewMode::UnreadOnly);
    assert_eq!(a.show_faded_unread_on_muted_channels, Some(true));
    assert_eq!(a.confirm_before_starting_calls, Some(false));
    assert_eq!(a.stay_interactive_when_unfocused, Some(true));
    assert_eq!(a.confirm_before_joining_voice_channels, Some(true));
    assert_eq!(a.compact_message_group_spacing, Some(4.0));
    assert_eq!(a.dim_strikethrough_text, Some(false));
    assert_eq!(a.sequential_file_send, Some(true));
    assert_eq!(a.animate_gif_picker, Some(false));

    let v = a.values();
    assert!((v.saturation_factor - 0.5).abs() < f64::EPSILON);
    assert_eq!(v.dm_message_preview_mode, DmPreview::UnreadOnly);
    assert!(!v.dim_strikethrough_text);
    assert!(!v.confirm_before_starting_calls);

    let p = &prefs.privacy;
    assert!(p.disable_stream_previews);
    assert_eq!(p.show_active_now, Some(false));
    assert!(!p.show_active_now_value());
    assert_eq!(p.preupload_message_attachments, Some(true));
    assert!(p.preupload_message_attachments_value(false));

    // The fields around the blocks are still read.
    assert!(prefs.sanitize_urls);
    assert_eq!(prefs.skin_tone, "\u{1F3FD}");
}

#[test]
fn defaults_match_the_original() {
    // `app/accessibility/state/Accessibility.ts:690-759` (desktop layout), and
    // `MessageGroupSpacing.ts:3-4` for the two spacings.
    let expected = AccessibilityValues {
        saturation_factor: 1.0,
        always_underline_links: false,
        show_textarea_focus_ring: true,
        hide_keyboard_hints: false,
        message_group_spacing: 16.0,
        font_size: 16.0,
        show_user_avatars_in_compact_mode: false,
        channel_typing_indicator_mode: ChannelTypingMode::Avatars,
        voice_channel_join_requires_double_click: false,
        show_favorites: true,
        dm_message_preview_mode: DmPreview::Never,
        show_faded_unread_on_muted_channels: false,
        confirm_before_starting_calls: true,
        stay_interactive_when_unfocused: false,
        confirm_before_joining_voice_channels: false,
        compact_message_group_spacing: 0.0,
        dim_strikethrough_text: true,
        sequential_file_send: false,
        animate_gif_picker: true,
        // Read aloud: `TtsCommand.enabled` defaults on, the rate to 1.
        enable_tts_command: true,
        tts_rate: 1.0,
    };
    assert_eq!(AccessibilityValues::default(), expected);
    assert_eq!(AccessibilityPrefs::default().values(), expected);
    assert_eq!(decode("").accessibility.values(), expected);
    // A snapshot without the block reads the same.
    let only_sanitize = snapshot(&[0x90, 0x05, 0x01]);
    assert_eq!(decode(&only_sanitize).accessibility.values(), expected);

    // `features/user/state/PrivacyPreferences.ts:10-36`.
    let privacy = PrivacyPrefs::default();
    assert!(!privacy.disable_stream_previews);
    assert!(privacy.show_active_now_value());
    assert!(!privacy.preupload_message_attachments_value(false));
    assert!(privacy.preupload_message_attachments_value(true));
    // Accounts created from 2026-06-04T16:10:00Z on upload attachments early by default.
    assert!(!PrivacyPrefs::preupload_default_for_account_created_at(
        1_780_589_399_999
    ));
    assert!(PrivacyPrefs::preupload_default_for_account_created_at(
        1_780_589_400_000
    ));
}

#[test]
fn favorites_visibility_defaults_and_preserves_unowned_fields() {
    assert!(decode("").accessibility.values().show_favorites);
    let mut fresh = decode("");
    fresh.accessibility.show_favorites = Some(false);
    let reread = decode(&fresh.encode());
    assert!(!reread.accessibility.values().show_favorites);
    assert_eq!(reread.accessibility.values().dm_message_preview_mode, DmPreview::Never);
    for (wire_value, expected) in [(0u8, false), (1u8, true)] {
        // `show_favorites = 46` (wire tag 0xf0 0x02), then unknown field 99 = 7.
        let payload = [0xf0, 0x02, wire_value, 0x98, 0x06, 0x07];
        let raw = snapshot(&len_field(1, &payload));
        let mut prefs = decode(&raw);
        assert_eq!(prefs.accessibility.values().show_favorites, expected);
        assert_eq!(prefs.encode(), raw, "unchanged snapshot is byte-identical");

        prefs.accessibility.show_favorites = Some(!expected);
        let written = prefs.encode();
        let before = chunks(&payload);
        let after = chunks(&block(&written, 1));
        let unknown = |fields: &[(u32, Vec<u8>)]| fields.iter().find(|(n, _)| *n == 99).cloned();
        assert_eq!(unknown(&after), unknown(&before), "unknown field is preserved");
        assert_eq!(decode(&written).accessibility.values().show_favorites, !expected);
    }
}

#[test]
fn unspecified_enums_read_as_the_original_does() {
    // `Accessibility.ts:676-681`: a block that is there but leaves the member out (or sends
    // UNSPECIFIED) reads as ALL; with no block at all, the default stays (NONE on desktop).
    let read = |payload: &[u8]| decode(&snapshot(&len_field(1, payload))).accessibility;

    let without = read(&[0x10, 0x01]); // always_underline_links only
    assert_eq!(
        without.dm_message_preview_mode,
        DmMessagePreviewMode::Unspecified
    );
    assert_eq!(without.values().dm_message_preview_mode, DmPreview::All);

    let explicit_zero = read(&[0x80, 0x03, 0x00]);
    assert_eq!(
        explicit_zero.values().dm_message_preview_mode,
        DmPreview::All
    );

    let none = read(&[0x80, 0x03, 0x03]);
    assert_eq!(none.dm_message_preview_mode, DmMessagePreviewMode::Never);
    assert_eq!(none.values().dm_message_preview_mode, DmPreview::Never);

    let unknown = read(&[0x80, 0x03, 0x09]);
    assert_eq!(
        unknown.dm_message_preview_mode,
        DmMessagePreviewMode::Unknown(9)
    );
    assert_eq!(unknown.values().dm_message_preview_mode, DmPreview::All);

    assert_eq!(
        decode("").accessibility.values().dm_message_preview_mode,
        DmPreview::Never
    );

    // The implicit-presence booleans read false when the block leaves them out.
    let empty_block = read(&[]);
    assert!(!empty_block.values().always_underline_links);
    assert!(!empty_block.values().hide_keyboard_hints);
}

#[test]
fn channel_typing_mode_exact_wire_preserves_selected_channel_and_unknowns() {
    // Field32 varint = 0x80 0x02; field33 (selected-channel flag) stays untouched.
    // Field99 is a future/unknown preference. Preserve raw field32 unknown on unrelated write.
    for (wire, mode) in [
        (0, ChannelTypingMode::Avatars),
        (1, ChannelTypingMode::Avatars),
        (2, ChannelTypingMode::IndicatorOnly),
        (3, ChannelTypingMode::Hidden),
        (9, ChannelTypingMode::IndicatorOnly),
    ] {
        let raw = [0x80, 0x02, wire, 0x88, 0x02, 0x01, 0x98, 0x06, 0x01];
        let encoded = snapshot(&len_field(1, &raw));
        let mut prefs = decode(&encoded);
        assert_eq!(
            prefs.accessibility.values().channel_typing_indicator_mode,
            mode
        );
        assert_eq!(prefs.encode(), encoded);
        prefs.accessibility.hide_keyboard_hints = true;
        let written = block(&prefs.encode(), 1);
        assert!(
            written.ends_with(&raw),
            "unknown and adjacent fields survive unrelated writes"
        );
        prefs.accessibility.channel_typing_indicator_mode = ChannelTypingIndicatorMode::Hidden;
        let changed = block(&prefs.encode(), 1);
        assert!(changed.ends_with(&[0x80, 0x02, 3, 0x88, 0x02, 1, 0x98, 0x06, 1]));
    }
}

#[test]
fn encode_of_decode_is_identity() {
    let encoded = fixture();
    let prefs = decode(&encoded);
    assert_eq!(prefs.encode(), encoded);

    // Non-canonical but valid blocks survive too: a repeated member (last one wins) and a
    // block split over two occurrences of field 1, which protobuf merges.
    let mut raw = len_field(1, &[0x10, 0x01, 0x10, 0x00]);
    raw.extend(len_field(1, &[0xf0, 0x03, 0x01]));
    raw.extend(len_field(80, &[0x08, 0x01]));
    let odd = snapshot(&raw);
    let prefs = decode(&odd);
    assert!(!prefs.accessibility.always_underline_links);
    assert_eq!(prefs.accessibility.dim_strikethrough_text, Some(true));
    assert!(prefs.privacy.disable_stream_previews);
    assert_eq!(prefs.encode(), odd);
}

/// One owned member: its block, its number, and a change to it.
struct Member {
    block: u32,
    number: u32,
    change: fn(&mut SyncedPreferences, bool, f64, i32),
}

fn members() -> Vec<Member> {
    let a = |number, change| Member {
        block: 1,
        number,
        change,
    };
    let p = |number, change| Member {
        block: 80,
        number,
        change,
    };
    vec![
        a(1, |s, _, f, _| s.accessibility.saturation_factor = Some(f)),
        a(2, |s, b, _, _| s.accessibility.always_underline_links = b),
        a(5, |s, b, _, _| {
            s.accessibility.show_textarea_focus_ring = Some(b);
        }),
        a(6, |s, b, _, _| s.accessibility.hide_keyboard_hints = b),
        a(10, |s, _, f, _| {
            s.accessibility.message_group_spacing = Some(f)
        }),
        a(12, |s, _, f, _| s.accessibility.font_size = Some(f)),
        a(13, |s, b, _, _| {
            s.accessibility.show_user_avatars_in_compact_mode = Some(b);
        }),
        a(32, |s, _, _, e| {
            s.accessibility.channel_typing_indicator_mode =
                ChannelTypingIndicatorMode::from_wire(e);
        }),
        a(44, |s, b, _, _| {
            s.accessibility.voice_channel_join_requires_double_click = Some(b);
        }),
        a(46, |s, b, _, _| s.accessibility.show_favorites = Some(b)),
        a(48, |s, _, _, e| {
            s.accessibility.dm_message_preview_mode = DmMessagePreviewMode::from_wire(e);
        }),
        a(51, |s, b, _, _| {
            s.accessibility.show_faded_unread_on_muted_channels = Some(b);
        }),
        a(53, |s, b, _, _| {
            s.accessibility.confirm_before_starting_calls = Some(b);
        }),
        a(56, |s, b, _, _| {
            s.accessibility.stay_interactive_when_unfocused = Some(b);
        }),
        a(57, |s, b, _, _| {
            s.accessibility.confirm_before_joining_voice_channels = Some(b);
        }),
        a(60, |s, _, f, _| {
            s.accessibility.compact_message_group_spacing = Some(f);
        }),
        a(62, |s, b, _, _| {
            s.accessibility.dim_strikethrough_text = Some(b)
        }),
        a(63, |s, b, _, _| {
            s.accessibility.sequential_file_send = Some(b)
        }),
        a(68, |s, b, _, _| {
            s.accessibility.animate_gif_picker = Some(b)
        }),
        p(1, |s, b, _, _| s.privacy.disable_stream_previews = b),
        p(2, |s, b, _, _| s.privacy.set_show_active_now(b)),
        p(3, |s, b, _, _| {
            s.privacy.preupload_message_attachments = Some(b)
        }),
    ]
}

/// Changes one member of the fixture and checks that every other top-level field, and every
/// other member of the changed block, is byte for byte what it was.
fn check_one_member(member: &Member, flag: bool, float: f64, enumeration: i32) {
    let encoded = fixture();
    let mut prefs = decode(&encoded);
    (member.change)(&mut prefs, flag, float, enumeration);
    let written = prefs.encode();

    let others = |list: Vec<(u32, Vec<u8>)>, skip: u32| {
        list.into_iter()
            .filter(|(n, _)| *n != skip)
            .collect::<Vec<_>>()
    };
    let label = format!("block {} member {}", member.block, member.number);
    assert_eq!(
        others(chunks(&bytes(&encoded)), member.block),
        others(chunks(&bytes(&written)), member.block),
        "top level, {label}"
    );
    assert_eq!(
        others(chunks(&block(&encoded, member.block)), member.number),
        others(chunks(&block(&written, member.block)), member.number),
        "inside the block, {label}"
    );

    // What was written reads back as what was set.
    let mut expected = decode(&encoded);
    (member.change)(&mut expected, flag, float, enumeration);
    let reread = decode(&written);
    assert_eq!(reread.accessibility, expected.accessibility, "{label}");
    assert_eq!(reread.privacy, expected.privacy, "{label}");
    // And re-encoding what was read changes nothing further.
    assert_eq!(reread.encode(), written, "{label}");
}

#[test]
fn changing_one_member_changes_only_its_bytes() {
    // Every member, to a value other than the fixture's, then to the fixture's own value.
    for member in members() {
        check_one_member(&member, false, 2.5, 1);
        check_one_member(&member, true, 0.5, 2);
        check_one_member(&member, false, 0.0, 0);
    }
}

proptest! {
    #[test]
    fn changing_any_member_to_any_value_changes_only_its_bytes(
        index in 0..22usize,
        flag in any::<bool>(),
        float in any::<f64>(),
        enumeration in -2..6i32,
    ) {
        let members = members();
        check_one_member(&members[index], flag, float, enumeration);
    }
}

#[test]
fn default_valued_member_is_omitted_as_the_original_omits_it() {
    let encoded = fixture();
    let members_of = |encoded: &str, number: u32| -> Vec<u32> {
        chunks(&block(encoded, number))
            .into_iter()
            .map(|(n, _)| n)
            .collect()
    };

    // protobuf-es leaves out implicit-presence members at their zero value…
    let mut prefs = decode(&encoded);
    prefs.accessibility.always_underline_links = false;
    prefs.accessibility.hide_keyboard_hints = false;
    prefs.accessibility.dm_message_preview_mode = DmMessagePreviewMode::Unspecified;
    // …but writes an `optional` member that is set, even to the default: the original's
    // `toMessage` sets every one of them (`Accessibility.ts:861-918`).
    prefs.accessibility.font_size = Some(16.0);
    prefs.accessibility.dim_strikethrough_text = Some(true);
    // An unset `optional` member is left out.
    prefs.accessibility.sequential_file_send = None;
    let written = prefs.encode();
    let numbers = members_of(&written, 1);
    for gone in [2, 6, 48, 63] {
        assert!(
            !numbers.contains(&gone),
            "member {gone} written: {numbers:?}"
        );
    }
    for kept in [12, 62] {
        assert!(
            numbers.contains(&kept),
            "member {kept} missing: {numbers:?}"
        );
    }
    let reread = decode(&written);
    assert_eq!(reread.accessibility.font_size, Some(16.0));
    assert_eq!(reread.accessibility.dim_strikethrough_text, Some(true));

    // Privacy: `show_active_now` equal to its default is left out
    // (`PrivacyPreferences.ts:50`), `disable_stream_previews` false is the zero value.
    let mut prefs = decode(&encoded);
    prefs.privacy.set_show_active_now(true);
    prefs.privacy.disable_stream_previews = false;
    let written = prefs.encode();
    let numbers = members_of(&written, 80);
    assert_eq!(
        numbers,
        [7, 3],
        "only the unknown member and preupload remain"
    );
    assert!(decode(&written).privacy.show_active_now_value());

    // `preupload_message_attachments` equal to the account's default is left out
    // (`PrivacyPreferences.ts:51-54`).
    let mut prefs = decode(&encoded);
    prefs.privacy.set_preupload_message_attachments(true, true);
    assert_eq!(prefs.privacy.preupload_message_attachments, None);
    prefs.privacy.set_preupload_message_attachments(true, false);
    assert_eq!(prefs.privacy.preupload_message_attachments, Some(true));

    // A block whose every member is back at its zero value is left out entirely.
    let mut prefs = decode(&snapshot(&len_field(80, &[0x08, 0x01])));
    prefs.privacy.disable_stream_previews = false;
    assert_eq!(prefs.encode(), "");
}

#[test]
fn new_block_keeps_the_originals_defaults() {
    // With no block on the wire, the original reads every member at its default. A block
    // this client creates must not change what the original then reads for a member it
    // did not set: `auto_send_klipy_gifs` (20, implicit, default true) and
    // `dm_message_preview_mode` (48, implicit, default NONE on desktop; UNSPECIFIED reads
    // as ALL) are written at the original's defaults.
    let mut prefs = decode("");
    prefs.accessibility.font_size = Some(18.0);
    let written = prefs.encode();
    let inner = block(&written, 1);
    assert_eq!(
        chunks(&inner),
        [
            (12, [&[0x61][..], &18.0f64.to_le_bytes()].concat()),
            (20, vec![0xa0, 0x01, 0x01]),
            (48, vec![0x80, 0x03, 0x03]),
        ]
    );
    let reread = decode(&written);
    assert_eq!(
        reread.accessibility.values().dm_message_preview_mode,
        DmPreview::Never
    );
    assert_eq!(reread.encode(), written);

    // Nothing set: nothing written.
    let untouched = decode("");
    assert_eq!(untouched.encode(), "");
}

#[test]
fn malformed_block_is_an_error_not_a_default() {
    // Field 1 holds a varint tag with no value.
    let truncated = snapshot(&len_field(1, &[0x10]));
    assert!(matches!(
        SyncedPreferences::decode(&truncated),
        Err(PrefsError::Malformed { .. })
    ));
    // Field 80 holds a length past its end.
    let past_end = snapshot(&len_field(80, &[0x1a, 0x05, 0x00]));
    assert!(matches!(
        SyncedPreferences::decode(&past_end),
        Err(PrefsError::Malformed { .. })
    ));
    // A group wire type inside the block.
    let group = snapshot(&len_field(1, &[0x0b]));
    assert!(matches!(
        SyncedPreferences::decode(&group),
        Err(PrefsError::Malformed { .. })
    ));
}

// Read aloud (plan Task 10): `enable_tts_command` (49, optional bool) and `tts_rate` (50,
// optional double).

/// A snapshot whose accessibility block holds 49 = false, 50 = 0.5 and an unknown 99 = 7.
fn tts_snapshot() -> Vec<u8> {
    let mut block = Vec::new();
    // Tag of field 49, wire type 0: (49 << 3) = 392 → varint 0x88 0x03.
    block.extend_from_slice(&[0x88, 0x03, 0x00]);
    // Tag of field 50, wire type 1: (50 << 3) | 1 = 401 → 0x91 0x03; then 0.5 LE.
    block.extend_from_slice(&[0x91, 0x03]);
    block.extend_from_slice(&0.5f64.to_le_bytes());
    // Tag of field 99, wire type 0: 792 → 0x98 0x06; value 7.
    block.extend_from_slice(&[0x98, 0x06, 0x07]);
    let mut raw = vec![0x0a, u8::try_from(block.len()).unwrap()];
    raw.extend_from_slice(&block);
    raw
}

#[test]
fn fields_49_50_round_trip_keeping_unknowns() {
    let raw = tts_snapshot();
    let mut prefs = SyncedPreferences::from_bytes(raw.clone()).expect("decodes");
    let values = prefs.accessibility.values();
    assert!(!values.enable_tts_command);
    assert!((values.tts_rate - 0.5).abs() < f64::EPSILON);
    assert_eq!(prefs.to_bytes(), raw, "unchanged: byte for byte");

    prefs.accessibility.tts_rate = Some(1.5);
    let written = prefs.to_bytes();
    let before = chunks(&block_of(&raw));
    let after = chunks(&block_of(&written));
    let find = |list: &[(u32, Vec<u8>)], n: u32| list.iter().find(|(m, _)| *m == n).cloned();
    assert_eq!(
        find(&after, 99),
        find(&before, 99),
        "the unknown member is kept"
    );
    assert_eq!(find(&after, 49), find(&before, 49), "49 is unchanged");
    let again = SyncedPreferences::from_bytes(written).unwrap();
    assert!((again.accessibility.values().tts_rate - 1.5).abs() < f64::EPSILON);
}

fn block_of(raw: &[u8]) -> Vec<u8> {
    wire::fields(raw)
        .unwrap()
        .into_iter()
        .find(|field| field.number == 1)
        .map(|field| match field.value {
            wire::WireValue::Len(payload) => payload.to_vec(),
            _ => Vec::new(),
        })
        .unwrap_or_default()
}

#[test]
fn absent_49_means_on() {
    assert!(AccessibilityPrefs::default().values().enable_tts_command);
    assert!(AccessibilityValues::default().enable_tts_command);
}

#[test]
fn absent_50_means_one() {
    assert!((AccessibilityPrefs::default().values().tts_rate - 1.0).abs() < f64::EPSILON);
}

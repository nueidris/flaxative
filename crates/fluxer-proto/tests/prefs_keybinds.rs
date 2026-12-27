//! The account's synced shortcuts (`SyncedPreferences.keybinds`, field 111) against wire bytes
//! written by hand from `preferences.proto` (upstream 69c9ba526).
//!
//! The rule under test: an edit changes one record and nothing else, whatever the other records
//! hold and whether or not this client knows their fields.

use fluxer_proto::prefs::{KeybindCombo, KeybindEdit, SyncedPreferences, wire};
use proptest::prelude::*;

/// Every member of the three messages, set.
const FULL: &[u8] = b"\xFA\x06\x4D\
    \x0A\x34\
    \x0A\x01a\
    \x12\x0Btoggle_mute\
    \x1A\x20\
    \x0A\x01m\
    \x12\x04KeyM\
    \x18\x01\x20\x01\x28\x01\x30\x01\x38\x01\
    \x40\x00\x48\x01\x50\x01\x58\x01\x60\x00\
    \x68\x85\x02\
    \x20\x01\
    \x12\x12voice_push_to_talk\
    \x18\xFA\x01";

/// An action no client here knows, on a gamepad button.
const GAMEPAD: &[u8] = b"\x0A\x02g1\x12\x0Cfuture_thing\x1A\x02\x68\x03\x20\x01";
/// Members out of order, with an unknown field in the record (15) and in its combo (14).
const TARGET: &[u8] =
    b"\x20\x01\x0A\x02t1\x78\x07\x1A\x08\x0A\x01m\x20\x01\x72\x01z\x12\x04mute";
/// Not assigned to an action, disabled, on a mouse button.
const UNASSIGNED: &[u8] = b"\x0A\x02u1\x1A\x02\x60\x04";
/// Turns an action's default off (`combo.enabled = false`).
const MARKER: &[u8] = b"\x0A\x02d1\x12\x04deaf\x1A\x02\x48\x00\x20\x01";
/// `sanitize_urls = true` (field 82).
const SANITIZE: &[u8] = b"\x90\x05\x01";
/// A field of the snapshot no client here knows (200).
const UNKNOWN_TOP: &[u8] = b"\xC0\x0C\x01";

fn len_field(tag: &[u8], payload: &[u8]) -> Vec<u8> {
    let len = u8::try_from(payload.len()).expect("short payload");
    assert!(len < 0x80, "one length byte");
    [tag, &[len], payload].concat()
}

fn block(payload: &[u8]) -> Vec<u8> {
    len_field(b"\xFA\x06", payload)
}

fn record(payload: &[u8]) -> Vec<u8> {
    len_field(b"\x0A", payload)
}

/// The account's list with `target` as its second record, an unknown field of the block (9)
/// and an unknown transmit mode.
fn account(target: &[u8]) -> Vec<u8> {
    block(
        &[
            &record(GAMEPAD)[..],
            &record(target),
            b"\x48\x05",
            &record(UNASSIGNED),
            &record(MARKER),
            b"\x12\x0Afuture_mod",
        ]
        .concat(),
    )
}

fn decode(raw: &[u8]) -> SyncedPreferences {
    SyncedPreferences::from_bytes(raw.to_vec()).expect("a readable snapshot")
}

fn disable(id: &str) -> KeybindEdit {
    KeybindEdit {
        id: id.to_owned(),
        enabled: Some(false),
        combo: None,
    }
}

#[test]
fn every_member_is_read() {
    let prefs = decode(FULL);
    let keybinds = &prefs.keybinds;
    assert!(!keybinds.is_unreadable());
    assert_eq!(keybinds.transmit_mode(), "voice_push_to_talk");
    assert_eq!(keybinds.push_to_talk_release_delay_ms(), Some(250));
    let [record] = keybinds.custom_keybinds() else {
        panic!("one record");
    };
    assert_eq!(record.id, "a");
    assert_eq!(record.action.as_deref(), Some("toggle_mute"));
    assert!(record.enabled);
    let expected = KeybindCombo {
        key: "m".to_owned(),
        code: Some("KeyM".to_owned()),
        ctrl_or_meta: true,
        ctrl: true,
        alt: true,
        shift: true,
        meta: true,
        global: Some(false),
        enabled: Some(true),
        modifier_only: true,
        both_sides: true,
        mouse_button: Some(0),
        gamepad_button: Some(261),
    };
    assert!(record.combo == Some(expected), "every combo member");
    assert_eq!(prefs.to_bytes(), FULL);
}

#[test]
fn records_this_client_cannot_use_are_read_and_kept() {
    let raw = account(TARGET);
    let prefs = decode(&raw);
    let records = prefs.keybinds.custom_keybinds();
    let ids: Vec<&str> = records.iter().map(|record| record.id.as_str()).collect();
    assert_eq!(ids, ["g1", "t1", "u1", "d1"]);
    assert_eq!(records[0].action.as_deref(), Some("future_thing"));
    let combo = |index: usize| records[index].combo.clone().expect("a combo");
    assert_eq!(combo(0).gamepad_button, Some(3));
    assert_eq!(records[2].action, None);
    assert!(!records[2].enabled);
    assert_eq!(combo(2).mouse_button, Some(4));
    assert_eq!(combo(3).enabled, Some(false));
    assert_eq!(prefs.keybinds.transmit_mode(), "future_mod");
    assert_eq!(prefs.keybinds.push_to_talk_release_delay_ms(), None);
    assert_eq!(prefs.to_bytes(), raw);
}

#[test]
fn an_edit_changes_only_its_record() {
    let mut prefs = decode(&[SANITIZE, &account(TARGET), UNKNOWN_TOP].concat());
    assert!(prefs.keybinds.apply(&KeybindEdit {
        id: "t1".to_owned(),
        enabled: Some(false),
        combo: Some(KeybindCombo {
            key: "k".to_owned(),
            shift: true,
            ..KeybindCombo::default()
        }),
    }));
    let edited: &[u8] = b"\x0A\x02t1\x78\x07\x1A\x08\x0A\x01k\x30\x01\x72\x01z\x12\x04mute";
    assert_eq!(
        prefs.to_bytes(),
        [SANITIZE, &account(edited), UNKNOWN_TOP].concat()
    );
    let record = &prefs.keybinds.custom_keybinds()[1];
    assert!(!record.enabled);
    assert!(record.combo.as_ref().is_some_and(|combo| combo.key == "k"));
}

#[test]
fn an_edit_writes_members_the_record_did_not_have() {
    let mut prefs = decode(&block(&record(b"\x0A\x01a\x78\x07")));
    assert!(prefs.keybinds.apply(&KeybindEdit {
        id: "a".to_owned(),
        enabled: Some(true),
        combo: Some(KeybindCombo {
            mouse_button: Some(0),
            ..KeybindCombo::default()
        }),
    }));
    assert_eq!(
        prefs.to_bytes(),
        block(&record(b"\x0A\x01a\x1A\x02\x60\x00\x20\x01\x78\x07")),
        "button 0 is written, unlike an absent one"
    );
}

#[test]
fn edits_that_name_no_single_record_or_change_nothing_do_nothing() {
    let twice = [record(b"\x0A\x01a\x20\x01"), record(b"\x0A\x01a\x20\x01")].concat();
    let no_id = record(b"\x20\x01");
    let cases = [
        (account(TARGET), disable("missing")),
        (account(TARGET), disable("u1")),
        (
            account(TARGET),
            KeybindEdit {
                id: "t1".to_owned(),
                ..KeybindEdit::default()
            },
        ),
        (block(&twice), disable("a")),
        (block(&no_id), disable("")),
        (Vec::new(), disable("a")),
    ];
    for (index, (raw, edit)) in cases.iter().enumerate() {
        let mut prefs = decode(raw);
        assert!(!prefs.keybinds.apply(edit), "case {index}");
        assert_eq!(&prefs.to_bytes(), raw, "case {index}");
    }
}

#[test]
fn a_block_sent_in_parts_is_read_as_one() {
    let first = record(GAMEPAD);
    let raw = [&block(&first)[..], SANITIZE, &block(&record(TARGET))].concat();
    let mut prefs = decode(&raw);
    assert_eq!(prefs.keybinds.custom_keybinds().len(), 2);
    assert_eq!(prefs.to_bytes(), raw);

    assert!(prefs.keybinds.apply(&disable("g1")));
    let disabled = record(&GAMEPAD[..GAMEPAD.len() - 2]);
    let merged = block(&[disabled, record(TARGET)].concat());
    assert_eq!(prefs.to_bytes(), [&merged[..], SANITIZE].concat());
}

#[test]
fn other_preferences_are_written_around_the_block() {
    let raw = account(TARGET);
    let mut prefs = decode(&raw);
    prefs.sanitize_urls = true;
    assert_eq!(prefs.to_bytes(), [SANITIZE, &raw].concat());
    prefs.skin_tone = "x".to_owned();
    assert!(prefs.to_bytes().ends_with(&raw));
}

#[test]
fn a_malformed_block_is_kept_and_leaves_the_other_preferences_readable() {
    let cut_record: &[u8] = b"\x0A\x05\x0A";
    let cut_combo = record(b"\x0A\x01a\x1A\x02\x0A\x05");
    for payload in [cut_record, &cut_combo] {
        let raw = block(payload);
        let mut prefs = decode(&[SANITIZE, &raw].concat());
        assert!(prefs.sanitize_urls);
        assert!(prefs.keybinds.is_unreadable());
        assert!(prefs.keybinds.custom_keybinds().is_empty());
        assert!(!prefs.keybinds.apply(&disable("a")));
        prefs.sanitize_urls = false;
        assert_eq!(prefs.to_bytes(), raw);
    }
}

#[test]
fn debug_prints_no_shortcut() {
    let prefs = decode(FULL);
    let record = &prefs.keybinds.custom_keybinds()[0];
    let edit = KeybindEdit {
        id: "EXAMPLE-ID".to_owned(),
        enabled: None,
        combo: record.combo.clone(),
    };
    let text = format!(
        "{:?} {record:?} {:?} {edit:?}",
        prefs.keybinds, record.combo
    );
    for secret in ["KeyM", "toggle_mute", "EXAMPLE", "261"] {
        assert!(!text.contains(secret), "{text}");
    }
}

proptest! {
    #[test]
    fn any_block_is_written_back_unchanged(payload in proptest::collection::vec(any::<u8>(), 0..100)) {
        let raw = block(&payload);
        prop_assert_eq!(decode(&raw).to_bytes(), raw);
    }

    /// Unknown varint fields of the block survive an edit, in place.
    #[test]
    fn an_edit_keeps_unknown_fields(
        fields in proptest::collection::vec((4_u8..16, 0_u8..0x80), 0..20),
        at in 0_usize..20,
    ) {
        let at = at.min(fields.len());
        let unknown = |fields: &[(u8, u8)]| -> Vec<u8> {
            fields.iter().flat_map(|&(number, value)| [number << 3, value]).collect()
        };
        let with = |target: &[u8]| {
            block(&[unknown(&fields[..at]), record(target), unknown(&fields[at..])].concat())
        };
        let mut prefs = decode(&with(b"\x0A\x01a\x20\x01"));
        prop_assert!(prefs.keybinds.apply(&disable("a")));
        let out = prefs.to_bytes();
        prop_assert_eq!(&out, &with(b"\x0A\x01a"));
        prop_assert!(wire::fields(&out).is_ok());
    }
}

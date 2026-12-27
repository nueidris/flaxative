//! `SyncedPreferences.keybinds` (top-level field 111): the `KeybindSettings` message of
//! `packages/schema/proto/fluxer/user/preferences/v1/preferences.proto` (upstream 69c9ba526).
//!
//! The block is read whole and changed one record at a time ([`KeybindSettings::apply`]): the
//! account's list holds actions, mouse and gamepad buttons and unassigned entries this client
//! has no equivalent for, so it is never rebuilt from the local shortcuts. Values are the
//! wire's; the original's defaults and clamping (`KeybindSyncCodec.ts`) are not applied.
//!
//! `Debug` never prints a key, an action or an id.

use std::fmt;

use super::PrefsError;
use super::accessibility::{implicit_bool, optional_bool, splice};
use super::pickers::{string, uint32};
use super::wire::{self, VARINT, WireValue, put_len_field, put_string_field, put_tag, put_varint};

/// `KeybindSettings.custom_keybinds`.
const CUSTOM_KEYBINDS: u32 = 1;
/// `CustomKeybind.combo`.
const COMBO: u32 = 3;
/// `CustomKeybind.enabled`.
const ENABLED: u32 = 4;

/// The members of `KeybindCombo`, in field-number order.
const COMBO_MEMBERS: [u32; 13] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13];

/// The account's synced shortcuts, as on the wire. `Default` is the absent block.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct KeybindSettings {
    custom_keybinds: Vec<CustomKeybind>,
    transmit_mode: String,
    push_to_talk_release_delay_ms: Option<u32>,
    unreadable: bool,
    /// The block as decoded (every occurrence of field 111, concatenated).
    raw: Vec<u8>,
}

/// `CustomKeybind`: one record of the account's list.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct CustomKeybind {
    /// `id = 1`.
    pub id: String,
    /// `action = 2`: `None` is an entry not assigned to an action yet.
    pub action: Option<String>,
    /// `combo = 3`.
    pub combo: Option<KeybindCombo>,
    /// `enabled = 4`.
    pub enabled: bool,
    raw: Vec<u8>,
}

/// `KeybindCombo`: what triggers a shortcut.
#[expect(
    clippy::struct_excessive_bools,
    reason = "one switch per member of the wire message"
)]
#[derive(Clone, Default, PartialEq, Eq)]
pub struct KeybindCombo {
    /// `key = 1`.
    pub key: String,
    /// `code = 2`: the physical key.
    pub code: Option<String>,
    /// `ctrl_or_meta = 3`.
    pub ctrl_or_meta: bool,
    /// `ctrl = 4`.
    pub ctrl: bool,
    /// `alt = 5`.
    pub alt: bool,
    /// `shift = 6`.
    pub shift: bool,
    /// `meta = 7`.
    pub meta: bool,
    /// `global = 8`.
    pub global: Option<bool>,
    /// `enabled = 9`: `Some(false)` with an action turns that action's default off.
    pub enabled: Option<bool>,
    /// `modifier_only = 10`.
    pub modifier_only: bool,
    /// `both_sides = 11`.
    pub both_sides: bool,
    /// `mouse_button = 12`.
    pub mouse_button: Option<u32>,
    /// `gamepad_button = 13`.
    pub gamepad_button: Option<u32>,
}

/// A change of one record, found by its id; `None` leaves a member as it is
/// (`InputKeybind.ts`, `updateCustomKeybind`).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct KeybindEdit {
    /// The record's id.
    pub id: String,
    /// The new `enabled`.
    pub enabled: Option<bool>,
    /// The new trigger; fields of the old one this client does not know stay.
    pub combo: Option<KeybindCombo>,
}

impl KeybindSettings {
    /// Reads the block. It never fails: a malformed block is kept as it is and marked
    /// [`is_unreadable`](Self::is_unreadable), so the other preferences stay usable.
    pub(crate) fn from_bytes(raw: Vec<u8>) -> Self {
        match Self::parse(&raw) {
            Ok(settings) => Self { raw, ..settings },
            Err(_) => Self {
                unreadable: true,
                raw,
                ..Self::default()
            },
        }
    }

    fn parse(raw: &[u8]) -> Result<Self, PrefsError> {
        let mut settings = Self::default();
        for field in wire::fields(raw)? {
            match (field.number, field.value) {
                (CUSTOM_KEYBINDS, WireValue::Len(bytes)) => {
                    settings.custom_keybinds.push(CustomKeybind::parse(bytes)?);
                }
                (2, WireValue::Len(bytes)) => settings.transmit_mode = string(bytes),
                (3, WireValue::Varint(value)) => {
                    settings.push_to_talk_release_delay_ms = Some(uint32(value));
                }
                _ => {}
            }
        }
        Ok(settings)
    }

    /// `custom_keybinds = 1`, in the account's order.
    #[must_use]
    pub fn custom_keybinds(&self) -> &[CustomKeybind] {
        &self.custom_keybinds
    }

    /// `transmit_mode = 2`, empty when absent.
    #[must_use]
    pub fn transmit_mode(&self) -> &str {
        &self.transmit_mode
    }

    /// `push_to_talk_release_delay_ms = 3`.
    #[must_use]
    pub const fn push_to_talk_release_delay_ms(&self) -> Option<u32> {
        self.push_to_talk_release_delay_ms
    }

    /// Whether the block is malformed: it shows no records and refuses edits.
    #[must_use]
    pub const fn is_unreadable(&self) -> bool {
        self.unreadable
    }

    /// Changes one record, leaving every other byte of the block as it is. `false`, with
    /// nothing changed, when the block is unreadable, the id is empty or does not name exactly
    /// one record, or the record already is as asked.
    pub fn apply(&mut self, edit: &KeybindEdit) -> bool {
        if self.unreadable || edit.id.is_empty() {
            return false;
        }
        let mut matches = self
            .custom_keybinds
            .iter()
            .enumerate()
            .filter(|(_, record)| record.id == edit.id);
        let (Some((index, record)), None) = (matches.next(), matches.next()) else {
            return false;
        };
        let edited = record.edited(edit);
        if edited == record.raw {
            return false;
        }
        let mut out = Vec::with_capacity(self.raw.len() + edited.len());
        let mut at = 0;
        // `raw` was split once in `parse`; it cannot fail now.
        for field in wire::fields(&self.raw).unwrap_or_default() {
            let is_record =
                field.number == CUSTOM_KEYBINDS && matches!(field.value, WireValue::Len(_));
            if is_record && at == index {
                put_len_field(&mut out, CUSTOM_KEYBINDS, &edited);
            } else {
                out.extend_from_slice(field.bytes);
            }
            at += usize::from(is_record);
        }
        *self = Self::from_bytes(out);
        true
    }

    /// The block's bytes (the payload of top-level field 111).
    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        self.raw.clone()
    }
}

impl CustomKeybind {
    fn parse(raw: &[u8]) -> Result<Self, PrefsError> {
        let mut record = Self {
            raw: raw.to_vec(),
            ..Self::default()
        };
        for field in wire::fields(raw)? {
            match (field.number, field.value) {
                (1, WireValue::Len(bytes)) => record.id = string(bytes),
                (2, WireValue::Len(bytes)) => record.action = Some(string(bytes)),
                (ENABLED, WireValue::Varint(value)) => record.enabled = value != 0,
                _ => {}
            }
        }
        record.combo = record
            .combo_bytes()
            .map(|bytes| KeybindCombo::parse(&bytes))
            .transpose()?;
        Ok(record)
    }

    /// The payload of `combo`, every occurrence concatenated: protobuf merges them.
    fn combo_bytes(&self) -> Option<Vec<u8>> {
        let mut combo = None;
        for field in wire::fields(&self.raw).unwrap_or_default() {
            if let (COMBO, WireValue::Len(bytes)) = (field.number, field.value) {
                combo.get_or_insert_with(Vec::new).extend_from_slice(bytes);
            }
        }
        combo
    }

    /// The record's bytes with `edit` made.
    fn edited(&self, edit: &KeybindEdit) -> Vec<u8> {
        let before = self.combo_bytes();
        let after = match &edit.combo {
            Some(combo) => Some(splice(
                before.as_deref().unwrap_or_default(),
                &COMBO_MEMBERS,
                &self.combo.clone().unwrap_or_default().encodings(),
                &combo.encodings(),
            )),
            None => before.clone(),
        };
        let members = |combo: Option<Vec<u8>>, enabled: bool| {
            let mut encoded = Vec::new();
            if let Some(combo) = combo {
                put_len_field(&mut encoded, COMBO, &combo);
            }
            [encoded, implicit_bool(ENABLED, enabled)]
        };
        splice(
            &self.raw,
            &[COMBO, ENABLED],
            &members(before, self.enabled),
            &members(after, edit.enabled.unwrap_or(self.enabled)),
        )
    }
}

impl KeybindCombo {
    fn parse(raw: &[u8]) -> Result<Self, PrefsError> {
        let mut combo = Self::default();
        for field in wire::fields(raw)? {
            match (field.number, field.value) {
                (1, WireValue::Len(bytes)) => combo.key = string(bytes),
                (2, WireValue::Len(bytes)) => combo.code = Some(string(bytes)),
                (3, WireValue::Varint(value)) => combo.ctrl_or_meta = value != 0,
                (4, WireValue::Varint(value)) => combo.ctrl = value != 0,
                (5, WireValue::Varint(value)) => combo.alt = value != 0,
                (6, WireValue::Varint(value)) => combo.shift = value != 0,
                (7, WireValue::Varint(value)) => combo.meta = value != 0,
                (8, WireValue::Varint(value)) => combo.global = Some(value != 0),
                (9, WireValue::Varint(value)) => combo.enabled = Some(value != 0),
                (10, WireValue::Varint(value)) => combo.modifier_only = value != 0,
                (11, WireValue::Varint(value)) => combo.both_sides = value != 0,
                (12, WireValue::Varint(value)) => combo.mouse_button = Some(uint32(value)),
                (13, WireValue::Varint(value)) => combo.gamepad_button = Some(uint32(value)),
                _ => {}
            }
        }
        Ok(combo)
    }

    /// Each of [`COMBO_MEMBERS`] as this client writes it (tag included), empty when left out.
    fn encodings(&self) -> [Vec<u8>; 13] {
        let mut key = Vec::new();
        put_string_field(&mut key, 1, &self.key);
        let mut code = Vec::new();
        if let Some(value) = &self.code {
            put_len_field(&mut code, 2, value.as_bytes());
        }
        [
            key,
            code,
            implicit_bool(3, self.ctrl_or_meta),
            implicit_bool(4, self.ctrl),
            implicit_bool(5, self.alt),
            implicit_bool(6, self.shift),
            implicit_bool(7, self.meta),
            optional_bool(8, self.global),
            optional_bool(9, self.enabled),
            implicit_bool(10, self.modifier_only),
            implicit_bool(11, self.both_sides),
            optional_uint32(12, self.mouse_button),
            optional_uint32(13, self.gamepad_button),
        ]
    }
}

/// An `optional uint32`: written when set, even when 0 (the left mouse button).
fn optional_uint32(number: u32, value: Option<u32>) -> Vec<u8> {
    let mut out = Vec::new();
    if let Some(value) = value {
        put_tag(&mut out, number, VARINT);
        put_varint(&mut out, u64::from(value));
    }
    out
}

impl fmt::Debug for KeybindSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeybindSettings")
            .field("records", &self.custom_keybinds.len())
            .field("unreadable", &self.unreadable)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for CustomKeybind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CustomKeybind")
            .field("enabled", &self.enabled)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for KeybindCombo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeybindCombo").finish_non_exhaustive()
    }
}

impl fmt::Debug for KeybindEdit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeybindEdit")
            .field("enabled", &self.enabled)
            .field("changes_combo", &self.combo.is_some())
            .finish_non_exhaustive()
    }
}

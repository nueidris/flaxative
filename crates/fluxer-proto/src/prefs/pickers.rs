//! The picker messages of `packages/schema/proto/fluxer/user/preferences/v1/pickers.proto`
//! that the client reads and writes: emoji, sticker and saved-media frecency and favourites,
//! favourite GIFs.
//!
//! Every message keeps the fields it does not know in [`UnknownFields`] and writes them back
//! after its own, so a field a newer client adds survives a rewrite by this one.

use std::collections::BTreeMap;

use super::PrefsError;
use super::wire::{self, Field, WireValue, put_len_field, put_string_field, put_varint_field};

/// The raw occurrences (tag included) of the fields a message does not know, in wire order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnknownFields(Vec<u8>);

impl UnknownFields {
    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The raw bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub(crate) fn push(&mut self, field: &Field<'_>) {
        self.0.extend_from_slice(field.bytes);
    }
}

/// A protobuf message the codec reads and writes.
pub(crate) trait Message: Default {
    /// Merges one field occurrence. `Ok(false)`: not a field of this message (or not with
    /// this wire type); the caller keeps it as unknown.
    fn merge(&mut self, field: &Field<'_>) -> Result<bool, PrefsError>;
    /// Writes the known fields, in field-number order, defaults left out.
    fn write_known(&self, out: &mut Vec<u8>);
    fn unknown(&self) -> &UnknownFields;
    fn unknown_mut(&mut self) -> &mut UnknownFields;

    /// Reads a whole message.
    fn decode(buf: &[u8]) -> Result<Self, PrefsError> {
        let mut message = Self::default();
        message.merge_from(buf)?;
        Ok(message)
    }

    /// Merges a further encoding into this one, as protobuf does with repeated occurrences
    /// of an embedded message.
    fn merge_from(&mut self, buf: &[u8]) -> Result<(), PrefsError> {
        for field in wire::fields(buf)? {
            if !self.merge(&field)? {
                self.unknown_mut().push(&field);
            }
        }
        Ok(())
    }

    /// The message's encoding: known fields, then the unknown ones.
    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.write_known(&mut out);
        out.extend_from_slice(self.unknown().as_bytes());
        out
    }
}

/// `uint32` from a varint: the low 32 bits, as protobuf reads it.
#[expect(
    clippy::cast_possible_truncation,
    reason = "protobuf's uint32 semantics"
)]
pub(super) fn uint32(value: u64) -> u32 {
    value as u32
}

/// `int64` from a varint: two's complement, as protobuf reads it.
#[expect(clippy::cast_possible_wrap, reason = "protobuf's int64 semantics")]
fn int64_from_wire(value: u64) -> i64 {
    value as i64
}

/// `int64` to a varint: two's complement, ten bytes when negative.
#[expect(clippy::cast_sign_loss, reason = "protobuf's int64 semantics")]
fn int64_to_wire(value: i64) -> u64 {
    value as u64
}

pub(super) fn string(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Reads a `map<string, M>` entry into `map` (a later entry for the same key wins).
fn merge_map_entry<M: Message>(
    map: &mut BTreeMap<String, M>,
    entry: &[u8],
) -> Result<(), PrefsError> {
    let mut key = String::new();
    let mut value: Option<M> = None;
    for field in wire::fields(entry)? {
        match (field.number, field.value) {
            (1, WireValue::Len(bytes)) => key = string(bytes),
            (2, WireValue::Len(bytes)) => value.get_or_insert_with(M::default).merge_from(bytes)?,
            _ => {}
        }
    }
    map.insert(key, value.unwrap_or_default());
    Ok(())
}

/// Writes a `map<string, M>`: one entry per key, key and value always present.
fn write_map<M: Message>(out: &mut Vec<u8>, number: u32, map: &BTreeMap<String, M>) {
    for (key, value) in map {
        let mut entry = Vec::new();
        put_len_field(&mut entry, 1, key.as_bytes());
        put_len_field(&mut entry, 2, &value.encode());
        put_len_field(out, number, &entry);
    }
}

fn write_strings(out: &mut Vec<u8>, number: u32, values: &[String]) {
    for value in values {
        put_len_field(out, number, value.as_bytes());
    }
}

/// `UsageStat`: how often and how recently something was picked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UsageStat {
    /// `count = 1`.
    pub count: u32,
    /// `last_used_ms = 2`, Unix milliseconds.
    pub last_used_ms: i64,
    /// Fields this client does not know.
    pub unknown: UnknownFields,
}

impl Message for UsageStat {
    fn merge(&mut self, field: &Field<'_>) -> Result<bool, PrefsError> {
        match (field.number, field.value) {
            (1, WireValue::Varint(value)) => self.count = uint32(value),
            (2, WireValue::Varint(value)) => self.last_used_ms = int64_from_wire(value),
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn write_known(&self, out: &mut Vec<u8>) {
        put_varint_field(out, 1, u64::from(self.count));
        put_varint_field(out, 2, int64_to_wire(self.last_used_ms));
    }

    fn unknown(&self) -> &UnknownFields {
        &self.unknown
    }

    fn unknown_mut(&mut self) -> &mut UnknownFields {
        &mut self.unknown
    }
}

/// Declares one of the three picker states, which share a layout: `usage = 1`, a favourites
/// list `= 2`, `collapsed_category_ids = 3`.
macro_rules! picker_state {
    ($(#[$meta:meta])* $name:ident, $(#[$fav_meta:meta])* $favorites:ident) => {
        $(#[$meta])*
        #[derive(Clone, Debug, Default, PartialEq, Eq)]
        pub struct $name {
            /// `usage = 1`: frecency by key (emoji name or id, sticker id, meme id).
            pub usage: BTreeMap<String, UsageStat>,
            $(#[$fav_meta])*
            pub $favorites: Vec<String>,
            /// `collapsed_category_ids = 3`.
            pub collapsed_category_ids: Vec<String>,
            /// Fields this client does not know.
            pub unknown: UnknownFields,
        }

        impl Message for $name {
            fn merge(&mut self, field: &Field<'_>) -> Result<bool, PrefsError> {
                match (field.number, field.value) {
                    (1, WireValue::Len(entry)) => merge_map_entry(&mut self.usage, entry)?,
                    (2, WireValue::Len(bytes)) => self.$favorites.push(string(bytes)),
                    (3, WireValue::Len(bytes)) => self.collapsed_category_ids.push(string(bytes)),
                    _ => return Ok(false),
                }
                Ok(true)
            }

            fn write_known(&self, out: &mut Vec<u8>) {
                write_map(out, 1, &self.usage);
                write_strings(out, 2, &self.$favorites);
                write_strings(out, 3, &self.collapsed_category_ids);
            }

            fn unknown(&self) -> &UnknownFields {
                &self.unknown
            }

            fn unknown_mut(&mut self) -> &mut UnknownFields {
                &mut self.unknown
            }
        }
    };
}

picker_state!(
    /// `EmojiPickerState` (`SyncedPreferences.emoji_picker = 20`).
    EmojiPickerState,
    /// `favorite_emoji_ids = 2`: custom emoji ids and Unicode emoji names.
    favorite_emoji_ids
);
picker_state!(
    /// `StickerPickerState` (`SyncedPreferences.sticker_picker = 21`).
    StickerPickerState,
    /// `favorite_sticker_ids = 2`.
    favorite_sticker_ids
);
picker_state!(
    /// `MemesPickerState` (`SyncedPreferences.memes_picker = 22`).
    MemesPickerState,
    /// `favorite_meme_ids = 2`.
    favorite_meme_ids
);

/// `FavoriteGifSettings` (`SyncedPreferences.favorite_gifs = 25`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FavoriteGifSettings {
    /// `entries = 1`.
    pub entries: Vec<FavoriteGifEntry>,
    /// `save_as_saved_media = 2`.
    pub save_as_saved_media: bool,
    /// `seen_first_time_prompt = 3`.
    pub seen_first_time_prompt: bool,
    /// Fields this client does not know.
    pub unknown: UnknownFields,
}

impl Message for FavoriteGifSettings {
    fn merge(&mut self, field: &Field<'_>) -> Result<bool, PrefsError> {
        match (field.number, field.value) {
            (1, WireValue::Len(bytes)) => self.entries.push(FavoriteGifEntry::decode(bytes)?),
            (2, WireValue::Varint(value)) => self.save_as_saved_media = value != 0,
            (3, WireValue::Varint(value)) => self.seen_first_time_prompt = value != 0,
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn write_known(&self, out: &mut Vec<u8>) {
        for entry in &self.entries {
            put_len_field(out, 1, &entry.encode());
        }
        put_varint_field(out, 2, u64::from(self.save_as_saved_media));
        put_varint_field(out, 3, u64::from(self.seen_first_time_prompt));
    }

    fn unknown(&self) -> &UnknownFields {
        &self.unknown
    }

    fn unknown_mut(&mut self) -> &mut UnknownFields {
        &mut self.unknown
    }
}

/// `FavoriteGifEntry`: one favourite GIF.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FavoriteGifEntry {
    /// `url = 1`: the provider page.
    pub url: String,
    /// `proxy_url = 2`.
    pub proxy_url: String,
    /// `width = 3`.
    pub width: u32,
    /// `height = 4`.
    pub height: u32,
    /// `media = 5`: format name (`mp4`, `tinywebp`, ...) to media.
    pub media: BTreeMap<String, FavoriteGifMediaFormat>,
    /// `content_type = 6`.
    pub content_type: String,
    /// `placeholder = 7`: thumbhash, base64.
    pub placeholder: String,
    /// Fields this client does not know.
    pub unknown: UnknownFields,
}

impl Message for FavoriteGifEntry {
    fn merge(&mut self, field: &Field<'_>) -> Result<bool, PrefsError> {
        match (field.number, field.value) {
            (1, WireValue::Len(bytes)) => self.url = string(bytes),
            (2, WireValue::Len(bytes)) => self.proxy_url = string(bytes),
            (3, WireValue::Varint(value)) => self.width = uint32(value),
            (4, WireValue::Varint(value)) => self.height = uint32(value),
            (5, WireValue::Len(entry)) => merge_map_entry(&mut self.media, entry)?,
            (6, WireValue::Len(bytes)) => self.content_type = string(bytes),
            (7, WireValue::Len(bytes)) => self.placeholder = string(bytes),
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn write_known(&self, out: &mut Vec<u8>) {
        put_string_field(out, 1, &self.url);
        put_string_field(out, 2, &self.proxy_url);
        put_varint_field(out, 3, u64::from(self.width));
        put_varint_field(out, 4, u64::from(self.height));
        write_map(out, 5, &self.media);
        put_string_field(out, 6, &self.content_type);
        put_string_field(out, 7, &self.placeholder);
    }

    fn unknown(&self) -> &UnknownFields {
        &self.unknown
    }

    fn unknown_mut(&mut self) -> &mut UnknownFields {
        &mut self.unknown
    }
}

/// `FavoriteGifMediaFormat`: one format of a favourite GIF.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FavoriteGifMediaFormat {
    /// `src = 1`.
    pub src: String,
    /// `proxy_src = 2`.
    pub proxy_src: String,
    /// `width = 3`.
    pub width: u32,
    /// `height = 4`.
    pub height: u32,
    /// Fields this client does not know.
    pub unknown: UnknownFields,
}

impl Message for FavoriteGifMediaFormat {
    fn merge(&mut self, field: &Field<'_>) -> Result<bool, PrefsError> {
        match (field.number, field.value) {
            (1, WireValue::Len(bytes)) => self.src = string(bytes),
            (2, WireValue::Len(bytes)) => self.proxy_src = string(bytes),
            (3, WireValue::Varint(value)) => self.width = uint32(value),
            (4, WireValue::Varint(value)) => self.height = uint32(value),
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn write_known(&self, out: &mut Vec<u8>) {
        put_string_field(out, 1, &self.src);
        put_string_field(out, 2, &self.proxy_src);
        put_varint_field(out, 3, u64::from(self.width));
        put_varint_field(out, 4, u64::from(self.height));
    }

    fn unknown(&self) -> &UnknownFields {
        &self.unknown
    }

    fn unknown_mut(&mut self) -> &mut UnknownFields {
        &mut self.unknown
    }
}

/// `EmojiState` (`SyncedPreferences.emoji = 23`); flattened into
/// [`SyncedPreferences::skin_tone`](super::SyncedPreferences::skin_tone).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct EmojiState {
    pub(crate) skin_tone: String,
    pub(crate) unknown: UnknownFields,
}

impl Message for EmojiState {
    fn merge(&mut self, field: &Field<'_>) -> Result<bool, PrefsError> {
        match (field.number, field.value) {
            (1, WireValue::Len(bytes)) => self.skin_tone = string(bytes),
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn write_known(&self, out: &mut Vec<u8>) {
        put_string_field(out, 1, &self.skin_tone);
    }

    fn unknown(&self) -> &UnknownFields {
        &self.unknown
    }

    fn unknown_mut(&mut self) -> &mut UnknownFields {
        &mut self.unknown
    }
}

/// `SoundboardPickerState` (`SyncedPreferences.soundboard_picker = 26`); flattened into
/// [`SyncedPreferences::soundboard_favorites`](super::SyncedPreferences::soundboard_favorites).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SoundboardPickerState {
    pub(crate) favorite_sound_keys: Vec<String>,
    pub(crate) unknown: UnknownFields,
}

impl Message for SoundboardPickerState {
    fn merge(&mut self, field: &Field<'_>) -> Result<bool, PrefsError> {
        match (field.number, field.value) {
            (1, WireValue::Len(bytes)) => self.favorite_sound_keys.push(string(bytes)),
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn write_known(&self, out: &mut Vec<u8>) {
        write_strings(out, 1, &self.favorite_sound_keys);
    }

    fn unknown(&self) -> &UnknownFields {
        &self.unknown
    }

    fn unknown_mut(&mut self) -> &mut UnknownFields {
        &mut self.unknown
    }
}

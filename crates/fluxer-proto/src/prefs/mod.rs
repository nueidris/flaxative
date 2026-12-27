//! Synced preferences: the protobuf snapshot the original client keeps in
//! `user_settings.synced_preferences` (base64), shared by every device of the account
//! (`packages/schema/proto/fluxer/user/preferences/v1/preferences.proto` in the fork).
//!
//! The client reads and writes only the picker fields: emoji, sticker and saved-media frecency
//! and favourites (20–22), the skin tone (23), favourite GIFs (25), soundboard favourites (26)
//! Favorite channels (40) and `sanitize_urls` (82); and, one level down, seventeen members
//! of the `accessibility`
//! block (1, [`accessibility`]) and the three of the `privacy` block (80, [`privacy`]), which
//! are rewritten member by member the same way. The `keybinds` block (111, [`KeybindSettings`])
//! is read whole and changed one record at a time. Everything else in the snapshot belongs to
//! other clients and must never be clobbered, so [`SyncedPreferences`] keeps the bytes it was
//! decoded from and [`encode`](SyncedPreferences::encode) rewrites only the top-level fields
//! whose value changed, copying every other field, known or not, byte for byte and in place.
//! `encode(decode(x)) == x`.
//!
//! This is the same field-by-field merge the original does
//! (`fluxer_app/src/features/user/state/SyncedPreferencesEngine.ts`, `replaceField`). The
//! server stores the snapshot as it was sent, re-encoded with unknown fields kept
//! (`packages/schema/src/domains/user/SyncedPreferencesCodec.ts`).
//!
//! ```text
//! let mut prefs = SyncedPreferences::decode(settings_value)?;
//! prefs.skin_tone = "\u{1F3FD}".into();
//! let patch = prefs.encode(); // PATCH /users/@me/settings {"synced_preferences": patch}
//! ```

pub mod accessibility;
mod favorites;
mod keybinds;
mod pickers;
pub mod privacy;
pub mod wire;

use base64::Engine as _;
use base64::engine::general_purpose::{
    STANDARD, STANDARD_PAD_INDIFFERENT, URL_SAFE_PAD_INDIFFERENT,
};

pub use accessibility::{
    AccessibilityPrefs, AccessibilityValues, ChannelTypingIndicatorMode, ChannelTypingMode,
    DmMessagePreviewMode, DmPreview,
};
pub use favorites::{
    FavoriteCategory, FavoriteCategoryCollapse, FavoriteCategoryEdit, FavoriteChannel,
    FavoriteChannelCategoryEdit, FavoriteChannelEdit, FavoriteChannelReorderEdit, FavoritesState,
};
pub use keybinds::{CustomKeybind, KeybindCombo, KeybindEdit, KeybindSettings};
pub use pickers::{
    EmojiPickerState, FavoriteGifEntry, FavoriteGifMediaFormat, FavoriteGifSettings,
    MemesPickerState, StickerPickerState, UnknownFields, UsageStat,
};
use pickers::{EmojiState, Message, SoundboardPickerState};
pub use privacy::PrivacyPrefs;
use wire::WireValue;

/// Why a snapshot could not be read. The caller keeps what it had and does not write: writing
/// a fresh snapshot over one it cannot read would clobber the account's other preferences.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PrefsError {
    /// Not base64 (standard or URL-safe, padded or not).
    #[error("synced preferences are not base64: {0}")]
    Base64(String),
    /// Not a protobuf message the client can split into fields.
    #[error("synced preferences are malformed at byte {offset}: {reason}")]
    Malformed {
        /// Byte offset within the (sub-)message where reading stopped.
        offset: usize,
        /// What was wrong.
        reason: &'static str,
    },
}

/// `SyncedPreferences.accessibility` (`AccessibilitySettings`).
const ACCESSIBILITY: u32 = 1;
/// `SyncedPreferences.emoji_picker`.
const EMOJI_PICKER: u32 = 20;
/// `SyncedPreferences.sticker_picker`.
const STICKER_PICKER: u32 = 21;
/// `SyncedPreferences.memes_picker`.
const MEMES_PICKER: u32 = 22;
/// `SyncedPreferences.emoji` (`EmojiState { skin_tone = 1 }`).
const EMOJI: u32 = 23;
/// `SyncedPreferences.favorite_gifs`.
const FAVORITE_GIFS: u32 = 25;
/// `SyncedPreferences.soundboard_picker` (`SoundboardPickerState { favorite_sound_keys = 1 }`).
const SOUNDBOARD_PICKER: u32 = 26;
/// `SyncedPreferences.favorites` (Favorite channels, not bookmarks).
const FAVORITES: u32 = 40;
/// `SyncedPreferences.privacy` (`PrivacyPreferences`).
const PRIVACY: u32 = 80;
/// `SyncedPreferences.sanitize_urls`.
const SANITIZE_URLS: u32 = 82;
/// `SyncedPreferences.keybinds` (`KeybindSettings`).
const KEYBINDS: u32 = 111;

/// The top-level fields the client owns, in field-number order.
const OWNED: [u32; 11] = [
    ACCESSIBILITY,
    EMOJI_PICKER,
    STICKER_PICKER,
    MEMES_PICKER,
    EMOJI,
    FAVORITE_GIFS,
    SOUNDBOARD_PICKER,
    FAVORITES,
    PRIVACY,
    SANITIZE_URLS,
    KEYBINDS,
];

/// A decoded `SyncedPreferences` snapshot: the picker fields, parsed, plus the snapshot's
/// bytes so the fields the client does not own are written back untouched.
///
/// `Default` is the empty snapshot (what the server sends as `""`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncedPreferences {
    /// `accessibility = 1`: the members this client owns, the rest kept as they were.
    pub accessibility: AccessibilityPrefs,
    /// `emoji_picker = 20`: emoji frecency, favourites and collapsed sections.
    pub emoji_picker: EmojiPickerState,
    /// `sticker_picker = 21`.
    pub sticker_picker: StickerPickerState,
    /// `memes_picker = 22`: saved media.
    pub memes_picker: MemesPickerState,
    /// `emoji.skin_tone` (23.1): the skin-tone modifier, empty for none.
    pub skin_tone: String,
    /// `favorite_gifs = 25`.
    pub favorite_gifs: FavoriteGifSettings,
    /// Account-synced Favorite channel shortcuts and organization, field 40.
    pub favorites: FavoritesState,
    /// `soundboard_picker.favorite_sound_keys` (26.1): favourite soundboard sounds (#92).
    pub soundboard_favorites: Vec<String>,
    /// `sanitize_urls = 82`: strip tracking parameters from links in sent messages.
    pub sanitize_urls: bool,
    /// `privacy = 80`.
    pub privacy: PrivacyPrefs,
    /// `keybinds = 111`: the account's synced shortcuts, changed one record at a time.
    pub keybinds: KeybindSettings,
    /// Unknown fields inside `emoji` (23).
    emoji_unknown: UnknownFields,
    /// Unknown fields inside `soundboard_picker` (26).
    soundboard_unknown: UnknownFields,
    /// The snapshot as decoded.
    raw: Vec<u8>,
    /// The encoding of each [`OWNED`] field as decoded; a field whose encoding still matches
    /// is copied from `raw` instead of being rewritten.
    decoded: [Vec<u8>; 11],
}

impl SyncedPreferences {
    /// Reads `user_settings.synced_preferences`. The empty string is the empty snapshot.
    /// Standard and URL-safe base64 are accepted, with or without padding, as the server does.
    pub fn decode(encoded: &str) -> Result<Self, PrefsError> {
        if encoded.is_empty() {
            return Ok(Self::default());
        }
        let engine = if encoded.contains(['-', '_']) {
            &URL_SAFE_PAD_INDIFFERENT
        } else {
            &STANDARD_PAD_INDIFFERENT
        };
        let raw = engine
            .decode(encoded)
            .map_err(|error| PrefsError::Base64(error.to_string()))?;
        Self::from_bytes(raw)
    }

    /// Reads a snapshot from its protobuf bytes.
    pub fn from_bytes(raw: Vec<u8>) -> Result<Self, PrefsError> {
        let mut prefs = Self::default();
        let mut emoji = EmojiState::default();
        let mut soundboard = SoundboardPickerState::default();
        // Every occurrence of a block, concatenated: protobuf merges them.
        let (mut accessibility, mut accessibility_present) = (Vec::new(), false);
        let mut privacy = Vec::new();
        let mut keybinds = Vec::new();
        for field in wire::fields(&raw)? {
            match (field.number, field.value) {
                (ACCESSIBILITY, WireValue::Len(bytes)) => {
                    accessibility.extend_from_slice(bytes);
                    accessibility_present = true;
                }
                (PRIVACY, WireValue::Len(bytes)) => privacy.extend_from_slice(bytes),
                (KEYBINDS, WireValue::Len(bytes)) => keybinds.extend_from_slice(bytes),
                (EMOJI_PICKER, WireValue::Len(bytes)) => prefs.emoji_picker.merge_from(bytes)?,
                (STICKER_PICKER, WireValue::Len(bytes)) => {
                    prefs.sticker_picker.merge_from(bytes)?;
                }
                (MEMES_PICKER, WireValue::Len(bytes)) => prefs.memes_picker.merge_from(bytes)?,
                (EMOJI, WireValue::Len(bytes)) => emoji.merge_from(bytes)?,
                (FAVORITE_GIFS, WireValue::Len(bytes)) => {
                    prefs.favorite_gifs.merge_from(bytes)?;
                }
                (SOUNDBOARD_PICKER, WireValue::Len(bytes)) => soundboard.merge_from(bytes)?,
                (FAVORITES, WireValue::Len(bytes)) => prefs.favorites.merge_from(bytes)?,
                (SANITIZE_URLS, WireValue::Varint(value)) => prefs.sanitize_urls = value != 0,
                // Not ours, or ours with a wire type the schema does not give it: kept in
                // `raw` and copied back unchanged.
                _ => {}
            }
        }
        prefs.accessibility = AccessibilityPrefs::from_bytes(accessibility, accessibility_present)?;
        prefs.privacy = PrivacyPrefs::from_bytes(privacy)?;
        prefs.keybinds = KeybindSettings::from_bytes(keybinds);
        prefs.skin_tone = emoji.skin_tone;
        prefs.emoji_unknown = emoji.unknown;
        prefs.soundboard_favorites = soundboard.favorite_sound_keys;
        prefs.soundboard_unknown = soundboard.unknown;
        prefs.decoded = prefs.owned_encodings();
        prefs.raw = raw;
        Ok(prefs)
    }

    /// The value for `PATCH /users/@me/settings {synced_preferences}`: standard base64 with
    /// padding, `""` for an empty snapshot.
    #[must_use]
    pub fn encode(&self) -> String {
        let bytes = self.to_bytes();
        if bytes.is_empty() {
            String::new()
        } else {
            STANDARD.encode(bytes)
        }
    }

    /// The snapshot's protobuf bytes. Every top-level field whose value did not change since
    /// [`decode`](Self::decode) is copied unchanged and in place; a changed field is written
    /// where it was (at its first occurrence), or, if it was absent, before the first field
    /// with a higher number. A field set back to its default is left out.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let current = self.owned_encodings();
        let changed: Vec<usize> = (0..OWNED.len())
            .filter(|&i| current[i] != self.decoded[i])
            .collect();
        if changed.is_empty() {
            return self.raw.clone();
        }
        // `raw` was split once in `from_bytes`; it cannot fail now.
        let chunks = wire::fields(&self.raw).unwrap_or_default();
        let present = |number: u32| chunks.iter().any(|chunk| chunk.number == number);
        let mut pending: Vec<usize> = changed
            .iter()
            .copied()
            .filter(|&i| !present(OWNED[i]))
            .collect();
        let mut written = Vec::new();
        let mut out = Vec::with_capacity(self.raw.len());
        for chunk in &chunks {
            pending.retain(|&i| {
                let before = OWNED[i] < chunk.number;
                if before {
                    out.extend_from_slice(&current[i]);
                }
                !before
            });
            match changed.iter().find(|&&i| OWNED[i] == chunk.number) {
                Some(&i) => {
                    if !written.contains(&i) {
                        out.extend_from_slice(&current[i]);
                        written.push(i);
                    }
                }
                None => out.extend_from_slice(chunk.bytes),
            }
        }
        for i in pending {
            out.extend_from_slice(&current[i]);
        }
        out
    }

    /// Each [`OWNED`] field as this client writes it (tag included), empty when default.
    fn owned_encodings(&self) -> [Vec<u8>; 11] {
        let message = |number: u32, encoded: Vec<u8>| {
            let mut out = Vec::new();
            wire::put_message_field(&mut out, number, &encoded);
            out
        };
        let emoji = EmojiState {
            skin_tone: self.skin_tone.clone(),
            unknown: self.emoji_unknown.clone(),
        };
        let soundboard = SoundboardPickerState {
            favorite_sound_keys: self.soundboard_favorites.clone(),
            unknown: self.soundboard_unknown.clone(),
        };
        let mut sanitize = Vec::new();
        wire::put_varint_field(&mut sanitize, SANITIZE_URLS, u64::from(self.sanitize_urls));
        [
            message(ACCESSIBILITY, self.accessibility.to_bytes()),
            message(EMOJI_PICKER, self.emoji_picker.encode()),
            message(STICKER_PICKER, self.sticker_picker.encode()),
            message(MEMES_PICKER, self.memes_picker.encode()),
            message(EMOJI, emoji.encode()),
            message(FAVORITE_GIFS, self.favorite_gifs.encode()),
            message(SOUNDBOARD_PICKER, soundboard.encode()),
            message(FAVORITES, self.favorites.encode()),
            message(PRIVACY, self.privacy.to_bytes()),
            sanitize,
            message(KEYBINDS, self.keybinds.to_bytes()),
        ]
    }
}

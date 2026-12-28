//! `SyncedPreferences.accessibility` (top-level field 1): the `AccessibilitySettings` message
//! of `packages/schema/proto/fluxer/user/preferences/v1/accessibility.proto` (upstream sync at
//! 45cc79a94). The message has about seventy members; this client owns twenty of them and
//! must never clobber the rest, so [`AccessibilityPrefs`] keeps the bytes it was decoded from
//! and rewrites only the members whose value changed, in place, copying every other member
//! (known to this client or not) byte for byte. `encode(decode(x)) == x`.
//!
//! The members owned, with their number and wire type in `accessibility.proto`. "optional"
//! members have explicit presence (`None` here is "not on the wire"); the others are
//! implicit-presence proto3 fields, absent when zero.
//!
//! | # | member | proto type | wire type |
//! |---|---|---|---|
//! | 1 | `saturation_factor` | `optional double` | `I64` |
//! | 2 | `always_underline_links` | `bool` | `VARINT` |
//! | 5 | `show_textarea_focus_ring` | `optional bool` | `VARINT` |
//! | 6 | `hide_keyboard_hints` | `bool` | `VARINT` |
//! | 10 | `message_group_spacing` | `optional double` | `I64` |
//! | 12 | `font_size` | `optional double` | `I64` |
//! | 13 | `show_user_avatars_in_compact_mode` | `optional bool` | `VARINT` |
//! | 32 | `channel_typing_indicator_mode` | `ChannelTypingIndicatorMode` (enum) | `VARINT` |
//! | 44 | `voice_channel_join_requires_double_click` | `optional bool` | `VARINT` |
//! | 46 | `show_favorites` | `optional bool` | `VARINT` |
//! | 48 | `dm_message_preview_mode` | `DmMessagePreviewMode` (enum) | `VARINT` |
//! | 49 | `enable_tts_command` | `optional bool` | `VARINT` |
//! | 50 | `tts_rate` | `optional double` | `I64` |
//! | 51 | `show_faded_unread_on_muted_channels` | `optional bool` | `VARINT` |
//! | 53 | `confirm_before_starting_calls` | `optional bool` | `VARINT` |
//! | 56 | `stay_interactive_when_unfocused` | `optional bool` | `VARINT` |
//! | 57 | `confirm_before_joining_voice_channels` | `optional bool` | `VARINT` |
//! | 60 | `compact_message_group_spacing` | `optional double` | `I64` |
//! | 62 | `dim_strikethrough_text` | `optional bool` | `VARINT` |
//! | 63 | `sequential_file_send` | `optional bool` | `VARINT` |
//! | 68 | `animate_gif_picker` | `optional bool` | `VARINT` |
//!
//! Writing follows the original (`fluxer_app/src/features/accessibility/state/Accessibility.ts`,
//! `toMessage`, which sets every `optional` member it persists): an `optional` member that is
//! `Some` is written even at its default, an implicit member at zero is left out, as
//! protobuf-es does. Reading follows `applyMessage` there: an absent `optional` member keeps the
//! default, an implicit member reads its zero value, and an enum that is `UNSPECIFIED` reads
//! as the original's table says ([`AccessibilityPrefs::values`]). The original's clamping of
//! font size and spacings, and its migration of a legacy single spacing, are rules, not wire
//! format; they belong to `flaxative-core`.

use super::PrefsError;
use super::wire::{self, I64, VARINT, WireValue, put_varint};

/// `AccessibilitySettings.auto_send_klipy_gifs` (20, `bool`): not owned, but written once
/// when this client creates the block (see [`AccessibilityPrefs::to_bytes`]).
const AUTO_SEND_KLIPY_GIFS: u32 = 20;

/// The members owned, in field-number order.
const OWNED: [u32; 21] = [
    1, 2, 5, 6, 10, 12, 13, 32, 44, 46, 48, 49, 50, 51, 53, 56, 57, 60, 62, 63, 68,
];
/// The index of `dm_message_preview_mode` in [`OWNED`].
const DM_INDEX: usize = 10;

/// Canonical `ChannelTypingIndicatorMode`, field 32 of accessibility.proto.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ChannelTypingIndicatorMode {
    #[default]
    Unspecified,
    Avatars,
    IndicatorOnly,
    Hidden,
    /// Preserve future enum values when another setting is written.
    Unknown(i32),
}

impl ChannelTypingIndicatorMode {
    #[must_use]
    pub const fn from_wire(value: i32) -> Self {
        match value {
            0 => Self::Unspecified,
            1 => Self::Avatars,
            2 => Self::IndicatorOnly,
            3 => Self::Hidden,
            other => Self::Unknown(other),
        }
    }

    #[must_use]
    pub const fn to_wire(self) -> i32 {
        match self {
            Self::Unspecified => 0,
            Self::Avatars => 1,
            Self::IndicatorOnly => 2,
            Self::Hidden => 3,
            Self::Unknown(other) => other,
        }
    }

    /// Canonical default is avatars; an unknown mode must not expose avatars.
    #[must_use]
    pub const fn value(self) -> ChannelTypingMode {
        match self {
            Self::Unspecified | Self::Avatars => ChannelTypingMode::Avatars,
            Self::IndicatorOnly | Self::Unknown(_) => ChannelTypingMode::IndicatorOnly,
            Self::Hidden => ChannelTypingMode::Hidden,
        }
    }
}

/// The three choices the client can present and write.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChannelTypingMode {
    Avatars,
    IndicatorOnly,
    Hidden,
}

impl From<ChannelTypingMode> for ChannelTypingIndicatorMode {
    fn from(value: ChannelTypingMode) -> Self {
        match value {
            ChannelTypingMode::Avatars => Self::Avatars,
            ChannelTypingMode::IndicatorOnly => Self::IndicatorOnly,
            ChannelTypingMode::Hidden => Self::Hidden,
        }
    }
}

/// `DmMessagePreviewMode` as it is on the wire (`accessibility.proto`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DmMessagePreviewMode {
    /// `DM_MESSAGE_PREVIEW_MODE_UNSPECIFIED = 0` (also: the member is absent).
    #[default]
    Unspecified,
    /// `DM_MESSAGE_PREVIEW_MODE_ALL = 1`.
    All,
    /// `DM_MESSAGE_PREVIEW_MODE_UNREAD_ONLY = 2`.
    UnreadOnly,
    /// `DM_MESSAGE_PREVIEW_MODE_NONE = 3`.
    Never,
    /// A number this client does not know, written back unchanged.
    Unknown(i32),
}

impl DmMessagePreviewMode {
    /// The value of a wire number.
    #[must_use]
    pub const fn from_wire(value: i32) -> Self {
        match value {
            0 => Self::Unspecified,
            1 => Self::All,
            2 => Self::UnreadOnly,
            3 => Self::Never,
            other => Self::Unknown(other),
        }
    }

    /// The wire number.
    #[must_use]
    pub const fn to_wire(self) -> i32 {
        match self {
            Self::Unspecified => 0,
            Self::All => 1,
            Self::UnreadOnly => 2,
            Self::Never => 3,
            Self::Unknown(other) => other,
        }
    }
}

impl From<DmPreview> for DmMessagePreviewMode {
    fn from(value: DmPreview) -> Self {
        match value {
            DmPreview::All => Self::All,
            DmPreview::UnreadOnly => Self::UnreadOnly,
            DmPreview::Never => Self::Never,
        }
    }
}

/// What a DM row shows under its name ("DM message previews").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DmPreview {
    /// The last message, always.
    All,
    /// The last message, when unread.
    UnreadOnly,
    /// Nothing.
    Never,
}

/// The owned members as the original reads them, defaults applied
/// (`Accessibility.ts:690-759`, desktop layout).
#[derive(Clone, Copy, Debug, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one switch per member of the wire message"
)]
pub struct AccessibilityValues {
    /// "Saturation", 0–1. Default 1.
    pub saturation_factor: f64,
    /// "Always underline links". Default off.
    pub always_underline_links: bool,
    /// "Show focus ring on chat text area". Default on.
    pub show_textarea_focus_ring: bool,
    /// Hide keyboard hints. Default off.
    pub hide_keyboard_hints: bool,
    /// Space between message groups in Comfy, px. Default 16.
    pub message_group_spacing: f64,
    /// Chat font size, px. Default 16.
    pub font_size: f64,
    /// Show avatars in the dense layout. Default off.
    pub show_user_avatars_in_compact_mode: bool,
    /// Channel list typing indicators. Default avatars + dots.
    pub channel_typing_indicator_mode: ChannelTypingMode,
    /// A voice channel row needs a double click to join. Default off.
    pub voice_channel_join_requires_double_click: bool,
    /// Show the Favorites navigation entry. Default on.
    pub show_favorites: bool,
    /// "DM message previews". Default never (desktop).
    pub dm_message_preview_mode: DmPreview,
    /// Faded unread marker on muted channels. Default off.
    pub show_faded_unread_on_muted_channels: bool,
    /// "Confirm before starting calls". Default on.
    pub confirm_before_starting_calls: bool,
    /// "Stay fully interactive when unfocused". Default off.
    pub stay_interactive_when_unfocused: bool,
    /// Ask before joining a voice channel. Default off.
    pub confirm_before_joining_voice_channels: bool,
    /// Space between message groups in the dense layout, px. Default 0.
    pub compact_message_group_spacing: f64,
    /// "Dim strikethrough text". Default on.
    pub dim_strikethrough_text: bool,
    /// Send several files one message at a time. Default off.
    pub sequential_file_send: bool,
    /// "Play GIFs in the GIF picker". Default on.
    pub animate_gif_picker: bool,
    /// "Enable /tts speech playback" (read aloud). Default on.
    pub enable_tts_command: bool,
    /// "Speech playback speed" (read aloud), as stored; `flaxative-core` clamps and snaps it.
    /// Default 1.
    pub tts_rate: f64,
}

impl Default for AccessibilityValues {
    fn default() -> Self {
        Self {
            saturation_factor: 1.0,
            always_underline_links: false,
            show_textarea_focus_ring: true,
            hide_keyboard_hints: false,
            // `COMFY_MESSAGE_GROUP_SPACING_DEFAULT` (`MessageGroupSpacing.ts:3`).
            message_group_spacing: 16.0,
            // `DEFAULT_FONT_SIZE_PX` (`Accessibility.ts:96`).
            font_size: 16.0,
            show_user_avatars_in_compact_mode: false,
            channel_typing_indicator_mode: ChannelTypingMode::Avatars,
            voice_channel_join_requires_double_click: false,
            show_favorites: true,
            // `getDefaultDmMessagePreviewMode`: NONE outside the mobile layout.
            dm_message_preview_mode: DmPreview::Never,
            show_faded_unread_on_muted_channels: false,
            confirm_before_starting_calls: true,
            stay_interactive_when_unfocused: false,
            confirm_before_joining_voice_channels: false,
            // `COMPACT_MESSAGE_GROUP_SPACING_DEFAULT` (`MessageGroupSpacing.ts:4`).
            compact_message_group_spacing: 0.0,
            dim_strikethrough_text: true,
            sequential_file_send: false,
            animate_gif_picker: true,
            enable_tts_command: true,
            tts_rate: 1.0,
        }
    }
}

/// `SyncedPreferences.accessibility`: the owned members, as on the wire, plus the block's
/// bytes so every other member is written back untouched. Set an `optional` member to `Some`
/// to write it, `None` to leave it out; [`values`](Self::values) is what they mean.
///
/// `Default` is the absent block.
#[derive(Clone, Debug, Default)]
pub struct AccessibilityPrefs {
    /// `saturation_factor = 1`.
    pub saturation_factor: Option<f64>,
    /// `always_underline_links = 2`.
    pub always_underline_links: bool,
    /// `show_textarea_focus_ring = 5`.
    pub show_textarea_focus_ring: Option<bool>,
    /// `hide_keyboard_hints = 6`.
    pub hide_keyboard_hints: bool,
    /// `message_group_spacing = 10`.
    pub message_group_spacing: Option<f64>,
    /// `font_size = 12`.
    pub font_size: Option<f64>,
    /// `show_user_avatars_in_compact_mode = 13`.
    pub show_user_avatars_in_compact_mode: Option<bool>,
    /// `channel_typing_indicator_mode = 32`.
    pub channel_typing_indicator_mode: ChannelTypingIndicatorMode,
    /// `voice_channel_join_requires_double_click = 44`.
    pub voice_channel_join_requires_double_click: Option<bool>,
    /// `show_favorites = 46` (default on).
    pub show_favorites: Option<bool>,
    /// `dm_message_preview_mode = 48`.
    pub dm_message_preview_mode: DmMessagePreviewMode,
    /// `show_faded_unread_on_muted_channels = 51`.
    pub show_faded_unread_on_muted_channels: Option<bool>,
    /// `confirm_before_starting_calls = 53`.
    pub confirm_before_starting_calls: Option<bool>,
    /// `stay_interactive_when_unfocused = 56`.
    pub stay_interactive_when_unfocused: Option<bool>,
    /// `confirm_before_joining_voice_channels = 57`.
    pub confirm_before_joining_voice_channels: Option<bool>,
    /// `compact_message_group_spacing = 60`.
    pub compact_message_group_spacing: Option<f64>,
    /// `dim_strikethrough_text = 62`.
    pub dim_strikethrough_text: Option<bool>,
    /// `sequential_file_send = 63`.
    pub sequential_file_send: Option<bool>,
    /// `animate_gif_picker = 68`.
    pub animate_gif_picker: Option<bool>,
    /// `enable_tts_command = 49` (read aloud).
    pub enable_tts_command: Option<bool>,
    /// `tts_rate = 50` (read aloud).
    pub tts_rate: Option<f64>,
    /// Whether the snapshot had the block at all.
    present: bool,
    /// The block as decoded (every occurrence of field 1, concatenated, as protobuf merges).
    raw: Vec<u8>,
    /// The encoding of each [`OWNED`] member as decoded.
    decoded: [Vec<u8>; 21],
}

/// Equal when the owned members are (and the block's presence, which decides how
/// `UNSPECIFIED` reads). `f64` members compare bit for bit, so this is an equivalence (a NaN
/// equals itself). The members this client does not own are not compared; the snapshot's
/// own equality ([`super::SyncedPreferences`]) compares its bytes.
impl PartialEq for AccessibilityPrefs {
    fn eq(&self, other: &Self) -> bool {
        self.present == other.present && self.encodings() == other.encodings()
    }
}

impl Eq for AccessibilityPrefs {}

impl AccessibilityPrefs {
    /// Reads the block from the payload of every occurrence of top-level field 1,
    /// concatenated; `present` is whether there was any.
    pub(crate) fn from_bytes(raw: Vec<u8>, present: bool) -> Result<Self, PrefsError> {
        let mut prefs = Self {
            present,
            ..Self::default()
        };
        for field in wire::fields(&raw)? {
            match (field.number, field.value) {
                (1, WireValue::I64(v)) => prefs.saturation_factor = Some(f64::from_le_bytes(v)),
                (2, WireValue::Varint(v)) => prefs.always_underline_links = v != 0,
                (5, WireValue::Varint(v)) => prefs.show_textarea_focus_ring = Some(v != 0),
                (6, WireValue::Varint(v)) => prefs.hide_keyboard_hints = v != 0,
                (10, WireValue::I64(v)) => {
                    prefs.message_group_spacing = Some(f64::from_le_bytes(v));
                }
                (12, WireValue::I64(v)) => prefs.font_size = Some(f64::from_le_bytes(v)),
                (13, WireValue::Varint(v)) => {
                    prefs.show_user_avatars_in_compact_mode = Some(v != 0);
                }
                (32, WireValue::Varint(v)) => {
                    prefs.channel_typing_indicator_mode =
                        ChannelTypingIndicatorMode::from_wire(int32(v));
                }
                (44, WireValue::Varint(v)) => {
                    prefs.voice_channel_join_requires_double_click = Some(v != 0);
                }
                (46, WireValue::Varint(v)) => prefs.show_favorites = Some(v != 0),
                (48, WireValue::Varint(v)) => {
                    prefs.dm_message_preview_mode = DmMessagePreviewMode::from_wire(int32(v));
                }
                (51, WireValue::Varint(v)) => {
                    prefs.show_faded_unread_on_muted_channels = Some(v != 0);
                }
                (53, WireValue::Varint(v)) => prefs.confirm_before_starting_calls = Some(v != 0),
                (56, WireValue::Varint(v)) => {
                    prefs.stay_interactive_when_unfocused = Some(v != 0);
                }
                (57, WireValue::Varint(v)) => {
                    prefs.confirm_before_joining_voice_channels = Some(v != 0);
                }
                (60, WireValue::I64(v)) => {
                    prefs.compact_message_group_spacing = Some(f64::from_le_bytes(v));
                }
                (62, WireValue::Varint(v)) => prefs.dim_strikethrough_text = Some(v != 0),
                (63, WireValue::Varint(v)) => prefs.sequential_file_send = Some(v != 0),
                (68, WireValue::Varint(v)) => prefs.animate_gif_picker = Some(v != 0),
                (49, WireValue::Varint(v)) => prefs.enable_tts_command = Some(v != 0),
                (50, WireValue::I64(v)) => prefs.tts_rate = Some(f64::from_le_bytes(v)),
                // Not ours, or ours with a wire type the schema does not give it: kept in
                // `raw` and copied back unchanged.
                _ => {}
            }
        }
        prefs.decoded = prefs.encodings();
        prefs.raw = raw;
        Ok(prefs)
    }

    /// The owned members as the original reads them (`Accessibility.ts`, `applyMessage`).
    ///
    /// An absent `optional` member is the default. With no block at all the original never
    /// applies one, so `dm_message_preview_mode` keeps its desktop default (never); with a
    /// block, `UNSPECIFIED` reads as all (`DM_PREVIEW_FROM_PROTO`, `Accessibility.ts:676-681`),
    /// and so does a number this client does not know (the original's table has no entry for
    /// it and stores `undefined`, which matches none of its choices; all is the nearest).
    #[must_use]
    pub fn values(&self) -> AccessibilityValues {
        let d = AccessibilityValues::default();
        let dm = match self.dm_message_preview_mode {
            DmMessagePreviewMode::Unspecified if !self.present => d.dm_message_preview_mode,
            DmMessagePreviewMode::UnreadOnly => DmPreview::UnreadOnly,
            DmMessagePreviewMode::Never => DmPreview::Never,
            DmMessagePreviewMode::Unspecified
            | DmMessagePreviewMode::All
            | DmMessagePreviewMode::Unknown(_) => DmPreview::All,
        };
        AccessibilityValues {
            saturation_factor: self.saturation_factor.unwrap_or(d.saturation_factor),
            always_underline_links: self.always_underline_links,
            show_textarea_focus_ring: self
                .show_textarea_focus_ring
                .unwrap_or(d.show_textarea_focus_ring),
            hide_keyboard_hints: self.hide_keyboard_hints,
            message_group_spacing: self
                .message_group_spacing
                .unwrap_or(d.message_group_spacing),
            font_size: self.font_size.unwrap_or(d.font_size),
            show_user_avatars_in_compact_mode: self
                .show_user_avatars_in_compact_mode
                .unwrap_or(d.show_user_avatars_in_compact_mode),
            channel_typing_indicator_mode: self.channel_typing_indicator_mode.value(),
            voice_channel_join_requires_double_click: self
                .voice_channel_join_requires_double_click
                .unwrap_or(d.voice_channel_join_requires_double_click),
            show_favorites: self.show_favorites.unwrap_or(d.show_favorites),
            dm_message_preview_mode: dm,
            show_faded_unread_on_muted_channels: self
                .show_faded_unread_on_muted_channels
                .unwrap_or(d.show_faded_unread_on_muted_channels),
            confirm_before_starting_calls: self
                .confirm_before_starting_calls
                .unwrap_or(d.confirm_before_starting_calls),
            stay_interactive_when_unfocused: self
                .stay_interactive_when_unfocused
                .unwrap_or(d.stay_interactive_when_unfocused),
            confirm_before_joining_voice_channels: self
                .confirm_before_joining_voice_channels
                .unwrap_or(d.confirm_before_joining_voice_channels),
            compact_message_group_spacing: self
                .compact_message_group_spacing
                .unwrap_or(d.compact_message_group_spacing),
            dim_strikethrough_text: self
                .dim_strikethrough_text
                .unwrap_or(d.dim_strikethrough_text),
            sequential_file_send: self.sequential_file_send.unwrap_or(d.sequential_file_send),
            animate_gif_picker: self.animate_gif_picker.unwrap_or(d.animate_gif_picker),
            enable_tts_command: self.enable_tts_command.unwrap_or(d.enable_tts_command),
            tts_rate: self.tts_rate.unwrap_or(d.tts_rate),
        }
    }

    /// The block's bytes (the payload of top-level field 1). Every member whose value did not
    /// change since decoding is copied unchanged and in place; a changed member is written
    /// where it was (its first occurrence), or, if it was absent, before the first member with
    /// a higher number.
    ///
    /// When the snapshot had no block and a member was set, the new block also carries the
    /// two implicit-presence members whose zero value is not the original's default, at that
    /// default: `auto_send_klipy_gifs` true, and `dm_message_preview_mode` NONE unless it was
    /// set. The original reads an absent implicit member as zero, so without them the first
    /// block written by this client would turn off another client's GIF auto-send and turn on
    /// its DM previews.
    #[must_use]
    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        let mut current = self.encodings();
        if current == self.decoded {
            return self.raw.clone();
        }
        if self.present {
            return splice(&self.raw, &OWNED, &self.decoded, &current);
        }
        if self.dm_message_preview_mode == DmMessagePreviewMode::Unspecified {
            current[DM_INDEX] = enum_member(OWNED[DM_INDEX], DmMessagePreviewMode::Never.to_wire());
        }
        let mut seed = Vec::new();
        put_tag(&mut seed, AUTO_SEND_KLIPY_GIFS, VARINT);
        put_varint(&mut seed, 1);
        splice(&seed, &OWNED, &self.decoded, &current)
    }

    /// Each [`OWNED`] member as this client writes it (tag included), empty when left out.
    fn encodings(&self) -> [Vec<u8>; 21] {
        [
            double(1, self.saturation_factor),
            implicit_bool(2, self.always_underline_links),
            optional_bool(5, self.show_textarea_focus_ring),
            implicit_bool(6, self.hide_keyboard_hints),
            double(10, self.message_group_spacing),
            double(12, self.font_size),
            optional_bool(13, self.show_user_avatars_in_compact_mode),
            enum_member(32, self.channel_typing_indicator_mode.to_wire()),
            optional_bool(44, self.voice_channel_join_requires_double_click),
            optional_bool(46, self.show_favorites),
            enum_member(48, self.dm_message_preview_mode.to_wire()),
            optional_bool(49, self.enable_tts_command),
            double(50, self.tts_rate),
            optional_bool(51, self.show_faded_unread_on_muted_channels),
            optional_bool(53, self.confirm_before_starting_calls),
            optional_bool(56, self.stay_interactive_when_unfocused),
            optional_bool(57, self.confirm_before_joining_voice_channels),
            double(60, self.compact_message_group_spacing),
            optional_bool(62, self.dim_strikethrough_text),
            optional_bool(63, self.sequential_file_send),
            optional_bool(68, self.animate_gif_picker),
        ]
    }
}

/// `int32` from a varint: the low 32 bits, as protobuf reads it (negative numbers are sent
/// as ten-byte varints).
#[expect(
    clippy::cast_possible_truncation,
    reason = "protobuf's int32 semantics: the low 32 bits"
)]
const fn int32(value: u64) -> i32 {
    value as i32
}

fn put_tag(out: &mut Vec<u8>, number: u32, wire_type: u8) {
    put_varint(out, (u64::from(number) << 3) | u64::from(wire_type));
}

/// An `optional bool`: written when set, even when false.
pub(super) fn optional_bool(number: u32, value: Option<bool>) -> Vec<u8> {
    let mut out = Vec::new();
    if let Some(value) = value {
        put_tag(&mut out, number, VARINT);
        put_varint(&mut out, u64::from(value));
    }
    out
}

/// A `bool` with implicit presence: left out when false.
pub(super) fn implicit_bool(number: u32, value: bool) -> Vec<u8> {
    optional_bool(number, value.then_some(true))
}

/// An `optional double`: written when set.
fn double(number: u32, value: Option<f64>) -> Vec<u8> {
    let mut out = Vec::new();
    if let Some(value) = value {
        put_tag(&mut out, number, I64);
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

/// An enum with implicit presence: left out when 0. A negative number is sign-extended to
/// ten bytes, as protobuf writes `int32`.
fn enum_member(number: u32, wire: i32) -> Vec<u8> {
    let mut out = Vec::new();
    if wire != 0 {
        put_tag(&mut out, number, VARINT);
        #[expect(
            clippy::cast_sign_loss,
            reason = "protobuf writes a negative int32 as its 64-bit two's complement"
        )]
        put_varint(&mut out, i64::from(wire) as u64);
    }
    out
}

/// Rewrites the members of `raw` (a message's bytes) numbered `owned` whose encoding changed
/// from `decoded` to `current`; every other field is copied unchanged and in place. A changed
/// member is written at its first occurrence (later ones are dropped: protobuf reads the last
/// occurrence of a scalar, and the new value replaces them all), or, if it was absent, before
/// the first field with a higher number, or at the end. An empty encoding removes the member.
///
/// The same merge as the top-level one in [`super::SyncedPreferences::to_bytes`], one level
/// down. `owned` must be in ascending order, and `raw` must split (it was read once already).
pub(super) fn splice(
    raw: &[u8],
    owned: &[u32],
    decoded: &[Vec<u8>],
    current: &[Vec<u8>],
) -> Vec<u8> {
    let changed: Vec<usize> = (0..owned.len())
        .filter(|&i| current[i] != decoded[i])
        .collect();
    if changed.is_empty() {
        return raw.to_vec();
    }
    let chunks = wire::fields(raw).unwrap_or_default();
    let present = |number: u32| chunks.iter().any(|chunk| chunk.number == number);
    let mut pending: Vec<usize> = changed
        .iter()
        .copied()
        .filter(|&i| !present(owned[i]))
        .collect();
    let mut written = Vec::new();
    let mut out = Vec::with_capacity(raw.len() + 16);
    for chunk in &chunks {
        pending.retain(|&i| {
            let before = owned[i] < chunk.number;
            if before {
                out.extend_from_slice(&current[i]);
            }
            !before
        });
        match changed.iter().find(|&&i| owned[i] == chunk.number) {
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

//! The accessibility rules (Settings spec §10): the synced members as the original reads
//! them (clamped), reduced motion, the animation table under it, the DM row's preview and
//! what a click on a voice channel row does.
//!
//! The system's reduced-motion setting is an argument: the store has no I/O, and the UI
//! reads it through a function that takes its source.

use fluxer_proto::models::UserSettingsPatch;
use fluxer_proto::prefs::{AccessibilityPrefs, AccessibilityValues, DmPreview};

use super::appearance::{clamp_font_size, group_spacings};
use super::local::AccessibilityLocal;

/// The owned members of the synced preferences as the original reads them
/// (`fluxer_proto`'s [`AccessibilityPrefs::values`]) with its clamping applied
/// (`applyMessage`, `Accessibility.ts:934-951`): the chat font size to 8–48, the two group
/// spacings to 0–64 with the legacy single spacing migrated. No block (no settings yet, or
/// a snapshot that does not decode) reads as the defaults.
#[must_use]
pub fn values(prefs: Option<&AccessibilityPrefs>) -> AccessibilityValues {
    let Some(prefs) = prefs else {
        return AccessibilityValues::default();
    };
    let mut values = prefs.values();
    values.font_size = clamp_font_size(values.font_size);
    let (comfy, dense) = group_spacings(prefs);
    values.message_group_spacing = comfy;
    values.compact_message_group_spacing = dense;
    values.tts_rate = crate::read_aloud::settings::snap_rate(values.tts_rate);
    values
}

// --- Reduced motion -----------------------------------------------------------------------

/// Where reduced motion comes from (`ReducedMotionSource`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReducedMotionSource {
    /// The system's setting.
    System,
    /// "Reduce motion".
    Manual,
}

/// Reduced motion as the page shows it and the views follow it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ReducedMotion {
    /// Whether motion is reduced.
    pub active: bool,
    /// Where it comes from.
    pub source: ReducedMotionSource,
    /// Whether the system answers at all: without an answer the sync switch is shown off
    /// and disabled with its sentence (spec §10.2).
    pub sync_available: bool,
    /// The sync switch as shown: on when it is on and the system answers.
    pub syncing: bool,
}

/// `selectReducedMotionActive` (`MotionPreferencesMachine.ts:103-105`): the system's
/// setting while syncing, else "Reduce motion". `system` is `None` when the platform does
/// not answer; "Reduce motion" decides then.
#[must_use]
pub fn reduced_motion(local: &AccessibilityLocal, system: Option<bool>) -> ReducedMotion {
    match system {
        Some(system) if local.sync_reduced_motion => ReducedMotion {
            active: system,
            source: ReducedMotionSource::System,
            sync_available: true,
            syncing: true,
        },
        _ => ReducedMotion {
            active: local.reduced_motion,
            source: ReducedMotionSource::Manual,
            sync_available: system.is_some(),
            syncing: false,
        },
    }
}

/// Whether wheel detents glide. Desktop smooth scrolling is independent from Reduce motion:
/// the latter wins without overwriting this device's explicit preference.
#[must_use]
pub fn smooth_scrolling(local: &AccessibilityLocal, system: Option<bool>) -> bool {
    local.smooth_scrolling && !reduced_motion(local, system).active
}

// --- Animation ----------------------------------------------------------------------------

/// "Sticker animations" (the account's `animate_stickers`, `StickerAnimationOptions`,
/// `const/UserConstants.ts:264-268`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StickerAnimation {
    /// 0, the default.
    #[default]
    Always,
    /// 1.
    OnInteraction,
    /// 2.
    Never,
}

impl StickerAnimation {
    /// The account's value; anything out of range is the default (as the accessor reads it).
    #[must_use]
    pub const fn from_wire(value: u8) -> Self {
        match value {
            1 => Self::OnInteraction,
            2 => Self::Never,
            _ => Self::Always,
        }
    }

    /// The account's value.
    #[must_use]
    pub const fn to_wire(self) -> u8 {
        match self {
            Self::Always => 0,
            Self::OnInteraction => 1,
            Self::Never => 2,
        }
    }
}

/// What the animation table reads (`MotionPreferencesContext`, desktop: the mobile members
/// do not apply). The three "keep … under reduced motion" switches are kept on the machine
/// by the original (`Accessibility.ts:56-91`), here in the `[accessibility]` table
/// ([`AccessibilityLocal`]'s `keep_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the original's context, one switch per field"
)]
pub struct MotionInputs {
    /// [`reduced_motion`]'s `active`.
    pub reduced_motion: bool,
    /// The account's `animate_emoji`.
    pub animate_emoji: bool,
    /// The account's `gif_auto_play`.
    pub gif_auto_play: bool,
    /// The account's `animate_stickers`.
    pub animate_stickers: StickerAnimation,
    /// `keepAnimatedEmojiUnderReducedMotion`.
    pub keep_emoji: bool,
    /// `keepGifAutoPlayUnderReducedMotion`.
    pub keep_gif: bool,
    /// `keepStickerAnimationUnderReducedMotion`.
    pub keep_stickers: bool,
}

impl Default for MotionInputs {
    /// `createMotionPreferencesContext({})`.
    fn default() -> Self {
        Self {
            reduced_motion: false,
            animate_emoji: true,
            gif_auto_play: true,
            animate_stickers: StickerAnimation::Always,
            keep_emoji: false,
            keep_gif: false,
            keep_stickers: false,
        }
    }
}

/// What every animated thing follows (`MotionPreferencesModel`): the one source for emoji,
/// GIFs and stickers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the original's model, one switch per field"
)]
pub struct Motion {
    pub reduced_motion: bool,
    /// Animated emoji play.
    pub animate_emoji: bool,
    /// GIFs play by themselves.
    pub gif_auto_play: bool,
    /// How stickers animate.
    pub animate_stickers: StickerAnimation,
    /// The emoji switch plays them despite reduced motion (the page says so).
    pub emoji_overrides_reduced_motion: bool,
    pub gif_overrides_reduced_motion: bool,
    pub sticker_overrides_reduced_motion: bool,
}

/// The animation table (`MotionPreferencesMachine.ts:137-189`): without reduced motion the
/// account's switches; with it, emoji and GIFs stop and "always" stickers animate on
/// interaction only, unless the matching "keep" switch is on.
#[must_use]
pub fn motion(inputs: MotionInputs) -> Motion {
    let reduced = inputs.reduced_motion;
    let animate_stickers = if !reduced || inputs.keep_stickers {
        inputs.animate_stickers
    } else if inputs.animate_stickers == StickerAnimation::Always {
        StickerAnimation::OnInteraction
    } else {
        inputs.animate_stickers
    };
    Motion {
        reduced_motion: reduced,
        animate_emoji: inputs.animate_emoji && (!reduced || inputs.keep_emoji),
        gif_auto_play: inputs.gif_auto_play && (!reduced || inputs.keep_gif),
        animate_stickers,
        emoji_overrides_reduced_motion: reduced && inputs.keep_emoji && inputs.animate_emoji,
        gif_overrides_reduced_motion: reduced && inputs.keep_gif && inputs.gif_auto_play,
        sticker_overrides_reduced_motion: reduced
            && inputs.keep_stickers
            && inputs.animate_stickers == StickerAnimation::Always,
    }
}

/// What an animation switch writes: the account's members and the machine's "keep"
/// switches (`MotionPreferencesWrite`, desktop).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct MotionWrite {
    pub animate_emoji: Option<bool>,
    pub gif_auto_play: Option<bool>,
    pub animate_stickers: Option<StickerAnimation>,
    pub keep_emoji: Option<bool>,
    pub keep_gif: Option<bool>,
    pub keep_stickers: Option<bool>,
}

impl MotionWrite {
    /// The account's part, for [`SettingsAction::Write`](super::SettingsAction::Write).
    #[must_use]
    pub fn patch(&self) -> UserSettingsPatch {
        UserSettingsPatch {
            animate_emoji: self.animate_emoji,
            gif_auto_play: self.gif_auto_play,
            animate_stickers: self.animate_stickers.map(StickerAnimation::to_wire),
            ..UserSettingsPatch::default()
        }
    }
}

/// "Play animated emojis" turned to `value` (`resolveAnimateEmojiRequest`,
/// `MotionPreferencesMachine.ts:207-215`): under reduced motion, on also keeps them playing
/// and off only drops the keep.
#[must_use]
pub fn animate_emoji_request(inputs: MotionInputs, value: bool) -> MotionWrite {
    if !inputs.reduced_motion {
        return MotionWrite {
            animate_emoji: Some(value),
            ..MotionWrite::default()
        };
    }
    if value {
        MotionWrite {
            animate_emoji: Some(true),
            keep_emoji: Some(true),
            ..MotionWrite::default()
        }
    } else {
        MotionWrite {
            keep_emoji: Some(false),
            ..MotionWrite::default()
        }
    }
}

/// "Automatically play GIFs" turned to `value` (`resolveGifAutoPlayRequest`): as
/// [`animate_emoji_request`].
#[must_use]
pub fn gif_auto_play_request(inputs: MotionInputs, value: bool) -> MotionWrite {
    if !inputs.reduced_motion {
        return MotionWrite {
            gif_auto_play: Some(value),
            ..MotionWrite::default()
        };
    }
    if value {
        MotionWrite {
            gif_auto_play: Some(true),
            keep_gif: Some(true),
            ..MotionWrite::default()
        }
    } else {
        MotionWrite {
            keep_gif: Some(false),
            ..MotionWrite::default()
        }
    }
}

/// "Sticker animations" set to `value` (`resolveAnimateStickersRequest`): always written;
/// under reduced motion "always" also keeps them animating and any other choice drops it.
#[must_use]
pub fn animate_stickers_request(inputs: MotionInputs, value: StickerAnimation) -> MotionWrite {
    MotionWrite {
        animate_stickers: Some(value),
        keep_stickers: inputs
            .reduced_motion
            .then_some(value == StickerAnimation::Always),
        ..MotionWrite::default()
    }
}

// --- DM previews --------------------------------------------------------------------------

/// The last message of a one-to-one DM, as its row's preview reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DmLastMessage<'a> {
    /// A message with text (a default message or a reply).
    Text {
        /// Written by the user.
        mine: bool,
        /// The author's name as the DM shows it.
        author: &'a str,
        content: &'a str,
    },
    /// A message with attachments and no text.
    Attachments { mine: bool, author: &'a str },
    /// A system message, as its row writes it.
    System(&'a str),
    /// No message, or one that has nothing to show.
    None,
}

/// The preview under a DM row's name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DmPreviewText {
    /// "You: " or "{name}: "; empty for a system message.
    pub prefix: String,
    /// The message's text (its Markdown, which the row draws on one line,
    /// `DMListItem.tsx:255-276`), "Sent an attachment" or the system message.
    pub text: String,
    /// Drawn in italics ("Sent an attachment").
    pub italic: bool,
    /// `text` is the message's Markdown, drawn inline (`SafeMarkdown` in the
    /// `RESTRICTED_INLINE_REPLY` context); otherwise plain text.
    pub markdown: bool,
}

/// "You", the prefix of the user's own message (`DMListItem.tsx:58`).
const YOU: &str = "You";
/// The preview of a message with attachments only (`DMListItem.tsx:62`).
const SENT_AN_ATTACHMENT: &str = "Sent an attachment";

/// The preview of a one-to-one DM row (`DMListItem.tsx:233-294`; group DMs show none):
/// with "DM message previews" at all, always; at unread only, when the DM is unread;
/// never, not at all. A system message drops its final full stop.
#[must_use]
pub fn dm_preview(mode: DmPreview, unread: bool, last: DmLastMessage<'_>) -> Option<DmPreviewText> {
    let shown = match mode {
        DmPreview::All => true,
        DmPreview::UnreadOnly => unread,
        DmPreview::Never => false,
    };
    if !shown {
        return None;
    }
    let prefix = |mine: bool, author: &str| {
        if mine {
            format!("{YOU}: ")
        } else {
            format!("{author}: ")
        }
    };
    match last {
        DmLastMessage::Text {
            mine,
            author,
            content,
        } if !content.is_empty() => Some(DmPreviewText {
            prefix: prefix(mine, author),
            text: content.to_owned(),
            italic: false,
            markdown: true,
        }),
        DmLastMessage::Text { .. } | DmLastMessage::None => None,
        DmLastMessage::Attachments { mine, author } => Some(DmPreviewText {
            prefix: prefix(mine, author),
            text: SENT_AN_ATTACHMENT.to_owned(),
            italic: true,
            markdown: false,
        }),
        DmLastMessage::System(text) if !text.is_empty() => Some(DmPreviewText {
            prefix: String::new(),
            text: text.strip_suffix('.').unwrap_or(text).to_owned(),
            italic: false,
            markdown: false,
        }),
        DmLastMessage::System(_) => None,
    }
}

// --- Voice channel rows -------------------------------------------------------------------

/// A click on a voice channel row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RowClick {
    Single,
    Double,
}

/// What a click on a voice channel row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VoiceRowOutcome {
    /// Open the channel (its chat), without joining.
    Open,
    /// Join at once.
    Join,
    /// Ask "Join this voice channel?" first.
    Confirm,
    /// Nothing.
    Nothing,
}

/// A click on a voice channel row (`ChannelItem.tsx:402-434`, `usePendingVoiceConnection.tsx:
/// 81-108`): a single click joins unless "Require double-click to join voice channels" is
/// on, the user is in that channel already, or may not connect, and then it opens the
/// channel; a join from a single click asks first when "Confirm before joining voice
/// channels" is on. A double click joins without asking, unless the user is in the channel
/// already or may not connect.
#[must_use]
pub fn voice_row_click(
    values: &AccessibilityValues,
    click: RowClick,
    connected_here: bool,
    can_connect: bool,
) -> VoiceRowOutcome {
    match click {
        RowClick::Single
            if !values.voice_channel_join_requires_double_click
                && !connected_here
                && can_connect =>
        {
            if values.confirm_before_joining_voice_channels {
                VoiceRowOutcome::Confirm
            } else {
                VoiceRowOutcome::Join
            }
        }
        RowClick::Single => VoiceRowOutcome::Open,
        RowClick::Double if connected_here || !can_connect => VoiceRowOutcome::Nothing,
        RowClick::Double => VoiceRowOutcome::Join,
    }
}

/// "Confirm before joining voice channels" as the Advanced page shows it, `(on, disabled)`
/// (`AdvancedAppearanceControls.tsx:92-98`): off and disabled while a double click is
/// required.
#[must_use]
pub const fn confirm_join_switch(values: &AccessibilityValues) -> (bool, bool) {
    let double = values.voice_channel_join_requires_double_click;
    (
        values.confirm_before_joining_voice_channels && !double,
        double,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_glide_preserves_the_independent_device_preference() {
        for smooth_scrolling in [true, false] {
            for sync_reduced_motion in [true, false] {
                for reduced_motion in [true, false] {
                    let local = AccessibilityLocal {
                        smooth_scrolling,
                        sync_reduced_motion,
                        reduced_motion,
                        ..AccessibilityLocal::default()
                    };
                    for system in [None, Some(false), Some(true)] {
                        let reduce = if sync_reduced_motion {
                            system.unwrap_or(reduced_motion)
                        } else {
                            reduced_motion
                        };
                        assert_eq!(
                            smooth_scrolling && !reduce,
                            super::smooth_scrolling(&local, system)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn sticker_values_round_trip_and_out_of_range_is_always() {
        for animation in [
            StickerAnimation::Always,
            StickerAnimation::OnInteraction,
            StickerAnimation::Never,
        ] {
            assert_eq!(StickerAnimation::from_wire(animation.to_wire()), animation);
        }
        assert_eq!(StickerAnimation::from_wire(9), StickerAnimation::Always);
    }

    #[test]
    fn no_block_reads_as_the_defaults() {
        assert_eq!(values(None), AccessibilityValues::default());
        assert_eq!(
            values(Some(&AccessibilityPrefs::default())),
            AccessibilityValues::default()
        );
    }

    #[test]
    fn an_empty_text_message_has_no_preview() {
        let last = DmLastMessage::Text {
            mine: false,
            author: "Alice",
            content: "",
        };
        assert_eq!(dm_preview(DmPreview::All, true, last), None);
        assert_eq!(
            dm_preview(DmPreview::All, true, DmLastMessage::System("")),
            None
        );
    }
}

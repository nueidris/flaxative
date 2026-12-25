//! The reply mention preference of a user or a community member (fluxerapp/fluxer PR 4643,
//! `readMentionReplyFlags` and `MentionReplyPreferenceUtils.ts`).

bitflags::bitflags! {
    /// Whether replies to someone mention them by default, and whether the sender is warned
    /// when they choose otherwise. Bits the client does not know are kept.
    ///
    /// The server accepts 0, 1, 2, 5 and 6 in a request's `mention_flags`.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct MentionReplyFlags: u32 {
        const PREFER_MENTION = 1 << 0;
        const PREFER_NO_MENTION = 1 << 1;
        const NO_WARNING = 1 << 2;

        const _ = !0;
    }
}

impl MentionReplyFlags {
    /// Reads the two fields of a user or member: `mention_reply_flags` (the whole value) when
    /// it is there, 0 included, else the older `mention_flags`, else none.
    ///
    /// A server that sends only `mention_flags` numbered the choices instead of combining bits:
    /// 3 and 4 were 1 and 2 without the warning.
    #[must_use]
    pub const fn read(mention_reply_flags: Option<u32>, mention_flags: Option<u32>) -> Self {
        let bits = match (mention_reply_flags, mention_flags) {
            (Some(bits), _) => bits,
            (None, Some(3)) => Self::PREFER_MENTION.bits() | Self::NO_WARNING.bits(),
            (None, Some(4)) => Self::PREFER_NO_MENTION.bits() | Self::NO_WARNING.bits(),
            (None, Some(bits)) => bits,
            (None, None) => 0,
        };
        Self::from_bits_retain(bits)
    }

    /// Whether replies mention the person by default; `None` without a preference.
    #[must_use]
    pub const fn default_mention(self) -> Option<bool> {
        if self.contains(Self::PREFER_MENTION) {
            Some(true)
        } else if self.contains(Self::PREFER_NO_MENTION) {
            Some(false)
        } else {
            None
        }
    }

    /// Whether the sender is asked before a reply goes against the preference; `mention` is
    /// what they chose.
    #[must_use]
    pub fn warns_against(self, mention: bool) -> bool {
        self.default_mention() == Some(!mention) && !self.contains(Self::NO_WARNING)
    }
}

#[cfg(test)]
mod tests {
    use super::MentionReplyFlags;

    fn read(full: Option<u32>, legacy: Option<u32>) -> u32 {
        MentionReplyFlags::read(full, legacy).bits()
    }

    #[test]
    fn the_whole_value_wins_over_the_older_field() {
        assert_eq!(read(Some(5), Some(1)), 5);
        assert_eq!(read(Some(6), Some(2)), 6);
        assert_eq!(read(Some(0), Some(2)), 0);
        assert_eq!(read(None, None), 0);
    }

    #[test]
    fn older_choices_without_a_warning_are_migrated_only_from_the_older_field() {
        for (legacy, bits) in [(0, 0), (1, 1), (2, 2), (3, 5), (4, 6), (5, 5), (6, 6)] {
            assert_eq!(read(None, Some(legacy)), bits, "{legacy}");
        }
        assert_eq!(read(Some(3), None), 3);
        assert_eq!(read(Some(4), Some(1)), 4);
    }

    #[test]
    fn unknown_bits_are_kept_and_decide_nothing() {
        assert_eq!(read(Some(0x8000_0000), None), 0x8000_0000);
        assert_eq!(read(None, Some(8)), 8);
        for (bits, mention) in [
            (0, None),
            (1, Some(true)),
            (2, Some(false)),
            (3, Some(true)),
            (4, None),
            (5, Some(true)),
            (6, Some(false)),
            (8, None),
            (10, Some(false)),
            (u32::MAX, Some(true)),
        ] {
            assert_eq!(
                MentionReplyFlags::from_bits_retain(bits).default_mention(),
                mention,
                "{bits}"
            );
        }
    }

    #[test]
    fn only_a_choice_against_a_strict_preference_warns() {
        for (bits, mention, no_mention) in [
            (0, false, false),
            (1, false, true),
            (2, true, false),
            (4, false, false),
            (5, false, false),
            (6, false, false),
            (8, false, false),
            (9, false, true),
            (10, true, false),
        ] {
            let flags = MentionReplyFlags::from_bits_retain(bits);
            assert_eq!(flags.warns_against(true), mention, "{bits}");
            assert_eq!(flags.warns_against(false), no_mention, "{bits}");
        }
    }
}

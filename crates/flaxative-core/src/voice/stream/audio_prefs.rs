//! How loud the user wants to hear each stream (the original's `StreamAudioPrefs`, spec
//! §3.5): a volume and a mute per stream key, forgotten 6 h after their last use.
//!
//! The store has no clock (issue #109), so "last use" is measured in *store time*: a clock
//! kept with the preferences that the store advances by [`STREAM_AUDIO_PREFS_PRUNE_INTERVAL`]
//! each time its prune timer fires. Store time passes only while the client runs and some
//! preference is kept; a stream key names one connection, which ends long before the client
//! has run another 6 h, so preferences that outlive a closed client harm nobody.

use std::collections::BTreeMap;
use std::time::Duration;

use fluxer_proto::stream::StreamKey;

use crate::voice::volumes::{DEFAULT_VOLUME_PERCENT, MAX_VOLUME_PERCENT, volume_gain};

/// How long a stream's preference is kept after its last use (the original's
/// `STREAM_AUDIO_PREFS_TTL_MS`).
pub const STREAM_AUDIO_PREFS_TTL: Duration = Duration::from_secs(6 * 60 * 60);

/// How often expired preferences are looked for, and the step of store time (the original's
/// `STREAM_AUDIO_PREFS_PRUNE_INTERVAL_MS`).
pub const STREAM_AUDIO_PREFS_PRUNE_INTERVAL: Duration = Duration::from_secs(10 * 60);

/// The preference of one stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamAudioPref {
    /// Percent, 0–200.
    pub volume: u8,
    pub muted: bool,
    /// When it was last set or its stream last watched, in store time.
    pub last_used: Duration,
}

/// The stream volumes and mutes, kept in the local settings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StreamAudioPrefs {
    /// By stream key; a stream without an entry plays at 100 %, not muted.
    pub entries: BTreeMap<StreamKey, StreamAudioPref>,
    /// Store time: how long preferences have been kept so far (see the module docs).
    pub clock: Duration,
}

impl StreamAudioPrefs {
    /// The volume of a stream in percent, 0–200.
    #[must_use]
    pub fn volume(&self, key: &StreamKey) -> u8 {
        self.entries
            .get(key)
            .map_or(DEFAULT_VOLUME_PERCENT, |pref| {
                pref.volume.min(MAX_VOLUME_PERCENT)
            })
    }

    /// Whether the user muted a stream.
    #[must_use]
    pub fn is_muted(&self, key: &StreamKey) -> bool {
        self.entries.get(key).is_some_and(|pref| pref.muted)
    }

    /// The preferences as loaded from the settings file, where anything can be written:
    /// volumes within 0–200 %, nothing from the future, nothing expired.
    #[must_use]
    pub fn normalized(mut self) -> Self {
        let clock = self.clock;
        for pref in self.entries.values_mut() {
            pref.volume = pref.volume.min(MAX_VOLUME_PERCENT);
            pref.last_used = pref.last_used.min(clock);
        }
        self.prune();
        self
    }

    pub(crate) fn set_volume(&mut self, key: &StreamKey, percent: u8) {
        let clock = self.clock;
        let pref = self.entry(key);
        pref.volume = percent.min(MAX_VOLUME_PERCENT);
        pref.last_used = clock;
    }

    pub(crate) fn set_muted(&mut self, key: &StreamKey, muted: bool) {
        let clock = self.clock;
        let pref = self.entry(key);
        pref.muted = muted;
        pref.last_used = clock;
    }

    /// Marks a stream's preference as in use, if it has one.
    pub(crate) fn touch(&mut self, key: &StreamKey) {
        let clock = self.clock;
        if let Some(pref) = self.entries.get_mut(key) {
            pref.last_used = clock;
        }
    }

    /// Advances store time by one prune interval. Without preferences there is nothing to
    /// measure, and the clock stays.
    pub(crate) fn tick(&mut self) {
        if !self.entries.is_empty() {
            self.clock = self.clock.saturating_add(STREAM_AUDIO_PREFS_PRUNE_INTERVAL);
        }
    }

    /// Forgets the preferences not used for [`STREAM_AUDIO_PREFS_TTL`] of store time.
    pub(crate) fn prune(&mut self) {
        let clock = self.clock;
        self.entries
            .retain(|_, pref| clock.saturating_sub(pref.last_used) < STREAM_AUDIO_PREFS_TTL);
    }

    fn entry(&mut self, key: &StreamKey) -> &mut StreamAudioPref {
        self.entries.entry(key.clone()).or_insert(StreamAudioPref {
            volume: DEFAULT_VOLUME_PERCENT,
            muted: false,
            last_used: Duration::ZERO,
        })
    }
}

/// The playback gain of a stream's sound: the curve of its volume times the output volume,
/// as for a participant's microphone (the original has no per-user factor here), and
/// silence when the stream is muted.
#[must_use]
pub fn stream_gain(volume_percent: u8, muted: bool, output_percent: u8) -> f32 {
    if muted {
        0.0
    } else {
        volume_gain(volume_percent) * volume_gain(output_percent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_gain_uses_both_sliders_unless_muted() {
        assert_eq!(stream_gain(50, false, 150), 0.25);
        assert_eq!(stream_gain(200, false, 50), 0.5);
        assert_eq!(stream_gain(200, true, 200), 0.0);
    }

    fn key(connection: &str) -> StreamKey {
        StreamKey::new(None, Some(fluxer_proto::Snowflake(1)), connection)
    }

    #[test]
    fn entries_expire_after_the_ttl_of_store_time() {
        let mut prefs = StreamAudioPrefs::default();
        prefs.tick();
        assert_eq!(prefs.clock, Duration::ZERO, "nothing kept, no time passes");
        prefs.set_volume(&key("a"), 250);
        assert_eq!(prefs.volume(&key("a")), 200);
        for _ in 0..35 {
            prefs.tick();
            prefs.prune();
        }
        prefs.set_muted(&key("b"), true);
        prefs.tick();
        prefs.prune();
        assert!(!prefs.entries.contains_key(&key("a")));
        assert!(prefs.is_muted(&key("b")));
    }

    #[test]
    fn normalized_clamps_and_prunes() {
        let prefs = StreamAudioPrefs {
            entries: BTreeMap::from([
                (
                    key("future"),
                    StreamAudioPref {
                        volume: 255,
                        muted: false,
                        last_used: Duration::from_secs(u64::MAX / 2),
                    },
                ),
                (
                    key("old"),
                    StreamAudioPref {
                        volume: 10,
                        muted: false,
                        last_used: Duration::ZERO,
                    },
                ),
            ]),
            clock: STREAM_AUDIO_PREFS_TTL,
        }
        .normalized();
        assert_eq!(prefs.entries.len(), 1);
        assert_eq!(prefs.volume(&key("future")), 200);
        assert_eq!(
            prefs.entries[&key("future")].last_used,
            STREAM_AUDIO_PREFS_TTL
        );
    }
}

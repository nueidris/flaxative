//! Per-user volume and local mute (the original's persisted `ParticipantVolume` store), and
//! the gain they turn into (Voice spec §5.2 "Gain").
//!
//! Both are the listener's own choices about other people: they belong to this machine, are
//! kept in the local settings and apply to every call.

use std::collections::{HashMap, HashSet};

use fluxer_proto::Snowflake;

/// The highest volume a user (or the output) can be set to, in percent.
pub const MAX_VOLUME_PERCENT: u8 = 200;
/// The volume of a user nothing was chosen for, in percent.
pub const DEFAULT_VOLUME_PERCENT: u8 = 100;

// Share the pure slider math without linking the device and DSP backends into core.
#[path = "../../../flaxative-audio/src/gain.rs"]
mod gain;

/// Inverse of the voice slider, rounded to a whole percentage.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "gain is finite and bounded by the legacy sliders"
)]
fn slider_for_gain(gain: f64) -> u8 {
    let fraction = if gain <= 1.0 {
        gain.cbrt()
    } else {
        1.0 + gain.log(f64::from(gain::MAX_GAIN))
    };
    (100.0 * fraction).round() as u8
}

/// Old microphone settings were linear on both sides of unity.
#[must_use]
pub fn migrate_legacy_input_percent(percent: u8) -> u8 {
    slider_for_gain(f64::from(percent.min(MAX_VOLUME_PERCENT)) / 100.0)
}

/// Converts a percentage stored with the legacy quiet-side curve to the nearest percentage
/// on the cubic curve with the same playback gain. Values at or above unity and explicit
/// silence already have the same meaning on both curves.
#[must_use]
pub fn migrate_legacy_volume_percent(percent: u8) -> u8 {
    if percent == 0 || percent >= DEFAULT_VOLUME_PERCENT {
        return percent.min(MAX_VOLUME_PERCENT);
    }
    let old_gain = 10_f64.powf((f64::from(percent) - 100.0) / 100.0 * 1.2);
    slider_for_gain(old_gain)
}

/// How loud the user wants to hear each other user, and whom they do not want to hear.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParticipantVolumes {
    /// Volume per user in percent, 0–200. A user without an entry is at 100 %.
    pub volumes: HashMap<Snowflake, u8>,
    /// Users muted for this listener only: their microphones are not received.
    pub local_mutes: HashSet<Snowflake>,
}

impl ParticipantVolumes {
    /// The volume of a user in percent, 0–200.
    #[must_use]
    pub fn volume(&self, user_id: Snowflake) -> u8 {
        self.volumes
            .get(&user_id)
            .map_or(DEFAULT_VOLUME_PERCENT, |percent| {
                (*percent).min(MAX_VOLUME_PERCENT)
            })
    }

    /// Whether the listener muted this user for themselves.
    #[must_use]
    pub fn is_locally_muted(&self, user_id: Snowflake) -> bool {
        self.local_mutes.contains(&user_id)
    }

    /// The volumes as loaded from the settings file, where anything can be written: nothing
    /// above [`MAX_VOLUME_PERCENT`].
    #[must_use]
    pub fn normalized(mut self) -> Self {
        for percent in self.volumes.values_mut() {
            *percent = (*percent).min(MAX_VOLUME_PERCENT);
        }
        self
    }

    /// Sets the volume of a user; the default is not stored.
    pub(crate) fn set_volume(&mut self, user_id: Snowflake, percent: u8) {
        let percent = percent.min(MAX_VOLUME_PERCENT);
        if percent == DEFAULT_VOLUME_PERCENT {
            self.volumes.remove(&user_id);
        } else {
            self.volumes.insert(user_id, percent);
        }
    }

    pub(crate) fn set_local_mute(&mut self, user_id: Snowflake, muted: bool) {
        if muted {
            self.local_mutes.insert(user_id);
        } else {
            self.local_mutes.remove(&user_id);
        }
    }
}

/// The same curve that the audio chain applies to the microphone.
#[must_use]
pub fn volume_gain(percent: u8) -> f32 {
    gain::percent(f32::from(percent))
}

/// The playback gain of a remote user: the curve of their volume times the output volume.
/// As in the original (`composeVoiceVolumeGain`), the output volume goes through the same
/// curve, so 100 % leaves the user's gain as it is.
#[must_use]
pub fn participant_gain(user_percent: u8, output_percent: u8) -> f32 {
    volume_gain(user_percent) * volume_gain(output_percent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_volume_is_not_stored() {
        let mut volumes = ParticipantVolumes::default();
        let user = Snowflake(1);
        volumes.set_volume(user, 30);
        assert_eq!(volumes.volume(user), 30);
        volumes.set_volume(user, 100);
        assert_eq!(volumes, ParticipantVolumes::default());
        volumes.set_volume(user, 255);
        assert_eq!(volumes.volume(user), 200);
    }

    #[test]
    fn linear_microphone_migration_preserves_the_old_gain() {
        for (old, new) in [(0, 0), (50, 79), (100, 100), (200, 150), (255, 150)] {
            assert_eq!(migrate_legacy_input_percent(old), new);
        }
        for old in 0..=MAX_VOLUME_PERCENT {
            let gain = volume_gain(migrate_legacy_input_percent(old));
            assert!((gain - f32::from(old) / 100.0).abs() < 0.016, "{old}");
        }
    }

    #[test]
    fn curve_is_monotonic_and_continuous_at_unity() {
        let mut last = -1.0;
        for percent in 0..=u8::MAX {
            let gain = volume_gain(percent);
            assert!(gain >= last, "{percent}");
            last = gain;
        }
        assert!((volume_gain(100) - 1.0).abs() < 1e-6);
        assert!((volume_gain(50) - 0.125).abs() < 1e-6);
        assert!((volume_gain(150) - 2.0).abs() < 1e-6);
        assert!((volume_gain(200) - 4.0).abs() < 1e-6);
        assert_eq!(migrate_legacy_volume_percent(50), 63);
        assert_eq!(migrate_legacy_volume_percent(0), 0);
        assert_eq!(migrate_legacy_volume_percent(100), 100);
        assert_eq!(migrate_legacy_volume_percent(150), 150);
        for percent in 1..100 {
            let migrated = migrate_legacy_volume_percent(percent);
            let old_gain = 10_f64.powf((f64::from(percent) - 100.0) / 100.0 * 1.2);
            let new_gain = f64::from(volume_gain(migrated));
            assert!(
                (new_gain - old_gain).abs() < 0.025,
                "{percent} -> {migrated}"
            );
        }
    }
}

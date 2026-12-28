//! Volume percentages to linear gains, as the original computes them
//! (`fluxer_app/src/features/voice/utils/VoiceVolumeUtils.ts`).

/// Highest volume a slider can be set to, in percent.
pub const MAX_PERCENT: f32 = 200.0;

/// Gain at [`MAX_PERCENT`] on the per-user curve.
pub(crate) const MAX_GAIN: f32 = 4.0;

/// Clamp a volume to 0–200 %; a non-finite value is 100 % (`clampVoiceVolumePercent`).
fn clamp_percent(percent: f32) -> f32 {
    if percent.is_finite() {
        percent.clamp(0.0, MAX_PERCENT)
    } else {
        100.0
    }
}

/// Gain for an input, user, connection or output volume of `percent`
/// (`boostedVoiceVolumePercentToTrackVolume`).
///
/// - up to 100 %: `(p / 100)^3`, so 50 % is `0.125`;
/// - above 100 %: `4^((p - 100) / 100)`, so 150 % is 2 and 200 % is 4;
/// - exactly 0 % is silence.
///
/// The user, connection and output volumes each go through this curve and are multiplied.
pub fn user_volume_gain(percent: f32) -> f32 {
    let clamped = clamp_percent(percent);
    if clamped == 0.0 {
        0.0
    } else if clamped <= 100.0 {
        (clamped / 100.0).powi(3)
    } else {
        MAX_GAIN.powf((clamped - 100.0) / (MAX_PERCENT - 100.0))
    }
}

/// Microphone input follows the same curve, after the gate.
pub use user_volume_gain as percent;

//! DSP tests on synthetic signals (Voice spec §11, "Audio"): no sound card, no files.

use std::f32::consts::TAU;

use flaxative_audio::gain::{self, user_volume_gain};
use flaxative_audio::gate::{self, Gate, GateConfig, GateMode};
use flaxative_audio::level::{self, DetectorConfig, LevelDetector};
use flaxative_audio::{
    CaptureChain, CaptureProcessor, ChainConfig, Denoiser, FRAME_LEN, Frame, Resampler,
    SAMPLE_RATE, soft_clip,
};

/// Samples in one millisecond at 48 kHz.
const MS: usize = (SAMPLE_RATE / 1000) as usize;

/// A sine of `peak` amplitude (full scale = 1.0), `len` samples long, starting at `phase`
/// samples so consecutive calls are continuous.
fn sine(freq: f32, peak: f32, phase: usize, len: usize) -> Vec<f32> {
    (phase..phase + len)
        .map(|n| peak * (TAU * freq * n as f32 / SAMPLE_RATE as f32).sin())
        .collect()
}

/// Deterministic white noise, uniform in `[-peak, peak]` (RMS = `peak / sqrt(3)`).
struct Noise(u64);

impl Noise {
    fn next(&mut self, peak: f32) -> f32 {
        // Knuth's MMIX linear congruential generator; the top 24 bits are well mixed.
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let unit = (self.0 >> 40) as f32 / (1u64 << 24) as f32;
        (unit * 2.0 - 1.0) * peak
    }

    fn samples(&mut self, rms: f32, len: usize) -> Vec<f32> {
        let peak = rms * 3f32.sqrt();
        (0..len).map(|_| self.next(peak)).collect()
    }
}

fn to_i16(samples: &[f32]) -> Vec<i16> {
    samples
        .iter()
        .map(|s| (s * 32767.0).round() as i16)
        .collect()
}

fn peak_of(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0, |acc, s| acc.max(s.abs()))
}

fn assert_close(actual: f32, expected: f32, tolerance: f32) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected} ± {tolerance}, got {actual}"
    );
}

fn manual_gate(threshold_rms: f32) -> GateConfig {
    GateConfig {
        mode: GateMode::Manual { threshold_rms },
        ..GateConfig::default()
    }
}

// --- gain -------------------------------------------------------------------------------

#[test]
fn user_volume_curve_reference_points() {
    // The cubic quiet-side curve and the preserved above-unity points.
    assert_close(user_volume_gain(50.0), 0.125, 1e-6);
    assert_close(user_volume_gain(0.0), 0.0, 1e-6);
    assert_close(user_volume_gain(100.0), 1.0, 1e-4);
    assert_close(user_volume_gain(150.0), 2.0, 1e-4);
    assert_close(user_volume_gain(200.0), 4.0, 1e-4);
    // The cubic curve approaches zero continuously...
    assert_close(user_volume_gain(0.001), 1e-15, 1e-20);
    // ...and exactly 0 % is silence, as in the original (`if (clamped === 0) return 0`).
    assert_eq!(user_volume_gain(0.0), 0.0);

    // Clamped to 0–200 %; a non-finite value is unity, as in the original.
    assert_close(user_volume_gain(250.0), 4.0, 1e-4);
    assert_eq!(user_volume_gain(-5.0), 0.0);
    assert_close(user_volume_gain(f32::NAN), 1.0, 1e-4);

    // The cubic and boosted input-volume gain (`inputVoiceVolumePercentToGain`).
    assert_close(gain::percent(0.0), 0.0, 1e-6);
    assert_close(gain::percent(50.0), 0.125, 1e-6);
    assert_close(gain::percent(100.0), 1.0, 1e-6);
    assert_close(gain::percent(150.0), 2.0, 1e-6);
    assert_close(gain::percent(200.0), 4.0, 1e-6);
    assert_close(gain::percent(300.0), 4.0, 1e-6);
    assert_close(gain::percent(f32::INFINITY), 1.0, 1e-6);
}

// --- gate -------------------------------------------------------------------------------

#[test]
fn gate_opens_within_attack_and_holds_180ms() {
    let config = manual_gate(0.01);
    assert_eq!(
        (
            config.attack_ms,
            config.release_ms,
            config.hold_ms,
            config.lookahead_ms
        ),
        (5, 20, 180, 10),
        "defaults are the original's constants"
    );
    let mut gate = Gate::new(config);

    // 100 ms of silence: a manual gate starts closed.
    let mut silence = vec![0.0; 100 * MS];
    assert!(!gate.process(&mut silence).open);

    // 300 ms of a 0.1-peak tone (RMS 0.07, far above the threshold).
    let mut tone = sine(440.0, 0.1, 0, 300 * MS);
    let status = gate.process(&mut tone);
    assert!(status.open);
    // The output is delayed by the 10 ms lookahead, so the gate is already fully open when
    // the first tone sample comes out: 5 ms attack after a detection that takes at most
    // 2.5 ms. From 10 ms on the tone passes at full level.
    assert_eq!(
        peak_of(&tone[..10 * MS - 1]),
        0.0,
        "lookahead delay is silent"
    );
    let opened = &tone[10 * MS..40 * MS];
    assert!(
        peak_of(opened) > 0.099,
        "tone passes at full level, peak {}",
        peak_of(opened)
    );
    assert!(peak_of(&tone[100 * MS..]) > 0.099);

    // Silence again. The gate holds for 180 ms: nothing of the tone's tail is cut, and the
    // gate still reports open 170 ms in.
    let mut tail = vec![0.0; 170 * MS];
    let status = gate.process(&mut tail);
    assert!(status.open, "still inside the 180 ms hold");
    assert!(
        peak_of(&tail[..10 * MS - 1]) > 0.09,
        "the delayed end of the tone is not gated"
    );

    // The hold counts from the moment the 10 ms level window has emptied; 25 ms later
    // (195 ms after the tone ended) it has run out.
    let mut after_hold = vec![0.0; 25 * MS];
    assert!(
        !gate.process(&mut after_hold).open,
        "closed once 180 ms of silence have passed"
    );

    // A closed gate silences what follows: after 200 ms (ten release time constants) a
    // sub-threshold signal comes out at less than a thousandth of its level.
    let mut quiet = sine(440.0, 0.005, 0, 300 * MS);
    assert!(!gate.process(&mut quiet).open);
    assert!(peak_of(&quiet[200 * MS..]) < 0.005 * 1e-3);
}

/// The level a `process` call reports is its loudest 2.5 ms block, the quantity the opening
/// compares with the threshold: it reaching the threshold is the gate opening.
#[test]
fn gate_reports_the_level_it_opens_on() {
    let mut gate = Gate::new(manual_gate(0.01));
    // 7.5 ms of silence and one 2.5 ms block of a tone at RMS 0.011 (800 Hz: two periods).
    let mut samples = vec![0.0; 3 * 120];
    samples.extend(sine(800.0, 0.011 * 2f32.sqrt(), 0, 120));
    let status = gate.process(&mut samples);
    assert_close(status.level_rms, 0.011, 1e-5);
    assert!(status.open, "one block at the threshold opens it");
    // Just below: the level shows, the gate stays closed.
    let mut gate = Gate::new(manual_gate(0.01));
    let mut below = sine(800.0, 0.0099 * 2f32.sqrt(), 0, 10 * MS);
    let status = gate.process(&mut below);
    assert_close(status.level_rms, 0.0099, 1e-5);
    assert!(!status.open);
}

/// An automatic gate is open while it seeds; made manual before it heard anything above the
/// threshold, it is closed at once (as a new manual gate), not faded over its release: the
/// first frames of a mic test with a manual threshold let a quieter tone through before.
#[test]
fn gate_made_manual_while_seeding_closes_at_once() {
    let mut gate = Gate::new(GateConfig::default());
    let mut seed = sine(800.0, 0.05, 0, 10 * MS);
    assert!(gate.process(&mut seed).open);
    gate.set_config(manual_gate(0.1));
    let mut below = sine(800.0, 0.05, 10 * MS, 50 * MS);
    assert!(!gate.process(&mut below).open);
    assert_eq!(peak_of(&below), 0.0, "nothing below the threshold passes");

    // Speaking when the mode changes keeps the gate open (the slider moved mid-sentence).
    let mut gate = Gate::new(GateConfig::default());
    let mut seed = sine(800.0, 0.05, 0, 400 * MS);
    gate.process(&mut seed);
    let mut word = sine(800.0, 0.2, 0, 20 * MS);
    assert!(gate.process(&mut word).open);
    gate.set_config(manual_gate(0.1));
    let mut quieter = sine(800.0, 0.05, 0, 50 * MS);
    assert!(gate.process(&mut quieter).open, "inside the hold");
}

#[test]
fn gate_attack_ramp_takes_5ms() {
    // Without lookahead the attack ramp is audible in the output: closed → open in 5 ms.
    let mut gate = Gate::new(GateConfig {
        lookahead_ms: 0,
        ..manual_gate(0.01)
    });
    let mut silence = vec![0.0; 50 * MS];
    gate.process(&mut silence);
    let mut dc = vec![0.5; 20 * MS];
    assert!(gate.process(&mut dc).open);
    assert!(dc[0] < 0.01, "starts closed, got {}", dc[0]);
    assert!(
        dc[2 * MS] > 0.1 && dc[2 * MS] < 0.4,
        "mid-ramp, got {}",
        dc[2 * MS]
    );
    assert_close(dc[5 * MS + 1], 0.5, 1e-4);
}

#[test]
fn auto_gate_tracks_noise_floor() {
    let mut noise = Noise(7);
    let mut gate = Gate::new(GateConfig {
        mode: GateMode::Auto,
        ..GateConfig::default()
    });

    // An auto gate starts open and stays open while it seeds its floor (300 ms).
    let mut seed = noise.samples(0.001, 200 * MS);
    assert!(gate.process(&mut seed).open);

    // Steady room noise at RMS 0.001: the floor (10th percentile × 1.5) settles near
    // 0.0015, the threshold at three times that, and the gate closes on the noise.
    let mut room = noise.samples(0.001, 2800 * MS);
    let status = gate.process(&mut room);
    assert!(!status.open, "room noise alone does not open the gate");
    assert!(
        (0.0010..0.0018).contains(&status.floor_rms),
        "floor {}",
        status.floor_rms
    );
    assert_close(status.threshold_rms, status.floor_rms * 3.0, 1e-6);
    assert!(peak_of(&room[2700 * MS..]) < 1e-5, "closed gate is silent");

    // Speech-level signal over that noise opens it.
    let mut speech = sine(300.0, 0.1, 0, 50 * MS);
    assert!(gate.process(&mut speech).open);

    // The room gets six times louder (a fan starts): the gate opens at first, then the
    // floor follows within its 2 s window and the gate closes on the new noise too.
    let mut fan = noise.samples(0.006, 100 * MS);
    assert!(gate.process(&mut fan).open, "louder than the old threshold");
    let mut fan = noise.samples(0.006, 3000 * MS);
    let status = gate.process(&mut fan);
    assert!(
        (0.0075..0.0095).contains(&status.floor_rms),
        "floor {}",
        status.floor_rms
    );
    assert!(!status.open, "the floor caught up with the fan");

    // The threshold never exceeds the manual range's maximum (0.04), so speech still opens
    // the gate in a very loud room.
    let mut loud = noise.samples(0.1, 3000 * MS);
    let status = gate.process(&mut loud);
    assert_close(status.threshold_rms, 0.04, 1e-6);
    assert!(status.open);
}

#[test]
fn manual_threshold_slider_points() {
    assert_close(gate::threshold_rms_for_slider(0.0), 0.0003, 1e-7);
    assert_close(gate::threshold_rms_for_slider(50.0), 0.008, 1e-7);
    assert_close(gate::threshold_rms_for_slider(100.0), 0.04, 1e-7);
    // Logarithmic below the default: the midpoint is the geometric mean.
    assert_close(
        gate::threshold_rms_for_slider(25.0),
        (0.0003f32 * 0.008).sqrt(),
        1e-7,
    );
    // Linear above it.
    assert_close(gate::threshold_rms_for_slider(75.0), 0.024, 1e-7);
    // Out-of-range and non-finite sliders are clamped / defaulted like the original.
    assert_close(gate::threshold_rms_for_slider(-10.0), 0.0003, 1e-7);
    assert_close(gate::threshold_rms_for_slider(400.0), 0.04, 1e-7);
    assert_close(gate::threshold_rms_for_slider(f32::NAN), 0.008, 1e-7);

    // The remote (speaking-indicator) thresholds are linear on both halves.
    assert_close(level::remote_threshold_rms_for_slider(0.0), 0.002, 1e-7);
    assert_close(level::remote_threshold_rms_for_slider(25.0), 0.004, 1e-7);
    assert_close(level::remote_threshold_rms_for_slider(50.0), 0.006, 1e-7);
    assert_close(level::remote_threshold_rms_for_slider(100.0), 0.035, 1e-7);
}

// --- level detector ---------------------------------------------------------------------

#[test]
fn level_detector_attack_release() {
    let config = DetectorConfig::default();
    assert_eq!((config.attack_ms, config.release_ms), (30, 220));
    assert_close(config.threshold_rms, 0.006, 1e-7);
    let mut detector = LevelDetector::new(config);

    let loud = Frame::mono(to_i16(&sine(440.0, 0.1, 0, FRAME_LEN)));
    let quiet = Frame::silence(1);

    // 30 ms attack: the third consecutive loud 10 ms frame turns speaking on.
    assert!(!detector.process(&loud));
    assert!(!detector.process(&loud));
    assert!(detector.process(&loud));
    assert!(detector.is_speaking());

    // 220 ms release: 21 quiet frames keep it on, the 22nd turns it off.
    for frame in 1..=21 {
        assert!(
            detector.process(&quiet),
            "still speaking after {frame} quiet frames"
        );
    }
    assert!(!detector.process(&quiet));

    // A burst shorter than the attack does not trigger, and a quiet frame restarts the count.
    assert!(!detector.process(&loud));
    assert!(!detector.process(&loud));
    assert!(!detector.process(&quiet));
    assert!(!detector.process(&loud));
    assert!(!detector.process(&loud));
    assert!(detector.process(&loud));

    // A pause shorter than the release does not drop speaking.
    for _ in 0..10 {
        assert!(detector.process(&quiet));
    }
    assert!(detector.process(&loud));
    for _ in 0..21 {
        assert!(detector.process(&quiet));
    }

    // The same detector driven by precomputed levels at another cadence (the original
    // samples every 50 ms).
    let mut detector = LevelDetector::new(DetectorConfig::for_slider(100.0));
    assert!(
        !detector.update(0.03, 50.0),
        "below the 0.035 threshold of slider 100"
    );
    assert!(
        detector.update(0.04, 50.0),
        "one 50 ms window covers the 30 ms attack"
    );
    for _ in 0..4 {
        assert!(detector.update(0.0, 50.0));
    }
    assert!(
        !detector.update(0.0, 50.0),
        "250 ms of silence exceed the 220 ms release"
    );
}

#[test]
fn rms_of_reference_signals() {
    assert_eq!(level::rms(&[]), 0.0);
    assert_eq!(Frame::silence(2).rms(), 0.0);
    assert_eq!(Frame::silence(2).samples.len(), 2 * FRAME_LEN);
    // A full-scale sine has RMS 1/sqrt(2).
    let frame = Frame::mono(to_i16(&sine(1000.0, 1.0, 0, FRAME_LEN)));
    assert_close(frame.rms(), 0.5f32.sqrt(), 1e-3);
    assert_eq!(frame.frames(), FRAME_LEN);
}

// --- soft clip --------------------------------------------------------------------------

#[test]
fn soft_clip_never_exceeds_one() {
    let mut samples: Vec<f32> = (-4000..=4000).map(|n| n as f32 * 0.005).collect();
    samples.extend([
        1e9,
        -1e9,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MAX,
        f32::MIN,
    ]);
    let input = samples.clone();
    soft_clip(&mut samples);
    for (x, y) in input.iter().zip(&samples) {
        assert!(y.abs() <= 1.0, "soft_clip({x}) = {y}");
        if x.abs() <= 0.8 {
            assert_eq!(x, y, "linear below the 0.8 knee");
        } else {
            assert_eq!(x.signum(), y.signum());
            assert!(y.abs() >= 0.8 && y.abs() <= x.abs());
        }
    }
    // Monotonic and continuous through the knee.
    let mut around = [0.79, 0.8, 0.81, 1.0, 2.0];
    soft_clip(&mut around);
    assert!(around.windows(2).all(|w| w[0] < w[1]));
    assert_close(around[2], 0.81, 1e-4);
    assert_close(around[3], 0.8 + 0.2 * 1f32.tanh(), 1e-6);

    // Not-a-number becomes silence instead of poisoning the stream.
    let mut nan = [f32::NAN];
    soft_clip(&mut nan);
    assert_eq!(nan[0], 0.0);
}

// --- resampler --------------------------------------------------------------------------

#[test]
fn resampler_44100_to_48000_keeps_duration() {
    // One second of a 440 Hz tone at 44.1 kHz, fed in uneven chunks like a device would.
    let input: Vec<i16> = (0..44_100)
        .map(|n| (0.5 * (TAU * 440.0 * n as f32 / 44_100.0).sin() * 32767.0) as i16)
        .collect();
    let mut resampler = Resampler::new(44_100, 48_000, 1).expect("valid rates");
    let mut output = Vec::new();
    for chunk in input.chunks(441 + 13) {
        resampler.process(chunk, &mut output);
    }
    assert!(output.len() <= 48_000);
    assert!(
        output.len() > 48_000 - 2048,
        "streaming latency is small, got {}",
        output.len()
    );
    resampler.flush(&mut output);
    assert_eq!(output.len(), 48_000, "one second in, one second out");

    // Still a 440 Hz tone at the same level: count zero crossings and compare the RMS.
    let body = &output[4_800..43_200];
    let crossings = body.windows(2).filter(|w| (w[0] < 0) != (w[1] < 0)).count();
    assert!(
        (700..=708).contains(&crossings),
        "440 Hz over 0.8 s, got {crossings} crossings"
    );
    assert_close(level::rms(body), 0.5 * 0.5f32.sqrt(), 0.01);
    // No startup gap: the tone starts at the first sample, not after the filter delay.
    assert!(level::rms(&output[48..480]) > 0.25);

    // Stereo keeps its channels apart: left tone, right silence.
    let stereo: Vec<i16> = input.iter().flat_map(|&s| [s, 0]).collect();
    let mut resampler = Resampler::new(44_100, 48_000, 2).expect("valid rates");
    let mut output = Vec::new();
    resampler.process(&stereo, &mut output);
    resampler.flush(&mut output);
    assert_eq!(output.len(), 96_000);
    let right: Vec<i16> = output.iter().skip(1).step_by(2).copied().collect();
    let left: Vec<i16> = output.iter().step_by(2).copied().collect();
    assert!(level::rms(&right) < 1e-4);
    assert_close(level::rms(&left[4_800..43_200]), 0.5 * 0.5f32.sqrt(), 0.01);

    // Equal rates are a pass-through; downsampling keeps the duration too.
    let mut same = Resampler::new(48_000, 48_000, 1).expect("valid rates");
    let mut output = Vec::new();
    same.process(&input[..1000], &mut output);
    assert_eq!(output, &input[..1000]);
    let mut down = Resampler::new(48_000, 16_000, 1).expect("valid rates");
    let mut output = Vec::new();
    down.process(&vec![0i16; 48_000], &mut output);
    down.flush(&mut output);
    assert_eq!(output.len(), 16_000);

    // Nonsense parameters are an error, not a panic.
    assert!(Resampler::new(0, 48_000, 1).is_err());
    assert!(Resampler::new(44_100, 48_000, 0).is_err());
}

// --- denoiser ---------------------------------------------------------------------------

#[test]
fn rnnoise_reduces_white_noise_energy() {
    let mut noise = Noise(99);
    let chain_config = |denoise| ChainConfig {
        denoise,
        gate: None,
        input_volume_percent: 100.0,
        stereo: false,
    };
    let mut with_rnnoise = CaptureChain::new(chain_config(Denoiser::Rnnoise));
    let mut without = CaptureChain::new(chain_config(Denoiser::None));

    // RNNoise is a recurrent network: how fast and how far it pulls noise down depends on
    // the signal, so the test asserts a floor that held for every level and seed tried
    // (3 dB over seconds 3 and 4; typically it is 10 to 30 dB by then).
    let (mut energy_in, mut energy_denoised, mut energy_plain) = (0.0f64, 0.0f64, 0.0f64);
    for index in 0..400 {
        let input = Frame::mono(to_i16(&noise.samples(0.02, FRAME_LEN)));
        let mut denoised = input.clone();
        let mut plain = input.clone();
        let output = with_rnnoise.process(&mut denoised);
        without.process(&mut plain);
        assert!(output.gate_open, "no gate configured means always open");
        assert_eq!(denoised.samples.len(), FRAME_LEN);
        assert_eq!(plain, input, "Denoiser::None leaves the frame untouched");
        assert_close(output.rms, denoised.rms(), 1e-6);
        if index >= 200 {
            energy_in += f64::from(input.rms()).powi(2);
            energy_denoised += f64::from(denoised.rms()).powi(2);
            energy_plain += f64::from(plain.rms()).powi(2);
        }
    }
    assert_eq!(energy_plain, energy_in);
    assert!(
        energy_denoised < energy_in * 0.5,
        "white noise should lose at least 3 dB, kept {:.1} %",
        100.0 * energy_denoised / energy_in
    );
}

// --- chain ------------------------------------------------------------------------------

#[test]
fn chain_applies_input_volume_after_gate() {
    let config = |input_volume_percent| ChainConfig {
        denoise: Denoiser::None,
        gate: Some(manual_gate(0.02)),
        input_volume_percent,
        stereo: false,
    };
    let run = |chain: &mut CaptureChain, peak: f32| {
        let mut last = None;
        let mut frame = Frame::silence(1);
        for index in 0..30 {
            frame = Frame::mono(to_i16(&sine(440.0, peak, index * FRAME_LEN, FRAME_LEN)));
            last = Some(chain.process(&mut frame));
        }
        (last.expect("at least one frame"), frame)
    };

    // RMS 0.014 at 200 %: boosted first it would be 0.056 and open the 0.02 gate. The gate
    // sees the unboosted signal and stays shut.
    let mut chain = CaptureChain::new(config(200.0));
    let (output, frame) = run(&mut chain, 0.02);
    assert!(!output.gate_open);
    assert_eq!(output.rms, 0.0);
    assert!(frame.samples.iter().all(|&s| s == 0));

    // RMS 0.07 at 50 %: attenuated first it would be about 0.009 and never open the gate. It
    // opens, and the volume is applied to what the gate lets through.
    let mut chain = CaptureChain::new(config(50.0));
    let (output, frame) = run(&mut chain, 0.1);
    assert!(output.gate_open);
    assert_close(output.rms, 0.1 / 2f32.sqrt() * 0.125, 3e-4);
    assert_close(frame.rms(), output.rms, 1e-6);

    // Above unity the soft clip bounds the result: a 0.9-peak tone at 200 % stays below
    // full scale instead of wrapping around.
    let mut chain = CaptureChain::new(config(200.0));
    let (output, frame) = run(&mut chain, 0.9);
    assert!(output.gate_open);
    let peak = frame
        .samples
        .iter()
        .map(|s| s.unsigned_abs())
        .max()
        .unwrap_or(0);
    assert!(peak > 29_000, "boosted into the knee, peak {peak}");
    assert!(output.rms > 0.7);

    // Changing only the volume keeps the gate's state (no re-closing mid-sentence).
    // (Two frames: the first still carries the 10 ms of lookahead from before the change.)
    chain.set_config(config(100.0));
    let mut frame = Frame::mono(to_i16(&sine(440.0, 0.5, 30 * FRAME_LEN, FRAME_LEN)));
    assert!(chain.process(&mut frame).gate_open);
    let mut frame = Frame::mono(to_i16(&sine(440.0, 0.5, 31 * FRAME_LEN, FRAME_LEN)));
    let output = chain.process(&mut frame);
    assert!(output.gate_open);
    assert_close(output.rms, 0.5 * 0.5f32.sqrt(), 0.01);
}

/// Doubles every sample: a stand-in for the application's gain control.
#[derive(Debug)]
struct Double;

impl CaptureProcessor for Double {
    fn process(&mut self, samples: &mut [i16], _channels: u8) {
        for sample in samples {
            *sample = sample.saturating_mul(2);
        }
    }
}

#[test]
fn chain_runs_the_processor_first_and_keeps_it_across_settings() {
    let config = |input_volume_percent| ChainConfig {
        denoise: Denoiser::None,
        gate: Some(manual_gate(0.02)),
        input_volume_percent,
        stereo: false,
    };
    let run = |chain: &mut CaptureChain, from: usize| {
        let mut last = None;
        for index in from..from + 30 {
            let mut frame = Frame::mono(to_i16(&sine(440.0, 0.02, index * FRAME_LEN, FRAME_LEN)));
            last = Some(chain.process(&mut frame));
        }
        last.expect("at least one frame")
    };
    // RMS 0.014, under the 0.02 gate: shut. Doubled before the gate (0.028), it opens.
    let mut chain = CaptureChain::new(config(100.0));
    assert!(!run(&mut chain, 0).gate_open);
    chain.set_processor(Some(Box::new(Double)));
    let output = run(&mut chain, 30);
    assert!(output.gate_open);
    assert_close(output.rms, 0.028, 1e-3);
    // A settings change keeps the processor; taking it away restores the plain chain.
    chain.set_config(config(50.0));
    assert_close(run(&mut chain, 60).rms, 0.028 * 0.125, 2e-4);
    chain.set_processor(None);
    chain.set_config(config(100.0));
    // (The gate, open now, holds on to the quieter signal: its close threshold is lower.)
    assert_close(run(&mut chain, 90).rms, 0.014, 1e-3);
}

#[test]
fn chain_never_gates_stereo_capture() {
    // Facts §3: the gate is active only for mono capture. A stereo chain passes a quiet
    // signal that a mono chain with the same gate would silence.
    let mut chain = CaptureChain::new(ChainConfig {
        denoise: Denoiser::None,
        gate: Some(manual_gate(0.02)),
        input_volume_percent: 100.0,
        stereo: true,
    });
    let quiet: Vec<i16> = to_i16(&sine(440.0, 0.01, 0, FRAME_LEN))
        .into_iter()
        .flat_map(|s| [s, s])
        .collect();
    let mut frame = Frame::stereo(quiet.clone());
    let output = chain.process(&mut frame);
    assert!(output.gate_open);
    assert_eq!(frame.samples, quiet);
    assert_eq!(frame.channels, 2);

    // A frame of an unexpected shape (server or device oddity) is processed, not a panic.
    let mut odd = Frame {
        samples: vec![100; 7],
        channels: 2,
    };
    chain.process(&mut odd);
    let mut empty = Frame {
        samples: Vec::new(),
        channels: 0,
    };
    assert_eq!(chain.process(&mut empty).rms, 0.0);
}

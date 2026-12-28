//! Engine tests on the `NullHost` (Voice spec §6 "Devices"): a virtual clock, no sound card.
//!
//! The pattern throughout: `control.advance(10 ms)` runs the device callbacks for 10 ms of
//! device time, `engine.sync()` waits until the engine's worker thread has caught up with
//! them.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::f32::consts::TAU;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use bytes::Bytes;
use flaxative_audio::{
    AudioEngine, ChainConfig, Chime, Denoiser, Direction, EngineEvent, FRAME_LEN, Frame,
    GateConfig, GateLevel, GateMode, NullConfig, NullControl, NullHost, SAMPLE_RATE, SourceId,
    StreamOutput, StreamOutputChange, level,
};

// ---------------------------------------------------------------------------
// A global allocator that counts the allocations of the threads that ask for it.
// ---------------------------------------------------------------------------

struct CountingAllocator;

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

fn note_allocation() {
    // `try_with`: the allocator also runs while a thread's locals are being torn down.
    let _ = COUNTING.try_with(|counting| {
        if counting.get() {
            let _ = ALLOCATIONS.try_with(|count| count.set(count.get() + 1));
        }
    });
}

// SAFETY: every call is forwarded unchanged to the system allocator; the counting touches
// only `Cell`s in const-initialised thread locals, which never allocate.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note_allocation();
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note_allocation();
        // SAFETY: the caller upholds `GlobalAlloc::alloc_zeroed`'s contract.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note_allocation();
        // SAFETY: the caller upholds `GlobalAlloc::realloc`'s contract.
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller upholds `GlobalAlloc::dealloc`'s contract.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

/// Number of heap allocations this thread makes while running `f`.
fn allocations_during(f: impl FnOnce()) -> usize {
    ALLOCATIONS.with(|count| count.set(0));
    COUNTING.with(|counting| counting.set(true));
    f();
    COUNTING.with(|counting| counting.set(false));
    ALLOCATIONS.with(Cell::get)
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

const TEN_MS: Duration = Duration::from_millis(10);
const WAIT: Duration = Duration::from_secs(10);

/// A chain that leaves the signal alone, so tests can compare input and output.
fn passthrough() -> ChainConfig {
    ChainConfig {
        denoise: Denoiser::None,
        gate: None,
        input_volume_percent: 100.0,
        stereo: false,
    }
}

/// `len` samples of a sine at `rate` Hz sampling, starting `phase` samples in.
fn sine(freq: f32, peak: f32, rate: u32, phase: usize, len: usize) -> Vec<i16> {
    (phase..phase + len)
        .map(|n| (peak * 32_767.0 * (TAU * freq * n as f32 / rate as f32).sin()) as i16)
        .collect()
}

/// A stereo 10 ms frame of a sine, continuous over consecutive `index` values.
fn sine_frame(freq: f32, peak: f32, index: usize) -> Frame {
    let mono = sine(freq, peak, SAMPLE_RATE, index * FRAME_LEN, FRAME_LEN);
    Frame::stereo(mono.iter().flat_map(|&s| [s, s]).collect())
}

struct Rig {
    engine: AudioEngine,
    control: NullControl,
    events: Receiver<EngineEvent>,
}

fn rig_with(config: NullConfig) -> Rig {
    let (host, control) = NullHost::with_config(config);
    let (tx, events) = mpsc::channel();
    let engine = AudioEngine::start(Arc::new(host), tx);
    Rig {
        engine,
        control,
        events,
    }
}

fn rig() -> Rig {
    rig_with(NullConfig::default())
}

impl Rig {
    /// Run `ms` milliseconds of device time in 10 ms periods, letting the engine catch up
    /// after each.
    fn run(&self, ms: u64) {
        for _ in 0..ms / 10 {
            self.control.advance(TEN_MS);
            self.engine.sync();
        }
    }

    /// Wait for the first event `pick` accepts, skipping the others.
    fn wait_for<T>(&self, mut pick: impl FnMut(EngineEvent) -> Option<T>) -> T {
        loop {
            let event = self
                .events
                .recv_timeout(WAIT)
                .expect("the engine should have reported the awaited event");
            if let Some(found) = pick(event) {
                return found;
            }
        }
    }

    /// Every event reported so far.
    fn drain_events(&self) -> Vec<EngineEvent> {
        self.events.try_iter().collect()
    }
}

fn drain(frames: &Receiver<Frame>) -> Vec<Frame> {
    frames.try_iter().collect()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn engine_reports_the_devices_at_start() {
    let rig = rig();
    let devices = rig.wait_for(|event| match event {
        EngineEvent::Devices(devices) => Some(devices),
        _ => None,
    });
    assert_eq!(devices, rig.engine.devices().unwrap());
    assert_eq!(devices.inputs.iter().filter(|d| d.is_default).count(), 1);
    assert_eq!(devices.outputs.iter().filter(|d| d.is_default).count(), 1);
    assert!(
        devices.inputs.len() >= 2,
        "a default and a second microphone"
    );
}

#[test]
fn capture_delivers_10ms_frames_through_chain() {
    let rig = rig();
    let frames = rig.engine.start_capture(ChainConfig {
        input_volume_percent: 50.0,
        ..passthrough()
    });
    rig.engine.sync();

    // 100 ms of a quarter-scale 440 Hz tone, delivered by the device in 10 ms periods.
    rig.control
        .feed_input(&sine(440.0, 0.25, SAMPLE_RATE, 0, 4_800));
    rig.run(100);

    let captured = drain(&frames);
    assert_eq!(captured.len(), 10, "100 ms of input is ten 10 ms frames");
    for frame in &captured {
        assert_eq!(frame.channels, 1);
        assert_eq!(frame.samples.len(), FRAME_LEN);
    }
    // The chain ran: 50 % leaves one eighth of the input signal.
    let all: Vec<i16> = captured.iter().flat_map(|f| f.samples.clone()).collect();
    let expected = 0.25 / 2f32.sqrt() * 0.125;
    assert!(
        (level::rms(&all) - expected).abs() < 0.005,
        "rms {} should be about {expected}",
        level::rms(&all)
    );

    // The level meter reports at most 20 times a second: 100 ms is two reports.
    let levels: Vec<(f32, bool)> = rig
        .drain_events()
        .into_iter()
        .filter_map(|event| match event {
            EngineEvent::LocalLevel { rms, gate_open, .. } => Some((rms, gate_open)),
            _ => None,
        })
        .collect();
    assert_eq!(levels.len(), 2);
    assert!(
        levels
            .iter()
            .all(|&(rms, open)| open && (rms - expected).abs() < 0.01)
    );

    // A new chain configuration applies to the frames that follow.
    rig.engine.set_chain_config(passthrough());
    rig.control
        .feed_input(&sine(440.0, 0.25, SAMPLE_RATE, 0, 4_800));
    rig.run(100);
    let all: Vec<i16> = drain(&frames)
        .iter()
        .flat_map(|f| f.samples.clone())
        .collect();
    assert!((level::rms(&all) - 0.25 / 2f32.sqrt()).abs() < 0.005);

    // After `stop_capture` the stream ends and the device is released.
    rig.engine.stop_capture();
    rig.engine.sync();
    assert!(!rig.control.is_open(Direction::Input));
    rig.run(20);
    assert!(frames.try_recv().is_err());
}

#[test]
fn capture_resamples_and_downmixes_the_device_format() {
    // A 44.1 kHz stereo microphone still yields 48 kHz mono frames of the same duration.
    let rig = rig_with(NullConfig {
        input_rate: 44_100,
        input_channels: 2,
        ..NullConfig::default()
    });
    let frames = rig.engine.start_capture(passthrough());
    rig.engine.sync();

    rig.control
        .feed_input(&sine(440.0, 0.25, 44_100, 0, 44_100));
    rig.run(1_000);

    let captured = drain(&frames);
    // The resampler holds back up to a chunk and the filter needs a moment to start.
    assert!(
        (97..=100).contains(&captured.len()),
        "one second of input is about a hundred frames, got {}",
        captured.len()
    );
    assert!(
        captured
            .iter()
            .all(|f| f.channels == 1 && f.samples.len() == FRAME_LEN)
    );
    let settled: Vec<i16> = captured[10..90]
        .iter()
        .flat_map(|f| f.samples.clone())
        .collect();
    assert!((level::rms(&settled) - 0.25 / 2f32.sqrt()).abs() < 0.01);
}

#[test]
fn unplugging_input_falls_back_to_default_and_reports_device_lost() {
    let rig = rig();
    let devices = rig.engine.devices().unwrap();
    let headset = devices
        .inputs
        .iter()
        .find(|device| !device.is_default)
        .expect("the null host has a second microphone")
        .clone();
    let default = devices
        .inputs
        .iter()
        .find(|d| d.is_default)
        .unwrap()
        .clone();

    rig.engine.set_input_device(Some(&headset.id));
    let frames = rig.engine.start_capture(passthrough());
    rig.engine.sync();
    assert_eq!(
        rig.control.open_device(Direction::Input),
        Some(headset.id.clone())
    );
    rig.control
        .feed_input(&sine(440.0, 0.25, SAMPLE_RATE, 0, 480));
    rig.run(10);
    assert_eq!(drain(&frames).len(), 1);
    rig.drain_events();

    // The headset is pulled out mid-call.
    rig.control.unplug_input();
    rig.engine.sync();

    let events = rig.drain_events();
    assert!(
        events.contains(&EngineEvent::DeviceLost { input: true }),
        "expected DeviceLost {{ input: true }} in {events:?}"
    );
    // The new device list no longer has the headset.
    let listed = events
        .iter()
        .rev()
        .find_map(|event| match event {
            EngineEvent::Devices(devices) => Some(devices.clone()),
            _ => None,
        })
        .expect("a device loss is followed by the new device list");
    assert!(listed.inputs.iter().all(|device| device.id != headset.id));
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, EngineEvent::Error(_)))
    );

    // Capture restarted on the default microphone, and the same receiver keeps delivering:
    // the call goes on.
    assert_eq!(
        rig.control.open_device(Direction::Input),
        Some(default.id.clone())
    );
    rig.control
        .feed_input(&sine(440.0, 0.25, SAMPLE_RATE, 0, 960));
    rig.run(20);
    let after = drain(&frames);
    assert_eq!(after.len(), 2);
    assert!(after.iter().all(|frame| frame.rms() > 0.1));
}

#[test]
fn unplugging_output_falls_back_to_default_and_keeps_playing() {
    let rig = rig();
    let devices = rig.engine.devices().unwrap();
    let headset = devices
        .outputs
        .iter()
        .find(|d| !d.is_default)
        .unwrap()
        .clone();
    let default = devices
        .outputs
        .iter()
        .find(|d| d.is_default)
        .unwrap()
        .clone();

    rig.engine.set_output_device(Some(&headset.id));
    rig.engine.push_remote("alice", sine_frame(440.0, 0.25, 0));
    rig.engine.sync();
    assert_eq!(
        rig.control.open_device(Direction::Output),
        Some(headset.id.clone())
    );
    rig.drain_events();

    rig.control.unplug_output();
    rig.engine.sync();
    assert!(
        rig.drain_events()
            .contains(&EngineEvent::DeviceLost { input: false })
    );
    assert_eq!(
        rig.control.open_device(Direction::Output),
        Some(default.id.clone())
    );

    rig.control.take_output();
    for index in 0..20 {
        rig.engine
            .push_remote("alice", sine_frame(440.0, 0.25, index));
        rig.run(10);
    }
    assert!(level::rms(&rig.control.take_output()) > 0.1);
}

#[test]
fn losing_every_input_device_reports_an_error_and_recovers_when_one_returns() {
    let rig = rig();
    let frames = rig.engine.start_capture(passthrough());
    rig.engine.sync();
    rig.drain_events();

    // Both microphones go away: first the default one, which capture was following…
    rig.control.unplug_input();
    rig.engine.sync();
    let events = rig.drain_events();
    assert!(events.contains(&EngineEvent::DeviceLost { input: true }));
    assert!(!events.iter().any(|e| matches!(e, EngineEvent::Error(_))));
    assert!(
        rig.control.is_open(Direction::Input),
        "the headset took over"
    );
    // …then the headset that became the default.
    rig.control.unplug_input();
    rig.engine.sync();
    let events = rig.drain_events();
    assert!(events.contains(&EngineEvent::DeviceLost { input: true }));
    assert!(
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::Error(_)))
    );
    assert!(!rig.control.is_open(Direction::Input));

    // A microphone is plugged in: capture resumes on the same receiver.
    rig.control
        .plug(Direction::Input, "usb-mic", "USB microphone");
    rig.engine.sync();
    assert_eq!(
        rig.control.open_device(Direction::Input).as_deref(),
        Some("usb-mic")
    );
    rig.control
        .feed_input(&sine(440.0, 0.25, SAMPLE_RATE, 0, 480));
    rig.run(10);
    assert_eq!(drain(&frames).len(), 1);
}

#[test]
fn a_device_that_dies_on_every_open_is_not_reopened_forever() {
    let rig = rig();
    let frames = rig.engine.start_capture(passthrough());
    rig.engine.sync();
    rig.drain_events();

    // The microphone's stream dies right after each open, before any audio, while the
    // device stays listed. Twice the engine reopens it; the third time it stops trying.
    for attempt in 1..=3 {
        assert!(rig.control.is_open(Direction::Input), "attempt {attempt}");
        rig.control.fail_stream(Direction::Input);
        rig.engine.sync();
    }
    assert!(!rig.control.is_open(Direction::Input));
    let events = rig.drain_events();
    let lost = events
        .iter()
        .filter(|event| **event == EngineEvent::DeviceLost { input: true })
        .count();
    assert_eq!(lost, 3);
    assert!(events.iter().any(|e| matches!(e, EngineEvent::Error(_))));

    // Choosing a device again (or any change of the devices) is a fresh start.
    rig.engine.set_input_device(None);
    rig.engine.sync();
    assert!(rig.control.is_open(Direction::Input));

    // A stream that worked for a while does not count towards giving up.
    for _ in 0..5 {
        rig.control
            .feed_input(&sine(440.0, 0.25, SAMPLE_RATE, 0, 480));
        rig.run(10);
        rig.control.fail_stream(Direction::Input);
        rig.engine.sync();
        assert!(rig.control.is_open(Direction::Input));
    }
    assert_eq!(drain(&frames).len(), 5);
}

#[test]
fn a_new_default_device_takes_over_streams_that_follow_the_default() {
    let rig = rig();
    let devices = rig.engine.devices().unwrap();
    let headset_mic = devices.inputs.iter().find(|d| !d.is_default).unwrap();
    let headset = devices.outputs.iter().find(|d| !d.is_default).unwrap();
    let speakers = devices.outputs.iter().find(|d| d.is_default).unwrap();

    // The microphone follows the default; the loudspeaker was chosen by the user.
    rig.engine.set_output_device(Some(&speakers.id));
    let frames = rig.engine.start_capture(passthrough());
    rig.engine.push_remote("alice", sine_frame(440.0, 0.25, 0));
    rig.engine.sync();
    rig.drain_events();

    rig.control.set_default(Direction::Input, &headset_mic.id);
    rig.control.set_default(Direction::Output, &headset.id);
    rig.engine.sync();

    assert_eq!(
        rig.control.open_device(Direction::Input).as_ref(),
        Some(&headset_mic.id),
        "capture restarts on the new default"
    );
    assert_eq!(
        rig.control.open_device(Direction::Output).as_ref(),
        Some(&speakers.id),
        "a chosen device is kept"
    );
    // Nothing was lost; the settings just get the new lists.
    let events = rig.drain_events();
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, EngineEvent::DeviceLost { .. }))
    );
    let listed = events
        .iter()
        .rev()
        .find_map(|event| match event {
            EngineEvent::Devices(devices) => Some(devices.clone()),
            _ => None,
        })
        .expect("a default change is reported as a new device list");
    assert!(
        listed
            .inputs
            .iter()
            .any(|d| d.is_default && d.id == headset_mic.id)
    );

    rig.control
        .feed_input(&sine(440.0, 0.25, SAMPLE_RATE, 0, 480));
    rig.run(10);
    assert_eq!(drain(&frames).len(), 1);
}

#[test]
fn stereo_capture_delivers_two_channel_frames() {
    let rig = rig_with(NullConfig {
        input_channels: 2,
        ..NullConfig::default()
    });
    let frames = rig.engine.start_capture(passthrough());
    rig.engine.sync();
    rig.control
        .feed_input(&sine(440.0, 0.25, SAMPLE_RATE, 0, 960));
    rig.run(20);
    let mono = drain(&frames);
    assert_eq!(mono.len(), 2);
    assert!(
        mono.iter()
            .all(|f| f.channels == 1 && f.samples.len() == FRAME_LEN)
    );

    // "Stereo microphone" is switched on mid-capture: same receiver, wider frames.
    rig.engine.set_chain_config(ChainConfig {
        stereo: true,
        ..passthrough()
    });
    rig.engine.sync();
    rig.control
        .feed_input(&sine(440.0, 0.25, SAMPLE_RATE, 0, 960));
    rig.run(20);
    let stereo = drain(&frames);
    assert_eq!(stereo.len(), 2);
    for frame in &stereo {
        assert_eq!(frame.channels, 2);
        assert_eq!(frame.samples.len(), FRAME_LEN * 2);
        assert!(frame.samples.as_chunks::<2>().0.iter().all(|[l, r]| l == r));
        assert!(frame.rms() > 0.1);
    }
}

#[test]
fn remote_levels_reported_per_identity() {
    let rig = rig();
    rig.drain_events();

    // 200 ms of a loud Alice and a quiet Bob.
    for index in 0..20 {
        rig.engine
            .push_remote("alice", sine_frame(440.0, 0.5, index));
        rig.engine
            .push_remote("bob", sine_frame(330.0, 0.05, index));
        rig.run(10);
    }
    rig.run(100);

    let reports: Vec<Vec<(String, f32)>> = rig
        .drain_events()
        .into_iter()
        .filter_map(|event| match event {
            EngineEvent::RemoteLevels(levels) => Some(levels),
            _ => None,
        })
        .collect();
    // At most 20 reports a second: 300 ms of playback is at most 6 (plus the queue's start).
    assert!(
        (3..=7).contains(&reports.len()),
        "got {} reports",
        reports.len()
    );
    let peak = |identity: &str| {
        reports
            .iter()
            .flatten()
            .filter(|(who, _)| who == identity)
            .map(|(_, rms)| *rms)
            .fold(0.0f32, f32::max)
    };
    assert!(
        (peak("alice") - 0.5 / 2f32.sqrt()).abs() < 0.02,
        "alice {}",
        peak("alice")
    );
    assert!(
        (peak("bob") - 0.05 / 2f32.sqrt()).abs() < 0.005,
        "bob {}",
        peak("bob")
    );
    assert!(reports.iter().all(|levels| levels.len() == 2));
    // Once both have stopped talking their level falls to zero.
    assert!(reports.last().unwrap().iter().all(|(_, rms)| *rms == 0.0));

    // The audio itself reached the device, Alice at her gain.
    let played = rig.control.take_output();
    assert!(level::rms(&played) > 0.05);

    // A gain of zero silences a participant without hiding their level.
    rig.engine
        .set_gain(SourceId::Remote("alice".to_owned()), 0.0);
    rig.engine.remove_remote("bob");
    rig.run(100);
    rig.control.take_output();
    rig.drain_events();
    for index in 0..10 {
        rig.engine
            .push_remote("alice", sine_frame(440.0, 0.5, index));
        rig.run(10);
    }
    rig.run(50);
    assert!(rig.control.take_output().iter().all(|&s| s == 0));
    let reports: Vec<Vec<(String, f32)>> = rig
        .drain_events()
        .into_iter()
        .filter_map(|event| match event {
            EngineEvent::RemoteLevels(levels) => Some(levels),
            _ => None,
        })
        .collect();
    assert!(reports.iter().flatten().all(|(who, _)| who == "alice"));
    assert!(reports.iter().flatten().any(|(_, rms)| *rms > 0.3));

    // Removing the last participant sends one empty report and releases the device.
    rig.engine.remove_remote("alice");
    rig.engine.sync();
    assert!(
        rig.drain_events()
            .contains(&EngineEvent::RemoteLevels(Vec::new()))
    );
}

#[test]
fn playback_resamples_to_the_device_format() {
    // A 44.1 kHz mono loudspeaker.
    let rig = rig_with(NullConfig {
        output_rate: 44_100,
        output_channels: 1,
        ..NullConfig::default()
    });
    for index in 0..50 {
        rig.engine
            .push_remote("alice", sine_frame(440.0, 0.25, index));
        // The loudspeaker opens with the first frame, before the clock moves.
        rig.engine.sync();
        rig.run(10);
    }
    rig.run(100);
    let played = rig.control.take_output();
    // 600 ms of device time at 44.1 kHz mono.
    assert_eq!(played.len(), 26_460);
    let loud = played.iter().filter(|s| s.unsigned_abs() > 1_000).count();
    // 500 ms of tone: about 22050 samples, of which a sine spends ~92 % above 1000/8192.
    assert!((18_000..=22_500).contains(&loud), "{loud} loud samples");
}

#[test]
fn mic_test_loops_input_to_output() {
    let rig = rig();
    rig.engine.set_chain_config(passthrough());
    rig.engine.start_mic_test();
    rig.engine.sync();
    assert!(rig.control.is_open(Direction::Input));
    assert!(rig.control.is_open(Direction::Output));

    rig.control
        .feed_input(&sine(440.0, 0.25, SAMPLE_RATE, 0, 24_000));
    rig.run(600);

    let played = rig.control.take_output();
    assert_eq!(played.len(), 600 * 48 * 2, "600 ms of stereo output");
    // The microphone's tone comes out of both loudspeaker channels at its own level.
    let left: Vec<i16> = played.iter().step_by(2).copied().collect();
    let right: Vec<i16> = played.iter().skip(1).step_by(2).copied().collect();
    assert_eq!(left, right);
    let loud = left.iter().filter(|s| s.unsigned_abs() > 1_000).count();
    assert!(
        (21_000..=24_000).contains(&loud),
        "{loud} loud samples of ~22000"
    );
    // The input meter runs during the test.
    assert!(
        rig.drain_events()
            .iter()
            .any(|event| matches!(event, EngineEvent::LocalLevel { rms, .. } if *rms > 0.1))
    );

    // Stopping the test silences the loop and releases the microphone.
    rig.engine.stop_mic_test();
    rig.engine.sync();
    assert!(!rig.control.is_open(Direction::Input));
    rig.control
        .feed_input(&sine(440.0, 0.25, SAMPLE_RATE, 0, 4_800));
    rig.run(200);
    let tail = rig.control.take_output();
    assert!(tail[tail.len() / 2..].iter().all(|&s| s == 0));
}

/// The threshold of the gate in the mic-test tests: -40 dBFS RMS.
const TEST_THRESHOLD: f32 = 0.01;

/// A chain with no noise suppression and a manual gate at [`TEST_THRESHOLD`].
fn gated() -> ChainConfig {
    ChainConfig {
        gate: Some(GateConfig {
            mode: GateMode::Manual {
                threshold_rms: TEST_THRESHOLD,
            },
            ..GateConfig::default()
        }),
        ..passthrough()
    }
}

/// An 800 Hz tone of RMS `rms`: exactly two periods per 2.5 ms block of the gate, so every
/// block measures the tone's own RMS.
fn tone_at(rms: f32) -> Option<(f32, f32)> {
    Some((800.0, rms * 2f32.sqrt()))
}

/// The RMS of every 10 ms of `played` (48 kHz stereo).
fn chunk_levels(played: &[i16]) -> Vec<f32> {
    played.chunks(FRAME_LEN * 2).map(level::rms).collect()
}

/// The `LocalLevel` reports among `events`: (rms, gate open, gate level).
fn local_levels(events: Vec<EngineEvent>) -> Vec<(f32, bool, Option<GateLevel>)> {
    events
        .into_iter()
        .filter_map(|event| match event {
            EngineEvent::LocalLevel {
                rms,
                gate_open,
                gate,
            } => Some((rms, gate_open, gate)),
            _ => None,
        })
        .collect()
}

/// A rig running the mic test through [`gated`].
fn rig_for_test() -> Rig {
    let rig = rig();
    rig.engine.set_chain_config(gated());
    rig.engine.start_mic_test();
    rig.engine.sync();
    rig
}

/// Charles, 2026-11-27: "The mic test should only trigger when above the threshold". What
/// the loop plays back is what the call would send: nothing while the tone stays below the
/// gate's threshold, the tone once it is above.
#[test]
fn mic_test_loop_is_silent_below_the_threshold() {
    let rig = rig_for_test();
    rig.control.set_tone(tone_at(TEST_THRESHOLD * 0.9));
    rig.run(500);
    let below = chunk_levels(&rig.control.take_output());
    assert!(
        below.iter().all(|&rms| rms < 1e-4),
        "the loop played a tone below the threshold: {below:?}"
    );

    rig.control.set_tone(tone_at(TEST_THRESHOLD * 1.1));
    rig.run(500);
    let above = chunk_levels(&rig.control.take_output());
    let loud = above
        .iter()
        .filter(|&&rms| (rms - TEST_THRESHOLD * 1.1).abs() < 0.002)
        .count();
    assert!(loud >= 40, "the tone above the threshold plays: {above:?}");
}

/// The loop keeps a quieter tail open as long as the call does: the gate's 180 ms hold, the
/// same 10 ms frames in the loop as sent to the call.
#[test]
fn mic_test_loop_has_the_hangover_of_the_call() {
    // Loud (above the threshold) for 300 ms, then a quiet tone below 70 % of it for 600 ms.
    let quiet = TEST_THRESHOLD * 0.5;
    let in_quiet = |rms: f32| (rms - quiet).abs() < quiet * 0.2;

    let rig = rig();
    let frames = rig.engine.start_capture(gated());
    rig.engine.sync();
    rig.control.set_tone(tone_at(TEST_THRESHOLD * 2.0));
    rig.run(300);
    rig.control.set_tone(tone_at(quiet));
    rig.run(600);
    let sent: Vec<f32> = drain(&frames).iter().map(Frame::rms).collect();
    let sent_tail = sent.iter().filter(|&&rms| in_quiet(rms)).count();

    let rig = rig_for_test();
    rig.control.set_tone(tone_at(TEST_THRESHOLD * 2.0));
    rig.run(300);
    rig.control.set_tone(tone_at(quiet));
    rig.run(600);
    let played = chunk_levels(&rig.control.take_output());
    let played_tail = played.iter().filter(|&&rms| in_quiet(rms)).count();

    // 180 ms of hold, less the 10 ms the level average takes to fall.
    assert!(
        (15..=20).contains(&sent_tail),
        "the call's hangover: {sent_tail} frames of {sent:?}"
    );
    assert!(
        played_tail.abs_diff(sent_tail) <= 1,
        "the loop's hangover is {played_tail} frames, the call's {sent_tail}"
    );
    // And after it, silence in both.
    assert!(sent[sent.len() - 20..].iter().all(|&rms| rms < 1e-4));
    assert!(played[played.len() - 20..].iter().all(|&rms| rms < 1e-4));
}

/// The level reports carry what the gate compares (its input, before the input volume and
/// the gate itself) and the threshold it compares it with, so the meter can mark the
/// threshold: below it the level shows and the gate is closed, above it the gate is open.
#[test]
fn mic_test_reports_the_gate_level_and_threshold() {
    let rig = rig();
    rig.engine.set_chain_config(ChainConfig {
        // The input volume does not change what the gate sees.
        input_volume_percent: 50.0,
        ..gated()
    });
    rig.engine.start_mic_test();
    rig.engine.sync();

    rig.control.set_tone(tone_at(TEST_THRESHOLD * 0.9));
    rig.run(300);
    let below = local_levels(rig.drain_events());
    assert_eq!(below.len(), 6);
    for (_, open, gate) in &below[1..] {
        let gate = gate.expect("a gate level");
        assert!(!open);
        assert!((gate.threshold_rms - TEST_THRESHOLD).abs() < 1e-9);
        assert!(
            (gate.level_rms - TEST_THRESHOLD * 0.9).abs() < 2e-4,
            "the gate's input shows below the threshold: {gate:?}"
        );
        assert!(gate.level_rms < gate.threshold_rms);
    }

    rig.control.set_tone(tone_at(TEST_THRESHOLD * 1.1));
    rig.run(300);
    let above = local_levels(rig.drain_events());
    for (rms, open, gate) in &above[1..] {
        let gate = gate.expect("a gate level");
        assert!(open);
        assert!(gate.level_rms >= gate.threshold_rms, "{gate:?}");
        assert!((gate.level_rms - TEST_THRESHOLD * 1.1).abs() < 2e-4);
        // The gain after the gate is one eighth.
        assert!((rms - TEST_THRESHOLD * 1.1 * 0.125).abs() < 5e-4, "{rms}");
    }

    // Without a gate (push-to-talk) there is no threshold to show.
    rig.engine.set_chain_config(passthrough());
    rig.run(100);
    let ungated = local_levels(rig.drain_events());
    assert!(
        ungated
            .iter()
            .all(|(_, open, gate)| *open && gate.is_none())
    );
}

/// The automatic gate reports the threshold it follows the room with: three times its
/// noise floor, rising when the room gets louder.
#[test]
fn mic_test_reports_the_automatic_threshold() {
    let rig = rig();
    rig.engine.set_chain_config(ChainConfig {
        gate: Some(GateConfig::default()),
        ..passthrough()
    });
    rig.engine.start_mic_test();
    rig.engine.sync();

    let threshold_after = |rms: f32| {
        rig.control.set_tone(tone_at(rms));
        rig.run(2_500);
        let levels = local_levels(rig.drain_events());
        let (_, _, gate) = levels.last().copied().expect("levels");
        gate.expect("a gate level").threshold_rms
    };
    let quiet = threshold_after(0.001);
    let loud = threshold_after(0.004);
    // The floor is the steady tone, rounded down to half a decibel, times 1.5; the
    // threshold three times that.
    assert!((quiet / 0.001 - 4.5).abs() < 0.3, "{quiet}");
    assert!((loud / 0.004 - 4.5).abs() < 0.3, "{loud}");
}

/// #1353: during a call the microphone test keeps the microphone from the call: nothing of
/// it reaches the call's frames while the loop and the meter work; stopping the test gives
/// the call the microphone back. Either order of starting the two.
#[test]
fn mic_test_keeps_the_microphone_from_the_call() {
    for test_first in [false, true] {
        let rig = rig();
        let frames = if test_first {
            rig.engine.start_mic_test();
            rig.engine.start_capture(passthrough())
        } else {
            let frames = rig.engine.start_capture(passthrough());
            rig.engine.start_mic_test();
            frames
        };
        rig.engine.sync();
        rig.control.set_tone(Some((440.0, 0.25)));
        rig.run(500);

        assert!(
            drain(&frames).is_empty(),
            "the call got the test's audio (test first: {test_first})"
        );
        // The loop plays the test and the meter sees it.
        assert!(level::rms(&rig.control.take_output()) > 0.1);
        assert!(
            rig.drain_events()
                .iter()
                .any(|event| matches!(event, EngineEvent::LocalLevel { rms, .. } if *rms > 0.1))
        );

        // The test ends: the call has the microphone again, and the loop is quiet.
        rig.engine.stop_mic_test();
        rig.engine.sync();
        assert!(
            rig.control.is_open(Direction::Input),
            "the call still captures"
        );
        rig.run(500);
        let captured = drain(&frames);
        assert!(
            captured.len() > 40,
            "the call gets the microphone back, got {} frames",
            captured.len()
        );
        let tail: Vec<i16> = captured[captured.len() - 10..]
            .iter()
            .flat_map(|f| f.samples.clone())
            .collect();
        assert!(level::rms(&tail) > 0.1);
        let played = rig.control.take_output();
        assert!(played[played.len() / 2..].iter().all(|&s| s == 0));
    }
}

#[test]
fn callbacks_do_not_allocate() {
    // Everything at once: capture through the default chain, the mic test loop, and two
    // remote participants, on a device format that needs resampling both ways.
    let rig = rig_with(NullConfig {
        input_rate: 44_100,
        input_channels: 2,
        output_rate: 44_100,
        output_channels: 2,
    });
    let frames = rig.engine.start_capture(ChainConfig::default());
    rig.engine.start_mic_test();
    // A screen share's sound, a soundboard clip and a chime on a second loudspeaker (#933,
    // #1000).
    rig.engine
        .set_stream_output(StreamOutput::Device(Some(HEADSET.to_owned())));
    rig.engine
        .play_clip("long", Some(clip_sine(3.0, 0.25)), 1.0, 1)
        .unwrap();
    rig.engine.play_chime(Chime::UserJoin, 1.0).unwrap();
    rig.engine.sync();
    rig.control.set_tone(Some((440.0, 0.25)));

    let step = |index: usize| {
        rig.engine
            .push_remote("alice", sine_frame(440.0, 0.25, index));
        rig.engine
            .push_remote("bob", sine_frame(330.0, 0.25, index));
        rig.engine
            .push_stream("carol", sine_frame(550.0, 0.25, index));
        rig.engine.sync();
        let allocations = allocations_during(|| rig.control.advance(TEN_MS));
        rig.engine.sync();
        allocations
    };

    // Warm-up: streams open, buffers reach their working size.
    for index in 0..50 {
        step(index);
    }
    let allocations: usize = (50..250).map(step).sum();
    assert_eq!(
        allocations, 0,
        "the device callbacks allocated {allocations} times in 2 s"
    );

    // The callbacks did real work meanwhile, on both loudspeakers.
    assert!(level::rms(&rig.control.take_output_of(HEADSET)) > 0.05);
    assert!(level::rms(&rig.control.take_output()) > 0.05);
    // The microphone went to the test, not to the call (#1353); after the test, to the call.
    assert!(drain(&frames).is_empty());
    rig.engine.stop_mic_test();
    for index in 250..300 {
        step(index);
    }
    assert!(drain(&frames).len() > 40);

    // The counter itself works.
    assert!(allocations_during(|| drop(std::hint::black_box(vec![0u8; 64]))) > 0);
}

#[test]
fn dropping_the_engine_closes_the_streams() {
    let rig = rig();
    let frames = rig.engine.start_capture(passthrough());
    rig.engine.push_remote("alice", sine_frame(440.0, 0.25, 0));
    rig.engine.sync();
    assert!(rig.control.is_open(Direction::Input));
    assert!(rig.control.is_open(Direction::Output));

    let Rig {
        engine, control, ..
    } = rig;
    drop(engine);
    assert!(!control.is_open(Direction::Input));
    assert!(!control.is_open(Direction::Output));
    assert!(
        frames.recv().is_err(),
        "the capture stream ends with the engine"
    );
    // The clock can still run with nothing attached.
    control.advance(TEN_MS);
}

/// Level in dBFS of an RMS value (full scale = 1.0).
fn dbfs(rms: f64) -> f64 {
    20.0 * rms.log10()
}

/// RMS (full scale = 1.0) of the device channels `0..2` of interleaved `samples`.
fn front_rms(samples: &[i16], channels: usize) -> f64 {
    let front: Vec<i16> = samples
        .chunks_exact(channels)
        .flat_map(|frame| frame[..channels.min(2)].to_vec())
        .collect();
    f64::from(level::rms(&front))
}

/// Issue #587: a remote voice at a known level reaches the loudspeaker at that level, whatever
/// the device's rate and channels, from a mono or a stereo frame.
#[test]
fn playback_keeps_the_level_of_a_remote_voice() {
    // −12 dBFS RMS: a sine of peak 10^(−12/20)·√2.
    let peak = 10f32.powf(-12.0 / 20.0) * std::f32::consts::SQRT_2;
    for (rate, channels) in [
        (48_000, 2),
        (44_100, 2),
        (48_000, 6),
        (44_100, 6),
        (48_000, 1),
    ] {
        for stereo in [false, true] {
            let rig = rig_with(NullConfig {
                output_rate: rate,
                output_channels: channels,
                ..NullConfig::default()
            });
            for index in 0..100 {
                let mono = sine(1_000.0, peak, SAMPLE_RATE, index * FRAME_LEN, FRAME_LEN);
                let frame = if stereo {
                    Frame::stereo(mono.iter().flat_map(|&s| [s, s]).collect())
                } else {
                    Frame::mono(mono)
                };
                rig.engine.push_remote("alice", frame);
                rig.engine.sync();
                rig.run(10);
            }
            let played = rig.control.take_output();
            let channels = usize::from(channels);
            // The middle 500 ms: past the start-up delay, before the queue runs dry.
            let frames = played.len() / channels;
            let rate = rate as usize;
            let middle =
                &played[(frames / 2 - rate / 4) * channels..(frames / 2 + rate / 4) * channels];
            let level = dbfs(front_rms(middle, channels));
            eprintln!(
                "playback {rate} Hz × {channels} ch, {}: −12.00 → {level:.2} dBFS",
                if stereo { "stereo" } else { "mono" }
            );
            assert!(
                (level + 12.0).abs() <= 0.5,
                "{rate} Hz × {channels} ch, {} frame: {level:.2} dBFS for −12 dBFS",
                if stereo { "stereo" } else { "mono" }
            );
            if channels > 2 {
                let rest: Vec<i16> = middle
                    .chunks_exact(channels)
                    .flat_map(|frame| frame[2..].to_vec())
                    .collect();
                assert!(rest.iter().all(|&s| s == 0), "only the front pair plays");
            }
        }
    }
}

/// The real host hands the engine's `i16` to `f32` devices with cpal's conversion: full
/// scale stays full scale (issue #587).
#[test]
fn f32_devices_get_the_same_scale_as_i16_devices() {
    use cpal::Sample;
    assert_eq!(f32::from_sample(i16::MIN), -1.0);
    assert!((f32::from_sample(16_384_i16) - 0.5).abs() < 1e-6);
    assert!((f32::from_sample(i16::MAX) - 1.0).abs() < 1e-4);
}

/// #931: the participants' sources left the mixer only through `remove_remote`, which
/// nothing called, so every identity ever heard stayed in the mix for the rest of the run
/// and kept the loudspeaker open. Leaving the room takes them all out, microphones and
/// screen-share sound, and the loudspeaker closes once nothing else plays.
#[test]
fn removing_every_remote_source_releases_the_loudspeaker() {
    let rig = rig();
    for index in 0..10 {
        rig.engine
            .push_remote("alice", sine_frame(440.0, 0.25, index));
        rig.engine
            .push_stream("bob", sine_frame(330.0, 0.25, index));
        rig.engine.sync();
        rig.run(10);
    }
    assert!(rig.control.is_open(Direction::Output));
    rig.run(200);

    rig.engine.remove_all_remote();
    rig.engine.sync();
    assert!(
        rig.drain_events()
            .contains(&EngineEvent::RemoteLevels(Vec::new())),
        "nobody is speaking any more"
    );
    // The loudspeaker lingers for 2 s of real time, then closes.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while rig.control.is_open(Direction::Output) {
        assert!(
            std::time::Instant::now() < deadline,
            "the loudspeaker stays open for sources that left"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
        rig.engine.sync();
    }
}

// ---------------------------------------------------------------------------
// The screen-share sound on a loudspeaker of its own (#933)
// ---------------------------------------------------------------------------

/// The `NullHost`'s devices: the default loudspeaker and a headset.
const SPEAKERS: &str = "null-output";
const HEADSET: &str = "null-output-headset";

impl Rig {
    /// 10 ms of a voice for alice (a 440 Hz sine at 0.1) and of bob's screen share (330 Hz
    /// at 0.4), `count` times, the devices running in between.
    fn play_voice_and_stream(&self, from: usize, count: usize) {
        for index in from..from + count {
            self.engine
                .push_remote("alice", sine_frame(440.0, 0.1, index));
            self.engine
                .push_stream("bob", sine_frame(330.0, 0.4, index));
            self.engine.sync();
            self.run(10);
        }
    }

    fn stream_changes(&self) -> Vec<(StreamOutputChange, String)> {
        self.drain_events()
            .into_iter()
            .filter_map(|event| match event {
                EngineEvent::StreamOutput { change, name } => Some((change, name)),
                _ => None,
            })
            .collect()
    }
}

/// The RMS of a loudspeaker's last `ms` milliseconds (stereo, 48 kHz).
fn tail_rms(played: &[i16], ms: usize) -> f32 {
    let len = (ms * 96).min(played.len());
    level::rms(&played[played.len() - len..])
}

/// The RMS of alice's voice and bob's stream played together: √((0.1² + 0.4²) / 2).
const BOTH_RMS: f32 = 0.2915;

/// A sine at peak `peak` has an RMS of `peak / √2`.
fn near(rms: f32, peak: f32) -> bool {
    (rms - peak / std::f32::consts::SQRT_2).abs() < 0.03
}

#[test]
fn without_a_stream_output_device_everything_plays_on_one_loudspeaker() {
    let rig = rig();
    rig.play_voice_and_stream(0, 40);
    assert_eq!(rig.control.open_devices(Direction::Output), [SPEAKERS]);
    let played = rig.control.take_output_of(SPEAKERS);
    // Both sines, summed.
    assert!((tail_rms(&played, 200) - BOTH_RMS).abs() < 0.02);
    assert!(rig.stream_changes().is_empty());
}

#[test]
fn the_stream_sound_plays_on_its_own_loudspeaker_and_the_voices_do_not() {
    let rig = rig();
    rig.engine
        .set_stream_output(StreamOutput::Device(Some(HEADSET.to_owned())));
    rig.engine.sync();
    // Nothing to play yet: nothing is opened.
    assert!(rig.control.open_devices(Direction::Output).is_empty());

    rig.play_voice_and_stream(0, 40);
    let mut open = rig.control.open_devices(Direction::Output);
    open.sort();
    assert_eq!(open, [SPEAKERS, HEADSET]);
    assert!(near(
        tail_rms(&rig.control.take_output_of(SPEAKERS), 200),
        0.1
    ));
    assert!(near(
        tail_rms(&rig.control.take_output_of(HEADSET), 200),
        0.4
    ));
    assert_eq!(
        rig.stream_changes(),
        [(StreamOutputChange::Opened, HEADSET.to_owned())]
    );

    // The stream's volume (and its mute, deafen and the output volume, which reach the
    // engine as this gain) applies there.
    rig.engine.set_gain(SourceId::Stream("bob".into()), 0.5);
    rig.play_voice_and_stream(40, 30);
    assert!(near(
        tail_rms(&rig.control.take_output_of(HEADSET), 200),
        0.2
    ));
    rig.engine.set_gain(SourceId::Stream("bob".into()), 0.0);
    rig.play_voice_and_stream(70, 30);
    assert!(tail_rms(&rig.control.take_output_of(HEADSET), 200) < 0.001);
    assert!(near(
        tail_rms(&rig.control.take_output_of(SPEAKERS), 200),
        0.1
    ));
}

#[test]
fn only_a_stream_sound_opens_only_its_own_loudspeaker() {
    let rig = rig();
    rig.engine
        .set_stream_output(StreamOutput::Device(Some(HEADSET.to_owned())));
    for index in 0..30 {
        rig.engine.push_stream("bob", sine_frame(330.0, 0.4, index));
        rig.engine.sync();
        rig.run(10);
    }
    assert_eq!(rig.control.open_devices(Direction::Output), [HEADSET]);
}

#[test]
fn the_stream_output_device_changes_during_a_call() {
    let rig = rig();
    rig.engine
        .set_stream_output(StreamOutput::Device(Some(HEADSET.to_owned())));
    rig.play_voice_and_stream(0, 30);
    rig.stream_changes();

    // Back to "same as output device": one loudspeaker with both.
    rig.engine.set_stream_output(StreamOutput::SameAsOutput);
    rig.control.take_output_of(SPEAKERS);
    rig.play_voice_and_stream(30, 30);
    assert_eq!(rig.control.open_devices(Direction::Output), [SPEAKERS]);
    assert!(tail_rms(&rig.control.take_output_of(SPEAKERS), 200) > BOTH_RMS - 0.01);
    assert_eq!(
        rig.stream_changes(),
        [(StreamOutputChange::Closed, HEADSET.to_owned())]
    );

    // And to the headset again, the voices staying where they are.
    rig.engine
        .set_stream_output(StreamOutput::Device(Some(HEADSET.to_owned())));
    rig.play_voice_and_stream(60, 30);
    assert!(near(
        tail_rms(&rig.control.take_output_of(SPEAKERS), 200),
        0.1
    ));
    assert!(near(
        tail_rms(&rig.control.take_output_of(HEADSET), 200),
        0.4
    ));
}

#[test]
fn a_lost_stream_output_device_falls_back_to_the_output_and_returns_when_plugged_in() {
    let rig = rig();
    rig.engine
        .set_stream_output(StreamOutput::Device(Some(HEADSET.to_owned())));
    rig.play_voice_and_stream(0, 30);
    rig.stream_changes();

    rig.control.unplug(Direction::Output, HEADSET);
    rig.engine.sync();
    rig.control.take_output_of(SPEAKERS);
    rig.play_voice_and_stream(30, 30);
    assert_eq!(rig.control.open_devices(Direction::Output), [SPEAKERS]);
    // The stream plays on with the voices.
    assert!(tail_rms(&rig.control.take_output_of(SPEAKERS), 200) > BOTH_RMS - 0.01);
    let changes = rig.stream_changes();
    assert_eq!(changes[0], (StreamOutputChange::Lost, HEADSET.to_owned()));
    // The device is gone: trying it again after the devices changed fails, and says so.
    assert!(
        changes[1..]
            .iter()
            .all(|(change, _)| *change == StreamOutputChange::OpenFailed),
        "{changes:?}"
    );

    // Plugged in again: the stream sound goes back to it.
    rig.control.plug(Direction::Output, HEADSET, "Null headset");
    rig.engine.sync();
    rig.play_voice_and_stream(60, 30);
    assert!(near(
        tail_rms(&rig.control.take_output_of(HEADSET), 200),
        0.4
    ));
    assert!(near(
        tail_rms(&rig.control.take_output_of(SPEAKERS), 200),
        0.1
    ));
    assert_eq!(
        rig.stream_changes(),
        [(StreamOutputChange::Opened, HEADSET.to_owned())]
    );
}

#[test]
fn a_stream_output_device_that_cannot_be_opened_plays_on_the_output() {
    let rig = rig();
    rig.engine
        .set_stream_output(StreamOutput::Device(Some("unplugged-dac".to_owned())));
    rig.play_voice_and_stream(0, 30);
    assert_eq!(rig.control.open_devices(Direction::Output), [SPEAKERS]);
    assert!(tail_rms(&rig.control.take_output_of(SPEAKERS), 200) > BOTH_RMS - 0.01);
    // Tried once, not on every tick.
    assert_eq!(
        rig.stream_changes(),
        [(StreamOutputChange::OpenFailed, "unplugged-dac".to_owned())]
    );
}

#[test]
fn leaving_the_room_takes_the_stream_sound_off_its_loudspeaker() {
    let rig = rig();
    rig.engine
        .set_stream_output(StreamOutput::Device(Some(HEADSET.to_owned())));
    rig.play_voice_and_stream(0, 30);
    rig.engine.remove_all_remote();
    rig.engine.sync();
    rig.control.take_output_of(HEADSET);
    rig.run(100);
    // What the ring held plays out; then silence.
    assert!(tail_rms(&rig.control.take_output_of(HEADSET), 50) < 0.001);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !rig.control.open_devices(Direction::Output).is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "the loudspeakers stay open for sources that left"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
        rig.engine.sync();
    }
    assert!(
        rig.stream_changes()
            .contains(&(StreamOutputChange::Closed, HEADSET.to_owned()))
    );
}

// ---------------------------------------------------------------------------
// Every sound but the voices on that loudspeaker (#1000)
// ---------------------------------------------------------------------------

/// A 48 kHz mono 16-bit WAV file of a 330 Hz sine, `seconds` long, at `peak`.
fn clip_sine(seconds: f32, peak: f32) -> Bytes {
    let pcm: Vec<u8> = sine(
        330.0,
        peak,
        SAMPLE_RATE,
        0,
        (SAMPLE_RATE as f32 * seconds) as usize,
    )
    .iter()
    .flat_map(|sample| sample.to_le_bytes())
    .collect();
    let mut file = Vec::with_capacity(44 + pcm.len());
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
    file.extend_from_slice(b"WAVEfmt ");
    file.extend_from_slice(&16u32.to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    file.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    file.extend_from_slice(&2u16.to_le_bytes());
    file.extend_from_slice(&16u16.to_le_bytes());
    file.extend_from_slice(b"data");
    file.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    file.extend_from_slice(&pcm);
    Bytes::from(file)
}

/// How many milliseconds of `played` (48 kHz stereo) are audible: 10 ms windows with an RMS
/// above 0.05, ten each.
fn audible_ms(played: &[i16]) -> usize {
    played
        .as_chunks::<960>()
        .0
        .iter()
        .filter(|window| level::rms(&window[..]) > 0.05)
        .count()
        * 10
}

/// A kind of sound the app plays, started on `rig`.
#[derive(Debug, Clone, Copy)]
enum Sound {
    Chime,
    Soundboard,
    Media,
    Stream,
}

impl Sound {
    const ALL: [Sound; 4] = [Sound::Chime, Sound::Soundboard, Sound::Media, Sound::Stream];

    /// Play 300 ms of it (a whole chime), the devices running.
    fn play(self, rig: &Rig) {
        match self {
            Sound::Chime => {
                rig.engine.play_chime(Chime::UserJoin, 1.0).unwrap();
                rig.engine.sync();
                rig.run(300);
            }
            Sound::Soundboard => {
                rig.engine
                    .play_clip("airhorn", Some(clip_sine(0.3, 0.4)), 1.0, 1)
                    .unwrap();
                rig.engine.sync();
                rig.run(300);
            }
            Sound::Media => {
                let media = rig.engine.open_media(1);
                let samples: Vec<i16> = (0..30)
                    .flat_map(|i| sine_frame(330.0, 0.4, i).samples)
                    .collect();
                assert!(media.push(&samples));
                rig.engine.sync();
                rig.run(300);
                assert!(
                    media.played() > Duration::from_millis(200),
                    "{:?}",
                    media.played()
                );
            }
            Sound::Stream => {
                for index in 0..30 {
                    rig.engine.push_stream("bob", sine_frame(330.0, 0.4, index));
                    rig.engine.sync();
                    rig.run(10);
                }
            }
        }
    }
}

#[test]
fn every_kind_of_sound_plays_on_the_sounds_output_device_alone() {
    for sound in Sound::ALL {
        let rig = rig();
        rig.engine
            .set_stream_output(StreamOutput::Device(Some(HEADSET.to_owned())));
        sound.play(&rig);
        // Only the sounds' loudspeaker opened, and it played the sound.
        assert_eq!(
            rig.control.open_devices(Direction::Output),
            [HEADSET],
            "{sound:?}"
        );
        assert!(
            level::rms(&rig.control.take_output_of(HEADSET)) > 0.02,
            "{sound:?}"
        );
        assert!(rig.control.take_output_of(SPEAKERS).is_empty(), "{sound:?}");
        assert_eq!(
            rig.stream_changes(),
            [(StreamOutputChange::Opened, HEADSET.to_owned())],
            "{sound:?}"
        );

        // "Same as output device": the one loudspeaker, as before.
        let rig = crate::rig();
        sound.play(&rig);
        assert_eq!(
            rig.control.open_devices(Direction::Output),
            [SPEAKERS],
            "{sound:?}"
        );
        assert!(
            level::rms(&rig.control.take_output_of(SPEAKERS)) > 0.02,
            "{sound:?}"
        );
        assert!(rig.stream_changes().is_empty(), "{sound:?}");
    }
}

#[test]
fn the_voices_stay_on_the_output_device_while_the_sounds_play_on_their_own() {
    let rig = rig();
    rig.engine
        .set_stream_output(StreamOutput::Device(Some(HEADSET.to_owned())));
    // A soundboard sound at half its volume (the soundboard volume reaches the engine as
    // the clip's gain), and a video at a quarter.
    rig.engine
        .play_clip("airhorn", Some(clip_sine(2.0, 0.4)), 0.5, 1)
        .unwrap();
    let media = rig.engine.open_media(1);
    media.set_gain(0.25);
    let samples: Vec<i16> = (0..100)
        .flat_map(|i| sine_frame(550.0, 0.4, i).samples)
        .collect();
    assert!(media.push(&samples));
    for index in 0..60 {
        rig.engine
            .push_remote("alice", sine_frame(440.0, 0.1, index));
        rig.engine.sync();
        rig.run(10);
    }
    let mut open = rig.control.open_devices(Direction::Output);
    open.sort();
    assert_eq!(open, [SPEAKERS, HEADSET]);
    // alice alone on the loudspeaker; the clip (0.2) and the video (0.1) on the headset.
    assert!(near(
        tail_rms(&rig.control.take_output_of(SPEAKERS), 200),
        0.1
    ));
    let both = ((0.2f32 * 0.2 + 0.1 * 0.1) / 2.0).sqrt();
    let headset = tail_rms(&rig.control.take_output_of(HEADSET), 200);
    assert!((headset - both).abs() < 0.02, "{headset} != {both}");

    // A gain of 0 (a deafen, an output volume of 0) silences it there too.
    rig.engine.set_gain(SourceId::Clip(1), 0.0);
    media.set_gain(0.0);
    for index in 60..90 {
        rig.engine
            .push_remote("alice", sine_frame(440.0, 0.1, index));
        rig.engine.sync();
        rig.run(10);
    }
    assert!(tail_rms(&rig.control.take_output_of(HEADSET), 200) < 0.001);
    assert!(near(
        tail_rms(&rig.control.take_output_of(SPEAKERS), 200),
        0.1
    ));
}

impl Rig {
    fn clips_finished(&self, events: &[EngineEvent]) -> usize {
        let _ = self;
        events
            .iter()
            .filter(|event| matches!(event, EngineEvent::ClipFinished { .. }))
            .count()
    }
}

#[test]
fn a_sound_playing_when_the_device_changes_moves_along_once() {
    let rig = rig();
    rig.engine
        .set_stream_output(StreamOutput::Device(Some(HEADSET.to_owned())));
    let duration = rig
        .engine
        .play_clip("long", Some(clip_sine(1.0, 0.4)), 1.0, 1)
        .unwrap();
    assert_eq!(duration, Duration::from_secs(1));
    rig.engine.sync();
    rig.run(300);
    // To "Same as output device" in the middle of it, and back.
    rig.engine.set_stream_output(StreamOutput::SameAsOutput);
    rig.engine.sync();
    rig.run(300);
    rig.engine
        .set_stream_output(StreamOutput::Device(Some(HEADSET.to_owned())));
    rig.engine.sync();
    rig.run(800);

    let headset = audible_ms(&rig.control.take_output_of(HEADSET));
    let speakers = audible_ms(&rig.control.take_output_of(SPEAKERS));
    // Each part on one loudspeaker: nothing played twice, and nothing dropped but what the
    // closed loudspeaker's playout ring held (some 30 ms) at the switch away from it. The
    // speakers play out their own ring (some 30 ms) after the switch back.
    assert!(
        (290..=340).contains(&speakers),
        "{speakers} ms on the speakers"
    );
    let total = headset + speakers;
    assert!((940..=1_010).contains(&total), "{headset} + {speakers} ms");
    let events = rig.drain_events();
    assert_eq!(rig.clips_finished(&events), 1, "{events:?}");
}

#[test]
fn a_lost_sounds_output_device_takes_the_sounds_to_the_output_and_back() {
    let rig = rig();
    rig.engine
        .set_stream_output(StreamOutput::Device(Some(HEADSET.to_owned())));
    rig.engine
        .play_clip("long", Some(clip_sine(3.0, 0.4)), 1.0, 1)
        .unwrap();
    rig.engine.sync();
    rig.run(300);
    assert_eq!(rig.control.open_devices(Direction::Output), [HEADSET]);
    rig.stream_changes();

    rig.control.unplug(Direction::Output, HEADSET);
    rig.engine.sync();
    rig.run(500);
    // The clip goes on, on the output device.
    assert_eq!(rig.control.open_devices(Direction::Output), [SPEAKERS]);
    assert!(near(
        tail_rms(&rig.control.take_output_of(SPEAKERS), 200),
        0.4
    ));
    assert_eq!(
        rig.stream_changes()[0],
        (StreamOutputChange::Lost, HEADSET.to_owned())
    );

    // Plugged in again: the rest of it plays there.
    rig.control.plug(Direction::Output, HEADSET, "Null headset");
    rig.engine.sync();
    rig.control.take_output_of(SPEAKERS);
    rig.run(500);
    assert!(near(
        tail_rms(&rig.control.take_output_of(HEADSET), 200),
        0.4
    ));
    assert!(tail_rms(&rig.control.take_output_of(SPEAKERS), 200) < 0.001);
    assert_eq!(
        rig.stream_changes(),
        [(StreamOutputChange::Opened, HEADSET.to_owned())]
    );
    rig.run(2_000);
    let events = rig.drain_events();
    assert_eq!(rig.clips_finished(&events), 1, "{events:?}");
}

#[test]
fn sounds_play_on_the_output_device_when_theirs_cannot_be_opened() {
    let rig = rig();
    rig.engine
        .set_stream_output(StreamOutput::Device(Some("unplugged-dac".to_owned())));
    rig.engine.play_chime(Chime::Mute, 1.0).unwrap();
    rig.engine
        .play_clip("airhorn", Some(clip_sine(0.3, 0.4)), 1.0, 1)
        .unwrap();
    rig.engine.sync();
    rig.run(500);
    assert_eq!(rig.control.open_devices(Direction::Output), [SPEAKERS]);
    assert!(audible_ms(&rig.control.take_output_of(SPEAKERS)) >= 280);
    let events = rig.drain_events();
    assert_eq!(rig.clips_finished(&events), 1, "{events:?}");
    let failed: Vec<_> = events
        .iter()
        .filter(|event| matches!(event, EngineEvent::StreamOutput { .. }))
        .collect();
    assert_eq!(
        failed,
        [&EngineEvent::StreamOutput {
            change: StreamOutputChange::OpenFailed,
            name: "unplugged-dac".to_owned()
        }]
    );
}

/// A notification sound with no call in progress: the sounds' loudspeaker opens for it and
/// closes 2 s after it, as the output device does.
#[test]
fn a_chime_outside_a_call_opens_the_sounds_output_and_lets_it_close() {
    let rig = rig();
    rig.engine
        .set_stream_output(StreamOutput::Device(Some(HEADSET.to_owned())));
    let duration = rig.engine.play_chime(Chime::UserJoin, 1.0).unwrap();
    rig.engine.sync();
    rig.run(u64::try_from(duration.as_millis()).unwrap() + 200);
    assert!(level::rms(&rig.control.take_output_of(HEADSET)) > 0.01);
    assert!(rig.control.take_output_of(SPEAKERS).is_empty());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !rig.control.open_devices(Direction::Output).is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "the sounds' loudspeaker stays open after the chime"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
        rig.engine.sync();
    }
    assert_eq!(
        rig.stream_changes(),
        [
            (StreamOutputChange::Opened, HEADSET.to_owned()),
            (StreamOutputChange::Closed, HEADSET.to_owned())
        ]
    );
    // The next one opens it again.
    rig.engine.play_chime(Chime::Mute, 1.0).unwrap();
    rig.engine.sync();
    rig.run(100);
    assert_eq!(rig.control.open_devices(Direction::Output), [HEADSET]);
}

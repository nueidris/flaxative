# flaxative-audio

## What it does

Local sound for the native client: the audio frame type every other crate exchanges, the microphone DSP chain, the audio devices, microphone capture, the line input (a second, unprocessed capture stream for a stream's sound: a capture card), the playback mixer, and the short sounds played into it: soundboard and entrance sounds decoded from downloaded files, and the bundled chimes; and, for uploads, the outline and WAV trim of a picked sound file. It has no network code (the application downloads a sound and hands over its bytes). All constants are the Electron client's, so the native client gates, meters and scales audio like the original (Voice spec §6; fork paths below are under `fluxer_app/src/features/voice/`).

| Module | What | Original |
|---|---|---|
| `frame` | `Frame { samples: Vec<i16>, channels: u8 }`: 10 ms of 48 kHz audio, interleaved. `SAMPLE_RATE`, `FRAME_MS`, `FRAME_LEN` (480 samples per channel). | |
| `resample` | `Resampler::new(from_hz, to_hz, channels)`: streaming conversion between a device rate and 48 kHz; `process` appends what is ready, `flush` ends a stream with exactly the input's duration. | |
| `gain` | `user_volume_gain(percent)`: the per-user playback curve (0 % = silence, 50 % = 0.125, 100 % = 1, 150 % = 2, 200 % = 4). `percent(p)`: the same curve for the 0–200 % microphone slider. | `utils/VoiceVolumeUtils.ts` |
| `gate` | `Gate`: the voice-activity gate (5 ms attack, 20 ms release, 180 ms hold, 10 ms lookahead), with an automatic threshold (3 × noise floor; the floor is the 10th percentile of the last 2 s × 1.5) or a manual one. `threshold_rms_for_slider(0..=100)`: 0.0003 / 0.008 / 0.04, logarithmic below 50. It opens when one 2.5 ms block's RMS reaches the threshold (`GateStatus::level_rms` is the loudest block of a `process` call, `threshold_rms` the threshold) and closes once the 10 ms average has stayed below 70 % of it for the hold; a manual gate starts closed, an automatic one open for 300 ms while it measures the room, and an automatic gate made manual during those 300 ms closes at once. | `utils/voiceGateProcessor.worklet.js`, `engine/VoiceSpeakingThreshold.ts` |
| `level` | `LevelDetector`: the speaking detector (30 ms attack, 220 ms release). `remote_threshold_rms_for_slider(0..=100)`: 0.002 / 0.006 / 0.035. `rms(&[i16])`. | `engine/VoiceSpeakingThreshold.ts` |
| `softclip` | `soft_clip(&mut [f32])`: linear to ±0.8, `tanh` shoulder, never beyond ±1. | `engine/VoiceSharedAudioContext.ts` |
| `denoise` | `Denoiser::{Rnnoise, DeepFilter, None}` and its state. DeepFilterNet loads and runs on a thread of its own (`deepfilternet`); the chain waits at most 8 ms for a frame, polling against `Instant` rather than in a timed blocking wait (which ends on the system timer tick, 15.6 ms by default on Windows), and a frame not back by then goes out unprocessed, delayed as DeepFilterNet delays it (3 frames), while DeepFilterNet carries on (#910; `DenoiseProcessor::late_frames`, `CaptureChain::denoise_late_frames`); it is given up after 50 late frames in a row or an average above 8 ms over 200 frames. RNNoise stands in while it loads and when it cannot start or stops, and `DenoiseStatus` (`CaptureChain::take_denoise_status`, `EngineEvent::Denoise`) says what runs and why. The original's other backends are not implemented; callers map them to `Rnnoise`. | `utils/noise_suppression/` |
| `deep_filter` | `DeepFilter`: DeepFilterNet3 with the original's settings (30 dB attenuation limit, deep-filter threshold 30 dB, 60 Hz high-pass, ×10 in, ×0.1 out), on the vendored `libDF` and tract; the model is compiled in (`DeepFilter::model`). Its warm-up runs a noisy tone through every network three times on the loading thread (the original's silent frames run none: libDF skips the networks for silence) and then restores the stream state (`WarmUp`, `DeepFilter::warm_up_runs`); `DeepFilter::delay_frames` is its delay. `DeepFilterError` says in plain words why it cannot run. | `utils/noise_suppression/DeepFilter.ts`, `deepFilterProcessor.worklet.js` |
| `chain` | `CaptureChain`: processor → noise suppression → gate → input volume → soft clip → level, on one `Frame` at a time. The processor is a `CaptureProcessor` the application injects (`set_processor`, or `AudioEngine::set_capture_processor`): WebRTC's automatic gain control, which Chromium applies to the original's microphone track before its graph. | `utils/VoiceInputProcessor.ts` |
| `host` | `AudioHost`: what the engine needs from a sound system (list devices, open streams of interleaved `i16` at the device's own rate and channel count, say when the devices change). `DeviceInfo { id, name, is_default }`. | |
| `host_cpal` | `CpalHost`: real devices through `cpal` (PipeWire or ALSA on Linux, WASAPI, CoreAudio). Device ids are `cpal`'s (`pipewire:<node.name>`, `alsa:default`, `wasapi:{…}`). `CpalHost::with_pipewire_init(init)` takes the function that initialises PipeWire (see below); `CpalHost::new()` uses `pipewire::init`. `backend()` says which sound system is in use (`"pipewire"`, `"alsa"`, or `cpal`'s host name). | |
| `pipewire_devices` | The Linux device lists (#220): `devices_from_nodes(&[PwNodeProps], &DefaultNodes) -> Devices` filters the property maps of a PipeWire registry snapshot like the original's list; `DefaultNodes::from_metadata(key, value)` reads the `default` metadata (`{"name":"…"}`); `filter_alsa` is the ALSA fallback list. Pure, tested on every platform; the snapshot itself is Linux only. | `utils/VoiceDeviceManager.ts` |
| `host_null` | `NullHost::new() -> (NullHost, NullControl)`: virtual devices on a virtual clock, for every test and the devserver mode. `NullControl`: `advance`, `feed_input`, `set_tone`, `take_output` (all loudspeakers summed) and `take_output_of(id)` (one), `open_devices`, `unplug_input` / `unplug_output` / `unplug(direction, id)`, `plug`, `set_default`, `fail_stream`, `set_stereo_tone(id, Some([(440.0, 0.25), (880.0, 0.25)]))` (that input becomes a stereo device with a tone per channel, apart from the shared signal: a capture card). | |
| `capture` | `Capture`: a device's capture stream (any rate, any channels) → 48 kHz mono or stereo 10 ms frames. | |
| `line_input` | `LineInputEvent::{Started { name }, Lost, Failed(String)}` (reported as `EngineEvent::LineInput`), `LINE_DELAY_MS` (0), and the delay line in front of the hand-out; the stream itself is the engine's (see "Line input" below). | Capture card spec §5.2–§5.4 |
| `clip` | `clip::decode(bytes, content_type) -> Result<Clip, ClipError>`: mp3, ogg/vorbis, m4a/aac or wav → a `Clip` of 48 kHz stereo; refuses files over 20 MiB, sounds over 30 s and sample rates outside 8 kHz to 192 kHz. `ClipCache::new(32)`: the most recently used decoded clips by key. | |
| `edit` | Preparing a picked file for upload (the trimmer): `edit::outline(bytes, content_type, buckets) -> Result<SoundOutline, ClipError>` (`SoundOutline { duration, channels, peaks }`: the source's channel count and, per bucket, the loudest absolute sample of the channel average, 0..=1); `edit::trim_to_wav(bytes, content_type, range, mono) -> Result<Vec<u8>, ClipError>`: the range, clamped to the sound, as a RIFF/WAVE PCM 16-bit 48 kHz file, stereo, or one channel with `mono` (the average) or a mono source; an empty range is `ClipError::Empty`. Both decode files up to 20 MiB with no 30 s cap: a long file is trimmed down, not refused. The header is written by hand. | `components/EntranceSoundTrimmerModal.tsx`, `components/AudioWaveform.tsx` (`computePeaks`), `utils/AudioWavEncode.ts` |
| `chime` | `Chime::{UserJoin, UserLeave, UserMove, Mute, Unmute, Deafen, Undeafen, VoiceDisconnect, ViewerJoin, ViewerLeave, IncomingCall, StreamStart, StreamStop, CameraOn, CameraOff}`: the bundled sounds (`assets/sounds/`), decoded on first use. | `fluxer_app/src/media/sounds/`, `features/notification/utils/SoundUtils.ts` |
| `mixer` | `Mixer`: per-source queues (`SourceId::{Remote(identity), Stream(identity), Clip(tag), Chime(n), MicTest, Media(player id), LineMonitor}`; `LineMonitor` is the own line input heard locally; `Stream` is a participant's screen-share sound, fed by `AudioEngine::push_stream` and with a gain of its own (the stream volume); `Media` is a playing video's sound, see `media`) and gains, summed and soft-clipped into 10 ms stereo frames; per-source levels (none for `Media`). | `engine/VoiceSharedAudioContext.ts` |
| `media` | `MediaAudio`, from `AudioEngine::open_media(player_id)`: the sound of a playing video. The decoder pushes 48 kHz interleaved stereo `i16` (`push` refuses past `MAX_MEDIA_QUEUE_MS` = 500 ms); `played()` is what the mixer consumed since open or the last `flush` (the player's clock), `queued()`, `pause`, `flush` (after a seek), `set_gain`, `close` (also when the last clone is dropped). `AudioEngine::output_latency()`: what the playout ring holds plus the device latency `cpal` reports (else 20 ms). `AudioEngine::open_speech()` (read aloud): the same queue as the one source `SourceId::Speech`, on the sounds route (the stream output device when set); opening it again replaces it and the old handle's `is_closed()` turns true (its pushes are dropped). | |
| `voice_note` | Voice messages (sub-project 15). `waveform(samples, rate) -> Vec<u8>`: the attachment's waveform bytes, exactly as the original's `buildWaveformBytes` (`min(256, max(1, ceil(s / 0.1)))` points of `round(sqrt(rms / max) × 255)`; checked against the original's own output in `fixtures/voice_note/waveform`, written by `tools/voice-note/waveform-fixtures.mjs`); `duration_seconds(samples, rate)` (`max(1, round(s))`); `to_mono(&Frame)` (stereo averaged). `meter`: `modal_amplitude` (the modal's `min(1, rms × 2.5)` over 1024 samples), with the original's constants. `spool`: `SpoolWriter` / `SpoolReader`, the raw little-endian mono `i16` file a recording is written to (created new, mode 0600 on Unix; `read_range`, `blocks`, `peaks(bins)` as `edit::outline`'s buckets; a torn last sample is dropped; `Debug` shows the sample count only). | `utils/VoiceMessageRecordingUtils.ts`, `components/VoiceMessageComposerModal.tsx` |
| `engine` | `AudioEngine`: the worker thread that owns the streams, (`play_samples(Clip, gain, tag)` plays samples already in memory, a voice message's preview, without the clip cache or its 30 s limit) runs capture through the chain and plays the mixer, clips and chimes included; reports `EngineEvent`s, `DeviceOpened` (name, format, how long it took) and `StreamOutput` (the sounds' own loudspeaker, #933, #1000) for the log among them. `set_stream_output(StreamOutput)`: where every sound but the voices plays (see below); `output_route(&SourceId) -> OutputRoute::{Voice, Sound}` says which source is which. | |

Two things to know:

- `user_volume_gain(0.0)` is `0.0`, as in the original (`if (clamped === 0) return 0`); the cubic curve also reaches zero continuously.
- The gate is never applied to stereo capture (as in the original), and it delays mono audio by its 10 ms lookahead.

Echo cancellation and automatic gain control are not here (Voice spec §12 Q3): the application puts WebRTC's gain control in front of the chain as a `CaptureProcessor`.

### Devices, capture and playback

```text
microphone ─callback─▶ ring ─▶ worker: channels → 48 kHz → 10 ms frames → CaptureChain ─▶ Receiver<Frame>
push_remote ─────────────────▶ worker: Mixer → device rate → channels ─▶ ring ─callback─▶ loudspeaker
push_stream, clips, chimes, media ─▶ the same, or with a sounds output device (#933, #1000) a second Mixer → its device ─▶ second loudspeaker
line input ─callback─▶ ring ─▶ worker: channels → 48 kHz stereo → 10 ms frames (no chain) → delay (0 ms) ─▶ Receiver<Frame>
                                   └─ when monitored: SourceId::LineMonitor, a sound, in the mixer of the sounds
```

- **Real-time rule.** The device callbacks only copy samples between the device buffer and a lock-free ring (`ringbuf`); they never lock, allocate or log. `tests/engine.rs` checks this with a counting allocator. Everything else runs on the engine's worker thread (`flaxative-audio`), which wakes every 5 ms while a stream is open and sleeps otherwise.
- **Devices are opened on demand.** The microphone is open while capturing, recording a voice message or testing; the loudspeaker while the mixer has a source or the microphone test runs, and for 2 s after.
- **The recording tap** (voice messages, sub-project 15). `start_recording(ChainConfig, Option<Box<dyn CaptureProcessor>>) -> Receiver<Frame>` is a second consumer of the opened microphone: each frame as the capture receives it, before the capture's chain, through a `CaptureChain` of its own with no gate (the engine drops `config.gate`) and with the processor given (the application's gain control, #1570; the capture's own processor stays with the capture), in the tap's own layout (stereo averaged, or mono doubled, when the capture's differs; with the tap alone the microphone opens in the tap's layout). No push-to-talk or mute applies to it and the microphone test does not pause it. Its channel is unbounded, so a tap that is not drained never holds up the call; a dropped receiver ends only the tap; `stop_recording` ends it; and when the engine gives up on the microphone (no input device can be opened) the tap's receiver is disconnected, while the capture keeps its receiver for when a device returns.
- **Device loss.** When the device in use disappears, the engine reports `EngineEvent::DeviceLost { input }`, reopens the default device and carries on: the capture receiver and the mixer's sources stay as they are, so a call survives an unplugged headset. The selection falls back to "default" (`None`). A stream that follows the default device moves when the default changes. If no device can be opened the engine reports `EngineEvent::Error` and tries again when the devices change. A device that fails three times in a row without ever delivering audio is left alone until then.
- **Mixer queues.** Each source holds at most 120 ms; older audio is dropped so a participant who fell behind catches up. A source starts (and, after running dry, resumes) once it has one device period plus 10 ms queued, at least 20 ms, so the frame-by-frame arrival does not leave gaps. Playback itself runs 30 ms (or two device periods) ahead of the device.
- **Gains** belong to a source id and survive `remove_remote`: a participant whose track comes back keeps their volume. Compute them with `gain::user_volume_gain`.
- **Participants leave the mix** (#931) with `remove_remote(identity)` (their microphone and their screen-share sound), with `remove_all_remote()` (the room is left), and by themselves when nothing was pushed for them for 5 s (`Mixer::remove_idle`): a received track delivers silence too, so such a source is gone (unsubscribed, or a frame that arrived after the room was left). Until then a participant's source keeps the loudspeaker open.
- **Sounds and streams output device** (#933, #1000). `set_stream_output(StreamOutput::Device(id))` plays every sound that is not a voice on a loudspeaker of its own: a second output stream with a second `Mixer` (`stream_mixer`), its own resampler, ring and playout target, fed on the same worker tick. Which sources those are is decided in one place, `output_route` (an exhaustive match, so a new kind of source has to be given a side): `SourceId::Remote` (the participants' microphones) and `SourceId::MicTest` (the own microphone looped back, heard as the others hear it) are `OutputRoute::Voice` and stay on the output device; `Stream` (a watched screen share's sound), `Clip` (soundboard, entrance sounds, previews: the soundboard counts as a sound, not a voice), `Chime` (call sounds, notification sounds and their previews) and `Media` (videos and other media in chat) are `OutputRoute::Sound`. `StreamOutput::SameAsOutput` (the default) is the single stream as before. Both mixers are paced by their own device's callbacks and both take their frames as they come, so the two device clocks need no conversion between them: each source's 120 ms queue absorbs the drift as it does for one device. The sounds are in exactly one mixer at a time (`sounds_on_second`, changed only by `route_sounds`, which moves them with their queued audio through `Mixer::move_sources`), and every push (stream frames, clip and chime frames, media frames) goes to the mixer they are in; so when the second loudspeaker opens, closes, is lost or the setting changes, in a call or in the middle of a sound, nothing queued is dropped or played twice (only what the closed device's playout ring held, some 30 ms, is cut). Clips and media are fed, and finished or credited, by the mix of the mixer they are in; `output_latency` follows the loudspeaker the media play on. Gains of the sounds (`set_gain`, a clip's or chime's gain, `MediaAudio::set_gain`) are kept in both mixers, so the stream volume, the soundboard volume, mute, deafen and the output volume (all of which reach the engine as these gains or as an unsubscribed track) apply on either device. The second loudspeaker opens for anything to play on it, a single chime with no call in progress included (the first frames land in the output's mixer and move before anything is mixed, so the output device is not opened for them), stays open 2 s after the last sound, and is closed by `remove_remote` / `remove_all_remote` / `remove_idle` like the first. Lost or impossible to open: `EngineEvent::StreamOutput { change: Lost | OpenFailed, name }`, the sounds play on the output device, and it is tried again when the devices change (the store also routes them back to the output device while the chosen device is not listed, and back to it once it is). `Opened` / `Closed` are reported too; `apps/flaxative` logs each as one line with the device name.
- **Levels.** `EngineEvent::LocalLevel` (after the chain; with a gate, `gate: Some(GateLevel { level_rms, threshold_rms })` too: the loudest 2.5 ms block of the gate's input, before the gate and the input volume, and its opening threshold, on one scale, for the mic test's meter and threshold mark) and `EngineEvent::RemoteLevels` (per identity, before gain) are the highest 10 ms RMS of each 50 ms, so at most 20 events a second.
- **Linux devices** (audio devices spec §3.1). With a PipeWire daemon, the lists come from a registry snapshot (one round trip, 2 s deadline enforced by a loop timer on the listing thread, so nothing is left running): outputs are `Audio/Sink` and `Audio/Duplex` nodes, inputs `Audio/Source`, `Audio/Source/Virtual` and `Audio/Duplex` (never a sink's monitor), minus `node.hidden` nodes and the client's own (`flaxative-stream-audio-*` or, from before the rename, `fluxer-native-stream-audio-*`, or a label containing the original's internal names, "Flaxative Stream Audio" or "Fluxer Native Stream Audio"). Names are `node.description`, `node.nick` or `node.name` without a USB id suffix ` (1b3f:2008)`; the default is WirePlumber's (`default.audio.sink` / `default.audio.source`). Streams open through `cpal`'s PipeWire host (vendored under `third_party/cpal`, patched so it opens `Audio/Source/Virtual` nodes too, #344): a stored id opens that node (the host is made again once when the node appeared after it), `None` opens `cpal`'s default device, which follows WirePlumber's default. Without a daemon, or with `FLUXER_AUDIO_HOST=alsa`, ALSA is used as before but the list keeps only `default`, `pipewire`, `pulse` and one `sysdefault:CARD=…` per card. An id of the other backend is simply not listed, and the engine falls back to the default device. The playback stream's `application.name` cannot be set to `Flaxative`: cpal 0.18's PipeWire host builds the stream properties itself (`cpal-playback-<pid>`) and libpipewire names the application after the binary (`flaxative`); through ALSA the plug-in names it `PipeWire ALSA [flaxative]`. `flaxative-capture` recognises the client's own playback by its process tree and binary name instead.
- **PipeWire initialisation.** In a binary that links libwebrtc, the `pw_*` symbols resolve to libwebrtc's stubs, which jump to address 0 until `webrtc::InitializePipeWire()` ran. This crate does not link libwebrtc and must not declare that symbol, so `CpalHost::with_pipewire_init(init)` takes the initialiser and calls it once, before any PipeWire call (`false` means ALSA); the application passes `flaxative_capture::initialize_pipewire`. `CpalHost::new()` is for binaries without libwebrtc (this crate's tests).

### Line input

A capture card's sound is an audio input device, so a device share's sound is a second capture stream beside the microphone (capture card spec §5.2–§5.4); the application feeds its frames to the share's audio track (`VoiceHandle::push_screen_audio`).

- `open_line_input(device, monitor) -> Result<Receiver<Frame>, HostError>` opens the input through the same `AudioHost::open_input` as the microphone (a second stream; on one device as well, which PipeWire and WASAPI allow) and waits for the worker to have done it. Frames are 48 kHz **stereo** 10 ms, cut by `Capture` (a mono device on both channels, other rates converted). `None` is the system default input; the application never asks for it for a capture card, whose sound is its paired input or none (never the microphone).
- **Unprocessed.** The frames never pass the `CaptureChain`: no noise suppression, gate, gain control, echo cancellation, input volume, level meter or `LocalLevel`. The microphone's device, stream, chain state and frames are exactly as without it (`tests/line_input.rs` compares them bit for bit).
- **Lip-sync.** A fixed delay line (`LINE_DELAY_MS` = 0) sits in front of the hand-out, so that a later "Audio delay" setting costs one line (spec §5.3).
- **Monitoring.** With `monitor` (or `set_line_monitor(true)` while open) the frames are also played as `SourceId::LineMonitor`, which `output_route` calls a sound: on the sounds output device when one is set, else with everything else. The watched streams' volumes, deafen and the participants' removals do not touch it (it is no participant); it leaves the mix with the line input.
- **Events.** `EngineEvent::LineInput(LineInputEvent::Started { name })` when opened; `Failed(reason)` when it cannot be (the call's `Err` is the same failure; nothing is open, no other device is tried); `Lost` when its stream reports the device lost or the device leaves the input list while open: the line input is closed and its receiver ends, and the engine never reopens it (the store decides). `close_line_input()` (or dropping the receiver, or opening again, which replaces it) closes it without an event.
- The callback is the microphone's: it copies into a lock-free ring and never locks, allocates or logs; everything else runs on the worker. No sample is written anywhere.

### Media playback

- **Feeding.** `MediaAudio::push` appends to a queue shared with the worker (a short lock, never in a device callback). The worker hands the mixer one 10 ms frame of it right before each mix, so the mixer never holds more than that frame and a media source starts after one frame, not the voice prefill. A short tail is padded with silence.
- **Clock.** `played()` counts only the samples the mixer consumed (a padded tail counts its real samples); a paused source leaves the mixer, keeps its queue and stops its clock; `flush` empties the queue and starts the clock at 0, and a frame handed to the mixer before the flush is not counted. The device plays a consumed sample `output_latency()` later, which the application subtracts.
- **Separation.** Media sources are not reported in `RemoteLevels` and never reach the capture chain or the voice send. A media source that is not paused keeps the loudspeaker open. Opening an id that is open replaces it; `close` (or dropping the last clone) takes the source and its gain out of the mixer.

### Clips and chimes

- **Decoding** happens on the thread that calls `play_clip` (a few milliseconds for a soundboard sound), never on the audio worker. The content type is only a hint: the file is recognised by its content. Mono plays on both channels, a sample rate from 8 kHz to 192 kHz becomes 48 kHz. A damaged packet is skipped; a file that is not audio, is cut off before its first packet, is over 20 MiB, lasts over 30 s or claims a sample rate outside that range is a `ClipError` (the server checks only size and duration, and converting from the rate a header claims costs time and memory in proportion to it). The bytes come from the server, so a decoder panic is caught and reported as `ClipError::Malformed`.
- **Cache.** The engine keeps the 32 most recently played clips by the caller's key (the sound's id), at most 64 MiB of decoded audio (`CLIP_CACHE_BYTES`; the clip just played always stays), dropping the least recently used first (#119). `play_clip(key, None, …)` plays a cached sound; `ClipError::NotCached` tells the caller to fetch it and call again with the bytes. `has_clip(key)` asks without playing. A cached key ignores new bytes: `forget_clip(key)` drops it (a sound whose audio changed, or a one-off such as the trimmer's preview, which the application forgets once it plays). Chimes are not in this cache: each is decoded once and kept.
- **Playback.** A clip is a mixer source of its own (`SourceId::Clip(tag)`), fed 10 ms at a time, so clips, chimes and voices overlap and the sum goes through the mixer's soft clipper. `gain` is linear and the caller's business (`flaxative-core` caps soundboard gain at 3). `play_clip` returns the clip's duration at once; `EngineEvent::ClipFinished { tag }` follows when it has been played, when `stop_clip(tag)` (that clip only: the trimmer's and the soundboard's preview) or `stop_clips` (all of them) cut it short, or at once when no output device can be opened. Playing a tag that is still playing replaces its clip (one `ClipFinished`, at the end).
- **Reserved clips** (#1161). A clip decoded on another thread is announced first, on the thread that also stops clips: `let ticket = engine.reserve_clip(tag)`, then `engine.play_reserved(ticket, key, bytes, gain)` once decoded. A `stop_clip(tag)` or `stop_clips` between the two cancels it: it reports its `ClipFinished` at the stop and never starts when it arrives. A reserved clip that cannot be played (an error from `play_reserved`) reports its `ClipFinished` from the engine, once. The application plays every soundboard, entrance and preview sound this way, so leaving a call while a long sound is still being decoded stops it.
- **Chimes** carry no tag, report no `ClipFinished` and are not stopped by `stop_clips` (leaving a channel stops the soundboard, not the disconnect chime). `stop_chime(chime)` stops every playback of that one chime at once (a join chime that an entrance sound replaces, #781). `Chime::IncomingCall` is one ring of 4.5 s; the caller repeats it while the call rings.
- **Sound files.** `assets/sounds/*.mp3` are copied unchanged from the Fluxer fork (`fluxer_app/src/media/sounds/`: `user-join`, `user-leave`, `mute`, `unmute`, `deaf`, `undeaf`, `voice-disconnect`, `viewer-join`, `viewer-leave`, `incoming-ring`, `stream-start`, `stream-stop`, `camera-on`, `camera-off`). Fluxer is licensed under the GNU Affero General Public License, version 3 or later (`LICENSE` at the fork's root; its sources carry `SPDX-License-Identifier: AGPL-3.0-or-later`), and the sound files are distributed here under that licence. `stream-start` and `stream-stop` also play when someone else in the channel starts or stops streaming (#1527, a Flaxative addition); the original plays them only for the own share, and they were checked unchanged against the fork's `fluxer_app/src/media/sounds/` at `4589dee9a60d034e524f632d942b17ba601df841` (2026-11-29). The client binary is AGPL-3.0-or-later already (it links the fork's Markdown parser).

## How to use it

```rust
use flaxative_audio::{CaptureChain, ChainConfig, Denoiser, Frame, GateConfig, GateMode, Resampler, gate};

// Device audio at 44.1 kHz → 48 kHz, then cut into 10 ms frames by the caller.
let mut resampler = Resampler::new(44_100, 48_000, 1)?;
let mut at_48k = Vec::new();
resampler.process(&device_samples, &mut at_48k);

// The microphone chain, configured from the voice settings.
let mut chain = CaptureChain::new(ChainConfig {
    denoise: Denoiser::Rnnoise,
    gate: Some(GateConfig {
        mode: GateMode::Manual { threshold_rms: gate::threshold_rms_for_slider(50.0) },
        ..GateConfig::default()
    }),
    input_volume_percent: 100.0,
    stereo: false,
});
let mut frame = Frame::mono(at_48k[..480].to_vec());
let output = chain.process(&mut frame); // in place; output.rms, output.gate_open
chain.set_config(ChainConfig { input_volume_percent: 150.0, ..chain.config() }); // keeps the gate's state
```

The engine, from the application (`apps/flaxative` translates `AudioCommand`s into these calls and `EngineEvent`s into `AudioEvent`s):

```rust
use std::sync::{Arc, mpsc};
use flaxative_audio::{AudioEngine, ChainConfig, CpalHost, EngineEvent, SourceId, StreamOutput, gain};

let (events, engine_events) = mpsc::channel::<EngineEvent>();
let engine = AudioEngine::start(Arc::new(CpalHost::new()), events);

engine.set_input_device(None);                         // None = system default
let microphone = engine.start_capture(ChainConfig::default());
// another thread: for frame in microphone { publish(frame) }   — 10 ms, 48 kHz, processed

engine.push_remote("user_123", frame_from_livekit);    // every 10 ms per participant
engine.set_gain(SourceId::Remote("user_123".into()), gain::user_volume_gain(150.0));
engine.remove_remote("user_123");                      // they left: microphone and stream sound
engine.remove_all_remote();                            // the room is left
engine.set_stream_output(StreamOutput::Device(Some("pipewire:hdmi".into()))); // every sound but the voices apart (#933, #1000)

engine.start_mic_test();                               // settings: hear yourself + LocalLevel;
                                                       // the capture's frames pause (#1353);
                                                       // through the same chain and gate as the
                                                       // call: silent below the threshold
engine.stop_capture();

// A capture card's sound, for a device share: raw 48 kHz stereo, never the chain.
let game = engine.open_line_input(Some("pipewire:alsa_input.usb-…"), false)?;
// another thread: for frame in game { voice.push_screen_audio(frame) }
engine.set_line_monitor(true);                         // "Listen to this device"
engine.close_line_input();                             // the share stops
```

Sounds (`AudioCommand::PlayClip` / `PlayChime`):

```rust
use flaxative_audio::{Chime, ClipError, EngineEvent};

// A soundboard sound: cached after its first play, so try without bytes first.
let lasts = match engine.play_clip(&sound_id, None, gain, tag) {
    Err(ClipError::NotCached(_)) => {
        let bytes = api.fetch_media(&sound_url).await?;        // `bytes::Bytes`
        engine.play_clip(&sound_id, Some(bytes), gain, tag)?
    }
    other => other?,
};
// … later: EngineEvent::ClipFinished { tag }

engine.play_chime(Chime::UserJoin, output_volume)?;   // overlaps everything, no event
engine.stop_clip(tag);                                 // that clip only (a preview)
engine.stop_clips();                                   // soundboard off; chimes play on
```

Without an engine, `clip::decode(&bytes, Some("audio/ogg"))?` gives the `Clip` (`samples()`, `frames()`, `duration()`), and `Chime::Mute.clip()?` a chime's.

The trimmer (on a blocking thread: decoding a long file takes a while):

```rust
use std::time::Duration;
use flaxative_audio::edit;

let shape = edit::outline(&file, None, 300)?;          // shape.duration, shape.peaks (300 bars)
let wav = edit::trim_to_wav(&file, None, Duration::from_millis(1_200)..Duration::from_millis(6_400), true)?;
// `wav` is audio/wav: 5.2 s of 48 kHz mono, ready for the entrance-sound upload
```

In tests, and in the devserver mode, use the virtual host; `sync` waits for the worker:

```rust
use std::time::Duration;
use flaxative_audio::{AudioEngine, NullHost};

let (host, control) = NullHost::new();
let engine = AudioEngine::start(Arc::new(host), events);
let microphone = engine.start_capture(ChainConfig::default());
engine.sync();
control.feed_input(&samples);                          // what the microphone hears
control.advance(Duration::from_millis(10));            // runs the device callbacks
engine.sync();
let frame = microphone.try_recv()?;
let played = control.take_output();                    // what the loudspeaker played
control.unplug_input();                                // the headset is pulled out
```

`CaptureChain::process`, `Gate::process` and the denoiser do not allocate for 10 ms frames, but they belong on a worker thread, not in a device callback: RNNoise takes a fraction of a millisecond per frame, DeepFilterNet about half a millisecond on its own thread (and a quarter of a second to load). Nothing panics on malformed frames (wrong length or channel count); the stages that need an exact 10 ms frame skip them.

## What it depends on

`cpal` (audio devices, vendored under `third_party/cpal` for virtual sources, #344; feature `pipewire`, so PipeWire and ALSA on Linux — the build needs `libasound2-dev` and libpipewire 0.3.53+ headers with libclang, the binary `libasound2` and `libpipewire-0.3` — WASAPI on Windows, CoreAudio on macOS), `pipewire` (Linux only: the registry snapshot behind the device lists; the same 0.10 crate as `flaxative-capture` and `cpal`'s PipeWire host), `ringbuf` (lock-free queues between the device callbacks and the worker), `nnnoiseless` (RNNoise in pure Rust, without its command-line features), `deep_filter` (DeepFilterNet's `libDF` 0.5.6 with its DeepFilterNet3 model, vendored under `third_party/deep_filter`; it brings tract, a pure-Rust ONNX runtime, and `ndarray`), `rubato` (FFT resampler; its `audioadapter` buffers are used through rubato's re-export), `symphonia` (pure-Rust decoding of clips; only the `mp3`, `ogg` + `vorbis`, `isomp4` + `aac` and `wav` + `pcm` features, MPL-2.0), `bytes` (the type downloaded sounds arrive in), `thiserror`. No other workspace crate: not `flaxative-core`, not LiveKit.

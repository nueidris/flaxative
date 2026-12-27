//! Local sound for Flaxative: audio frames, the microphone DSP chain, the audio devices,
//! the playback mixer, sound clips and chimes, and the trimmer's outline and WAV cut of a
//! sound file before upload.
//!
//! Everything works on 48 kHz, 10 ms frames. There is no network code and no dependency on
//! `flaxative-core` or LiveKit (Voice spec §3 and §6). The constants are the Electron client's
//! (`fluxer_app/src/features/voice` in the fork), so the native client gates, meters and
//! scales audio the way the original does.
//!
//! [`AudioEngine`] is the entry point for an application: it owns the device streams of an
//! [`AudioHost`] ([`CpalHost`] for real devices, [`NullHost`] for tests and the devserver
//! mode), runs the [`CaptureChain`] on the microphone and plays the [`Mixer`]'s output:
//! remote participants, decoded sound [`Clip`]s, the bundled [`Chime`]s and the sound of
//! playing videos ([`MediaAudio`]). A second, unprocessed capture stream, the
//! [line input](line_input), carries a stream's sound from an input device (a capture card).
//!
//! See `README.md` in this crate for what it does, how to use it and what it depends on.

pub mod capture;
pub mod chain;
pub mod chime;
pub mod clip;
pub mod deep_filter;
pub mod denoise;
pub mod edit;
pub mod engine;
pub mod frame;
pub mod gain;
pub mod gate;
pub mod host;
pub mod host_cpal;
pub mod host_null;
pub mod level;
pub mod line_input;
pub mod media;
pub mod mixer;
pub mod pipewire_devices;
pub mod resample;
pub mod softclip;
pub mod voice_note;

pub use capture::Capture;
pub use chain::{CaptureChain, CaptureProcessor, ChainConfig, ChainOutput};
pub use chime::{Chime, ChimePack};
pub use clip::{CLIP_CACHE_BYTES, CLIP_CACHE_CAPACITY, Clip, ClipCache, ClipError};
pub use deep_filter::{DeepFilter, DeepFilterError};
pub use denoise::{DenoiseStatus, Denoiser};
pub use edit::SoundOutline;
pub use engine::{
    AudioEngine, ClipTicket, Devices, EngineEvent, OutputRoute, StreamOutput, StreamOutputChange,
    output_route,
};
pub use frame::{FRAME_LEN, FRAME_MS, Frame, SAMPLE_RATE};
pub use gate::{Gate, GateConfig, GateLevel, GateMode, GateStatus};
pub use host::{
    AudioHost, AudioStream, DeviceInfo, Direction, HostError, HostEvent, StreamError, StreamFormat,
};
pub use host_cpal::CpalHost;
pub use host_null::{NullConfig, NullControl, NullHost};
pub use level::{DetectorConfig, LevelDetector};
pub use line_input::{LINE_DELAY_MS, LineInputEvent};
pub use media::{MAX_MEDIA_QUEUE_MS, MediaAudio};
pub use mixer::{Mixer, SourceId};
pub use resample::{ResampleError, Resampler};
pub use softclip::soft_clip;

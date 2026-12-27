# flaxative-media-playback

## What it does

Plays video attachments, video embeds and GIFV embeds inside the client (Text chat spec §19,
plan Task 64): it demuxes, decodes, converts, keeps sound and picture in sync and seeks, with
the bundled LGPL FFmpeg (`tools/ffmpeg/`) through `rsmpeg`. It is the crate that links
FFmpeg (`flaxative-voice` uses its `h264::decode_annex_b` for the Windows hardware encoder's
self-test, #229). It does no network I/O, never sees a URL, and knows nothing of the mixer, the
`FrameBus` or the store: bytes come in through `ByteSource`, pictures leave through
`VideoOut`, sound through `AudioOut`, and what happens is reported as `PlayerEvent`s. It
also encodes voice messages (`encode`, sub-project 15).

| Module | What |
|---|---|
| `source` | `trait ByteSource: Send + Sync { len() -> Option<u64>; read_at(offset, &mut buf) -> io::Result<usize> }` (blocking, called only from the demux thread) and `MemorySource(Arc<[u8]>)`. |
| `avio` | A custom `AVIOContext` over a `ByteSource` (read + seek, `AVSEEK_SIZE` from `len`, 64 KiB buffer). A read that blocks for 250 ms reports `Buffering(true)`, `Buffering(false)` when it returns. I/O errors keep only their kind. |
| `demux` | Opens the container, picks the best video and audio streams (cover art is not video), reads packets, seeks backward to the keyframe. Media time is relative to the container's start. |
| `video` | The decoder: the first hardware kind whose device and codec configuration work, else software with `min(4, cores)` threads; AV1 decodes with dav1d in software. A hardware error mid-stream reopens the decoder in software at the current position, once. Frames (hardware ones copied to system memory) are converted to 8-bit I420 within `max_size`, keeping the aspect ratio, in BT.601 limited range (what `widgets::video`'s shader assumes): BT.601 input directly with `swscale`, other matrices (BT.709 for HD, BT.2020) through BGRA with the stream's matrix and range and then `flaxative_video::convert::bgra_to_i420`. The video thread holds at most two decoded frames, shows a frame when its time is ≤ clock + 10 ms and drops it when < clock − 40 ms. |
| `audio` | The decoder, `swresample` to 48 kHz stereo `i16`, and an `atempo` filter when the rate is not 1 (pitch kept; an `aformat` after it pins the output to interleaved stereo `i16`). After a seek, samples before the target are dropped. |
| `clock` | Audio is the master clock when the file has sound and an `AudioOut` was given (`played()`); otherwise, and once the sound has run out, a monotonic clock that stops while paused. Both run at the playback rate. `TimeSource`; with feature `testing`, `ManualTime` and `Player::open_with_time`. |
| `hw` | `HwKind::{Vaapi, Nvdec, D3d11va}`, `HwPreference::{Auto, Off}`, `hardware_decoders()` (probes device creation once per process; never panics, empty without a GPU). Order: VAAPI then NVDEC on Linux, D3D11VA then NVDEC on Windows. |
| `player` | `Player`, `OpenOptions`, `MediaInfo`, `PlayerEvent`, `AudioOut`, `VideoOut`, `MAX_PLAYERS`, and the demux thread. |
| `error` | `PlaybackError::{Open, Unsupported, Io, Decode}`; no string ever holds a URL. |
| `encode` | Voice messages (voice messages spec §5.5, §7.2): `encode_voice(read, out) -> Result<Encoded { duration_ms, bytes }, EncodeError>` reads mono 48 kHz `i16` from a closure (0 = the end) in 1024-sample blocks, converts them to `f32` planar and encodes AAC-LC at 96 kbit/s (`VOICE_BIT_RATE`, `VOICE_SAMPLE_RATE`) into the `VOICE_MUXER` container (`mp4`, major brand `isom`, until FFmpeg revision 3 brings `ipod`). The muxer writes into memory (no protocol is compiled in); the `moov` box is then moved in front of `mdat` with its chunk offsets shifted, as `movflags=+faststart` does (that pass of the muxer reopens its output by name), and the file is written mode 0600 and synced. `VOICE_CONTENT_TYPE` is `audio/mp4`. `EncodeError::{Empty, Io(kind), Ffmpeg { step, code }}` never names a path. 20 minutes is about 14.6 MB and takes about 8 s in a debug build. Every FFmpeg call of an encode goes through a table of functions (`voice_api`, the bound functions: on Windows the bundled DLLs', see "FFmpeg on Windows" below), filled once after the libraries' versions are checked; every object of an encode is made and freed through it. |

## How to use it

```text
let (tx, events) = std::sync::mpsc::channel();
let player = Player::open(
    Arc::new(source),                                // flaxative-platform's HttpRangeSource
    OpenOptions { autoplay: true, ..OpenOptions::default() },
    Box::new(move |frame| bus.publish(VideoKey::Media { id }, frame)),
    Some(Arc::new(media_audio_adapter)),             // flaxative-audio's MediaAudio, latency added
    tx,
);
// events: Opened(MediaInfo) or Error first; then Position (≤ 4/s while playing, and after
// every seek), Buffering(bool), Ended (not when looping), Error, and Hardware(kind) when the
// decoder in use is not the one Opened named (hardware handed the stream to software).
player.seek(Duration::from_secs(10));
player.set_rate(1.5);
drop(player);                                        // stops and joins its threads (#1389)
```

- **Threads.** `Player::open` returns at once. The demux thread opens the file, reads packets,
  decodes and queues the sound, and handles commands; the video thread decodes, converts and
  shows frames, and watches for stalled reads. The demuxer stops reading at 2 s of queued
  sound, or at 32 queued video packets while at least 200 ms of sound is queued, and at 256
  queued video packets in any case. When the sound runs dry with those 256 queued (a file
  whose sound ends before its pictures), the video follows the wall clock until sound comes
  again, instead of freezing until the end of the file (#469).
- **Seeking** is exact: the keyframe before the target, then the decoders discard up to it;
  the audio output is flushed and the clock re-based, then `Position(target)`. The first frame
  after a seek is shown even while paused, and so is the first frame of a player opened
  without `autoplay` (its picture, as a browser's `<video>`). Seeking past the end ends.
- **The end.** `Ended` leaves the player paused at the end; `play` starts again from 0, a seek
  shows that frame. With `looping`, the player seeks to 0 instead (no `Ended`).
- **Rate** changes re-base the clock; with sound, the player re-seeks to where it is so the
  queued sound made at the old rate is not heard.
- **Limits.** At most `MAX_PLAYERS = 10` players at once, process-wide (eight for the store, two
  for the video behind the client while another takes its place): the next one gets `Error(Unsupported("too many players"))`. Corrupt, truncated or non-media input ends in
  `Error`, never a panic; a file cut short whose index is whole (a faststart MP4) plays what
  is there, then ends in `Error(Decode)` rather than `Ended`. An audio-only file opened
  without an `AudioOut` is `Error(Unsupported)`. FFmpeg's own log is silenced below fatal; the player reports through
  events.
- **`h264::decode_annex_b(units)`** (#229): decodes a short Annex B H.264 stream with
  FFmpeg's software decoder (one thread, damage reported as an error), pictures as I420.
- **`--debug-info`**: `ffmpeg_info()` (`avcodec`, `avformat`, `avutil` versions, `license`;
  `unavailable` when the libraries cannot be used), `ffmpeg_check()` and `hardware_decoders()`.
- **`ffmpeg_check() -> Result<(), String>`** (#1577): the bundled FFmpeg is the one this process
  reaches: on Windows its DLLs load; avutil, avcodec and avformat are of the bound major version
  and not older; and the decoders playback needs are there (h264, hevc, vp8, vp9, libdav1d,
  aac, opus, mp3). The app logs it at start-up (`ffmpeg check: ok` or `ffmpeg check: failed`)
  and prints it in `--debug-info`; `cargo xtask package` refuses a Windows exe whose report
  does not say `ffmpeg check: ok`. When the libraries cannot be used (a missing DLL, a wrong
  version), a player ends in `Error(Unsupported)`, `h264::decode_annex_b` and the encoder fail,
  and nothing calls into FFmpeg.

### FFmpeg on Windows

LiveKit's prebuilt Windows `webrtc.lib`, linked into the same executable by `flaxative-voice`,
carries Chromium's own FFmpeg as static objects: `avcodec_*`, `avformat_*` and `av_*` with
only Chromium's decoders and demuxers (H.264, AAC, MP3, Opus, Vorbis, FLAC, PCM): no VP8, VP9,
AV1 or HEVC, no encoder, no muxer, no hardware decoding. The static library sits inside
`webrtc-sys`'s rlib, which rustc puts on the linker's command line before every upstream
`dylib` library (the bundled FFmpeg's import libraries), so the MSVC linker resolved this
crate's plain references to `avcodec_send_packet` & co. to Chromium's copy: the shipped
`flaxative.exe` imported nothing from `avcodec-62.dll`, `avformat-62.dll` or `avutil-60.dll`
(#1577). Reordering the link is not a sound fix: it depends on the linker's library search
order, the objects libwebrtc's own H.264 decoder pulls in define the same names (a clash with
the import libraries' thunks), and whatever resolved to our DLLs would redirect that decoder
too.

So on Windows the vendored `rusty_ffmpeg` (`third_party/rusty_ffmpeg/PATCHES.md`) turns every
non-variadic avutil, avcodec and avformat function of the binding into a Rust function of the
same name and signature that calls the bundled DLL's export, looked up by name once
(`GetProcAddress`; `rusty_ffmpeg::fluxer_dll`, which loads `avcodec-62.dll`,
`avformat-62.dll` and `avutil-60.dll` by their full path beside the executable, or from an
absolute `PATH` entry for a test binary; never by bare name). Every call of this crate, through `rsmpeg`'s wrappers or `ffi::`
directly, playback, `h264` and the encoder alike, reaches the bundled DLLs; nothing is
resolved against `webrtc.lib`, whose own H.264 decoder keeps Chromium's copy to itself. The
executable no longer imports those three DLLs (it loads them at run time); swscale, swresample
and avfilter, which Chromium does not carry, stay ordinary imports. The variadic functions of
those three (`av_log` & co.) cannot be forwarded and are left out of the Windows binding, so
calling one does not compile. Linux's
`libwebrtc.a` carries no FFmpeg, so nothing changes there.

### Tests

No test needs a GPU, a display or the network. `tests/support/clips.rs` encodes
`flaxative_video::TestPattern` frames (and a 440 Hz tone) as MPEG-4 Part 2 + AAC in MP4, in
memory, with the bundled LGPL encoders, and can move the `moov` box to the front
(`faststart`). `tests/fixtures/` holds three vendored clips of at most 20 KB (H.264 + AAC in
MP4, VP9 + Opus in WebM, AV1 in WebM), made by `tools/ffmpeg/make-fixtures.sh` with any
ffmpeg; they are data, no GPL code ships. `tests/player.rs` covers opening, frame order,
exact seeking, looping, the end, the audio and monotonic clocks (injected), pause, rate,
downscaling, truncated and garbage input, reading only the head of a faststart MP4,
buffering, the player limit and shutdown; `tests/decode.rs` the fixtures, BT.709 → BT.601
limited conversion and the hardware preference. Player tests of one binary run one at a time
(the player limit is process-wide). `tests/hw.rs` decodes with VAAPI (Linux) or D3D11VA
(Windows) only with `FLUXER_HW_DECODER_TESTS=1`, on a machine with a GPU.

Building needs the pinned FFmpeg: `cargo xtask ci` fetches it and sets the variables;
otherwise run `cargo xtask ffmpeg env` and apply what it prints. The build script gives this
crate's Linux test binaries a `RUNPATH` to `$FLUXER_FFMPEG_DIR/lib`.

## What it depends on

- `rsmpeg` (MIT; pinned with `=`), and through it `rusty_ffmpeg` (MIT, bindings generated with
  `bindgen` 0.72 at build time, so building needs libclang). `rsmpeg` is the published crate;
  `rusty_ffmpeg` is vendored under `third_party/` to use the workspace's bindgen 0.72
  (`third_party/rusty_ffmpeg/PATCHES.md`), and on Windows to call avutil, avcodec and
  avformat through the bundled DLLs (above); this crate names it directly on Windows only, for
  its DLL loader. Both link all seven FFmpeg libraries, so the bundled FFmpeg has `libavdevice`,
  with no device in it (`tools/ffmpeg`, revision 2).
- The shared FFmpeg libraries of `tools/ffmpeg/ffmpeg.lock` at build and run time
  (LGPL-2.1-or-later, linked dynamically).
- `flaxative-video` (frames, the BT.601 conversion), `thiserror`, `tracing`.
- Not `flaxative-audio`, `tokio` or `reqwest`: sound and bytes go through the two traits (the
  encode tests use `flaxative-audio` and `tempfile` as dev-dependencies, to decode with symphonia
  and compare the waveform).

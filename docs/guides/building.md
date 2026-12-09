# Building and testing Flaxative

Building from source, the bundled FFmpeg, hardware video encoding, the tests and CI, and how the repository is laid out. Back to the [README](../../README.md).

## Build, run, and develop with Nix

The Flaxative package and development shell support `x86_64-linux` with Nix flakes enabled.
Run each command from the checkout.

### Build

Build the release package with Rust 1.100. The `result` symlink points to the build output.

```sh
nix build
```

A consuming flake with this repository as its `flaxative` input can reference
`inputs.flaxative.packages.${pkgs.stdenv.hostPlatform.system}.flaxative`.

### Run

Open the client in the current graphical session.

```sh
nix run
```

`nix run . -- --debug-info` prints diagnostics without opening a window.

### Develop

Enter the development shell with Rust 1.100, Clippy, rustfmt, and the package's native dependencies.

```sh
nix develop
```

The shell provides a Cargo configuration for using the locked sources offline.

```sh
cargo --config "$FLAXATIVE_CARGO_CONFIG" check --offline --locked --workspace
cargo --config "$FLAXATIVE_CARGO_CONFIG" run --offline --locked -p flaxative -- --devserver
```

`nix fmt` formats the Nix files with Alejandra.

### Validate the flake

Evaluate the flake and verify that the packaged executable can print its command-line help in
the Nix sandbox.

```sh
nix flake check
```

## Build from source

Rust 1.98.1 (pinned in `rust-toolchain.toml`; `rustup` installs it on first use). On
Debian or Ubuntu the build needs:

```sh
sudo apt-get install build-essential pkg-config curl git file libssl-dev libdbus-1-dev \
  libwayland-dev libxkbcommon-dev libvulkan-dev libasound2-dev libpipewire-0.3-dev \
  libfontconfig1-dev libglib2.0-dev libva-dev
```

The LiveKit SDK's `webrtc-sys` compiles its C++ glue with clang 21 or newer (GCC is
refused): set `CXX=clang++-21`. CI builds on Ubuntu 22.04 (the glibc 2.35 baseline) with
clang from apt.llvm.org and PipeWire headers newer than the stock ones;
`tools/ci/linux-packages.sh` is the exact recipe.

On Windows: the MSVC toolchain and the Windows SDK (its `rc.exe` embeds the icon); for
`cargo xtask package` also the .NET 8 SDK with `DOTNET_ROOT` set (the pinned Velopack `vpk`
is a .NET tool, installed by xtask into the target directory) and a release `--version`.

```sh
cargo run -p flaxative                     # the client
cargo run -p flaxative -- --devserver      # against recorded fixtures: no account, no network
cargo xtask ci                          # what CI runs (see Testing)
cargo xtask package --target linux      # dist/Flaxative-<version>-linux-x86_64.AppImage
cargo xtask package --target windows --version 2026.1113.1  # dist/Flaxative-…-win-x64-Setup.exe
cargo xtask ffmpeg fetch                # the pinned LGPL FFmpeg (ci and package do it too)
```

`--devserver` logs in as a demo user on an in-process fixture server and touches neither
your settings, your keyring nor your cache; it is how every task is developed and tested.
`--devserver <scenario>` plays another scenario of `fixtures/scenarios/` (`voice` for voice
channels with a fake room, `multi` for two instances at once); the `registration` ones
(`registration`, `registration_refused`, `registration_under_age`, `registration_closed`,
`registration_approval`) and the `forgot_password` ones (`forgot_password`,
`forgot_password_expired`, `forgot_password_email`) start at the login screen instead.
The other `xtask` commands (`gen-theme`, `vendor-spec`, `extract-parity`, `parity-check`,
`check-manifest`) are described in `xtask/README.md`.

### FFmpeg

Video playback links a pinned LGPL build of FFmpeg 8.0 with dav1d (`tools/ffmpeg/`:
`ffmpeg.lock` holds the versions, the build revision and the checksums,
`configure-flags.txt` the configuration, `build.sh` the recipe; `tools/ffmpeg/README.md`
explains them). The current archives are revision 2, which adds libavdevice (with no device
in it) and carries no paths of the build machine. Nobody builds FFmpeg to build the client:
`cargo xtask ffmpeg fetch` downloads the prebuilt archive for the host from the Forgejo
release `ffmpeg-<version>-r<revision>` into the target directory and checks its SHA-256 and
its licence, and `eval "$(cargo xtask ffmpeg env)"` (PowerShell: `cargo xtask ffmpeg env |
Invoke-Expression`) sets what the Rust build and the tests need. `cargo xtask ci` and
`cargo xtask package` do both themselves. Without network access to the release,
`cargo xtask ffmpeg build` builds the archive from source (needs `nasm`, `meson`, `ninja`,
`patchelf`, `libva-dev`; `mingw-w64` and `llvm` for `--target windows`).

### Hardware video encoding

Screen sharing encodes in software (libvpx, libaom, OpenH264) everywhere. On Windows the
H.264 hardware encoder is MediaFoundation's, per GPU (`crates/flaxative-mf`). On Linux x86-64 a
build can also encode on the GPU; whether it does is decided when `webrtc-sys` is built, and
checked again at run time:

- **VAAPI** (Intel, AMD; H.264): compiled in when `pkg-config` finds libva's headers
  (`libva-dev` above; `libva` on Fedora and Arch). CI and the release packages have it. The
  SDK loads `libva.so.2` and `libva-drm.so.2` only when the client looks for an encoder; the
  bundled FFmpeg links them, which is why the package declares them ([Installing](install.md)). At run
  time every render node (`/dev/dri/renderD128` …) is tried with the default driver, then with
  the driver of its kernel driver (`amdgpu`: radeonsi; `i915`/`xe`: iHD, then i965), so a
  `LIBVA_DRIVER_NAME` meant for another GPU (such as `nvidia`, which only decodes) does not
  hide an AMD or Intel encoder (#857). Measured on an AMD Radeon 610M (radeonsi) at 1280×720
  to 2560×1440 at 60 fps; Intel is untested. Without libva at build time the build log says
  `libva not found; building without hardware accelerated video codecs`.
- **NVENC** (NVIDIA; H.264, H.265, AV1, plus NVDEC decoding): compiled in only when the
  CUDA toolkit's `cuda.h` is found, in `$CUDA_HOME/include` (default `/usr/local/cuda`).
  CI's Linux job and the Linux release packages have it: they install NVIDIA's
  `cuda-cudart-dev-12-9` (headers only), so a release AppImage on an NVIDIA machine reports
  `hardware_encoders: ["nvenc", …]`. `libcuda`, `libnvidia-encode` and `libnvcuvid` come with
  the NVIDIA driver and are loaded at run time; without them the package runs as without
  NVENC. To build with it yourself, install the CUDA headers (the toolkit, or that package's
  `cuda.h`), then build in a clean target directory so that `webrtc-sys` runs its build script
  again:

  ```sh
  CUDA_HOME=/opt/cuda CARGO_TARGET_DIR=target-nvenc cargo xtask package --target linux
  ```

  The build log no longer says `cuda.h not found`. H.264 at 1280×720, 1920×1080 and
  2560×1440 at 60 fps was measured on an RTX 5090 (#764; `third_party/webrtc-sys/PATCHES.md`
  has the patch that lifted NVENC's 720p30 limit for H.264).
- **Which GPU** (#857): the client lists the GPUs (DRM cards, their kind as Vulkan reports
  it, and which one has the monitors), and a share tries the encoder of the GPU the display
  is on first, then the other GPUs' (discrete before integrated), then the software encoder;
  an encoder that cannot start or breaks mid-share gives way to the next. "Encoding GPU"
  (Advanced → Media → Configure, shown with two GPUs or more that encode) picks one GPU,
  tried alone before software. `flaxative --debug-info` prints the GPUs and the order
  (`encoder gpu:`, `encoder order:`), and each share logs it (`voice: screen share encoder
  order`). `FLUXER_ENCODER_GPU=<GPU id or render node>` picks a GPU like the setting does
  (a diagnostic).

The log line `voice: video codecs probed` names the hardware encoders found
(`hardware_encoders`), `voice: screen share published` the backend each share asked for, and
`voice: screen share encoder` the encoder that actually runs (`implementation`, and `hardware`
as WebRTC reports it), again whenever it changes. The "Encoder path" setting (auto, prefer
hardware, prefer software) chooses between hardware and software for each share. A hardware
encoder that cannot start falls back to the next one and, last, to the software one: with
"Prefer hardware" or a GPU picked under "Encoding GPU" the app says so once ("Hardware encoder
unavailable").

## Testing

`cargo xtask ci` runs exactly what CI runs, stopping at the first failure: the FFmpeg fetch,
`cargo fmt --check`, clippy with `-D warnings` (and a check that the Flaxative Preview build
compiles), `cargo deny`, the core isolation check (`flaxative-core` never depends on iced, wgpu,
winit, reqwest or tokio-tungstenite), the parity check, the workspace's tests (several test
binaries at a time; they include the `CHANGELOG.md` format check) and the vendored crates'
tests.
`xtask/README.md` lists every step. A failed test is retried once; one that passes on retry
is reported as flaky and does not fail the run, and known-flaky tests are quarantined in
`tools/ci/quarantine.toml`, each with its issue.

- **Screenshot tests** (`FLUXER_SCREENSHOT_TESTS=1`): `crates/flaxative-ui/tests/screenshots.rs`
  draws the screens offscreen with wgpu and compares them with the golden images in
  `fixtures/golden/` (Dark and Light), failing when more than 0.5 % of the pixels differ. The
  goldens are drawn on lavapipe, Mesa's software Vulkan driver, as on the CI runner, which has
  no GPU; redraw them on lavapipe too. `docs/screenshots/README.md` lists every test and the
  state it shows.
- **LiveKit interop** (`FLUXER_LIVEKIT_TESTS=1`): voice, screen share and camera against a
  real `livekit-server` (v1.12.0, fetched by `tools/livekit-test-server.sh`), which the step
  starts on loopback with free ports and a key pair of its own.
- **CI** (`.forgejo/workflows/ci.yaml`) runs `cargo xtask ci` on Linux (an Ubuntu 22.04
  container, with the screenshot and LiveKit tests) and on Windows for every push to an
  integration branch. On Windows the renderer tests (`flaxative-ui`'s integration tests) draw
  with wgpu's GL backend on Mesa's software OpenGL (llvmpipe, put next to the test binaries
  by `tools/ci/mesa-opengl.ps1`) and run only for the pushes that start a nightly release
  build (or a dispatch that asks for them); Linux runs them on every push.
- **Releases** (`.forgejo/workflows/release.yaml`): a green push to a release branch packages
  both targets, starts each package on a clean machine (the AppImage in a bare Ubuntu 24.04
  with only the declared libraries, the installer as a silent install and uninstall) and only
  then publishes. `tools/release/README.md` describes the manifest, the changelog and the
  feeds; `.forgejo/workflows/preview.yaml` builds the separate Flaxative Preview test build
  on demand.

## Layout

| Path | What |
| --- | --- |
| `apps/flaxative` | the package and binary `flaxative`: effect runtime, configuration, logging |
| `crates/fluxer-proto` | wire types (REST models, gateway events), pure data |
| `crates/fluxer-api` | REST client |
| `crates/fluxer-gateway` | gateway state machine and WebSocket transport |
| `crates/flaxative-core` | application state and reducers; no I/O, no UI |
| `crates/flaxative-ui` | iced views and widgets, the theme, the overlay's renderer, the screenshot harness; no I/O |
| `crates/flaxative-platform` | OS adapters: paths, settings file, keyring, cache, images, notifications, tray, shortcuts, overlay windows, game detection, updates |
| `crates/flaxative-voice` | voice transport: one LiveKit room per call |
| `crates/flaxative-audio` | audio devices, the microphone's processing, the playback mixer, soundboard clips |
| `crates/flaxative-capture` | screen, window, stream audio and camera capture |
| `crates/flaxative-video` | video frames, conversions and the `FrameBus` that carries them to the views |
| `crates/flaxative-mf` | MediaFoundation's H.264 encoder on Windows |
| `crates/flaxative-media-playback` | video and audio playback with the bundled FFmpeg |
| `crates/flaxative-speech` | read aloud: eSpeak NG phonemes and system voice, the Kokoro session, the voice catalogue, WinRT voices |
| `crates/flaxative-emoji` | Unicode emoji data and the original client's emoji rules |
| `crates/flaxative-status-api` | the companion-apps status server (`127.0.0.1:21863`) |
| `crates/fluxer-devserver` | fixture server for development and tests |
| `xtask` | repository tasks (`cargo xtask ...`) |
| `third_party` | vendored and patched crates (`third_party/README.md`) |
| `packaging` | AppImage and Windows installer files, icons, licence notices |
| `tools` | FFmpeg recipe, CI and release scripts |
| `fixtures` | recorded REST and gateway data, scenarios, golden images |
| `docs` | specs and plans (`superpowers/`), parity lists, acceptance records, guides, screenshots |

Every crate has a `README.md` saying what it does, how to use it and what it depends on.

## Documents

- `docs/superpowers/specs/2026-11-11-fluxer-native-program-overview.md`: the sub-projects
  and their order; the other specs and the plans in `docs/superpowers/` describe each one.
- `docs/parity/README.md`: what each parity list covers and how it is checked.
- `docs/acceptance/`: the owner's checks per sub-project, and what is still open.
- `docs/guides/graphics.md`: sizes and formats of every picture you can upload.
- `docs/superpowers/specs/2026-11-13-fluxer-native-autoupdate-design.md` and
  `tools/release/README.md`: update channels, the manifest and the feeds.
- `CHANGELOG.md`: what changed for users, and how to write it.

Agents and contributors: read `CLAUDE.md` first.

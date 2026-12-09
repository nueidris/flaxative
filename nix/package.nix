{
  lib,
  stdenv,
  rustPlatform,
  src,
  gitSha,
  fetchurl,
  runCommand,
  unzip,
  pkg-config,
  llvmPackages_21,
  autoPatchelfHook,
  addDriverRunpath,
  patchelf,
  makeWrapper,
  alsa-lib,
  dbus,
  fontconfig,
  glib,
  libdrm,
  libgbm,
  libglvnd,
  libva,
  libx11,
  libxcb,
  libxcomposite,
  libxcursor,
  libxdamage,
  libxext,
  libxfixes,
  libxi,
  libxkbcommon,
  libxrandr,
  openssl,
  pipewire,
  vulkan-loader,
  wayland,
  xdg-utils,
}: let
  unpackArtifact = name: lock: let
    artifact = (builtins.fromTOML (builtins.readFile lock)).artifacts.linux-x86_64;
  in
    runCommand name
    {
      src = fetchurl {inherit (artifact) url sha256;};
    }
    ''
      mkdir "$out"
      tar -xf "$src" -C "$out"
    '';
  ffmpeg = unpackArtifact "flaxative-ffmpeg" ../tools/ffmpeg/ffmpeg.lock;
  espeak = unpackArtifact "flaxative-espeak-ng" ../tools/espeak-ng/espeak-ng.lock;
  onnxruntime = unpackArtifact "flaxative-onnxruntime" ../tools/onnxruntime/onnxruntime.lock;
  cxx = "${llvmPackages_21.clang}/bin/clang++";

  # Match webrtc-sys-build 0.3.21 in Cargo.lock, including its sysroot and libc++ headers.
  webrtc =
    runCommand "webrtc-a545de4"
    {
      nativeBuildInputs = [unzip];
      src = fetchurl {
        url = "https://github.com/livekit/rust-sdks/releases/download/webrtc-a545de4/webrtc-linux-x64-release.zip";
        sha256 = "2ece73b9a72a2cacd73d0c62ac3a414e202f37885c3c8f49dddb43c1443ac0bd";
      };
    }
    ''
      unzip -q "$src"
      mv linux-x64-release "$out"
    '';

  # WebRTC needs the CUDA driver header at build time. The driver is loaded at run time.
  cudaHeaders =
    runCommand "cuda-driver-headers-12.9"
    {
      src = fetchurl {
        url = "https://developer.download.nvidia.com/compute/cuda/redist/cuda_cudart/linux-x86_64/cuda_cudart-linux-x86_64-12.9.79-archive.tar.xz";
        sha256 = "1f6ad42d4f530b24bfa35894ccf6b7209d2354f59101fd62ec4a6192a184ce99";
      };
    }
    ''
      mkdir -p "$out/include"
      tar -xOf "$src" --wildcards '*/include/cuda.h' > "$out/include/cuda.h"
      test -s "$out/include/cuda.h"
    '';

  # Winit, wgpu, the desktop portal and WebRTC load these libraries by soname.
  runtimeLibraries = [
    dbus
    libdrm
    libgbm
    libglvnd
    libva
    libx11
    libxcb
    libxcomposite
    libxcursor
    libxdamage
    libxext
    libxfixes
    libxi
    libxkbcommon
    libxrandr
    pipewire
    vulkan-loader
    wayland
  ];

  buildEnvironment = {
    CXX = cxx;
    # cc-rs reads the target-specific compiler before the stdenv's HOST_CXX.
    CXX_x86_64_unknown_linux_gnu = cxx;
    CUDA_HOME = cudaHeaders;
    LK_CUSTOM_WEBRTC = webrtc;
    FLUXER_ESPEAK_NG_DIR = espeak;
    FLUXER_FFMPEG_DIR = ffmpeg;
    FFMPEG_PKG_CONFIG_PATH = "${ffmpeg}/lib/pkgconfig";
    # Resolve the bundled FFmpeg libraries' VA-API dependencies during the final link.
    NIX_LDFLAGS = "-rpath-link ${lib.getLib libva}/lib";
  };
in
  rustPlatform.buildRustPackage {
    pname = "flaxative";
    inherit src;
    version = (builtins.fromTOML (builtins.readFile ../Cargo.toml)).workspace.package.version;

    cargoLock = {
      lockFile = ../Cargo.lock;
      outputHashes."fluxer_markdown_parser-0.1.0" = "sha256-mFTS0if4wQCcBbVOSx1Gb3+WL9GnSbdZVo5eqipZEu8=";
    };
    cargoBuildFlags = [
      "--locked"
      "--package"
      "flaxative"
      "--bin"
      "flaxative"
    ];
    buildNoDefaultFeatures = true;
    # Keep the Cargo features that select bundled libraries, including SQLite.
    dontCargoUseSystemLibs = true;
    # The workspace suite is run by cargo xtask ci, which prepares its own fixtures and libraries.
    doCheck = false;
    strictDeps = true;

    nativeBuildInputs = [
      addDriverRunpath
      autoPatchelfHook
      makeWrapper
      patchelf
      pkg-config
      rustPlatform.bindgenHook
    ];

    buildInputs = [
      alsa-lib
      dbus
      fontconfig
      glib
      libva
      libxkbcommon
      openssl
      pipewire
      stdenv.cc.cc.lib
      wayland
    ];

    env =
      buildEnvironment
      // {
        FLAXATIVE_PACKAGE = "1";
        FLUXER_GIT_SHA = gitSha;
      };

    passthru = {
      devEnvironment =
        buildEnvironment
        // {
          FLUXER_ORT_DYLIB = "${onnxruntime}/lib/libonnxruntime.so.1";
        };
      devLibraryPath = lib.makeLibraryPath (
        [
          stdenv.cc.cc.lib
          stdenv.cc.cc.libgcc
        ]
        ++ runtimeLibraries
      );
    };

    postInstall = ''
      mkdir -p "$out/lib/flaxative" "$out/share/flaxative"
      cp -a ${ffmpeg}/lib/*.so* "$out/lib/flaxative/"
      install -m755 ${espeak}/lib/libespeak-ng.so.1 ${onnxruntime}/lib/libonnxruntime.so.1 "$out/lib/flaxative/"
      cp -r ${espeak}/espeak-ng-data "$out/share/flaxative/"
      find "$out/lib/flaxative" -type f -exec chmod u+w {} +

      mkdir -p "$out/share/applications" "$out/share/icons"
      substitute packaging/linux/flaxative.desktop "$out/share/applications/flaxative.desktop" \
        --replace-fail 'Exec=flaxative ' "Exec=$out/bin/flaxative "
      cp -r packaging/linux/icons/hicolor "$out/share/icons/"
      install -Dm644 packaging/linux/flaxative.svg "$out/share/icons/hicolor/scalable/apps/flaxative.svg"

      doc="$out/share/doc/flaxative"
      install -Dm644 LICENSE "$doc/LICENSE"
      install -Dm644 -t "$doc/licenses/ffmpeg" packaging/licenses/ffmpeg/COPYING.LGPLv2.1 \
        tools/ffmpeg/ffmpeg.lock tools/ffmpeg/configure-flags.txt ${ffmpeg}/buildinfo.toml
      install -Dm644 -t "$doc/licenses/dav1d" packaging/licenses/dav1d/COPYING
      install -Dm644 -t "$doc/licenses/espeak-ng" packaging/licenses/espeak-ng/COPYING \
        tools/espeak-ng/espeak-ng.lock ${espeak}/buildinfo.txt
      install -Dm644 -t "$doc/licenses/onnxruntime" ${onnxruntime}/{LICENSE,ThirdPartyNotices.txt}
    '';

    # Patch the prebuilt libraries, then add the application's dlopen paths after RPATH shrinking.
    dontAutoPatchelf = true;
    postFixup = ''
      autoPatchelf -- "$out/lib/flaxative"
      patchelf --add-rpath "$out/lib/flaxative:${lib.makeLibraryPath runtimeLibraries}" "$out/bin/flaxative"
      addDriverRunpath "$out/bin/flaxative"
      for library in "$out/lib/flaxative/"*.so*; do
        if [[ ! -L "$library" ]]; then
          addDriverRunpath "$library"
        fi
      done
      wrapProgram "$out/bin/flaxative" --prefix PATH : "${lib.makeBinPath [xdg-utils]}"
    '';

    meta = {
      description = "Native desktop client for Fluxer";
      homepage = "https://git.forked.io/charles/fluxer-native";
      license = lib.licenses.agpl3Plus;
      mainProgram = "flaxative";
      platforms = ["x86_64-linux"];
    };
  }

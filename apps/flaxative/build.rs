//! Bakes the git commit into the binary as `FLUXER_GIT_SHA`, for `--debug-info`, panic
//! reports and the gateway's `build_version`.
//!
//! A packaging build can set `FLUXER_GIT_SHA` itself (a source archive has no `.git`);
//! without git and without the variable the value is `unknown`.
//!
//! It also bakes the release (auto-update spec §3.1): `FLUXER_RELEASE_VERSION` (`YYYY.MMDD.N`)
//! and `FLUXER_RELEASE_CHANNEL` (`nightly` or `stable`), which `cargo xtask package` sets for a
//! release version and nothing sets otherwise. Both are passed on as they are, empty when unset
//! (`debug_info::RELEASE` is then `None`: a development build, whose updater is off); a value of
//! another shape fails the build rather than baking a release the updater cannot read.
//!
//! On Linux it gives the binary its `RUNPATH` to the FFmpeg libraries of video playback
//! ([`ffmpeg_runpath`]).
//!
//! On Windows it also embeds the application icon (`packaging/windows/flaxative.ico`)
//! and a version resource into `flaxative.exe`. That needs the Windows SDK's resource compiler
//! (`rc.exe`, found through the registry or the `RC_PATH` variable). Without it a normal
//! build warns and goes on without an icon; a packaging build (`cargo xtask package`, which
//! sets `FLUXER_REQUIRE_ICON=1`) fails.

use std::process::Command;

#[cfg(windows)]
#[path = "../../crates/flaxative-core/src/branding.rs"]
mod branding;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=FLUXER_GIT_SHA");

    let sha = std::env::var("FLUXER_GIT_SHA")
        .ok()
        .filter(|sha| !sha.trim().is_empty())
        .or_else(|| git(&["rev-parse", "--short=12", "HEAD"]))
        .unwrap_or_else(|| "unknown".to_owned());
    println!("cargo:rustc-env=FLUXER_GIT_SHA={}", sha.trim());

    println!("cargo:rerun-if-env-changed=FLUXER_RELEASE_VERSION");
    println!("cargo:rerun-if-env-changed=FLUXER_RELEASE_CHANNEL");
    let version = std::env::var("FLUXER_RELEASE_VERSION").unwrap_or_default();
    let channel = std::env::var("FLUXER_RELEASE_CHANNEL").unwrap_or_default();
    let version = version.trim();
    let channel = channel.trim();
    assert!(
        version.is_empty() || is_release_version(version),
        "FLUXER_RELEASE_VERSION must be YYYY.MMDD.N, got `{version}`"
    );
    assert!(
        matches!(channel, "" | "nightly" | "stable"),
        "FLUXER_RELEASE_CHANNEL must be nightly or stable, got `{channel}`"
    );
    println!("cargo:rustc-env=FLUXER_RELEASE_VERSION={version}");
    println!("cargo:rustc-env=FLUXER_RELEASE_CHANNEL={channel}");

    // Rebuild when the checked-out commit changes: `logs/HEAD` grows with every commit,
    // checkout and merge (also in a worktree, whose `.git` is a file).
    for path in ["HEAD", "logs/HEAD"] {
        // A path that does not exist (a shallow CI checkout has no reflog) would make
        // cargo rebuild every time.
        if let Some(path) = git(&["rev-parse", "--path-format=absolute", "--git-path", path])
            && std::path::Path::new(path.trim()).exists()
        {
            println!("cargo:rerun-if-changed={}", path.trim());
        }
    }

    ffmpeg_runpath();

    #[cfg(windows)]
    embed_windows_resources();
}

/// Where the Linux binary finds the FFmpeg libraries of video playback (Text chat 68): in the
/// AppImage, `$ORIGIN/../lib/flaxative` (`xtask/src/package.rs`); in a development build, also
/// the fetched FFmpeg (`FLUXER_FFMPEG_DIR/lib`, set by `cargo xtask ci` and
/// `cargo xtask ffmpeg env`), unless `FLAXATIVE_PACKAGE=1` asks for the package's only. The test
/// binaries get the same. Windows finds the DLLs next to the exe (or through `PATH`).
fn ffmpeg_runpath() {
    println!("cargo:rerun-if-env-changed=FLUXER_FFMPEG_DIR");
    println!("cargo:rerun-if-env-changed=FLAXATIVE_PACKAGE");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") {
        return;
    }
    let package = std::env::var("FLAXATIVE_PACKAGE").is_ok_and(|value| value == "1");
    let mut paths = vec!["$ORIGIN/../lib/flaxative".to_owned()];
    if !package && let Some(dir) = std::env::var_os("FLUXER_FFMPEG_DIR") {
        paths.push(
            std::path::Path::new(&dir)
                .join("lib")
                .to_string_lossy()
                .into_owned(),
        );
    }
    // eSpeak NG (read aloud), linked through `flaxative-speech`: the fetched one in development.
    println!("cargo:rerun-if-env-changed=FLUXER_ESPEAK_NG_DIR");
    if !package && let Some(dir) = std::env::var_os("FLUXER_ESPEAK_NG_DIR") {
        paths.push(
            std::path::Path::new(&dir)
                .join("lib")
                .to_string_lossy()
                .into_owned(),
        );
    }
    // Link against the pinned FFmpeg, not one installed on the build machine: `alsa-sys`
    // (through cpal) adds `-L /usr/lib` when pkg-config names it, and a system FFmpeg there
    // (another major version) would win the `-lavcodec` lookup. The package's own search path
    // comes first on the linker's command line.
    if let Some(dir) = std::env::var_os("FLUXER_FFMPEG_DIR") {
        let lib = std::path::Path::new(&dir).join("lib");
        println!("cargo:rustc-link-search=native={}", lib.display());
    }
    let arg = format!("-Wl,--enable-new-dtags,-rpath,{}", paths.join(":"));
    println!("cargo:rustc-link-arg-bins={arg}");
    if !package {
        println!("cargo:rustc-link-arg-tests={arg}");
    }
}

/// The application icon, relative to this crate.
#[cfg(windows)]
const ICON: &str = "../../packaging/windows/flaxative.ico";

/// Icon and version resource for the `flaxative` binary only (the library and the test
/// binaries of this package get none). `cfg(windows)` is the build machine; the target is
/// checked at run time, as build scripts must.
#[cfg(windows)]
fn embed_windows_resources() {
    println!("cargo:rerun-if-changed={ICON}");
    println!("cargo:rerun-if-env-changed=FLUXER_REQUIRE_ICON");
    println!("cargo:rerun-if-env-changed=RC_PATH");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    // Absolute, so it does not matter which directory the resource compiler is started in.
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_owned());
    let icon = std::path::Path::new(&manifest_dir).join(ICON);
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon(&icon.to_string_lossy());
    // Explorer/Task Manager share the runtime's visible name; the binary filename,
    // installer identity and user storage remain their established values.
    println!("cargo:rerun-if-changed=../../crates/flaxative-core/src/branding.rs");
    let name = branding::name(std::env::var_os("CARGO_FEATURE_PREVIEW").is_some());
    resource.set("ProductName", name);
    resource.set("FileDescription", name);
    if let Err(error) = resource.compile_for("flaxative") {
        let required = std::env::var("FLUXER_REQUIRE_ICON").is_ok_and(|value| value == "1");
        assert!(
            !required,
            "cannot embed the icon and version resource into flaxative.exe: {error}"
        );
        println!("cargo:warning=flaxative.exe is built without icon and version resource: {error}");
    }
}

/// `YYYY.MMDD.N` in ASCII digits.
fn is_release_version(version: &str) -> bool {
    let parts: Vec<&str> = version.split('.').collect();
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    matches!(parts.as_slice(), [year, mmdd, n]
        if year.len() == 4 && mmdd.len() == 4 && digits(year) && digits(mmdd) && digits(n))
}

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    (!text.trim().is_empty()).then_some(text)
}

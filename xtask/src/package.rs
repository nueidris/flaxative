//! `cargo xtask package --target <linux|windows>`: build the release binary and wrap it for
//! distribution (Foundation spec §8), with the pinned LGPL FFmpeg (`tools/ffmpeg`, fetched by
//! [`crate::ffmpeg`]) and its licence notices.
//!
//! - `linux` → `dist/Flaxative-<version>-linux-x86_64.AppImage`: the binary, the desktop
//!   entry, the icon and `AppRun` from `packaging/linux`, the FFmpeg libraries under
//!   `usr/lib/flaxative/` (with their soname links; each has `RUNPATH=$ORIGIN`) and the
//!   licences under `usr/share/doc/flaxative/licenses/{ffmpeg,dav1d}/` (with those of the
//!   bundled assets under `…/licenses/assets/`, [`notices`]), squashed by
//!   `appimagetool`. The tool and the AppImage runtime it prepends are downloaded once (with
//!   `curl`) into the target directory and must match the SHA-256 pinned here; the tool also
//!   needs `file`. The binary is built with `FLAXATIVE_PACKAGE=1`, so its only `RUNPATH` is
//!   `$ORIGIN/../lib/flaxative`. Nothing else is bundled: the binary links glibc, GCC's runtime
//!   and the declared runtime dependencies (ALSA, PipeWire, GLib, libva:
//!   `libs::LINUX_DECLARED`) dynamically, everything else statically (libwebrtc included),
//!   and opens Vulkan, Wayland/X11 and D-Bus at run time, so no `linuxdeploy` pass is needed.
//! - `windows` → a Velopack installer (auto-update spec §5.3, [`velopack`]): the app folder
//!   `<target dir>/package/win-x64/app/` holds `flaxative.exe` (static C runtime and
//!   delay-loaded optional DLLs from `.cargo/config.toml`, icon and version resource from
//!   `apps/flaxative/build.rs`), the FFmpeg DLLs next to it and `licenses/…` (the LGPL lets a
//!   user replace the FFmpeg libraries, which needs them as separate DLLs, so they cannot be
//!   folded into the exe). The exe is smoke-run from there (`--debug-info`), then the pinned
//!   `vpk` packs the folder and `dist/` gets `Flaxative-<version>-win-x64-Setup.exe`, the full
//!   `Flaxative-<pack version>-nightly-full.nupkg` and `releases.nightly.json`, checked by
//!   [`velopack::check_output`]. Velopack's portable zip is deleted: there is no portable
//!   package. Needs the .NET 8 SDK (`vpk` is a .NET tool) and a release `--version`.
//!
//! Before packaging, [`libs`] reads the libraries the binary and the bundled libraries need at
//! load time and refuses one a clean machine may lack.
//!
//! Both write `dist/SHA256SUMS` (`sha256sum --check` format) covering the packages (the
//! AppImage, the Setup.exe) present in
//! the output directory. The version is `--version`, else the `native-YYYY.MMDD.N` tag on
//! `HEAD` without its prefix, else `0.0.0-dev+<sha>`.
//!
//! The release channel (auto-update spec §3.1) is `--channel`, `nightly` by default (every CI
//! build; promoting a release to stable does not rebuild it). A release version (`YYYY.MMDD.N`)
//! is baked into the binary with that channel (`FLUXER_RELEASE_VERSION`,
//! `FLUXER_RELEASE_CHANNEL`, read by `apps/flaxative/build.rs`); a development version bakes
//! neither, so that build's updater stays off. On Windows the channel is also Velopack's
//! (`vpk pack --channel`, which names `releases.<channel>.json`).
//!
//! Next to the package, `dist/<package>.asset.json` is the asset fragment the release workflow
//! builds the update manifest from (`tools/release/manifest.jq`, spec §3.2): one line,
//! `{"platform","kind","name","sha256","size"}` (`linux-x86_64`/`appimage`,
//! `windows-x86_64`/`velopack`), plus for the installer the `velopack` object
//! `{"version","feed","package":{"name","sha256","size"}}` taken from the checked `vpk` output.
//! Nothing downstream derives a file name: the workflow reads it from the fragment.
//!
//! Packaging does not cross-compile: each target is built on its own operating system, as
//! `.forgejo/workflows/release.yaml` does.

#[path = "../../crates/flaxative-core/src/branding.rs"]
mod branding;
mod libs;
mod notices;
pub(crate) mod velopack;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};
use clap::ValueEnum;
use sha2::{Digest, Sha256};

use crate::espeak_ng;
use crate::ffmpeg;
use crate::onnxruntime;

/// Prefix of release tags: `native-YYYY.MMDD.N`.
const TAG_PREFIX: &str = "native-";
/// File listing the SHA-256 of each package, next to the packages.
const SUMS_FILE: &str = "SHA256SUMS";
/// Set for the release build: `apps/flaxative/build.rs` then fails, instead of warning, when
/// it cannot embed the Windows icon.
const REQUIRE_ICON_ENV: &str = "FLUXER_REQUIRE_ICON";
/// The release version baked into the binary (`apps/flaxative/build.rs`), for a release build.
const RELEASE_VERSION_ENV: &str = "FLUXER_RELEASE_VERSION";
/// The build's default update channel, baked with the version.
const RELEASE_CHANNEL_ENV: &str = "FLUXER_RELEASE_CHANNEL";
/// Suffix of the asset fragment written next to a package.
const FRAGMENT_SUFFIX: &str = ".asset.json";
/// The installer's icon, relative to the workspace root.
const WINDOWS_ICON: &str = "packaging/windows/flaxative.ico";
/// Set for the release build: the binary's `RUNPATH` is then only `$ORIGIN/../lib/flaxative`,
/// never the development FFmpeg directory (`apps/flaxative/build.rs`).
const PACKAGE_ENV: &str = "FLAXATIVE_PACKAGE";
/// The licence files of the bundled libraries, relative to the workspace root.
const LICENSES_DIR: &str = "packaging/licenses";

/// What to package for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Target {
    /// An x86_64 AppImage.
    Linux,
    /// An x64 Velopack installer.
    Windows,
}

/// The update channel a build is made for (auto-update spec §3.1): its default channel and,
/// on Windows, its Velopack channel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum Channel {
    /// Every CI build (the default).
    #[default]
    Nightly,
    /// A dedicated stable build (nothing makes one today: stable is promoted, not rebuilt).
    Stable,
}

impl Channel {
    /// The wire name (`nightly`, `stable`), as in the manifest and Velopack's feed file.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Nightly => "nightly",
            Self::Stable => "stable",
        }
    }
}

/// Which client a package carries (multi-instance plan, Task 0; spec §13): the daily build, or
/// the Aurora Preview, which is built with the client's `preview` feature and packaged under
/// its own ids, file names, AppDir and desktop file, so it installs beside the daily build.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum Variant {
    /// Flaxative (the default).
    #[default]
    Standard,
    /// Aurora Preview.
    Preview,
}

impl Variant {
    /// Velopack's package id: the install folder (`%LocalAppData%\<id>`) and the prefix of the
    /// files `vpk` writes.
    pub fn pack_id(self) -> &'static str {
        match self {
            Self::Standard => velopack::PACK_ID,
            Self::Preview => "FlaxativePreview",
        }
    }

    /// The installer's, the shortcuts' and the uninstall entry's title:
    /// `flaxative_platform::APP_DISPLAY_NAME` of the variant.
    pub fn pack_title(self) -> &'static str {
        match self {
            Self::Standard => velopack::PACK_TITLE,
            Self::Preview => branding::name(true),
        }
    }

    /// The shortcuts' AppUserModelID: `flaxative_platform::WINDOWS_APP_USER_MODEL_ID` of the
    /// variant.
    pub fn shortcut_aumid(self) -> &'static str {
        match self {
            Self::Standard => velopack::SHORTCUT_AUMID,
            Self::Preview => "Forked.FlaxativePreview",
        }
    }

    /// `flaxative_platform::APP_ID` of the variant: the basename of the desktop file and the icon
    /// in the AppImage. Only the AppImage packaging reads it, which is not built on Windows.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn app_id(self) -> &'static str {
        match self {
            Self::Standard => "flaxative",
            Self::Preview => "flaxative-preview",
        }
    }

    /// The first part of the package file names and of the AppDir.
    fn file_prefix(self) -> &'static str {
        match self {
            // Keep the asset prefix until the release workflows and updater manifest contract
            // are migrated together; these names are consumed by CI and existing feeds.
            Self::Standard => "Flaxative",
            Self::Preview => "Flaxative-Preview",
        }
    }

    /// The client's cargo features the variant adds (`apps/flaxative/Cargo.toml`).
    fn features(self) -> &'static [&'static str] {
        match self {
            Self::Standard => &[],
            Self::Preview => &["--features", "preview"],
        }
    }
}

impl Target {
    /// The manifest's platform key of the package.
    fn platform(self) -> &'static str {
        match self {
            Self::Linux => "linux-x86_64",
            Self::Windows => "windows-x86_64",
        }
    }

    /// The manifest's asset kind of the package.
    fn kind(self) -> &'static str {
        match self {
            Self::Linux => "appimage",
            Self::Windows => "velopack",
        }
    }

    /// `std::env::consts::OS` of the machine this target is built on.
    fn os(self) -> &'static str {
        match self {
            Self::Linux => "linux",
            Self::Windows => "windows",
        }
    }

    /// File name of the `variant` package for `version`.
    fn package_name(self, variant: Variant, version: &str) -> String {
        let prefix = variant.file_prefix();
        match self {
            Self::Linux => format!("{prefix}-{version}-linux-x86_64.AppImage"),
            Self::Windows => format!("{prefix}-{version}-win-x64-Setup.exe"),
        }
    }

    /// File name of the client's executable (`[[bin]]` of `apps/flaxative/Cargo.toml`).
    fn binary_name(self) -> &'static str {
        match self {
            Self::Linux => "flaxative",
            Self::Windows => "flaxative.exe",
        }
    }
}

/// Build and package the `variant` client for `target` and `channel` from the workspace at
/// `root`.
///
/// `version` overrides the version derived from git; `out_dir` replaces `<root>/dist`.
pub fn run(
    root: &Path,
    target: Target,
    variant: Variant,
    version: Option<&str>,
    channel: Channel,
    out_dir: Option<&Path>,
) -> Result<()> {
    ensure!(
        env::consts::OS == target.os() && env::consts::ARCH == "x86_64",
        "`--target {os}` must run on {os} x86_64 (packaging does not cross-compile); this is {} {}",
        env::consts::OS,
        env::consts::ARCH,
        os = target.os(),
    );
    let version = match version {
        Some(version) => parse_version(version)?,
        None => version_from_git(root),
    };
    let out_dir = out_dir.map_or_else(|| root.join("dist"), Path::to_path_buf);
    let target_dir = cargo_target_dir(root)?;

    // Before the long build, not after it.
    #[cfg(target_os = "linux")]
    if target == Target::Linux {
        linux::require_tools()?;
    }
    if target == Target::Windows {
        velopack::pack_version(&version)?;
        velopack::install_vpk(&vpk_tools(&target_dir))?;
    }
    // An asset folder without its licence file fails here, not after the build (#1529).
    notices::collect(root)?;

    let lock = ffmpeg::read_lock(root)?;
    let ffmpeg_dir = ffmpeg::fetch(root, target)?;
    eprintln!(
        "==> xtask package: FFmpeg {} from {}",
        lock.build_name(),
        ffmpeg_dir.display()
    );

    let what = match variant {
        Variant::Standard => "flaxative",
        Variant::Preview => "flaxative (Aurora Preview)",
    };
    match release_env(&version, channel) {
        Some(_) => eprintln!(
            "==> xtask package: release build of {what} {version} ({} channel)",
            channel.as_str()
        ),
        None => eprintln!(
            "==> xtask package: release build of {what} {version} (development build, no release version)"
        ),
    }
    let binary = build_release(
        root,
        &target_dir,
        target,
        variant,
        &ffmpeg_dir,
        &version,
        channel,
    )?;
    check_load_time_libraries(&binary, target)?;
    check_deep_filter_model(root, &binary)?;

    fs::create_dir_all(&out_dir).with_context(|| format!("create {}", out_dir.display()))?;
    let work = target_dir.join("package");
    let (package, fragment) = match target {
        Target::Linux => {
            let package = out_dir.join(target.package_name(variant, &version));
            package_appimage(
                root,
                &work,
                variant,
                &binary,
                &ffmpeg_dir,
                &lock,
                &version,
                &package,
            )?;
            let fragment = asset_fragment(target, &package, None)?;
            (package, fragment)
        }
        Target::Windows => {
            let (setup, checked) = package_windows(
                root,
                &work,
                variant,
                &binary,
                &ffmpeg_dir,
                &lock,
                &version,
                channel,
                &out_dir,
            )?;
            let fragment = asset_fragment(
                target,
                &setup,
                Some(&VelopackFragment {
                    pack_version: velopack::pack_version(&version)?,
                    channel,
                    package: &checked.package,
                }),
            )?;
            (setup, fragment)
        }
    };

    let sums = out_dir.join(SUMS_FILE);
    write_sums(&out_dir, &package)?;
    let fragment = write_fragment(&out_dir, &package, &fragment)?;
    eprintln!("==> xtask package: {}", package.display());
    eprintln!("==> xtask package: {}", sums.display());
    eprintln!("==> xtask package: {}", fragment.display());
    Ok(())
}

/// What the Windows fragment records about the Velopack package.
pub(crate) struct VelopackFragment<'a> {
    /// Velopack's package version ([`velopack::pack_version`]).
    pub pack_version: String,
    /// The channel it was packed for (its feed file is `releases.<channel>.json`).
    pub channel: Channel,
    /// The full `.nupkg`, as [`velopack::check_output`] verified it.
    pub package: &'a velopack::PackageRef,
}

/// The asset fragment of `package` (auto-update spec §3.2): platform and kind from `target`,
/// the file's name, SHA-256 and size, and for the Windows installer (`velopack` is required
/// there and refused elsewhere) the `velopack` object.
pub(crate) fn asset_fragment(
    target: Target,
    package: &Path,
    velopack: Option<&VelopackFragment<'_>>,
) -> Result<serde_json::Value> {
    let name = package
        .file_name()
        .and_then(|name| name.to_str())
        .context("the package has no UTF-8 file name")?;
    let size = fs::metadata(package)
        .with_context(|| format!("read {}", package.display()))?
        .len();
    let mut fragment = serde_json::json!({
        "platform": target.platform(),
        "kind": target.kind(),
        "name": name,
        "sha256": sha256_file(package)?,
        "size": size,
    });
    match (target, velopack) {
        (Target::Windows, Some(velopack)) => {
            fragment["velopack"] = serde_json::json!({
                "version": velopack.pack_version,
                "feed": format!("releases.{}.json", velopack.channel.as_str()),
                "package": {
                    "name": velopack.package.name,
                    "sha256": velopack.package.sha256.to_ascii_lowercase(),
                    "size": velopack.package.size,
                },
            });
        }
        (Target::Linux, None) => {}
        (Target::Windows, None) => bail!("the Windows fragment needs the Velopack package"),
        (Target::Linux, Some(_)) => bail!("an AppImage has no Velopack package"),
    }
    Ok(fragment)
}

/// Writes `fragment` as one line to `<out_dir>/<package name>.asset.json`; returns the path.
pub(crate) fn write_fragment(
    out_dir: &Path,
    package: &Path,
    fragment: &serde_json::Value,
) -> Result<PathBuf> {
    let name = package
        .file_name()
        .and_then(|name| name.to_str())
        .context("the package has no UTF-8 file name")?;
    let path = out_dir.join(format!("{name}{FRAGMENT_SUFFIX}"));
    fs::write(&path, format!("{fragment}\n"))
        .with_context(|| format!("write {}", path.display()))?;
    Ok(path)
}

/// The build variables that make the binary a release build of `channel`: only for a release
/// version (`YYYY.MMDD.N`); a development version (`0.0.0-dev+…`, any other name) gets none.
fn release_env(version: &str, channel: Channel) -> Option<[(&'static str, String); 2]> {
    velopack::pack_version(version).ok()?;
    Some([
        (RELEASE_VERSION_ENV, version.to_owned()),
        (RELEASE_CHANNEL_ENV, channel.as_str().to_owned()),
    ])
}

/// Sets [`release_env`] on `cmd`, or removes both variables (so a development build does not
/// inherit them from the caller's environment).
fn apply_release_env(cmd: &mut Command, version: &str, channel: Channel) {
    match release_env(version, channel) {
        Some(vars) => {
            for (name, value) in vars {
                cmd.env(name, value);
            }
        }
        None => {
            cmd.env_remove(RELEASE_VERSION_ENV)
                .env_remove(RELEASE_CHANNEL_ENV);
        }
    }
}

/// A version given on the command line: a release version with or without the tag prefix
/// (`native-2026.1111.0` or `2026.1111.0`), or any other name that is safe in a file name.
fn parse_version(input: &str) -> Result<String> {
    let version = input.strip_prefix(TAG_PREFIX).unwrap_or(input);
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-');
    ensure!(
        version.starts_with(|c: char| c.is_ascii_alphanumeric()) && version.chars().all(allowed),
        "`{input}` is not a version: expected `YYYY.MMDD.N` (letters, digits, `.`, `+`, `-`)"
    );
    Ok(version.to_owned())
}

/// The version of the checked-out commit: its `native-*` tag without the prefix, else
/// `0.0.0-dev+<sha>` (`unknown` for the sha outside a git checkout).
fn version_from_git(root: &Path) -> String {
    let tag = git(
        root,
        &[
            "describe",
            "--tags",
            "--exact-match",
            "--match",
            "native-*",
            "HEAD",
        ],
    );
    if let Some(version) = tag.as_deref().and_then(|tag| parse_version(tag).ok()) {
        return version;
    }
    let sha = git(root, &["rev-parse", "--short=12", "HEAD"]);
    dev_version(sha.as_deref())
}

/// The version of a build that is not a tagged release.
fn dev_version(sha: Option<&str>) -> String {
    format!("0.0.0-dev+{}", sha.unwrap_or("unknown"))
}

/// Trimmed stdout of `git <args>` in `root`; `None` when git is missing, fails or prints
/// nothing.
fn git(root: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn cargo_command(root: &Path) -> Command {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut cmd = Command::new(cargo);
    cmd.current_dir(root);
    cmd
}

/// Where cargo puts build output for this workspace (honours `CARGO_TARGET_DIR` and
/// `--target-dir` configuration).
pub(crate) fn cargo_target_dir(root: &Path) -> Result<PathBuf> {
    let output = cargo_command(root)
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .output()
        .context("run `cargo metadata`")?;
    ensure!(
        output.status.success(),
        "`cargo metadata` failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: serde_json::Value =
        serde_json::from_slice(&output.stdout).context("parse `cargo metadata` output")?;
    let dir = metadata
        .get("target_directory")
        .and_then(serde_json::Value::as_str)
        .context("`cargo metadata` output has no `target_directory`")?;
    Ok(PathBuf::from(dir))
}

/// The features a release of `target` is built with besides the client's defaults-off: on
/// Windows the hardware H.264 encoder (`flaxative-voice/mf-encoder`, #229), rebuilt for #888. It
/// is compiled in so that `--check-hardware-encoder` exists, and used only on request
/// ("Prefer hardware", self-test passed) until `flaxative_voice::hwenc::WINDOWS_HARDWARE_BY_DEFAULT`
/// is flipped. The client's manifest turns it on for Windows already; naming it here makes the
/// release say so even if that line moves.
fn release_features(target: Target) -> &'static [&'static str] {
    match target {
        Target::Linux => &[],
        Target::Windows => &["--features", "flaxative-voice/mf-encoder"],
    }
}

/// `cargo build --release` of the client without the development-only `devserver` feature
/// (`apps/flaxative/Cargo.toml`), with the `variant`'s features; returns the binary.
fn build_release(
    root: &Path,
    target_dir: &Path,
    target: Target,
    variant: Variant,
    ffmpeg_dir: &Path,
    version: &str,
    channel: Channel,
) -> Result<PathBuf> {
    let mut cmd = cargo_command(root);
    cmd.args([
        "build",
        "--release",
        "--locked",
        "-p",
        "flaxative",
        "--no-default-features",
    ])
    .env(REQUIRE_ICON_ENV, "1")
    .env(PACKAGE_ENV, "1");
    cmd.args(release_features(target));
    cmd.args(variant.features());
    apply_release_env(&mut cmd, version, channel);
    // The libraries the binary links against are the ones the package ships.
    for (name, value) in ffmpeg::env_vars(ffmpeg_dir, target, None) {
        if name != "LD_LIBRARY_PATH" && name != "PATH" {
            cmd.env(name, value);
        }
    }
    // eSpeak NG, which `flaxative-speech` links (read aloud): its build script adds the link
    // flags only when it is named (without it the release build fails to link, run 625). With
    // FLAXATIVE_PACKAGE set it adds no RUNPATH: the package ships the library.
    let espeak_dir = espeak_ng::fetch(root, target)?;
    cmd.env(espeak_ng::DIR_ENV, espeak_dir.display().to_string());
    // Windows: the static C runtime (portable, no Visual C++ redistributable) and the
    // delay-loaded DLLs come from `.cargo/config.toml`, the same flags the tests are built
    // with; `check_load_time_libraries` refuses an exe built without them.
    let display = format!("{cmd:?}");
    let status = cmd.status().with_context(|| format!("spawn {display}"))?;
    ensure!(status.success(), "{display} exited with {status}");

    let binary = target_dir.join("release").join(target.binary_name());
    ensure!(
        binary.is_file(),
        "the release build left no {}",
        binary.display()
    );
    Ok(binary)
}

/// Reads the libraries `binary` needs before `main` from the file, prints them and fails
/// when one would be missing on a clean machine (`libs`).
fn check_load_time_libraries(binary: &Path, target: Target) -> Result<()> {
    let bytes = fs::read(binary).with_context(|| format!("read {}", binary.display()))?;
    match target {
        Target::Linux => {
            let needed = libs::elf_needed(&bytes)
                .with_context(|| format!("read the libraries of {}", binary.display()))?;
            eprintln!("==> xtask package: loads {}", needed.join(", "));
            libs::check_linux(&needed)?;
            let runpath = libs::elf_runpath(&bytes)
                .with_context(|| format!("read the RUNPATH of {}", binary.display()))?;
            eprintln!("==> xtask package: runpath {}", runpath.join(":"));
            libs::check_runpath("the binary", &runpath)
        }
        Target::Windows => {
            let imports = libs::pe_imports(&bytes)
                .with_context(|| format!("read the imports of {}", binary.display()))?;
            eprintln!("==> xtask package: loads {}", imports.load_time.join(", "));
            eprintln!(
                "==> xtask package: delay-loads {}",
                imports.delayed.join(", ")
            );
            libs::check_windows(&imports, in_system32)?;
            let subsystem = libs::pe_subsystem(&bytes)
                .with_context(|| format!("read the subsystem of {}", binary.display()))?;
            if subsystem == libs::PE_SUBSYSTEM_GUI {
                eprintln!("==> xtask package: subsystem windows");
            } else {
                eprintln!("==> xtask package: subsystem {subsystem}");
            }
            libs::check_windows_subsystem(subsystem)
        }
    }
}

/// The DeepFilterNet model `flaxative-audio` compiles into the client (#868), relative to the
/// repository.
const DEEP_FILTER_MODEL: &str = "third_party/deep_filter/models/DeepFilterNet3_onnx.tar.gz";

/// Fails unless `binary` carries DeepFilterNet's model byte for byte (#868): the client
/// has no other copy, so without it the noise suppression setting falls back to RNNoise.
fn check_deep_filter_model(root: &Path, binary: &Path) -> Result<()> {
    let model_path = root.join(DEEP_FILTER_MODEL);
    let model = fs::read(&model_path).with_context(|| format!("read {}", model_path.display()))?;
    let bytes = fs::read(binary).with_context(|| format!("read {}", binary.display()))?;
    ensure!(
        contains(&bytes, &model),
        "{} does not contain DeepFilterNet's model ({DEEP_FILTER_MODEL}, {} bytes): its noise \
         suppression would fall back to RNNoise",
        binary.display(),
        model.len()
    );
    eprintln!(
        "==> xtask package: DeepFilterNet model compiled in ({} bytes)",
        model.len()
    );
    Ok(())
}

/// Whether `needle` occurs in `haystack`, byte for byte.
pub(crate) fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    let Some((&first, _)) = needle.split_first() else {
        return true;
    };
    if needle.len() > haystack.len() {
        return false;
    }
    let last_start = haystack.len() - needle.len();
    let mut at = 0;
    while at <= last_start {
        match haystack[at..=last_start]
            .iter()
            .position(|&byte| byte == first)
        {
            Some(offset) => {
                let start = at + offset;
                if haystack[start..start + needle.len()] == *needle {
                    return true;
                }
                at = start + 1;
            }
            None => return false,
        }
    }
    false
}

/// Runs the packaged client with `--check-hardware-encoder` (#888) and fails unless it ran
/// and printed its report: the console output of a GUI-subsystem binary, and the
/// MediaFoundation encoder compiled into the package. Whether an encoder passed is the
/// machine's business, not the package's: the runner has no GPU.
fn check_hardware_encoder(mut client: Command) -> Result<()> {
    client.arg("--check-hardware-encoder");
    let display = format!("{client:?}");
    let output = client
        .output()
        .with_context(|| format!("spawn {display}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    ensure!(
        output.status.success() && hardware_encoder_report_ran(&stdout),
        "{display} exited with {}:\n{stdout}{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    for line in stdout.lines().filter(|line| !line.trim().is_empty()) {
        eprintln!("==> xtask package: {}", line.trim_end());
    }
    Ok(())
}

/// Whether `stdout` is a complete `--check-hardware-encoder` report.
fn hardware_encoder_report_ran(stdout: &str) -> bool {
    stdout.starts_with("Flaxative hardware encoder check")
        && stdout.contains("\nautomatic uses: ")
        && stdout.contains("\nprefer hardware uses: ")
}

/// The exe's `--debug-info` (`report`) says the bundled FFmpeg is the one it reaches, with
/// every decoder playback needs (#1577): on Windows the exe also carries Chromium's FFmpeg
/// inside LiveKit's `webrtc.lib`, and a call that reached it would find no VP9 or AV1.
fn check_ffmpeg_reached(report: &str) -> Result<()> {
    let line = report
        .lines()
        .find_map(|line| line.strip_prefix("ffmpeg check: "))
        .context("--debug-info has no `ffmpeg check:` line")?;
    ensure!(
        line == "ok",
        "the packaged exe does not reach the bundled FFmpeg: {line}"
    );
    eprintln!("==> xtask package: ffmpeg check: ok");
    Ok(())
}

/// Runs the packaged client with `--check-noise-suppression` (DeepFilterNet on a test
/// signal, no sound device, no window) and fails unless it ran (#868).
///
/// It runs once. One late frame no longer ends DeepFilterNet (#910: the warm-up runs the
/// networks, and a frame not back in time goes out unprocessed while DeepFilterNet carries
/// on), which is what the three attempts this check used to make were working around.
/// "Too slow to keep up" now means the machine was slow for half a second or more, which
/// says something about the build runner (a loaded virtual machine) and not about the
/// package, so that result alone is printed as a warning and the package is kept: the
/// model is in the binary (checked before this) and DeepFilterNet loaded and started.
/// Every other failure, a thread that stops answering included, fails the package.
fn check_noise_suppression(mut client: Command) -> Result<()> {
    client.arg("--check-noise-suppression");
    let display = format!("{client:?}");
    let output = client
        .output()
        .with_context(|| format!("spawn {display}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.success() {
        for line in stdout.lines().filter(|line| !line.trim().is_empty()) {
            eprintln!("==> xtask package: {}", line.trim_end());
        }
        return Ok(());
    }
    ensure!(
        machine_too_slow(&stdout) || machine_too_slow(&stderr),
        "{display} exited with {}:\n{stdout}{stderr}",
        output.status,
    );
    eprintln!(
        "==> xtask package: warning: {}",
        format!("{stdout}{stderr}").trim()
    );
    eprintln!(
        "==> xtask package: warning: this machine is too slow to run DeepFilterNet in real \
         time; the package is kept (the model is in the binary and DeepFilterNet started)"
    );
    Ok(())
}

/// Whether `--check-noise-suppression` failed only because this machine could not keep up.
fn machine_too_slow(output: &str) -> bool {
    output.contains("too slow to keep up")
}

/// Whether `dll` is in this machine's `System32`.
fn in_system32(dll: &str) -> bool {
    PathBuf::from(env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
        .join("System32")
        .join(dll)
        .is_file()
}

/// The licence files for the bundled FFmpeg (and dav1d inside it), written into `dest`:
/// `ffmpeg/COPYING.LGPLv2.1`, `ffmpeg/NOTICE.txt` filled from the archive's
/// `buildinfo.toml` and the lock, `dav1d/COPYING`; and those of the bundled assets (fonts,
/// icons, flags, syntaxes, sounds, avatars) under `assets/<crate>/…` ([`notices`], #1529).
pub(crate) fn stage_licenses(
    root: &Path,
    ffmpeg_dir: &Path,
    lock: &ffmpeg::Lock,
    dest: &Path,
) -> Result<()> {
    let licenses = root.join(LICENSES_DIR);
    let info_path = ffmpeg_dir.join(ffmpeg::BUILDINFO);
    let info = ffmpeg::check_buildinfo(
        &fs::read_to_string(&info_path).with_context(|| format!("read {}", info_path.display()))?,
    )?;
    let template_path = licenses.join("ffmpeg/NOTICE.txt");
    let template = fs::read_to_string(&template_path)
        .with_context(|| format!("read {}", template_path.display()))?;
    let notice = fill_notice(&template, &info, lock)?;
    for dir in ["ffmpeg", "dav1d"] {
        fs::create_dir_all(dest.join(dir))
            .with_context(|| format!("create {}", dest.join(dir).display()))?;
    }
    for file in ["ffmpeg/COPYING.LGPLv2.1", "dav1d/COPYING"] {
        fs::copy(licenses.join(file), dest.join(file))
            .with_context(|| format!("copy {}", licenses.join(file).display()))?;
    }
    fs::write(dest.join("ffmpeg/NOTICE.txt"), notice)
        .with_context(|| format!("write {}", dest.join("ffmpeg/NOTICE.txt").display()))?;
    espeak_ng::stage_licenses(root, dest)?;
    onnxruntime::stage_licenses(root, dest)?;
    let assets = notices::stage(root, dest)?;
    eprintln!("==> xtask package: {assets} licence and provenance files of the bundled assets");
    Ok(())
}

/// `packaging/licenses/ffmpeg/NOTICE.txt` with its `{{placeholders}}` filled.
pub(crate) fn fill_notice(
    template: &str,
    info: &ffmpeg::BuildInfo,
    lock: &ffmpeg::Lock,
) -> Result<String> {
    let values = [
        ("version", info.version.clone()),
        ("revision", info.revision.to_string()),
        ("license", info.license.clone()),
        ("configure", info.configure.clone()),
        ("source_url", lock.mirrored_source_url(&lock.ffmpeg)?),
        ("upstream_source_url", lock.ffmpeg.source_url.clone()),
        ("source_sha256", lock.ffmpeg.source_sha256.clone()),
        ("dav1d_version", lock.dav1d.version.clone()),
        ("dav1d_source_url", lock.mirrored_source_url(&lock.dav1d)?),
        ("dav1d_source_sha256", lock.dav1d.source_sha256.clone()),
        ("nvh_version", lock.nv_codec_headers.version.clone()),
        (
            "nvh_source_url",
            lock.mirrored_source_url(&lock.nv_codec_headers)?,
        ),
        (
            "nvh_source_sha256",
            lock.nv_codec_headers.source_sha256.clone(),
        ),
    ];
    let mut text = template.to_owned();
    for (key, value) in values {
        text = text.replace(&format!("{{{{{key}}}}}"), &value);
    }
    ensure!(
        !text.contains("{{"),
        "{LICENSES_DIR}/ffmpeg/NOTICE.txt has an unknown placeholder"
    );
    Ok(text)
}

/// Where the pinned `vpk` is installed: `<target dir>/tools/vpk`.
fn vpk_tools(target_dir: &Path) -> PathBuf {
    target_dir.join("tools").join("vpk")
}

/// The `vpk` arguments that pack `app` as the `variant` client's `version` for `channel` into
/// `out`.
fn windows_pack_args(
    app: &Path,
    variant: Variant,
    version: &str,
    channel: Channel,
    icon: &Path,
    out: &Path,
) -> Vec<std::ffi::OsString> {
    velopack::vpk_pack_args(&velopack::PackInput {
        variant,
        app_dir: app,
        version,
        channel: channel.as_str(),
        icon,
        out_dir: out,
    })
}

/// Stage the app folder (the exe, the FFmpeg DLLs, the licences), smoke-run the exe from it,
/// pack it with `vpk` for `channel` and copy the checked installer, full package and feed file
/// to `out_dir`; returns the copied installer and the checked `vpk` output.
#[allow(clippy::too_many_arguments)]
fn package_windows(
    root: &Path,
    work: &Path,
    variant: Variant,
    binary: &Path,
    ffmpeg_dir: &Path,
    lock: &ffmpeg::Lock,
    version: &str,
    channel: Channel,
    out_dir: &Path,
) -> Result<(PathBuf, velopack::VelopackOutput)> {
    let stage = work.join("win-x64");
    if stage.exists() {
        fs::remove_dir_all(&stage).with_context(|| format!("clear {}", stage.display()))?;
    }
    let app = stage.join("app");
    fs::create_dir_all(&app).with_context(|| format!("create {}", app.display()))?;
    let exe = app.join(Target::Windows.binary_name());
    fs::copy(binary, &exe).with_context(|| format!("copy {}", binary.display()))?;

    let espeak_dir = espeak_ng::fetch(root, Target::Windows)?;
    let ort_dir = onnxruntime::fetch(root, Target::Windows)?;
    let dll_dirs = [
        ffmpeg_dir.join("bin"),
        espeak_dir.join("bin"),
        ort_dir.join("bin"),
    ];
    let mut dlls = Vec::new();
    for name in libs::WINDOWS_BUNDLED {
        let from = dll_dirs
            .iter()
            .map(|dir| dir.join(name))
            .find(|path| path.is_file())
            .unwrap_or_else(|| dll_dirs[0].join(name));
        let bytes = fs::read(&from).with_context(|| format!("read {}", from.display()))?;
        let imports = libs::pe_imports(&bytes)
            .with_context(|| format!("read the imports of {}", from.display()))?;
        eprintln!(
            "==> xtask package: {name} loads {}",
            imports.load_time.join(", ")
        );
        fs::write(app.join(name), &bytes).with_context(|| format!("write {name}"))?;
        dlls.push(((*name).to_owned(), imports));
    }
    libs::check_windows_bundled(&dlls, in_system32)?;
    espeak_ng::stage_data(&espeak_dir, &app.join(espeak_ng::DATA_DIR))?;
    stage_licenses(root, ffmpeg_dir, lock, &app.join("licenses"))?;
    onnxruntime::stage_windows_licenses(root, &app.join("licenses"))?;
    eprintln!(
        "==> xtask package: bundled FFmpeg {} bytes",
        dir_size(&app, |name| name.ends_with(".dll"))?
    );
    eprintln!("==> xtask package: app folder {}", app.display());

    // `--debug-info` exits before any window: a missing DLL or a broken build shows here,
    // before it is packed.
    let mut smoke = Command::new(&exe);
    smoke.arg("--debug-info");
    let display = format!("{smoke:?}");
    let output = smoke.output().with_context(|| format!("spawn {display}"))?;
    ensure!(
        output.status.success(),
        "{display} exited with {}:\n{}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    check_ffmpeg_reached(&String::from_utf8_lossy(&output.stdout))?;
    // DeepFilterNet starts and runs from the app folder as it will be installed (#868).
    check_noise_suppression(Command::new(&exe))?;
    // The hardware encoder check runs and prints from the GUI-subsystem binary (#888). The
    // build runner has no GPU: it lists what it finds and says so; the owner's machines run
    // it for the numbers.
    check_hardware_encoder(Command::new(&exe))?;

    let vpk_out = stage.join("vpk");
    let target_dir = work
        .parent()
        .context("the packaging directory has no parent")?;
    let vpk = velopack::install_vpk(&vpk_tools(target_dir))?;
    let icon = root.join(WINDOWS_ICON);
    let mut cmd = Command::new(&vpk);
    cmd.args(windows_pack_args(
        &app, variant, version, channel, &icon, &vpk_out,
    ));
    let display = format!("{cmd:?}");
    eprintln!("==> xtask package: {display}");
    let output = cmd.output().with_context(|| format!("spawn {display}"))?;
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    ensure!(
        output.status.success(),
        "{display} exited with {}:\n{log}",
        output.status
    );
    for line in log.lines().filter(|line| !line.trim().is_empty()) {
        eprintln!("==> vpk: {}", line.trim_end());
    }
    velopack::remove_portable(&vpk_out)?;
    velopack::rename_setup(&vpk_out, &Target::Windows.package_name(variant, version))?;
    let checked = velopack::check_output(&vpk_out, version, channel.as_str(), variant)?;
    eprintln!(
        "==> xtask package: Velopack package {} ({} bytes, sha256 {})",
        checked.package.name, checked.package.size, checked.package.sha256
    );

    let mut setup = None;
    for file in [&checked.setup, &checked.full_nupkg, &checked.feed_json] {
        let name = file.file_name().context("a Velopack file has no name")?;
        let to = out_dir.join(name);
        fs::copy(file, &to)
            .with_context(|| format!("copy {} to {}", file.display(), to.display()))?;
        eprintln!("==> xtask package: {}", to.display());
        setup.get_or_insert(to);
    }
    Ok((setup.context("no installer was copied")?, checked))
}

/// Total size of the regular files in `dir` (not following links) whose name `keep` accepts.
fn dir_size(dir: &Path, keep: impl Fn(&str) -> bool) -> Result<u64> {
    let mut total = 0;
    for entry in fs::read_dir(dir).with_context(|| format!("read {}", dir.display()))? {
        let entry = entry?;
        let meta = fs::symlink_metadata(entry.path())?;
        if meta.is_file() && keep(&entry.file_name().to_string_lossy()) {
            total += meta.len();
        }
    }
    Ok(total)
}

#[cfg(not(target_os = "linux"))]
#[allow(clippy::too_many_arguments)]
fn package_appimage(
    _: &Path,
    _: &Path,
    _: Variant,
    _: &Path,
    _: &Path,
    _: &ffmpeg::Lock,
    _: &str,
    _: &Path,
) -> Result<()> {
    bail!("AppImages are built on Linux")
}

/// Stage an AppDir from `packaging/linux`, the release `binary`, the FFmpeg libraries and
/// their licences, and squash it into the AppImage `package`. The `variant` names the AppDir,
/// the desktop file and the icon; the binary, the library folder and the licences keep their
/// names inside the image.
#[cfg(target_os = "linux")]
#[allow(clippy::too_many_arguments)]
fn package_appimage(
    root: &Path,
    work: &Path,
    variant: Variant,
    binary: &Path,
    ffmpeg_dir: &Path,
    lock: &ffmpeg::Lock,
    version: &str,
    package: &Path,
) -> Result<()> {
    let tools = work.join("tools");
    let tool = linux::fetch(&tools, &linux::APPIMAGETOOL)?;
    let runtime = linux::fetch(&tools, &linux::RUNTIME)?;

    let app_dir = work.join(format!("{}.AppDir", variant.file_prefix()));
    linux::stage_app_dir(&root.join("packaging/linux"), variant, binary, &app_dir)?;
    let lib_dir = app_dir.join("usr/lib/flaxative");
    let espeak_dir = espeak_ng::fetch(root, Target::Linux)?;
    let ort_dir = onnxruntime::fetch(root, Target::Linux)?;
    linux::stage_bundled(
        &[
            ffmpeg_dir.join("lib"),
            espeak_dir.join("lib"),
            ort_dir.join("lib"),
        ],
        &lib_dir,
    )?;
    espeak_ng::stage_data(
        &espeak_dir,
        &app_dir
            .join("usr/share/flaxative")
            .join(espeak_ng::DATA_DIR),
    )?;
    eprintln!(
        "==> xtask package: bundled FFmpeg {} bytes",
        dir_size(&lib_dir, |_| true)?
    );
    stage_licenses(
        root,
        ffmpeg_dir,
        lock,
        &app_dir.join("usr/share/doc/flaxative/licenses"),
    )?;

    if package.exists() {
        fs::remove_file(package).with_context(|| format!("remove {}", package.display()))?;
    }
    // `APPIMAGE_EXTRACT_AND_RUN` unpacks into `$TMPDIR/appimage_extracted_<hash>` and the
    // runtime does not always remove it: 171 of them (25 GB) filled a `/tmp` tmpfs (#983).
    // Both runs below unpack into a folder beside the package, removed afterwards.
    let extract_tmp = package.with_extension("extract-tmp");
    if extract_tmp.exists() {
        fs::remove_dir_all(&extract_tmp)
            .with_context(|| format!("remove {}", extract_tmp.display()))?;
    }
    fs::create_dir_all(&extract_tmp)
        .with_context(|| format!("create {}", extract_tmp.display()))?;
    let mut cmd = Command::new(&tool);
    cmd.env("ARCH", "x86_64")
        .env("TMPDIR", &extract_tmp)
        // Recorded in the image's desktop entry as `X-AppImage-Version`.
        .env("VERSION", version)
        // appimagetool is itself an AppImage; containers (CI) have no FUSE to mount it with.
        .env("APPIMAGE_EXTRACT_AND_RUN", "1")
        .arg("--no-appstream")
        // Without this the tool downloads whatever runtime is current.
        .arg("--runtime-file")
        .arg(&runtime)
        .arg(&app_dir)
        .arg(package);
    let display = format!("{cmd:?}");
    let output = cmd.output().with_context(|| format!("spawn {display}"))?;
    ensure!(
        output.status.success() && package.is_file(),
        "{display} exited with {}:\n{}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    linux::make_executable(package)?;
    // DeepFilterNet starts and runs from the finished AppImage (#868). Extracted, not
    // mounted: containers (CI) have no FUSE.
    let mut check = Command::new(package);
    check
        .env("APPIMAGE_EXTRACT_AND_RUN", "1")
        .env("TMPDIR", &extract_tmp);
    let checked = check_noise_suppression(check).and_then(|()| {
        // The hardware encoder check prints its report from the AppImage too (#888): on
        // Linux it says the MediaFoundation encoder is Windows-only.
        let mut hardware = Command::new(package);
        hardware
            .env("APPIMAGE_EXTRACT_AND_RUN", "1")
            .env("TMPDIR", &extract_tmp);
        check_hardware_encoder(hardware)
    });
    // Best effort: a leftover here is inside the output folder, not in `/tmp`.
    let _ = fs::remove_dir_all(&extract_tmp);
    checked
}

#[cfg(target_os = "linux")]
mod linux {
    //! The AppImage half: pinned tools and the AppDir layout.

    use std::fs;
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use anyhow::{Context, Result, ensure};

    use super::{Variant, libs, sha256_file};

    /// Copies the bundled libraries ([`libs::LINUX_BUNDLED`]: FFmpeg's, eSpeak NG's) from the
    /// first of `from` (the fetched archives' `lib/`) that has each into `to`: each soname as
    /// a link to its real file, as installed. Checks what each needs at load time and that
    /// its `RUNPATH` is `$ORIGIN`-relative.
    pub(super) fn stage_bundled(from: &[std::path::PathBuf], to: &Path) -> Result<()> {
        fs::create_dir_all(to).with_context(|| format!("create {}", to.display()))?;
        let mut checked = Vec::new();
        for soname in libs::LINUX_BUNDLED {
            let link = from
                .iter()
                .map(|dir| dir.join(soname))
                .find(|path| path.exists())
                .unwrap_or_else(|| from[0].join(soname));
            let real = fs::canonicalize(&link)
                .with_context(|| format!("no fetched archive has {}", link.display()))?;
            let file_name = real.file_name().context("a library has no file name")?;
            let bytes = fs::read(&real).with_context(|| format!("read {}", real.display()))?;
            let needed = libs::elf_needed(&bytes)
                .with_context(|| format!("read the libraries of {soname}"))?;
            let runpath = libs::elf_runpath(&bytes)
                .with_context(|| format!("read the RUNPATH of {soname}"))?;
            libs::check_runpath(soname, &runpath)?;
            fs::write(to.join(file_name), &bytes)
                .with_context(|| format!("write {}", to.join(file_name).display()))?;
            if file_name != *soname {
                symlink(file_name, to.join(soname)).with_context(|| format!("link {soname}"))?;
            }
            checked.push(((*soname).to_owned(), needed));
        }
        libs::check_linux_bundled(&checked)
    }

    /// A file downloaded for packaging, pinned by content.
    pub(super) struct Download {
        /// File name in the tools directory (the pinned version is part of it, so a new pin
        /// does not collide with a cached old one).
        pub file: &'static str,
        pub url: &'static str,
        pub sha256: &'static str,
    }

    /// `appimagetool` 1.9.1, a static AppImage (brings its own `mksquashfs`).
    pub(super) const APPIMAGETOOL: Download = Download {
        file: "appimagetool-1.9.1-x86_64.AppImage",
        url: "https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage",
        sha256: "ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0",
    };

    /// The type-2 AppImage runtime (static, FUSE 3 or `--appimage-extract-and-run`) that is
    /// prepended to the squashfs image.
    pub(super) const RUNTIME: Download = Download {
        file: "runtime-20251108-x86_64",
        url: "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64",
        sha256: "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d",
    };

    /// Programs packaging runs that a minimal system (the CI container) may lack: `curl` for
    /// the downloads, and `file`, which `appimagetool` insists on.
    pub(super) fn require_tools() -> Result<()> {
        for program in ["curl", "file"] {
            let found = Command::new(program)
                .arg("--version")
                .output()
                .is_ok_and(|output| output.status.success());
            ensure!(
                found,
                "`{program}` must be on PATH to build an AppImage (Debian/Ubuntu: `apt-get install {program}`)"
            );
        }
        Ok(())
    }

    /// The verified, executable copy of `download` in `tools`, fetched with `curl` when it is
    /// not there yet or does not match its SHA-256.
    pub(super) fn fetch(tools: &Path, download: &Download) -> Result<PathBuf> {
        let path = tools.join(download.file);
        if path.is_file() && sha256_file(&path)? == download.sha256 {
            return Ok(path);
        }
        fs::create_dir_all(tools).with_context(|| format!("create {}", tools.display()))?;
        eprintln!("==> xtask package: downloading {}", download.url);
        let partial = tools.join(format!("{}.partial", download.file));
        let output = Command::new("curl")
            .args(["--fail", "--silent", "--show-error", "--location"])
            .args(["--retry", "3", "--output"])
            .arg(&partial)
            .arg(download.url)
            .output()
            .context("spawn `curl` (it must be on PATH to download the packaging tools)")?;
        ensure!(
            output.status.success(),
            "curl {} failed with {}: {}",
            download.url,
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
        let actual = sha256_file(&partial)?;
        if actual != download.sha256 {
            // Never leave an unverified executable where a later run could pick it up.
            let _ = fs::remove_file(&partial);
            anyhow::bail!(
                "{} has SHA-256 {actual}, expected {}; refusing to use it",
                download.url,
                download.sha256
            );
        }
        make_executable(&partial)?;
        fs::rename(&partial, &path).with_context(|| format!("move to {}", path.display()))?;
        Ok(path)
    }

    /// Recreate `app_dir` with the layout an AppImage needs: `AppRun`, the desktop entry and
    /// the icon at the top (plus `.DirIcon` for thumbnailers), and the same under `usr/` for
    /// tools that integrate the application into the desktop, with the PNG renderings of
    /// `packaging/linux/icons/hicolor` beside the SVG (#1501). `.DirIcon` is a link to the
    /// 256 px PNG: thumbnailers and `appimaged` read a PNG there. The desktop entry and the
    /// icons are named after the `variant`'s application id (`packaging/linux/<app id>.desktop`;
    /// the icon is `flaxative.svg` / `flaxative.png` for both).
    pub(super) fn stage_app_dir(
        packaging: &Path,
        variant: Variant,
        binary: &Path,
        app_dir: &Path,
    ) -> Result<()> {
        const ICON_SOURCE: &str = "flaxative.svg";
        const PNG_SOURCE: &str = "flaxative.png";
        /// The sizes under `packaging/linux/icons/hicolor` (see `packaging/logo/README.md`).
        const PNG_SIZES: [u32; 8] = [16, 24, 32, 48, 64, 128, 256, 512];
        const BINARY: &str = "flaxative";
        let desktop = format!("{}.desktop", variant.app_id());
        let icon = format!("{}.svg", variant.app_id());
        let png = format!("{}.png", variant.app_id());
        let (desktop, icon) = (desktop.as_str(), icon.as_str());

        if app_dir.exists() {
            fs::remove_dir_all(app_dir).with_context(|| format!("clear {}", app_dir.display()))?;
        }
        let bin = app_dir.join("usr/bin");
        let applications = app_dir.join("usr/share/applications");
        let icons = app_dir.join("usr/share/icons/hicolor/scalable/apps");
        for dir in [&bin, &applications, &icons] {
            fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        }

        copy(binary, &bin.join(BINARY))?;
        make_executable(&bin.join(BINARY))?;
        copy(&packaging.join("AppRun"), &app_dir.join("AppRun"))?;
        make_executable(&app_dir.join("AppRun"))?;
        copy(&packaging.join(desktop), &app_dir.join(desktop))?;
        copy(&packaging.join(desktop), &applications.join(desktop))?;
        copy(&packaging.join(ICON_SOURCE), &app_dir.join(icon))?;
        copy(&packaging.join(ICON_SOURCE), &icons.join(icon))?;
        let hicolor = app_dir.join("usr/share/icons/hicolor");
        for n in PNG_SIZES {
            let size = format!("{n}x{n}/apps");
            let to = hicolor.join(&size);
            fs::create_dir_all(&to).with_context(|| format!("create {}", to.display()))?;
            copy(
                &packaging.join("icons/hicolor").join(&size).join(PNG_SOURCE),
                &to.join(&png),
            )?;
        }
        symlink(
            format!("usr/share/icons/hicolor/256x256/apps/{png}"),
            app_dir.join(".DirIcon"),
        )
        .context("link .DirIcon")?;
        Ok(())
    }

    fn copy(from: &Path, to: &Path) -> Result<()> {
        fs::copy(from, to)
            .with_context(|| format!("copy {} to {}", from.display(), to.display()))?;
        Ok(())
    }

    pub(super) fn make_executable(path: &Path) -> Result<()> {
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))
            .with_context(|| format!("make {} executable", path.display()))
    }
}

/// Lower-case hex SHA-256 of the file at `path`.
pub(crate) fn sha256_file(path: &Path) -> Result<String> {
    let bytes = fs::read(path).with_context(|| format!("read {}", path.display()))?;
    Ok(hex(&Sha256::digest(&bytes)))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        // Writing to a `String` cannot fail.
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Record `package` in `SHA256SUMS` of `out_dir`, keeping the lines of other packages that
/// are still there (the other platform's, when both are collected in one directory).
fn write_sums(out_dir: &Path, package: &Path) -> Result<()> {
    let name = package
        .file_name()
        .and_then(|name| name.to_str())
        .context("the package has no UTF-8 file name")?;
    let digest = sha256_file(package)?;
    let path = out_dir.join(SUMS_FILE);
    let existing = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => bail!("read {}: {error}", path.display()),
    };
    let sums = merge_sums(&existing, name, &digest, |other| {
        out_dir.join(other).is_file()
    });
    fs::write(&path, sums).with_context(|| format!("write {}", path.display()))
}

/// `existing` (`<sha256>  <name>` lines) with the line for `name` replaced or added, lines
/// whose file is gone (`exists` says no) dropped, sorted by name.
fn merge_sums(existing: &str, name: &str, digest: &str, exists: impl Fn(&str) -> bool) -> String {
    let mut entries: Vec<(&str, &str)> = existing
        .lines()
        .filter_map(|line| line.split_once("  "))
        .map(|(digest, file)| (file, digest))
        .filter(|(file, _)| *file != name && exists(file))
        .collect();
    entries.push((name, digest));
    entries.sort_unstable();
    entries.dedup_by_key(|(file, _)| *file);
    entries
        .iter()
        .map(|(file, digest)| format!("{digest}  {file}\n"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #1577: the package fails unless the exe reaches the bundled FFmpeg.
    #[test]
    fn the_ffmpeg_check_line_must_say_ok() {
        let report = "flaxative 0.1.0\nffmpeg licence: LGPL\nffmpeg check: ok\n";
        assert!(check_ffmpeg_reached(report).is_ok());
        let failed = "ffmpeg check: failed: no decoder for vp9, libdav1d\n";
        let error = check_ffmpeg_reached(failed).unwrap_err().to_string();
        assert!(error.contains("no decoder for vp9"), "{error}");
        assert!(check_ffmpeg_reached("flaxative 0.1.0\n").is_err());
    }

    /// Width and height from a PNG's `IHDR`, after checking the signature.
    #[cfg(target_os = "linux")]
    fn png_size(bytes: &[u8]) -> (u32, u32) {
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "not a PNG");
        assert_eq!(&bytes[12..16], b"IHDR");
        let word = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().expect("4 bytes"));
        (word(16), word(20))
    }

    /// #1501: the AppImage carries the PNG sizes besides the SVG under `usr/share/icons`, named
    /// after the variant's app id, and a PNG `.DirIcon` (thumbnailers and `appimaged` read
    /// it; an SVG there shows the generic icon).
    #[cfg(target_os = "linux")]
    #[test]
    fn app_dir_carries_the_png_icons_and_a_png_dir_icon() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let packaging = root.join("packaging/linux");
        let scratch = tempfile::tempdir().expect("scratch directory");
        let binary = scratch.path().join("flaxative");
        fs::write(&binary, b"#!/bin/sh\n").expect("write the fake binary");
        for variant in [Variant::Standard, Variant::Preview] {
            let id = variant.app_id();
            let app_dir = scratch.path().join(format!("{id}.AppDir"));
            linux::stage_app_dir(&packaging, variant, &binary, &app_dir).expect("stage");

            let hicolor = app_dir.join("usr/share/icons/hicolor");
            for n in [16, 24, 32, 48, 64, 128, 256, 512] {
                let icon = hicolor.join(format!("{n}x{n}/apps/{id}.png"));
                let bytes =
                    fs::read(&icon).unwrap_or_else(|error| panic!("{}: {error}", icon.display()));
                assert_eq!(png_size(&bytes), (n, n), "{}", icon.display());
            }
            assert!(hicolor.join(format!("scalable/apps/{id}.svg")).is_file());
            assert!(app_dir.join(format!("{id}.svg")).is_file());
            assert!(app_dir.join(format!("{id}.desktop")).is_file());

            let dir_icon = fs::read(app_dir.join(".DirIcon")).expect(".DirIcon");
            assert_eq!(png_size(&dir_icon), (256, 256), "{id}: .DirIcon");
            let link = fs::read_link(app_dir.join(".DirIcon")).expect(".DirIcon is a link");
            assert!(link.is_relative(), "{}", link.display());
        }
    }

    /// A build runner too slow for DeepFilterNet is told apart from a package without it.
    #[test]
    fn a_slow_machine_is_not_a_broken_package() {
        assert!(machine_too_slow(
            "noise suppression: DeepFilterNet could not start: this computer takes 250 ms to \
             clean each 10 ms of sound, too slow to keep up"
        ));
        assert!(!machine_too_slow(
            "noise suppression: DeepFilterNet could not start: its model could not be read (x)"
        ));
        // #910: a thread that stops answering is a fault, not a slow machine.
        assert!(!machine_too_slow(
            "noise suppression: DeepFilterNet stopped after 49 frames: it did not answer for 400 ms"
        ));
    }

    /// #888: Windows releases have the hardware encoder compiled in (the diagnostic needs it),
    /// by the packaging and by the client's manifest; Linux releases do not.
    #[test]
    fn windows_releases_have_the_hardware_encoder_compiled_in() {
        assert_eq!(
            release_features(Target::Windows),
            ["--features", "flaxative-voice/mf-encoder"]
        );
        assert!(release_features(Target::Linux).is_empty());
        let manifest = include_str!("../../apps/flaxative/Cargo.toml");
        assert!(
            manifest.contains(
                "flaxative-voice = { path = \"../../crates/flaxative-voice\", features = [\"mf-encoder\"] }"
            ),
            "the client's manifest turns the encoder on for Windows"
        );
        let windows_section = manifest
            .split("[target.'cfg(windows)'.dependencies]")
            .nth(1)
            .expect("the client has Windows dependencies");
        assert!(windows_section.contains("features = [\"mf-encoder\"]"));
    }

    /// #888: compiled in is not used by default: "Automatic" resolves to software on Windows
    /// until the one constant is flipped, and that constant is the only switch.
    #[test]
    fn automatic_stays_software_on_windows_until_the_one_constant_is_flipped() {
        let source = include_str!("../../crates/flaxative-voice/src/hwenc/mod.rs");
        assert!(
            source.contains("pub const WINDOWS_HARDWARE_BY_DEFAULT: bool = false;"),
            "flip `WINDOWS_HARDWARE_BY_DEFAULT` only after real machines passed the check"
        );
    }

    #[test]
    fn a_hardware_encoder_report_is_recognised() {
        let report = "Flaxative hardware encoder check (client x)\nwindows: 10.0.20348\n\
                      adapters: none found\nautomatic uses: software\n\
                      prefer hardware uses: software (no hardware encoder passed)\n";
        assert!(hardware_encoder_report_ran(report));
        assert!(!hardware_encoder_report_ran("error: unexpected argument"));
        assert!(!hardware_encoder_report_ran(
            "Flaxative hardware encoder check (client x)\nwindows: 10.0.20348\n"
        ));
    }

    #[test]
    fn contains_finds_a_slice_anywhere() {
        assert!(contains(b"abcabd", b"abd"));
        assert!(contains(b"abd", b"abd"));
        assert!(contains(b"xyz", b""));
        assert!(!contains(b"abcab", b"abd"));
        assert!(!contains(b"ab", b"abd"));
        // A binary carries the model among other bytes.
        let model = b"\x1f\x8bDeepFilterNet3".repeat(50);
        let mut binary = vec![0x1f; 1000];
        binary.extend_from_slice(&model);
        binary.extend_from_slice(&[0; 100]);
        assert!(contains(&binary, &model));
        assert!(!contains(&binary[..1500], &model));
    }

    /// The model the package check looks for is DeepFilterNet3's, as the original ships it
    /// (`deepfilternet3/NOTICE.md` in the fork gives the same SHA-256) (#868).
    #[test]
    fn deep_filter_model_is_the_original_s() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        assert_eq!(
            sha256_file(&root.join(DEEP_FILTER_MODEL)).expect("the model is in the repository"),
            "c94d91f70911001c946e0fabb4aa9adc37045f45a03b56008cb0c8244cb63616"
        );
    }

    #[test]
    fn package_file_names_match_release_contract() {
        assert_eq!(
            Target::Linux.package_name(Variant::Standard, "2026.1111.0"),
            "Flaxative-2026.1111.0-linux-x86_64.AppImage"
        );
        assert_eq!(
            Target::Windows.package_name(Variant::Standard, "2026.1111.0"),
            "Flaxative-2026.1111.0-win-x64-Setup.exe"
        );
        assert_eq!(Target::Linux.binary_name(), "flaxative");
        assert_eq!(Target::Windows.binary_name(), "flaxative.exe");
        assert_eq!(Variant::Standard.pack_title(), "Aurora");
        assert_eq!(Variant::Standard.app_id(), "flaxative");
        assert_eq!(Variant::Standard.pack_id(), velopack::PACK_ID);
    }

    #[test]
    fn version_accepts_a_release_with_or_without_the_tag_prefix() {
        assert_eq!(parse_version("2026.1111.0").unwrap(), "2026.1111.0");
        assert_eq!(parse_version("native-2026.1111.0").unwrap(), "2026.1111.0");
        assert_eq!(
            parse_version("0.0.0-dev+abc123def456").unwrap(),
            "0.0.0-dev+abc123def456"
        );
    }

    #[test]
    fn version_rejects_what_is_unsafe_in_a_file_name() {
        for bad in [
            "", "native-", "../etc", "1.0/2", "1 0", ".hidden", "-flag", "1.0\n",
        ] {
            assert!(parse_version(bad).is_err(), "{bad:?} must be rejected");
        }
    }

    #[test]
    fn dev_version_names_the_commit() {
        assert_eq!(dev_version(Some("abc123def456")), "0.0.0-dev+abc123def456");
        assert_eq!(dev_version(None), "0.0.0-dev+unknown");
        // What `version_from_git` produces must itself be an acceptable `--version`.
        assert!(parse_version(&dev_version(None)).is_ok());
    }

    #[test]
    fn sha256_is_lower_case_hex() {
        // The SHA-256 test vector for "abc" (FIPS 180-2).
        assert_eq!(
            hex(&Sha256::digest(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn sums_replace_the_package_and_keep_the_other_platform() {
        let existing = "aa  Flaxative-1-win-x64-Setup.exe\n\
                        bb  Flaxative-1-linux-x86_64.AppImage\n\
                        cc  Flaxative-0-linux-x86_64.AppImage\n";
        let merged = merge_sums(
            existing,
            "Flaxative-1-linux-x86_64.AppImage",
            "dd",
            // The package of version 0 was deleted from the directory.
            |file| !file.contains("-0-"),
        );
        assert_eq!(
            merged,
            "dd  Flaxative-1-linux-x86_64.AppImage\n\
             aa  Flaxative-1-win-x64-Setup.exe\n"
        );
    }

    #[test]
    fn sums_start_from_nothing() {
        assert_eq!(merge_sums("", "a.exe", "ff", |_| true), "ff  a.exe\n");
    }

    /// A scratch directory holding a fake package file `name` with `bytes`.
    fn fake_package(name: &str, bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("scratch directory");
        let path = dir.path().join(name);
        fs::write(&path, bytes).expect("write the fake package");
        (dir, path)
    }

    #[test]
    fn fragment_kind_follows_the_target() {
        let (_dir, appimage) =
            fake_package("Flaxative-2026.1113.412-linux-x86_64.AppImage", b"ELF");
        let linux = asset_fragment(Target::Linux, &appimage, None).expect("Linux fragment");
        assert_eq!(linux["platform"], "linux-x86_64");
        assert_eq!(linux["kind"], "appimage");
        assert_eq!(
            linux["name"],
            "Flaxative-2026.1113.412-linux-x86_64.AppImage"
        );
        assert_eq!(linux["sha256"], hex(&Sha256::digest(b"ELF")));
        assert_eq!(linux["size"], 3);
        assert_eq!(linux.get("velopack"), None);

        let (_dir, setup) = fake_package("Flaxative-2026.1113.412-win-x64-Setup.exe", b"MZ");
        let package = velopack::PackageRef {
            name: "Flaxative-2026.1113.412-nightly-full.nupkg".to_owned(),
            sha256: "ab".repeat(32),
            size: 22,
        };
        let windows = asset_fragment(
            Target::Windows,
            &setup,
            Some(&VelopackFragment {
                pack_version: "2026.1113.412".to_owned(),
                channel: Channel::Nightly,
                package: &package,
            }),
        )
        .expect("Windows fragment");
        assert_eq!(windows["platform"], "windows-x86_64");
        assert_eq!(windows["kind"], "velopack");
        assert_eq!(windows["name"], "Flaxative-2026.1113.412-win-x64-Setup.exe");

        // Each target has exactly its own kind of extra data.
        assert!(asset_fragment(Target::Windows, &setup, None).is_err());
        assert!(
            asset_fragment(
                Target::Linux,
                &appimage,
                Some(&VelopackFragment {
                    pack_version: "2026.1113.412".to_owned(),
                    channel: Channel::Nightly,
                    package: &package,
                })
            )
            .is_err()
        );
    }

    #[test]
    fn windows_fragment_records_the_velopack_package() {
        // `vpk pack` output from the fixtures, through Text chat 63's `check_output`.
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/velopack");
        let dir = tempfile::tempdir().expect("scratch directory");
        let nupkg = "Flaxative-2026.1113.412-nightly-full.nupkg";
        fs::copy(
            fixtures.join("releases.nightly.json"),
            dir.path().join("releases.nightly.json"),
        )
        .unwrap();
        fs::copy(fixtures.join("fake-full.nupkg"), dir.path().join(nupkg)).unwrap();
        let setup = dir.path().join("Flaxative-2026.1113.412-win-x64-Setup.exe");
        fs::write(&setup, b"MZ installer").unwrap();
        let checked =
            velopack::check_output(dir.path(), "2026.1113.412", "nightly", Variant::Standard)
                .unwrap();

        let fragment = asset_fragment(
            Target::Windows,
            &checked.setup,
            Some(&VelopackFragment {
                pack_version: velopack::pack_version("2026.1113.412").unwrap(),
                channel: Channel::Nightly,
                package: &checked.package,
            }),
        )
        .unwrap();
        assert_eq!(fragment["sha256"], hex(&Sha256::digest(b"MZ installer")));
        assert_eq!(fragment["size"], 12);
        assert_eq!(
            fragment["velopack"],
            serde_json::json!({
                "version": "2026.1113.412",
                "feed": "releases.nightly.json",
                "package": {
                    "name": nupkg,
                    "sha256": "8739c76e681f900923b900c9df0ef75cf421d39cabb54650c4b9ad19b6a76d85",
                    "size": 22,
                },
            })
        );
        // The stable channel names its own feed file.
        let stable = asset_fragment(
            Target::Windows,
            &checked.setup,
            Some(&VelopackFragment {
                pack_version: "2026.1113.412".to_owned(),
                channel: Channel::Stable,
                package: &checked.package,
            }),
        )
        .unwrap();
        assert_eq!(stable["velopack"]["feed"], "releases.stable.json");
    }

    #[test]
    fn fragment_file_is_one_line_next_to_the_package() {
        let (dir, appimage) = fake_package("Flaxative-1-linux-x86_64.AppImage", b"ELF");
        let fragment = asset_fragment(Target::Linux, &appimage, None).unwrap();
        let path = write_fragment(dir.path(), &appimage, &fragment).unwrap();
        assert_eq!(
            path,
            dir.path()
                .join("Flaxative-1-linux-x86_64.AppImage.asset.json")
        );
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(
            text.lines().count(),
            1,
            "one line, for a job output: {text}"
        );
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed, fragment);
    }

    #[test]
    fn release_build_gets_version_and_channel_variables() {
        assert_eq!(
            release_env("2026.1113.412", Channel::Nightly),
            Some([
                ("FLUXER_RELEASE_VERSION", "2026.1113.412".to_owned()),
                ("FLUXER_RELEASE_CHANNEL", "nightly".to_owned()),
            ])
        );
        assert_eq!(
            release_env("2026.0105.7", Channel::Stable),
            Some([
                ("FLUXER_RELEASE_VERSION", "2026.0105.7".to_owned()),
                ("FLUXER_RELEASE_CHANNEL", "stable".to_owned()),
            ])
        );
        let mut cmd = Command::new("cargo");
        apply_release_env(&mut cmd, "2026.1113.412", Channel::Nightly);
        let envs: Vec<_> = cmd.get_envs().collect();
        assert!(envs.contains(&(
            std::ffi::OsStr::new("FLUXER_RELEASE_VERSION"),
            Some(std::ffi::OsStr::new("2026.1113.412"))
        )));
        assert!(envs.contains(&(
            std::ffi::OsStr::new("FLUXER_RELEASE_CHANNEL"),
            Some(std::ffi::OsStr::new("nightly"))
        )));
    }

    #[test]
    fn dev_version_sets_no_release_variables() {
        for version in [
            "0.0.0-dev+abc123def456",
            "0.0.0-dev+unknown",
            "my-test-build",
            "2026.1313.1",
        ] {
            assert_eq!(release_env(version, Channel::Nightly), None, "{version}");
            // And the build does not inherit them from the caller's environment either.
            let mut cmd = Command::new("cargo");
            apply_release_env(&mut cmd, version, Channel::Nightly);
            let envs: Vec<_> = cmd.get_envs().collect();
            for name in ["FLUXER_RELEASE_VERSION", "FLUXER_RELEASE_CHANNEL"] {
                assert!(
                    envs.contains(&(std::ffi::OsStr::new(name), None)),
                    "{name} is removed for {version}: {envs:?}"
                );
            }
        }
    }

    #[test]
    fn channel_flag_reaches_vpk_pack() {
        for (channel, name) in [(Channel::Nightly, "nightly"), (Channel::Stable, "stable")] {
            let args: Vec<String> = windows_pack_args(
                Path::new("app"),
                Variant::Standard,
                "2026.1113.412",
                channel,
                Path::new("icon.ico"),
                Path::new("out"),
            )
            .into_iter()
            .map(|arg| arg.into_string().unwrap())
            .collect();
            let at = args.iter().position(|arg| arg == "--channel").unwrap();
            assert_eq!(args[at + 1], name);
        }
    }

    #[test]
    fn vpk_args_have_both_shortcuts_and_aumid() {
        let args: Vec<String> = windows_pack_args(
            Path::new("app"),
            Variant::Standard,
            "2026.1117.1",
            Channel::Nightly,
            Path::new("icon.ico"),
            Path::new("out"),
        )
        .into_iter()
        .map(|arg| arg.into_string().unwrap())
        .collect();
        let value = |flag: &str| {
            let at = args.iter().position(|arg| arg == flag);
            at.map(|at| args[at + 1].clone())
        };
        // Desktop and the Start menu's root folder (spec §10.4, §18 Q9; #614): the names are
        // `Velopack.Windows.ShortcutLocation` values, as `vpk [win] pack -H` of the pinned
        // version lists them (`--shortcuts <LOC>`, default `Desktop,StartMenuRoot`).
        assert_eq!(
            value("--shortcuts").as_deref(),
            Some("Desktop,StartMenuRoot")
        );
        // Both shortcuts carry the client's AppUserModelID (#544).
        assert_eq!(value("--aumid").as_deref(), Some("Forked.Flaxative"));
        assert_eq!(velopack::SHORTCUT_AUMID, "Forked.Flaxative");
        assert_eq!(
            args.iter().filter(|arg| *arg == "--shortcuts").count(),
            1,
            "{args:?}"
        );
    }

    /// The `key=value` lines of each group of a desktop file, in order: `(group, key, value)`.
    fn desktop_groups(text: &str) -> Vec<(String, String, String)> {
        let mut group = String::new();
        let mut lines = Vec::new();
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                group = name.to_owned();
                continue;
            }
            let (key, value) = line.split_once('=').expect("a key=value line");
            lines.push((group.clone(), key.to_owned(), value.to_owned()));
        }
        lines
    }

    /// The keys `flaxative_platform::desktop_entry` writes (`body()` of
    /// `crates/flaxative-platform/src/desktop_entry/linux.rs`, read as text: xtask does not
    /// depend on the client's crates), per group in order, with the value of each key whose
    /// value is a literal in the source (`"Key=value"`) or one of the module's `const`s.
    fn written_keys() -> Vec<(String, String, Option<String>)> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../crates/flaxative-platform/src/desktop_entry/linux.rs");
        let source = fs::read_to_string(&path).expect("read the desktop entry writer");
        let body = source
            .split_once("fn body(")
            .and_then(|(_, rest)| rest.split_once("\nfn "))
            .map(|(body, _)| body)
            .expect("the writer's `fn body`");
        let constant = |name: &str| {
            let needle = format!("const {name}: &str = \"");
            source
                .split_once(needle.as_str())
                .and_then(|(_, rest)| rest.split_once('"'))
                .map(|(value, _)| value.to_owned())
        };
        let mut group = "Desktop Entry".to_owned();
        let mut keys = Vec::new();
        for literal in body.split('"').skip(1).step_by(2) {
            if let Some(name) = literal.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                group = name.to_owned();
                continue;
            }
            let Some((key, value)) = literal.split_once('=') else {
                continue;
            };
            if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                continue;
            }
            let value = match value.strip_prefix('{').and_then(|v| v.strip_suffix('}')) {
                Some(name)
                    if !name.is_empty()
                        && name.chars().all(|c| c.is_ascii_uppercase() || c == '_') =>
                {
                    constant(name)
                }
                Some(_) => None,
                None if value.contains(['{', '}']) => None,
                None => Some(value.to_owned()),
            };
            keys.push((group.clone(), key.to_owned(), value));
        }
        keys
    }

    #[test]
    fn packaged_desktop_file_matches_written_one() {
        // Keys only the writer has: `TryExec` is the absolute path of the AppImage (in the
        // image there is none to name, and a bare `flaxative` is not on `PATH`, so a launcher
        // would hide the entry), `NoDisplay` is set only when another entry runs the same file.
        const WRITER_ONLY: [&str; 2] = ["TryExec", "NoDisplay"];
        let packaged_path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../packaging/linux/flaxative.desktop");
        let packaged =
            desktop_groups(&fs::read_to_string(&packaged_path).expect("read the desktop file"));
        let written: Vec<(String, String, Option<String>)> = written_keys()
            .into_iter()
            .filter(|(group, key, _)| {
                !(group == "Desktop Entry" && WRITER_ONLY.contains(&key.as_str()))
            })
            .collect();
        assert!(written.len() >= 18, "too few keys found: {written:?}");

        // The same groups and keys, in the same order.
        let packaged_keys: Vec<(&str, &str)> = packaged
            .iter()
            .map(|(group, key, _)| (group.as_str(), key.as_str()))
            .collect();
        let written_keys: Vec<(&str, &str)> = written
            .iter()
            .map(|(group, key, _)| (group.as_str(), key.as_str()))
            .collect();
        assert_eq!(packaged_keys, written_keys);

        // The same value wherever the writer's does not depend on the path or the handler.
        for ((group, key, value), (_, _, expected)) in packaged.iter().zip(&written) {
            if let Some(expected) = expected {
                assert_eq!(value, expected, "[{group}] {key}");
            }
        }
        let value = |group: &str, key: &str| {
            packaged
                .iter()
                .find(|(g, k, _)| g == group && k == key)
                .map(|(_, _, v)| v.as_str())
        };
        // `fluxer://` is listed by the writer only when nothing else holds it (spec §10.3);
        // the image cannot know, so it lists its own scheme only.
        assert_eq!(
            value("Desktop Entry", "MimeType"),
            Some("x-scheme-handler/flaxative;")
        );
        assert_eq!(value("Desktop Entry", "Exec"), Some("flaxative %U"));
        assert_eq!(value("Desktop Entry", "Name"), Some("Aurora"));
        assert_eq!(
            value("Desktop Entry", "Actions"),
            Some("open-settings;new-dm;")
        );
        assert_eq!(
            value("Desktop Action open-settings", "Exec"),
            Some("flaxative --task open-settings")
        );
        assert_eq!(
            value("Desktop Action new-dm", "Exec"),
            Some("flaxative --task new-dm")
        );
    }

    /// `packaging/linux/flaxative-preview.desktop` is the standard file with the Preview's name,
    /// application id (icon, window class) and URL scheme, and nothing else changed; the
    /// binary inside the image keeps its name.
    #[test]
    fn preview_desktop_file_is_the_standard_one_with_preview_ids() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../packaging/linux");
        let read = |name: &str| {
            desktop_groups(&fs::read_to_string(dir.join(name)).expect("read a desktop file"))
        };
        let standard = read(&format!("{}.desktop", Variant::Standard.app_id()));
        let preview = read(&format!("{}.desktop", Variant::Preview.app_id()));
        let expected: Vec<(String, String, String)> = standard
            .into_iter()
            .map(|(group, key, value)| {
                let value = match (group.as_str(), key.as_str()) {
                    ("Desktop Entry", "Name") => Variant::Preview.pack_title().to_owned(),
                    ("Desktop Entry", "Icon" | "StartupWMClass") => {
                        Variant::Preview.app_id().to_owned()
                    }
                    ("Desktop Entry", "MimeType") => {
                        "x-scheme-handler/flaxative-preview;".to_owned()
                    }
                    _ => value,
                };
                (group, key, value)
            })
            .collect();
        assert_eq!(preview, expected);
    }

    #[test]
    fn preview_package_names_are_their_own() {
        assert_eq!(
            Target::Linux.package_name(Variant::Preview, "2026.1124.7"),
            "Flaxative-Preview-2026.1124.7-linux-x86_64.AppImage"
        );
        assert_eq!(
            Target::Windows.package_name(Variant::Preview, "2026.1124.7"),
            "Flaxative-Preview-2026.1124.7-win-x64-Setup.exe"
        );
        assert!(Variant::Standard.features().is_empty());
        assert_eq!(Variant::Preview.features(), ["--features", "preview"]);
        let app = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../apps/flaxative/Cargo.toml"),
        )
        .expect("read apps/flaxative/Cargo.toml");
        assert!(
            app.contains("preview = [\"flaxative-platform/preview\", \"flaxative-ui/preview\"]"),
            "the client's `preview` feature switches both identity crates"
        );
    }

    #[test]
    fn check_install_script_expects_the_packed_identity() {
        let script = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../packaging/windows/check-install.ps1"),
        )
        .expect("read packaging/windows/check-install.ps1");
        for (what, needle) in [
            ("the AUMID", format!("'{}'", velopack::SHORTCUT_AUMID)),
            ("the package id", format!("'{}'", velopack::PACK_ID)),
            (
                "the shortcut name",
                format!("'{}.lnk'", velopack::PACK_TITLE),
            ),
            ("the executable", format!("'{}'", velopack::MAIN_EXE)),
            (
                "the legacy Start-menu folder",
                format!("'{}'", velopack::PACK_AUTHORS),
            ),
            ("the client's scheme", "'flaxative'".to_owned()),
            ("the Electron client's scheme", "'fluxer'".to_owned()),
        ] {
            assert!(
                script.contains(&needle),
                "{what}: {needle} not in the script"
            );
        }
    }
}

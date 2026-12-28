//! `cargo xtask package`: the release packages are real, runnable files.
//!
//! Each test builds the release binary and packages it for the operating system the test
//! runs on (packaging does not cross-compile), into a scratch directory instead of `dist/`.
//! The Linux one downloads `appimagetool`, the Windows one installs the pinned `vpk` (it needs
//! the .NET 8 SDK) and both download the pinned FFmpeg
//! (`tools/ffmpeg/ffmpeg.lock`) on their first run (cached in the target directory
//! afterwards), so they need network access once. The Linux tests share one package, built
//! by the first test that needs it.
//!
//! Building the package takes the longest of all the workspace's tests (13 minutes of the
//! Linux runner's test step, run 416), so the tests that need one run only when asked:
//!
//! - `FLUXER_PACKAGE_TESTS=1`: they build their own package, as described above (version
//!   `2026.1111.0`). `cargo xtask ci` passes the variable on, so
//!   `FLUXER_PACKAGE_TESTS=1 cargo xtask ci` runs them too.
//! - `FLUXER_PACKAGE_TEST_DIST=<dist dir>`, `FLUXER_PACKAGE_TEST_REPORT=<file>` and
//!   `FLUXER_PACKAGE_TEST_VERSION=<version>`: they check a package `cargo xtask package
//!   --version <version> --channel nightly` already built into `<dist dir>`, whose progress
//!   report (its standard error) is in `<file>`. The release workflow does this with the
//!   package it is about to publish, before publishing it (`.forgejo/workflows/release.yaml`).
//!
//! Otherwise each of them says it is skipped. The tests that need no package always run.

#![cfg(any(target_os = "linux", windows))]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(target_os = "linux")]
use std::sync::OnceLock;

/// The libraries the Linux package bundles (`LINUX_BUNDLED` in `xtask/src/package/libs.rs`):
/// FFmpeg, and eSpeak NG and ONNX Runtime for read aloud.
#[cfg(target_os = "linux")]
const LINUX_BUNDLED: [&str; 9] = [
    "libavcodec.so.62",
    "libavdevice.so.62",
    "libavfilter.so.11",
    "libavformat.so.62",
    "libavutil.so.60",
    "libswresample.so.6",
    "libswscale.so.9",
    "libespeak-ng.so.1",
    "libonnxruntime.so.1",
];
/// The FFmpeg DLLs the Windows package ships next to the exe (`WINDOWS_BUNDLED`).
#[cfg(windows)]
const WINDOWS_BUNDLED: [&str; 7] = [
    "avcodec-62.dll",
    "avdevice-62.dll",
    "avfilter-11.dll",
    "avformat-62.dll",
    "avutil-60.dll",
    "swresample-6.dll",
    "swscale-9.dll",
];

/// What `--version` is given when a test builds its own package: the shape of a release
/// version (`native-YYYY.MMDD.N`).
const OWN_VERSION: &str = "2026.1111.0";
/// `1`: the tests that need a package build one.
const PACKAGE_TESTS_ENV: &str = "FLUXER_PACKAGE_TESTS";
/// The `dist` directory of a package to check instead of building one.
const PACKAGE_DIST_ENV: &str = "FLUXER_PACKAGE_TEST_DIST";
/// `cargo xtask package`'s progress report (standard error) for that package.
const PACKAGE_REPORT_ENV: &str = "FLUXER_PACKAGE_TEST_REPORT";
/// The `--version` that package was built with.
const PACKAGE_VERSION_ENV: &str = "FLUXER_PACKAGE_TEST_VERSION";

/// Where the package under test comes from.
#[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
enum Source {
    /// Not asked for: the tests that need a package are skipped.
    Skip,
    /// Build one (`FLUXER_PACKAGE_TESTS=1`).
    Build,
    /// Check this one: (`dist` directory, progress report).
    Built(PathBuf, String),
}

fn source() -> Source {
    let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    if let Some(dist) = var(PACKAGE_DIST_ENV) {
        let report_path = var(PACKAGE_REPORT_ENV)
            .unwrap_or_else(|| panic!("{PACKAGE_DIST_ENV} needs {PACKAGE_REPORT_ENV}"));
        let report = fs::read_to_string(&report_path)
            .unwrap_or_else(|error| panic!("read {}: {error}", Path::new(&report_path).display()));
        assert!(
            var(PACKAGE_VERSION_ENV).is_some(),
            "{PACKAGE_DIST_ENV} needs {PACKAGE_VERSION_ENV}"
        );
        return Source::Built(PathBuf::from(dist), report);
    }
    if var(PACKAGE_TESTS_ENV).is_some_and(|value| value == "1") {
        Source::Build
    } else {
        Source::Skip
    }
}

/// The version of the package under test.
fn version() -> String {
    std::env::var(PACKAGE_VERSION_ENV)
        .ok()
        .filter(|value| !value.is_empty() && std::env::var_os(PACKAGE_DIST_ENV).is_some())
        .unwrap_or_else(|| OWN_VERSION.to_owned())
}

/// Velopack's version of `version` (`2026.0105.412` → `2026.105.412`), as `xtask package`
/// packs it.
#[cfg_attr(not(windows), allow(dead_code))]
fn pack_version(version: &str) -> String {
    version
        .parse::<fluxer_proto::update::ReleaseVersion>()
        .unwrap_or_else(|error| panic!("{version} is not a release version: {error:?}"))
        .velopack_version()
}

/// Says why a test that needs a package does nothing.
#[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
fn skipped() {
    eprintln!(
        "skipped: set {PACKAGE_TESTS_ENV}=1 to build and check a package \
         (or {PACKAGE_DIST_ENV}, {PACKAGE_REPORT_ENV} and {PACKAGE_VERSION_ENV} to check one)"
    );
}

/// The workspace root of the checkout the tests run in (see `ci_smoke.rs`).
fn workspace_root() -> PathBuf {
    let manifest_dir = std::env::var_os("CARGO_MANIFEST_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    manifest_dir
        .parent()
        .expect("xtask lives directly under the workspace root")
        .to_path_buf()
}

/// Runs `xtask package --target <target> --version 2026.1111.0 --out-dir <out>`; returns
/// its stderr (the progress report).
fn package(target: &str, out: &Path) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .current_dir(workspace_root())
        .args(["package", "--target", target, "--version", OWN_VERSION])
        .arg("--out-dir")
        .arg(out)
        .output()
        .expect("spawn `xtask package`");
    assert!(
        output.status.success(),
        "`cargo xtask package --target {target}` failed ({}):\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// `--debug-info` prints the report and exits before any window, network or keyring use;
/// its paths are pointed into `home` so nothing of the user's is read.
///
/// On Windows this runs on the CI runner too, Windows Server Core, which lacks
/// `opengl32.dll` and `msdmo.dll`: the release exe delay-loads both (`.cargo/config.toml`),
/// so it must start there.
fn assert_debug_info_runs(binary: &Path, home: &Path) {
    let output = Command::new(binary)
        .arg("--debug-info")
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_STATE_HOME", home.join("state"))
        .output()
        .unwrap_or_else(|error| panic!("spawn {}: {error}", binary.display()));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "`{} --debug-info` failed ({}):\n{stdout}\n{}",
        binary.display(),
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout.starts_with("flaxative "),
        "`--debug-info` should print the report, got:\n{stdout}"
    );
    // `--version` makes it a release build of the default channel (Text chat 70).
    let first = stdout.lines().next().unwrap_or_default();
    assert!(
        first.ends_with(&format!(", nightly {}", version())),
        "`--debug-info` should name the baked release, got: {first}"
    );
    assert_no_old_name(&format!("{} --debug-info", binary.display()), &stdout);
    // The bundled FFmpeg is the one the exe reaches, with every decoder playback needs; on
    // Windows not Chromium's copy inside libwebrtc (#1577).
    assert!(
        stdout.lines().any(|line| line == "ffmpeg check: ok"),
        "`--debug-info` should say `ffmpeg check: ok`, got:\n{stdout}"
    );
    // The screen-share section (Screen share spec §12): capture backends and codecs, which
    // the packaged binary must be able to report on a machine without a desktop session.
    for label in ["screen capture: ", "stream audio: ", "encode: ", "decode: "] {
        assert!(
            stdout.lines().any(|line| line.starts_with(label)),
            "`--debug-info` should report `{label}`, got:\n{stdout}"
        );
    }
}

/// `SHA256SUMS` in `out` has exactly one line, for `name`, in `sha256sum` format.
fn assert_sums_name(out: &Path, name: &str) -> String {
    let sums = fs::read_to_string(out.join("SHA256SUMS")).expect("read SHA256SUMS");
    let lines: Vec<&str> = sums.lines().collect();
    assert_eq!(lines.len(), 1, "one package, one line:\n{sums}");
    let (digest, file) = lines[0].split_once("  ").expect("`<sha256>  <name>`");
    assert_eq!(file, name);
    assert_eq!(digest.len(), 64, "a SHA-256 in hex: {digest}");
    assert!(digest.bytes().all(|b| b.is_ascii_hexdigit()), "{digest}");
    digest.to_owned()
}

/// The names the client had before it was called Flaxative.
const OLD_NAMES: [&str; 3] = ["Fluxer Native", "Fluxer-Native", "fluxer-native"];

/// Places where the old name may stay: the repository keeps its name, so do the paths that
/// are not shown to anyone (the runners' build caches), and the release notes say what the
/// client was called before.
const ALLOWED_OLD: [&str; 6] = [
    "charles/fluxer-native",
    "fcargo\\fluxer-native",
    // Docker volume names on the CI runner (release.yaml's Linux job), not product text.
    "fluxer-native-cargo",
    "fluxer-native-target",
    "formerly Fluxer Native",
    "renamed from Fluxer Native",
];

/// `text` (from `what`) shows none of [`OLD_NAMES`] outside [`ALLOWED_OLD`].
fn assert_no_old_name(what: &str, text: &str) {
    for (number, line) in text.lines().enumerate() {
        let mut rest = line.to_owned();
        for allowed in ALLOWED_OLD {
            rest = rest.replace(allowed, "");
        }
        for old in OLD_NAMES {
            assert!(
                !rest.contains(old),
                "{what}:{}: `{old}` is the old name: {line}",
                number + 1
            );
        }
    }
}

/// `--help` of `binary` names the client by its new name only.
#[cfg(target_os = "linux")]
fn assert_help_names_flaxative(binary: &Path) {
    let output = Command::new(binary)
        .arg("--help")
        .output()
        .unwrap_or_else(|error| panic!("spawn {}: {error}", binary.display()));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    assert!(stdout.contains("Flaxative"), "{stdout}");
    assert!(stdout.contains("Usage: flaxative"), "{stdout}");
    assert_no_old_name("--help", &stdout);
}

#[test]
fn no_old_product_name_in_shipped_files() {
    let root = workspace_root();
    let mut checked = 0;
    for dir in ["packaging/linux", "packaging/windows"] {
        for entry in fs::read_dir(root.join(dir)).expect("read packaging") {
            let path = entry.expect("entry").path();
            let name = path
                .file_name()
                .expect("name")
                .to_string_lossy()
                .into_owned();
            for old in OLD_NAMES {
                assert!(!name.contains(old), "{}", path.display());
            }
            // Text files only (the icons' artwork is not searched).
            if let Ok(text) = fs::read_to_string(&path) {
                assert_no_old_name(&path.display().to_string(), &text);
                checked += 1;
            }
        }
    }
    assert!(checked >= 3, "AppRun, the desktop entry and the SVG icon");
    let workflow = root.join(".forgejo/workflows/release.yaml");
    let text = fs::read_to_string(&workflow).expect("read the release workflow");
    assert_no_old_name(&workflow.display().to_string(), &text);
}

/// `key=value` of the `[Desktop Entry]` group of `text`.
fn desktop_entry(text: &str) -> std::collections::BTreeMap<String, String> {
    text.lines()
        .skip_while(|line| line.trim() != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim().to_owned(), value.trim().to_owned()))
        .collect()
}

/// The desktop entry ties the window (its Wayland `app_id` / X11 `WM_CLASS`, `flaxative`),
/// the binary and the icon together; a mismatch shows the window without its icon.
#[test]
fn desktop_entry_icon_exec_and_wm_class_match_app_id() {
    const APP_ID: &str = "flaxative";
    let packaging = workspace_root().join("packaging");
    let path = packaging.join("linux").join(format!("{APP_ID}.desktop"));
    let entry = desktop_entry(&fs::read_to_string(&path).expect("read the desktop entry"));
    assert_eq!(entry["Name"], "Aurora");
    assert_eq!(entry["Exec"], format!("{APP_ID} %U"));
    assert_eq!(entry["Icon"], APP_ID);
    assert_eq!(entry["StartupWMClass"], APP_ID);
    assert!(
        packaging
            .join("linux")
            .join(format!("{APP_ID}.svg"))
            .is_file()
    );
    assert!(
        packaging
            .join("windows")
            .join(format!("{APP_ID}.ico"))
            .is_file()
    );
    // The client's window settings use the same id (`flaxative_ui::app::APP_ID`).
    let app = fs::read_to_string(workspace_root().join("crates/flaxative-ui/src/app.rs"))
        .expect("read app.rs");
    assert!(
        app.contains(&format!("pub const APP_ID: &str = \"{APP_ID}\";")),
        "flaxative-ui's APP_ID"
    );
    // And `AppRun` starts the binary of that name.
    let apprun = fs::read_to_string(packaging.join("linux/AppRun")).expect("read AppRun");
    assert!(
        apprun.contains(&format!("binary=\"$here/usr/bin/{APP_ID}\"")),
        "{apprun}"
    );
}

/// The Linux package of this test run: built once, extracted, shared by the tests.
#[cfg(target_os = "linux")]
struct LinuxPackage {
    /// The output directory (`SHA256SUMS`, the AppImage).
    out: PathBuf,
    /// `xtask package`'s progress report.
    report: String,
    /// The extracted image (`squashfs-root`).
    app_dir: PathBuf,
    /// A scratch home for running the client.
    home: PathBuf,
}

#[cfg(target_os = "linux")]
fn linux_package() -> Option<&'static LinuxPackage> {
    static PACKAGE: OnceLock<Option<LinuxPackage>> = OnceLock::new();
    let package = PACKAGE.get_or_init(|| {
        let source = source();
        if matches!(source, Source::Skip) {
            return None;
        }
        let scratch = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("package-linux");
        if scratch.exists() {
            fs::remove_dir_all(&scratch).expect("clear the scratch directory");
        }
        fs::create_dir_all(&scratch).expect("scratch directory");
        let (out, report) = match source {
            Source::Built(dist, report) => (dist, report),
            _ => {
                let out = scratch.join("dist");
                let report = package("linux", &out);
                (out, report)
            }
        };
        let appimage = out.join(format!("Aurora-{}-linux-x86_64.AppImage", version()));
        // `--appimage-extract` unpacks into `./squashfs-root` without FUSE.
        let extract = Command::new(&appimage)
            .arg("--appimage-extract")
            .current_dir(&scratch)
            .output()
            .expect("run the AppImage");
        assert!(
            extract.status.success(),
            "`--appimage-extract` failed ({}):\n{}",
            extract.status,
            String::from_utf8_lossy(&extract.stderr)
        );
        Some(LinuxPackage {
            out,
            report,
            app_dir: scratch.join("squashfs-root"),
            // Outside the target dir, whose path may carry the old name (the report prints
            // every path the client uses); a small leak per test run.
            home: tempfile::tempdir().expect("scratch home").keep(),
        })
    });
    if package.is_none() {
        skipped();
    }
    package.as_ref()
}

/// The value of the `==> xtask package: <label> ` line of `report`.
fn report_line<'a>(report: &'a str, label: &str) -> &'a str {
    let prefix = format!("==> xtask package: {label} ");
    report
        .lines()
        .find_map(|line| line.strip_prefix(prefix.as_str()))
        .unwrap_or_else(|| panic!("no `{label}` line in:\n{report}"))
}

#[cfg(target_os = "linux")]
#[test]
fn appimage_has_flaxative_desktop_icon_and_binary() {
    use std::os::unix::fs::PermissionsExt as _;

    let Some(package) = linux_package() else {
        return;
    };
    // The libraries the binary needs at load time, checked and named by `xtask package`:
    // glibc and GCC's runtime, and the declared runtime dependencies.
    let loads = report_line(&package.report, "loads");
    assert!(loads.contains("libasound.so.2"), "{loads}");
    // Screen share: PipeWire stream audio and libwebrtc's GLib-driven portal capture (#243).
    assert!(loads.contains("libpipewire-0.3.so.0"), "{loads}");
    assert!(loads.contains("libglib-2.0.so.0"), "{loads}");
    assert!(loads.contains("libc.so.6"), "{loads}");

    let name = format!("Aurora-{}-linux-x86_64.AppImage", version());
    let appimage = package.out.join(&name);
    let metadata = fs::metadata(&appimage)
        .unwrap_or_else(|error| panic!("{} is missing: {error}", appimage.display()));
    assert!(metadata.is_file());
    assert_ne!(
        metadata.permissions().mode() & 0o111,
        0,
        "the AppImage must be executable"
    );

    let app_dir = &package.app_dir;
    for file in [
        "AppRun",
        "flaxative.desktop",
        "flaxative.svg",
        ".DirIcon",
        "usr/bin/flaxative",
        "usr/share/applications/flaxative.desktop",
        "usr/share/icons/hicolor/scalable/apps/flaxative.svg",
    ] {
        assert!(app_dir.join(file).exists(), "the AppImage lacks `{file}`");
    }
    // #1501: the PNG sizes besides the SVG, and a PNG `.DirIcon` for thumbnailers.
    for n in [16, 24, 32, 48, 64, 128, 256, 512] {
        let file = format!("usr/share/icons/hicolor/{n}x{n}/apps/flaxative.png");
        assert!(app_dir.join(&file).is_file(), "the AppImage lacks `{file}`");
    }
    let dir_icon = fs::read(app_dir.join(".DirIcon")).expect("read .DirIcon");
    assert!(
        dir_icon.starts_with(b"\x89PNG\r\n\x1a\n"),
        ".DirIcon is not a PNG"
    );
    for old in [
        "fluxer-native.desktop",
        "fluxer-native.svg",
        "usr/bin/fluxer",
    ] {
        assert!(
            !app_dir.join(old).exists(),
            "the AppImage still has `{old}`"
        );
    }
    assert_help_names_flaxative(&app_dir.join("usr/bin/flaxative"));
    assert_debug_info_runs(&app_dir.join("usr/bin/flaxative"), &package.home);
    // The entry point a user starts: `AppRun` must find the binary next to itself.
    assert_debug_info_runs(&app_dir.join("AppRun"), &package.home);

    let digest = assert_sums_name(&package.out, &name);
    let check = Command::new("sha256sum")
        .args(["--check", "--status", "SHA256SUMS"])
        .current_dir(&package.out)
        .status();
    match check {
        Ok(status) => assert!(status.success(), "sha256sum rejects SHA256SUMS ({digest})"),
        Err(error) => eprintln!("sha256sum is not installed ({error}); format checked only"),
    }
}

/// The DeepFilterNet model, which the client compiles in (#868).
const DEEP_FILTER_MODEL: &str = "third_party/deep_filter/models/DeepFilterNet3_onnx.tar.gz";

/// What DeepFilterNet needs is in the packaged `binary` (#868): the model, byte for byte,
/// as `xtask package` reported; and the binary starts it and cleans a test signal with it
/// (`--check-noise-suppression`, no sound device), as `xtask package` reported for the
/// package it built.
fn assert_deep_filter_runs(report: &str, binary: &Path, home: &Path) {
    let model = fs::read(workspace_root().join(DEEP_FILTER_MODEL)).expect("the model");
    assert_eq!(
        report_line(report, "DeepFilterNet model compiled in"),
        format!("({} bytes)", model.len())
    );
    let bytes = fs::read(binary).expect("the packaged binary");
    assert!(
        bytes
            .windows(model.len())
            .any(|window| window == model.as_slice()),
        "{} lacks DeepFilterNet's model",
        binary.display()
    );
    assert!(
        report
            .lines()
            .any(|line| line.starts_with("==> xtask package: noise suppression: DeepFilterNet ok")),
        "`xtask package` should have run DeepFilterNet in the package:\n{report}"
    );
    let output = Command::new(binary)
        .arg("--check-noise-suppression")
        .env("HOME", home)
        .output()
        .unwrap_or_else(|error| panic!("spawn {}: {error}", binary.display()));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.starts_with("noise suppression: DeepFilterNet ok"),
        "`{} --check-noise-suppression` failed ({}):\n{stdout}\n{}",
        binary.display(),
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}

/// #868: the AppImage carries DeepFilterNet's model and starts DeepFilterNet, from the
/// binary and from `AppRun`, the entry point a user starts.
#[cfg(target_os = "linux")]
#[test]
fn appimage_carries_and_starts_deep_filter() {
    let Some(package) = linux_package() else {
        return;
    };
    let binary = package.app_dir.join("usr/bin/flaxative");
    assert_deep_filter_runs(&package.report, &binary, &package.home);
    let output = Command::new(package.app_dir.join("AppRun"))
        .arg("--check-noise-suppression")
        .env("HOME", &package.home)
        .output()
        .expect("run AppRun");
    assert!(
        output.status.success(),
        "`AppRun --check-noise-suppression` failed ({}):\n{}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The FFmpeg libraries sit under `usr/lib/flaxative` as installed (soname link to the real
/// file), and each resolves its siblings through its own `RUNPATH`.
#[cfg(target_os = "linux")]
#[test]
fn appimage_bundles_ffmpeg_under_usr_lib_flaxative() {
    let Some(package) = linux_package() else {
        return;
    };
    let lib_dir = package.app_dir.join("usr/lib/flaxative");
    for soname in LINUX_BUNDLED {
        let link = lib_dir.join(soname);
        let real = fs::canonicalize(&link)
            .unwrap_or_else(|error| panic!("{} is missing: {error}", link.display()));
        assert!(
            real.starts_with(fs::canonicalize(&lib_dir).unwrap()),
            "{}",
            real.display()
        );
        assert!(real.is_file());
    }
    // Nothing else: no development links, no static libraries.
    let mut names: Vec<String> = fs::read_dir(&lib_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert!(
        names
            .iter()
            .all(|name| LINUX_BUNDLED.iter().any(|soname| name.starts_with(soname))),
        "{names:?}"
    );
    // The loader finds every sibling next to each library (RUNPATH=$ORIGIN). Without the
    // LD_LIBRARY_PATH `cargo xtask ci` sets, which the loader searches before RUNPATH.
    if let Ok(output) = Command::new("ldd")
        .env_remove("LD_LIBRARY_PATH")
        .arg(lib_dir.join("libavcodec.so.62"))
        .output()
    {
        let text = String::from_utf8_lossy(&output.stdout);
        for sibling in ["libavutil.so.60", "libswresample.so.6"] {
            let line = text
                .lines()
                .find(|line| line.contains(sibling))
                .unwrap_or_else(|| panic!("libavcodec does not need {sibling}:\n{text}"));
            assert!(line.contains("usr/lib/flaxative"), "{line}");
        }
    }
}

/// The packaged binary was built with `FLAXATIVE_PACKAGE=1`: no `RUNPATH` entry may point
/// outside the image. The bundled libraries' own `RUNPATH` is `$ORIGIN`.
#[cfg(target_os = "linux")]
#[test]
fn binary_runpath_is_origin_relative_only() {
    let Some(package) = linux_package() else {
        return;
    };
    let runpath = report_line(&package.report, "runpath");
    for entry in runpath.split(':').filter(|entry| !entry.is_empty()) {
        assert!(entry.starts_with("$ORIGIN"), "{runpath}");
    }
    let Ok(output) = Command::new("readelf")
        .arg("-d")
        .arg(package.app_dir.join("usr/lib/flaxative/libavcodec.so.62"))
        .output()
    else {
        eprintln!("readelf is not installed; `xtask package` checked the libraries itself");
        return;
    };
    let dynamic = String::from_utf8_lossy(&output.stdout);
    assert!(dynamic.contains("Library runpath: [$ORIGIN]"), "{dynamic}");
    let binary = Command::new("readelf")
        .arg("-d")
        .arg(package.app_dir.join("usr/bin/flaxative"))
        .output()
        .unwrap();
    let dynamic = String::from_utf8_lossy(&binary.stdout);
    for line in dynamic.lines().filter(|line| line.contains("path: [")) {
        let paths = line.split_once("path: [").unwrap().1.trim_end_matches(']');
        for entry in paths.split(':') {
            assert!(entry.starts_with("$ORIGIN"), "{line}");
        }
    }
}

/// The LGPL text, dav1d's licence and the notice: version, configure line, and the source
/// tarball's URL on the Forgejo release with its SHA-256; the bundled assets' notices.
#[cfg(target_os = "linux")]
#[test]
fn appimage_ships_lgpl_text_and_notice_with_source_url() {
    let Some(package) = linux_package() else {
        return;
    };
    let licenses = package.app_dir.join("usr/share/doc/flaxative/licenses");
    assert_licences(&licenses);
}

/// What `stage_licenses` writes, checked against the lock.
fn assert_licences(licenses: &Path) {
    let lgpl = fs::read_to_string(licenses.join("ffmpeg/COPYING.LGPLv2.1")).expect("LGPL text");
    assert!(
        lgpl.contains("GNU LESSER GENERAL PUBLIC LICENSE"),
        "LGPL text"
    );
    assert!(lgpl.contains("Version 2.1"), "LGPL 2.1");
    let dav1d = fs::read_to_string(licenses.join("dav1d/COPYING")).expect("dav1d licence");
    assert!(dav1d.contains("VideoLAN and dav1d authors"), "{dav1d}");

    // The bundled assets' notices (#1529), copied unchanged from the source tree.
    for (shipped, source) in [
        (
            "assets/flaxative-ui/flags/LICENSE-flag-icons.txt",
            "crates/flaxative-ui/assets/flags/LICENSE-flag-icons.txt",
        ),
        (
            "assets/flaxative-ui/flags/README.md",
            "crates/flaxative-ui/assets/flags/README.md",
        ),
        (
            "assets/flaxative-ui/fonts/LICENSE-IBM-PLEX.txt",
            "crates/flaxative-ui/assets/fonts/LICENSE-IBM-PLEX.txt",
        ),
        (
            "assets/flaxative-ui/syntaxes/LICENSES/bat.txt",
            "crates/flaxative-ui/assets/syntaxes/LICENSES/bat.txt",
        ),
        (
            "assets/flaxative-audio/sounds/README.md",
            "crates/flaxative-audio/assets/sounds/README.md",
        ),
    ] {
        assert_eq!(
            fs::read(licenses.join(shipped)).unwrap_or_else(|e| panic!("{shipped}: {e}")),
            fs::read(workspace_root().join(source)).expect("source notice"),
            "{shipped}"
        );
    }

    // The native DeepFilterNet code's license texts and model provenance are distinct
    // from the assets' notices and copied unchanged in both package layouts.
    for relative in [
        "deep_filter/LICENSE-MIT",
        "deep_filter/LICENSE-APACHE",
        "deep_filter/PATCHES.md",
        "deep_filter/MODEL-PROVENANCE.md",
        "webrtc-sys/NOTICE.md",
    ] {
        assert_eq!(
            fs::read(licenses.join("vendored").join(relative)).expect("vendored notice"),
            fs::read(workspace_root().join("third_party").join(relative)).expect("source notice"),
            "{relative}"
        );
    }

    let notice = fs::read_to_string(licenses.join("ffmpeg/NOTICE.txt")).expect("NOTICE.txt");
    let lock = fs::read_to_string(workspace_root().join("tools/ffmpeg/ffmpeg.lock")).unwrap();
    let value = |section: &str, key: &str| -> String {
        let body = lock.split(&format!("[{section}]\n")).nth(1).unwrap();
        let line = body
            .lines()
            .find(|line| line.starts_with(&format!("{key} = ")))
            .unwrap();
        line.split('"').nth(1).unwrap().to_owned()
    };
    let version = value("ffmpeg", "version");
    let revision = lock
        .lines()
        .find_map(|line| line.strip_prefix("revision = "))
        .unwrap()
        .trim();
    assert!(
        notice.contains(&format!(
            "This program uses FFmpeg {version} (https://ffmpeg.org) under the GNU LGPL version 2.1 or\nlater."
        )),
        "{notice}"
    );
    let source = format!(
        "https://git.forked.io/charles/fluxer-native/releases/download/ffmpeg-{version}-r{revision}/ffmpeg-{version}.tar.xz"
    );
    assert!(notice.contains(&source), "names {source}:\n{notice}");
    assert!(
        notice.contains(&value("ffmpeg", "source_sha256")),
        "{notice}"
    );
    assert!(
        notice.contains("--disable-everything"),
        "the configure line: {notice}"
    );
    assert!(
        !notice.contains('\\'),
        "a plain configure line, no shell escapes: {notice}"
    );
    assert!(!notice.contains("unmodified,"), "{notice}");
    assert!(
        notice.contains("strip") && notice.contains("RUNPATH") && notice.contains("patchelf"),
        "the notice says how the built libraries were changed: {notice}"
    );
    assert!(notice.contains("Replacing the libraries"), "{notice}");
    assert!(!notice.contains("{{"), "unfilled placeholder: {notice}");
    assert!(!notice.contains("--enable-gpl"), "{notice}");
}

/// The report's size of the bundled FFmpeg (unpacked) is what the package holds; the test
/// prints it. There is no cap on it (Charles, 2026-11-13: "remove the cap").
#[cfg(target_os = "linux")]
#[test]
fn bundled_ffmpeg_size_is_reported() {
    let Some(package) = linux_package() else {
        return;
    };
    let bytes: u64 = report_line(&package.report, "bundled FFmpeg")
        .trim_end_matches(" bytes")
        .parse()
        .expect("a byte count");
    let lib_dir = package.app_dir.join("usr/lib/flaxative");
    let measured: u64 = fs::read_dir(&lib_dir)
        .unwrap()
        .map(|entry| fs::symlink_metadata(entry.unwrap().path()).unwrap())
        .filter(fs::Metadata::is_file)
        .map(|meta| meta.len())
        .sum();
    assert_eq!(bytes, measured);
    eprintln!(
        "bundled FFmpeg: {measured} bytes ({:.1} MiB)",
        measured as f64 / 1024.0 / 1024.0
    );
}

/// The Windows package of this test run: built once, shared by the tests.
#[cfg(windows)]
struct WindowsPackage {
    out: PathBuf,
    report: String,
    /// The staged app folder `vpk` packed (`flaxative.exe`, the DLLs, `licenses/`).
    app: PathBuf,
    home: PathBuf,
}

#[cfg(windows)]
fn windows_package() -> Option<&'static WindowsPackage> {
    static PACKAGE: std::sync::OnceLock<Option<WindowsPackage>> = std::sync::OnceLock::new();
    let package = PACKAGE.get_or_init(|| {
        let (out, report) = match source() {
            Source::Skip => return None,
            Source::Built(dist, report) => (dist, report),
            Source::Build => {
                let scratch = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("package-windows");
                if scratch.exists() {
                    fs::remove_dir_all(&scratch).expect("clear the scratch directory");
                }
                fs::create_dir_all(&scratch).expect("scratch directory");
                let out = scratch.join("dist");
                let report = package("windows", &out);
                (out, report)
            }
        };
        let app = PathBuf::from(report_line(&report, "app folder").trim());
        Some(WindowsPackage {
            out,
            report,
            app,
            // Outside the target dir, whose path may carry the old name (the report prints
            // every path the client uses); a small leak per test run.
            home: tempfile::tempdir().expect("scratch home").keep(),
        })
    });
    if package.is_none() {
        skipped();
    }
    package.as_ref()
}

/// The installer, Velopack's full package and feed file are in `dist/`; the folder `vpk`
/// packed (what the installer puts in `%LocalAppData%\AuroraFluxer\current`) holds the exe, the
/// FFmpeg DLLs next to it and the licences, and the exe starts from it.
#[cfg(windows)]
#[test]
fn windows_app_dir_has_exe_dlls_and_licences() {
    let Some(package) = windows_package() else {
        return;
    };
    let loads = report_line(&package.report, "loads");
    assert!(
        loads.to_ascii_lowercase().contains("kernel32.dll"),
        "{loads}"
    );
    let delayed = report_line(&package.report, "delay-loads");
    assert!(delayed.contains("opengl32.dll"), "{delayed}");
    // A GUI program: no console window opens with the app (#657). Its `--debug-info`, piped
    // below, must still arrive.
    assert_eq!(report_line(&package.report, "subsystem"), "windows");

    let name = format!("Aurora-{}-win-x64-Setup.exe", version());
    assert!(package.out.join(&name).is_file());
    assert_sums_name(&package.out, &name);
    assert!(package.out.join("releases.nightly.json").is_file());
    assert!(
        package
            .out
            .join(format!(
                "AuroraFluxer-{}-nightly-full.nupkg",
                pack_version(&version())
            ))
            .is_file()
    );
    for entry in fs::read_dir(&package.out).expect("read dist") {
        let file = entry.expect("entry").file_name();
        let file = file.to_string_lossy();
        assert!(!file.ends_with("Portable.zip"), "no portable zip: {file}");
    }
    let exe = package.app.join("flaxative.exe");
    assert!(exe.is_file(), "{} is missing", exe.display());
    for dll in WINDOWS_BUNDLED {
        assert!(
            package.app.join(dll).is_file(),
            "the app folder lacks {dll}"
        );
    }
    assert_licences(&package.app.join("licenses"));
    // Started from the app folder, next to its DLLs.
    assert_debug_info_runs(&exe, &package.home);
}

/// #868: the exe in the app folder carries DeepFilterNet's model and starts DeepFilterNet.
#[cfg(windows)]
#[test]
fn windows_exe_carries_and_starts_deep_filter() {
    let Some(package) = windows_package() else {
        return;
    };
    assert_deep_filter_runs(
        &package.report,
        &package.app.join("flaxative.exe"),
        &package.home,
    );
}

/// The DLLs need only system DLLs and each other: no MinGW runtime DLL.
#[cfg(windows)]
#[test]
fn windows_dlls_need_only_system_dlls() {
    let Some(package) = windows_package() else {
        return;
    };
    for dll in WINDOWS_BUNDLED {
        let loads = report_line(&package.report, &format!("{dll} loads")).to_ascii_lowercase();
        for mingw in [
            "libgcc_s_seh-1.dll",
            "libwinpthread-1.dll",
            "libstdc++-6.dll",
        ] {
            assert!(!loads.contains(mingw), "{dll} loads {mingw}: {loads}");
        }
    }
    let bytes: u64 = report_line(&package.report, "bundled FFmpeg")
        .trim_end_matches(" bytes")
        .parse()
        .expect("a byte count");
    eprintln!("bundled FFmpeg DLLs: {bytes} bytes");
}

/// The asset fragment `dist/<package>.asset.json` (auto-update spec §3.2): one line, the
/// platform, kind, name, SHA-256 (the one in `SHA256SUMS`) and size of the package.
fn assert_fragment(out: &Path, name: &str, platform: &str, kind: &str) -> serde_json::Value {
    let path = out.join(format!("{name}.asset.json"));
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    assert_eq!(text.lines().count(), 1, "one line: {text}");
    let fragment: serde_json::Value = serde_json::from_str(&text).expect("JSON fragment");
    assert_eq!(fragment["platform"], platform);
    assert_eq!(fragment["kind"], kind);
    assert_eq!(fragment["name"], name);
    assert_eq!(fragment["sha256"], assert_sums_name(out, name));
    let size = fs::metadata(out.join(name)).expect("the package").len();
    assert_eq!(fragment["size"], size);
    fragment
}

#[cfg(target_os = "linux")]
#[test]
fn package_writes_the_asset_fragment() {
    let Some(package) = linux_package() else {
        return;
    };
    let name = format!("Aurora-{}-linux-x86_64.AppImage", version());
    let fragment = assert_fragment(&package.out, &name, "linux-x86_64", "appimage");
    assert_eq!(fragment.get("velopack"), None);
}

#[cfg(windows)]
#[test]
fn package_writes_the_asset_fragment() {
    let Some(package) = windows_package() else {
        return;
    };
    let name = format!("Aurora-{}-win-x64-Setup.exe", version());
    let fragment = assert_fragment(&package.out, &name, "windows-x86_64", "velopack");
    let nupkg = format!(
        "AuroraFluxer-{}-nightly-full.nupkg",
        pack_version(&version())
    );
    assert_eq!(fragment["velopack"]["version"], pack_version(&version()));
    assert_eq!(fragment["velopack"]["feed"], "releases.nightly.json");
    assert_eq!(fragment["velopack"]["package"]["name"], nupkg);
    let size = fs::metadata(package.out.join(&nupkg))
        .expect("the package")
        .len();
    assert_eq!(fragment["velopack"]["package"]["size"], size);
}

/// Packaging for another operating system than the one xtask runs on is refused with a
/// message, not attempted.
#[test]
fn packaging_for_another_os_is_refused() {
    let other = if cfg!(windows) { "linux" } else { "windows" };
    let scratch = tempfile::tempdir().expect("scratch directory");
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .current_dir(workspace_root())
        .args(["package", "--target", other, "--version", OWN_VERSION])
        .arg("--out-dir")
        .arg(scratch.path())
        .output()
        .expect("spawn `xtask package`");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "must not cross-package");
    assert!(
        stderr.contains("must run on"),
        "should say where to run it; stderr:\n{stderr}"
    );
    assert!(
        fs::read_dir(scratch.path()).expect("read").next().is_none(),
        "nothing may be written"
    );
}

/// `AppRun` with `ldd` replaced by a script that prints `ldd_output`, next to a stand-in
/// client that prints its arguments; returns (exit code, stdout, stderr).
#[cfg(target_os = "linux")]
fn run_apprun_with_ldd(ldd_output: &str) -> (Option<i32>, String, String) {
    use std::os::unix::fs::PermissionsExt as _;

    let scratch = tempfile::tempdir().expect("scratch directory");
    let app_dir = scratch.path().join("AppDir");
    let bin = app_dir.join("usr/bin");
    fs::create_dir_all(&bin).expect("create usr/bin");
    let fake_bin = scratch.path().join("fake-bin");
    fs::create_dir_all(&fake_bin).expect("create fake-bin");
    let executable = |path: &Path, text: &str| {
        fs::write(path, text).expect("write script");
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
    };
    let apprun = app_dir.join("AppRun");
    fs::copy(workspace_root().join("packaging/linux/AppRun"), &apprun).expect("copy AppRun");
    fs::set_permissions(&apprun, fs::Permissions::from_mode(0o755)).expect("chmod");
    executable(
        &bin.join("flaxative"),
        "#!/bin/sh\necho \"client ran: $*\"\n",
    );
    executable(
        &fake_bin.join("ldd"),
        &format!("#!/bin/sh\ncat <<'EOF'\n{ldd_output}\nEOF\n"),
    );
    let path = format!(
        "{}:{}",
        fake_bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    // Through `sh` rather than executing the copy: another test thread forking while the copy
    // was open for writing would make an `execve` of it fail with "text file busy".
    let output = Command::new("sh")
        .arg(&apprun)
        .arg("--debug-info")
        .env("PATH", path)
        .output()
        .expect("run AppRun");
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// The Linux package declares ALSA as its runtime dependency: without it, `AppRun` says
/// what to install instead of leaving the user with the loader's message.
#[cfg(target_os = "linux")]
#[test]
fn apprun_names_the_missing_audio_library() {
    let (code, stdout, stderr) = run_apprun_with_ldd(
        "\tlibm.so.6 => /lib/x86_64-linux-gnu/libm.so.6 (0x0)\n\
         \tlibasound.so.2 => not found\n\
         \tlibc.so.6 => /lib/x86_64-linux-gnu/libc.so.6 (0x0)",
    );
    assert_eq!(code, Some(127), "stdout: {stdout}\nstderr: {stderr}");
    assert!(stderr.contains("libasound.so.2"), "{stderr}");
    assert!(stderr.contains("libasound2"), "names the package: {stderr}");
    assert!(!stdout.contains("client ran"), "{stdout}");
}

#[cfg(target_os = "linux")]
#[test]
fn apprun_starts_the_client_when_the_audio_library_is_there() {
    let (code, stdout, stderr) = run_apprun_with_ldd(
        "\tlibasound.so.2 => /lib/x86_64-linux-gnu/libasound.so.2 (0x0)\n\
         \tlibc.so.6 => /lib/x86_64-linux-gnu/libc.so.6 (0x0)",
    );
    assert_eq!(code, Some(0), "stderr: {stderr}");
    assert_eq!(stdout.trim(), "client ran: --debug-info");
}

/// Screen share made PipeWire and GLib load-time dependencies (#243): `AppRun` names every
/// missing declared library at once, with the packages that provide them, and does not
/// start the client.
#[cfg(target_os = "linux")]
#[test]
fn apprun_names_the_missing_screen_share_libraries() {
    let (code, stdout, stderr) = run_apprun_with_ldd(
        "\tlibasound.so.2 => /lib/x86_64-linux-gnu/libasound.so.2 (0x0)\n\
         \tlibpipewire-0.3.so.0 => not found\n\
         \tlibglib-2.0.so.0 => not found\n\
         \tlibgobject-2.0.so.0 => not found\n\
         \tlibgio-2.0.so.0 => not found\n\
         \tlibc.so.6 => /lib/x86_64-linux-gnu/libc.so.6 (0x0)",
    );
    assert_eq!(code, Some(127), "stdout: {stdout}\nstderr: {stderr}");
    for library in [
        "libpipewire-0.3.so.0",
        "libglib-2.0.so.0",
        "libgobject-2.0.so.0",
        "libgio-2.0.so.0",
    ] {
        assert!(stderr.contains(library), "names {library}: {stderr}");
    }
    assert!(!stderr.contains("libasound"), "ALSA is there: {stderr}");
    // Debian and Ubuntu 22.04, Ubuntu 24.04+, Fedora, Arch; GLib's package named once.
    for package in [
        "libpipewire-0.3-0 libglib2.0-0",
        "libpipewire-0.3-0t64 libglib2.0-0t64",
        "pipewire-libs glib2",
        "libpipewire glib2",
    ] {
        assert!(stderr.contains(package), "names `{package}`: {stderr}");
    }
    assert!(!stdout.contains("client ran"), "{stdout}");
}

/// Missing ALSA and PipeWire together: one message names both.
#[cfg(target_os = "linux")]
#[test]
fn apprun_names_every_missing_library_in_one_message() {
    let (code, _, stderr) = run_apprun_with_ldd(
        "\tlibasound.so.2 => not found\n\
         \tlibpipewire-0.3.so.0 => not found\n\
         \tlibglib-2.0.so.0 => /lib/x86_64-linux-gnu/libglib-2.0.so.0 (0x0)",
    );
    assert_eq!(code, Some(127), "stderr: {stderr}");
    assert!(
        stderr.contains("sudo apt install libasound2 libpipewire-0.3-0\n"),
        "{stderr}"
    );
    assert!(!stderr.contains("libglib2.0-0"), "GLib is there: {stderr}");
}

/// FFmpeg's VAAPI decoding made libva a load-time dependency: `AppRun` names libva and
/// libva-drm with their packages.
#[cfg(target_os = "linux")]
#[test]
fn apprun_names_missing_libva() {
    let (code, stdout, stderr) = run_apprun_with_ldd(
        "\tlibasound.so.2 => /lib/x86_64-linux-gnu/libasound.so.2 (0x0)\n\
         \tlibva.so.2 => not found\n\
         \tlibva-drm.so.2 => not found\n\
         \tlibc.so.6 => /lib/x86_64-linux-gnu/libc.so.6 (0x0)",
    );
    assert_eq!(code, Some(127), "stdout: {stdout}\nstderr: {stderr}");
    assert!(stderr.contains("libva.so.2, libva-drm.so.2"), "{stderr}");
    assert!(
        stderr.contains("sudo apt install libva2 libva-drm2\n"),
        "{stderr}"
    );
    assert!(stderr.contains("sudo dnf install libva\n"), "{stderr}");
    assert!(stderr.contains("sudo pacman -S libva\n"), "{stderr}");
    assert!(!stdout.contains("client ran"), "{stdout}");
}

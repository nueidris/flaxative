//! The Windows package: a Velopack installer (`vpk pack`) of the staged app folder.
//!
//! Auto-update spec §5.3 (decision 3): a per-user install under `%LocalAppData%\AuroraFluxer`,
//! shortcuts on the Desktop and in the Start menu (desktop shell spec §10.4, #614) and an
//! uninstall entry; the install folder holds `flaxative.exe`, the
//! FFmpeg DLLs next to it (the LGPL lets a user replace them) and `licenses\`. `vpk` (the
//! .NET 8 CLI, pinned to [`VPK_VERSION`]) writes the `Setup.exe`, the full `.nupkg` and the
//! feed file `releases.<channel>.json`; [`check_output`] verifies them before anything is
//! published.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};

use super::Variant;

/// The `vpk` CLI version (nuget.org) the installer is packed with; Text chat 72 pins the
/// `velopack` crate to the same version.
pub const VPK_VERSION: &str = "1.2.161";
/// Velopack's package id: the install folder (`%LocalAppData%\AuroraFluxer`) and the prefix of
/// the files `vpk` writes.
pub const PACK_ID: &str = "AuroraFluxer";
/// The installer's and the uninstall entry's title: `flaxative_platform::APP_DISPLAY_NAME` (a
/// test compares them; xtask does not depend on the client's crates).
pub const PACK_TITLE: &str = super::branding::name(false);
/// The installer's publisher.
pub const PACK_AUTHORS: &str = "Aurora contributors";
/// Where the installer puts its shortcuts (`vpk pack --shortcuts`, Velopack's
/// `ShortcutLocation` names as `vpk [win] pack -H` of [`VPK_VERSION`] lists them): the
/// Desktop, and the Start menu's own folder (`StartMenuRoot`; `StartMenu` is a subfolder named
/// after [`PACK_AUTHORS`], used before #614). Desktop shell spec §10.4, §18 Q9.
pub const SHORTCUTS: &str = "Desktop,StartMenuRoot";
/// The executable the shortcuts start.
pub const MAIN_EXE: &str = "flaxative.exe";
/// The AppUserModelID of the shortcuts (`vpk pack --aumid`, written to the
/// package manifest as `shortcutAumid`): `flaxative_platform::WINDOWS_APP_USER_MODEL_ID`, which
/// the process and its toasts use (a test compares them). Without it Velopack gives the
/// shortcut and the process `velopack.<packId>`, and Windows may drop toasts raised under
/// the client's own id (#544).
pub const SHORTCUT_AUMID: &str = "AuroraContributors.AuroraFluxer";

/// What `vpk pack` packs.
pub struct PackInput<'a> {
    /// The client the package carries: its package id, title and AppUserModelID
    /// ([`Variant::pack_id`], [`Variant::pack_title`], [`Variant::shortcut_aumid`]).
    pub variant: Variant,
    /// The staged app folder (`flaxative.exe`, the DLLs, `licenses\`).
    pub app_dir: &'a Path,
    /// The release version (`YYYY.MMDD.N`); the package gets [`pack_version`] of it.
    pub version: &'a str,
    /// The Velopack channel (`nightly`).
    pub channel: &'a str,
    /// The installer's icon (`packaging/windows/flaxative.ico`).
    pub icon: &'a Path,
    /// Where `vpk` writes its output.
    pub out_dir: &'a Path,
}

/// The full package Velopack's feed lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageRef {
    /// Its file name (a plain name, next to the feed file).
    pub name: String,
    /// Lower-case hex SHA-256 of the file.
    pub sha256: String,
    /// Its size in bytes.
    pub size: u64,
}

/// The verified output of `vpk pack`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VelopackOutput {
    /// The installer.
    pub setup: PathBuf,
    /// The full `.nupkg`.
    pub full_nupkg: PathBuf,
    /// `releases.<channel>.json`.
    pub feed_json: PathBuf,
    /// What the feed file says about the full package (checked against the file).
    pub package: PackageRef,
}

/// Velopack's package version of a release version: SemVer 2 forbids leading zeros, so
/// `2026.0105.412` becomes `2026.105.412` (auto-update spec §3.5). The mapping keeps the
/// order (`MMDD` is a number either way). Anything but `YYYY.MMDD.N` with a real month and
/// day is refused: a development build (`0.0.0-dev+…`) has no installer.
pub fn pack_version(release: &str) -> Result<String> {
    let refuse = || {
        anyhow::anyhow!(
            "`{release}` is not a release version (`YYYY.MMDD.N`); the Windows installer \
             needs one: pass `--version`"
        )
    };
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let parts: Vec<&str> = release.split('.').collect();
    let [year, mmdd, n] = parts.as_slice() else {
        return Err(refuse());
    };
    if !(digits(year) && digits(mmdd) && digits(n)) || year.len() != 4 || mmdd.len() != 4 {
        return Err(refuse());
    }
    let year: u16 = year.parse().map_err(|_| refuse())?;
    let mmdd: u16 = mmdd.parse().map_err(|_| refuse())?;
    let n: u32 = n.parse().map_err(|_| refuse())?;
    let (month, day) = (mmdd / 100, mmdd % 100);
    if year < 1000 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return Err(refuse());
    }
    Ok(format!("{year}.{mmdd}.{n}"))
}

/// The arguments of `vpk` that pack `input` (`vpk --yes pack …`): a per-user install with
/// Desktop and Start-menu shortcuts ([`SHORTCUTS`]) carrying [`SHORTCUT_AUMID`], no delta package, unsigned. `input.version` must already have passed
/// [`pack_version`]; a version that does not is passed on unchanged and `vpk` refuses it.
pub fn vpk_pack_args(input: &PackInput<'_>) -> Vec<OsString> {
    let version = pack_version(input.version).unwrap_or_else(|_| input.version.to_owned());
    let mut args: Vec<OsString> = Vec::new();
    let mut flag = |name: &str, value: OsString| {
        args.push(name.into());
        args.push(value);
    };
    flag("--yes", "pack".into());
    flag("--packId", input.variant.pack_id().into());
    flag("--packVersion", version.into());
    flag("--packDir", input.app_dir.into());
    flag("--mainExe", MAIN_EXE.into());
    flag("--packTitle", input.variant.pack_title().into());
    flag("--packAuthors", PACK_AUTHORS.into());
    flag("--shortcuts", SHORTCUTS.into());
    flag("--aumid", input.variant.shortcut_aumid().into());
    flag("--runtime", "win-x64".into());
    flag("--icon", input.icon.into());
    flag("--channel", input.channel.into());
    flag("--delta", "None".into());
    flag("--outputDir", input.out_dir.into());
    args
}

/// The `vpk` executable in `tools`, installed there with `dotnet tool install` first unless
/// it already reports [`VPK_VERSION`]. Needs the .NET 8 SDK (`dotnet`) on `PATH`; `vpk.exe`
/// finds the runtime through `DOTNET_ROOT`.
pub fn install_vpk(tools: &Path) -> Result<PathBuf> {
    let vpk = tools.join(if cfg!(windows) { "vpk.exe" } else { "vpk" });
    if reports_version(&vpk) {
        return Ok(vpk);
    }
    let dotnet = Command::new("dotnet")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    ensure!(
        dotnet,
        "`vpk` {VPK_VERSION} packs the Windows installer and is a .NET tool: install the .NET 8 \
         SDK and set DOTNET_ROOT (https://dot.net/v1/dotnet-install.ps1 -Channel 8.0)"
    );
    // Another version in the same tool path would make `install` fail; start clean.
    if tools.exists() {
        fs::remove_dir_all(tools).with_context(|| format!("clear {}", tools.display()))?;
    }
    eprintln!("==> xtask package: installing vpk {VPK_VERSION}");
    let output = Command::new("dotnet")
        .args(["tool", "install", "--tool-path"])
        .arg(tools)
        .args(["vpk", "--version", VPK_VERSION])
        .output()
        .context("run `dotnet tool install`")?;
    ensure!(
        output.status.success(),
        "`dotnet tool install vpk --version {VPK_VERSION}` failed ({}):\n{}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    ensure!(
        reports_version(&vpk),
        "{} does not report version {VPK_VERSION} after the install (is DOTNET_ROOT set?)",
        vpk.display()
    );
    Ok(vpk)
}

/// Whether `vpk --help` runs and names [`VPK_VERSION`] ("Velopack CLI 1.2.161, …").
fn reports_version(vpk: &Path) -> bool {
    if !vpk.is_file() {
        return false;
    }
    Command::new(vpk)
        .args(["--skip-updates", "--help"])
        .output()
        .is_ok_and(|output| {
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            output.status.success() && text.contains(&format!("Velopack CLI {VPK_VERSION},"))
        })
}

/// One asset of Velopack's `releases.<channel>.json` (the fields this check reads; the
/// file has more, e.g. `SHA1`).
struct FeedAsset {
    package_id: String,
    version: String,
    kind: String,
    file_name: String,
    sha256: String,
    size: u64,
}

/// The assets of a feed file: `{"Assets":[{"PackageId","Version","Type","FileName","SHA1",
/// "SHA256","Size",…}]}`.
fn parse_feed(text: &str) -> Result<Vec<FeedAsset>> {
    let feed: serde_json::Value = serde_json::from_str(text)?;
    let assets = feed
        .get("Assets")
        .and_then(serde_json::Value::as_array)
        .context("no `Assets` array")?;
    assets
        .iter()
        .map(|asset| {
            let text = |key: &str| {
                asset
                    .get(key)
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
                    .with_context(|| format!("an asset has no string `{key}`"))
            };
            Ok(FeedAsset {
                package_id: text("PackageId")?,
                version: text("Version")?,
                kind: text("Type")?,
                file_name: text("FileName")?,
                sha256: text("SHA256")?,
                size: asset
                    .get("Size")
                    .and_then(serde_json::Value::as_u64)
                    .context("an asset has no numeric `Size`")?,
            })
        })
        .collect()
}

/// Checks what `vpk pack` wrote to `out_dir` for `version` on `channel`: the feed file
/// `releases.<channel>.json` lists exactly one `Full` package of the `variant`'s package id
/// ([`PACK_ID`] for the standard client) at [`pack_version`]`(version)`, whose `FileName` is
/// a plain name of a file in `out_dir` with the listed size and SHA-256; there is exactly one
/// `*-Setup.exe` and no portable zip.
pub fn check_output(
    out_dir: &Path,
    version: &str,
    channel: &str,
    variant: Variant,
) -> Result<VelopackOutput> {
    let pack_id = variant.pack_id();
    let expected = pack_version(version)?;
    let feed_json = out_dir.join(format!("releases.{channel}.json"));
    let text = fs::read_to_string(&feed_json)
        .with_context(|| format!("read Velopack's feed file {}", feed_json.display()))?;
    let assets = parse_feed(&text).with_context(|| format!("parse {}", feed_json.display()))?;
    let full: Vec<&FeedAsset> = assets.iter().filter(|a| a.kind == "Full").collect();
    let [asset] = full.as_slice() else {
        bail!(
            "{} must list exactly one Full package, it lists {}",
            feed_json.display(),
            full.len()
        );
    };
    ensure!(
        asset.package_id == pack_id,
        "the feed's package is `{}`, expected `{pack_id}`",
        asset.package_id
    );
    ensure!(
        asset.version == expected,
        "the feed's package version is `{}`, expected `{expected}` (release {version})",
        asset.version
    );
    let name = &asset.file_name;
    ensure!(
        is_plain_name(name),
        "the feed's FileName `{name}` is not a plain file name"
    );
    let full_nupkg = out_dir.join(name);
    let size = fs::metadata(&full_nupkg)
        .with_context(|| {
            format!(
                "the feed lists {name}, which is not in {}",
                out_dir.display()
            )
        })?
        .len();
    ensure!(
        size == asset.size,
        "{name} has size {size}, the feed says {}",
        asset.size
    );
    let sha256 = super::sha256_file(&full_nupkg)?;
    ensure!(
        sha256.eq_ignore_ascii_case(&asset.sha256),
        "{name} has SHA-256 {sha256}, the feed says {}",
        asset.sha256
    );

    let setups = files_ending(out_dir, "-Setup.exe")?;
    let [setup] = setups.as_slice() else {
        bail!(
            "{} must hold exactly one *-Setup.exe, it holds {}",
            out_dir.display(),
            setups.len()
        );
    };
    let portable = files_ending(out_dir, "-Portable.zip")?;
    ensure!(
        portable.is_empty(),
        "{} still holds Velopack's *-Portable.zip, which is not shipped",
        out_dir.display()
    );
    Ok(VelopackOutput {
        setup: setup.clone(),
        full_nupkg,
        feed_json,
        package: PackageRef {
            name: name.clone(),
            sha256,
            size,
        },
    })
}

/// A file name Velopack resolves next to the feed: no directory, drive or parent part.
fn is_plain_name(name: &str) -> bool {
    !name.is_empty() && name != "." && !name.contains("..") && !name.contains(['/', '\\', ':'])
}

/// The regular files in `dir` whose name ends with `suffix`, sorted.
fn files_ending(dir: &Path, suffix: &str) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).with_context(|| format!("read {}", dir.display()))? {
        let entry = entry?;
        if entry.file_type()?.is_file() && entry.file_name().to_string_lossy().ends_with(suffix) {
            found.push(entry.path());
        }
    }
    found.sort();
    Ok(found)
}

/// Deletes Velopack's portable zip (`*-Portable.zip`) from `out_dir`: there is no portable
/// package. Nothing to delete is fine.
pub fn remove_portable(out_dir: &Path) -> Result<()> {
    for zip in files_ending(out_dir, "-Portable.zip")? {
        fs::remove_file(&zip).with_context(|| format!("remove {}", zip.display()))?;
    }
    Ok(())
}

/// Renames the one installer `vpk` wrote (`<packId>-<channel>-Setup.exe`) to `name`.
pub fn rename_setup(out_dir: &Path, name: &str) -> Result<PathBuf> {
    let setups = files_ending(out_dir, "-Setup.exe")?;
    let [setup] = setups.as_slice() else {
        bail!(
            "vpk must write exactly one *-Setup.exe to {}, it wrote {}",
            out_dir.display(),
            setups.len()
        );
    };
    let renamed = out_dir.join(name);
    if *setup != renamed {
        fs::rename(setup, &renamed)
            .with_context(|| format!("rename {} to {name}", setup.display()))?;
    }
    Ok(renamed)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    /// The fixture feed's release version and its full package's file name.
    const VERSION: &str = "2026.1113.412";
    const NUPKG: &str = "AuroraFluxer-2026.1113.412-nightly-full.nupkg";

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/velopack")
    }

    /// A directory shaped like `vpk pack --channel nightly` output, from the fixtures: the
    /// feed file, the full package, the installer (and, when `portable`, the portable zip).
    fn vpk_output(portable: bool) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("scratch directory");
        fs::copy(
            fixtures().join("releases.nightly.json"),
            dir.path().join("releases.nightly.json"),
        )
        .expect("copy the feed fixture");
        fs::copy(fixtures().join("fake-full.nupkg"), dir.path().join(NUPKG))
            .expect("copy the package fixture");
        fs::write(dir.path().join("AuroraFluxer-nightly-Setup.exe"), b"MZ").expect("setup");
        fs::write(dir.path().join("assets.nightly.json"), b"[]").expect("assets");
        fs::write(dir.path().join("RELEASES-nightly"), b"").expect("RELEASES");
        if portable {
            fs::write(dir.path().join("AuroraFluxer-nightly-Portable.zip"), b"PK").expect("zip");
        }
        dir
    }

    fn edit_feed(dir: &Path, edit: impl FnOnce(&mut serde_json::Value)) {
        let path = dir.join("releases.nightly.json");
        let mut feed: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).expect("read feed")).expect("json");
        edit(&mut feed["Assets"][0]);
        fs::write(&path, feed.to_string()).expect("write feed");
    }

    fn error(result: Result<VelopackOutput>) -> String {
        format!("{:#}", result.expect_err("must be refused"))
    }

    fn args(input: &PackInput<'_>) -> Vec<String> {
        vpk_pack_args(input)
            .into_iter()
            .map(|arg| arg.into_string().expect("UTF-8 argument"))
            .collect()
    }

    /// The value after `flag` in `args`.
    fn value<'a>(args: &'a [String], flag: &str) -> &'a str {
        let at = args
            .iter()
            .position(|arg| arg == flag)
            .unwrap_or_else(|| panic!("{flag} missing from {args:?}"));
        &args[at + 1]
    }

    fn input<'a>(paths: &'a (PathBuf, PathBuf, PathBuf), channel: &'a str) -> PackInput<'a> {
        PackInput {
            variant: Variant::Standard,
            app_dir: &paths.0,
            version: "2026.0105.412",
            channel,
            icon: &paths.1,
            out_dir: &paths.2,
        }
    }

    fn paths() -> (PathBuf, PathBuf, PathBuf) {
        (
            PathBuf::from("stage/app"),
            PathBuf::from("packaging/windows/flaxative.ico"),
            PathBuf::from("stage/vpk"),
        )
    }

    fn triple(version: &str) -> (u64, u64, u64) {
        let parts: Vec<u64> = version
            .split('.')
            .map(|part| part.parse().expect("a number"))
            .collect();
        assert_eq!(parts.len(), 3, "{version}");
        (parts[0], parts[1], parts[2])
    }

    #[test]
    fn pack_version_strips_leading_zeros_and_keeps_order() {
        let table = [
            ("2025.1231.7", "2025.1231.7"),
            ("2026.0101.0", "2026.101.0"),
            ("2026.0105.9", "2026.105.9"),
            ("2026.0105.10", "2026.105.10"),
            ("2026.0105.412", "2026.105.412"),
            ("2026.1001.1", "2026.1001.1"),
            ("2026.1113.412", "2026.1113.412"),
        ];
        for (release, expected) in table {
            assert_eq!(pack_version(release).unwrap(), expected, "{release}");
            // A SemVer 2 core version: no part has a leading zero.
            for part in expected.split('.') {
                assert!(part == "0" || !part.starts_with('0'), "{expected}");
            }
        }
        // The table is in release order, and so are the package versions.
        for pair in table.windows(2) {
            let (a, b) = (
                pack_version(pair[0].0).unwrap(),
                pack_version(pair[1].0).unwrap(),
            );
            assert!(triple(&a) < triple(&b), "{a} must sort before {b}");
        }
    }

    #[test]
    fn pack_version_rejects_non_release_versions() {
        for bad in [
            "",
            "0.0.0-dev+abc123def456",
            "native-2026.1113.412",
            "2026.105.412",
            "2026.1113",
            "2026.1113.412.1",
            "2026.1113.-1",
            "2026.1113.4a",
            "2026.1313.1",
            "2026.0100.1",
            "2026.0132.1",
            "0026.1113.1",
            "2026.1113.99999999999",
            "２０２６.1113.1",
        ] {
            assert!(pack_version(bad).is_err(), "{bad:?} must be rejected");
        }
    }

    /// The release versions of Text chat 69's ordering test (`ORDER_TABLE` in
    /// `crates/fluxer-proto/tests/update.rs`), read from that file so both use one table.
    fn order_table() -> Vec<String> {
        let source = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/fluxer-proto/tests/update.rs"),
        )
        .expect("read fluxer-proto's update test");
        let start = source
            .find("pub const ORDER_TABLE: &[&str] = &[")
            .expect("ORDER_TABLE");
        let body = &source[start..];
        let body = &body[..body.find("];").expect("ORDER_TABLE ends")];
        body.split('"')
            .skip(1)
            .step_by(2)
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn pack_version_matches_fluxer_proto_velopack_version() {
        use fluxer_proto::update::ReleaseVersion;

        let table = order_table();
        assert!(table.len() >= 5, "{table:?}");
        for release in &table {
            let parsed: ReleaseVersion = release.parse().expect("a release version");
            let packed = pack_version(release).expect("packable");
            assert_eq!(packed, parsed.velopack_version(), "{release}");
            assert_eq!(
                ReleaseVersion::from_velopack_version(&packed),
                Some(parsed),
                "{release}"
            );
        }
    }

    #[test]
    fn vpk_args_are_per_user_start_menu_no_delta() {
        let paths = paths();
        let args = args(&input(&paths, "nightly"));
        assert_eq!(args[0], "--yes", "no prompt on the runner: {args:?}");
        assert_eq!(args[1], "pack");
        assert_eq!(value(&args, "--packId"), PACK_ID);
        assert_eq!(value(&args, "--packVersion"), "2026.105.412");
        assert_eq!(value(&args, "--packDir"), "stage/app");
        assert_eq!(value(&args, "--packTitle"), "Aurora");
        assert_eq!(value(&args, "--packAuthors"), "Aurora contributors");
        assert_eq!(value(&args, "--shortcuts"), "Desktop,StartMenuRoot");
        assert_eq!(value(&args, "--aumid"), "AuroraContributors.AuroraFluxer");
        assert_eq!(value(&args, "--runtime"), "win-x64");
        assert_eq!(value(&args, "--icon"), "packaging/windows/flaxative.ico");
        assert_eq!(value(&args, "--delta"), "None");
        assert_eq!(value(&args, "--outputDir"), "stage/vpk");
        // Nothing that would need administrator rights or a signing service.
        for flag in [
            "--signTemplate",
            "--signParams",
            "--azureTrustedSignFile",
            "--msi",
        ] {
            assert!(!args.iter().any(|arg| arg == flag), "{flag} in {args:?}");
        }
    }

    #[test]
    fn standard_pack_args_unchanged() {
        let paths = paths();
        assert_eq!(
            args(&input(&paths, "nightly")),
            [
                "--yes",
                "pack",
                "--packId",
                "AuroraFluxer",
                "--packVersion",
                "2026.105.412",
                "--packDir",
                "stage/app",
                "--mainExe",
                "flaxative.exe",
                "--packTitle",
                "Aurora",
                "--packAuthors",
                "Aurora contributors",
                "--shortcuts",
                "Desktop,StartMenuRoot",
                "--aumid",
                "AuroraContributors.AuroraFluxer",
                "--runtime",
                "win-x64",
                "--icon",
                "packaging/windows/flaxative.ico",
                "--channel",
                "nightly",
                "--delta",
                "None",
                "--outputDir",
                "stage/vpk",
            ]
        );
    }

    #[test]
    fn preview_pack_args_use_preview_ids() {
        let paths = paths();
        let preview = args(&PackInput {
            variant: Variant::Preview,
            ..input(&paths, "nightly")
        });
        assert_eq!(value(&preview, "--packId"), "AuroraFluxerPreview");
        assert_eq!(value(&preview, "--packTitle"), "Aurora Preview");
        assert_eq!(
            value(&preview, "--aumid"),
            "AuroraContributors.AuroraFluxerPreview"
        );
        // Everything else is the standard package's, in the same order.
        let standard = args(&input(&paths, "nightly"));
        let expected: Vec<String> = standard
            .iter()
            .enumerate()
            .map(
                |(at, arg)| match at.checked_sub(1).map(|flag| standard[flag].as_str()) {
                    Some("--packId") => "AuroraFluxerPreview".to_owned(),
                    Some("--packTitle") => "Aurora Preview".to_owned(),
                    Some("--aumid") => "AuroraContributors.AuroraFluxerPreview".to_owned(),
                    _ => arg.clone(),
                },
            )
            .collect();
        assert_eq!(preview, expected);
    }

    #[test]
    fn preview_ids_are_the_preview_clients() {
        let lib = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/flaxative-platform/src/lib.rs"),
        )
        .expect("read flaxative-platform's lib.rs");
        assert_eq!(
            Variant::Preview.pack_title(),
            super::super::branding::name(true)
        );
        for line in [format!(
            "pub const WINDOWS_APP_USER_MODEL_ID: &str = \"{}\";",
            Variant::Preview.shortcut_aumid()
        )] {
            assert!(
                lib.contains(&line),
                "{line} not in flaxative-platform's lib.rs"
            );
        }
    }

    #[test]
    fn check_output_wants_the_variants_package_id() {
        let dir = vpk_output(false);
        let message = format!(
            "{:#}",
            check_output(dir.path(), VERSION, "nightly", Variant::Preview)
                .expect_err("a standard package is not a Preview package")
        );
        assert!(message.contains("AuroraFluxerPreview"), "{message}");
        edit_feed(dir.path(), |asset| {
            asset["PackageId"] = "AuroraFluxerPreview".into();
        });
        check_output(dir.path(), VERSION, "nightly", Variant::Preview).expect("a Preview package");
        assert!(check_output(dir.path(), VERSION, "nightly", Variant::Standard).is_err());
    }

    #[test]
    fn vpk_args_name_the_channel_and_main_exe() {
        let paths = paths();
        let nightly = args(&input(&paths, "nightly"));
        assert_eq!(value(&nightly, "--channel"), "nightly");
        assert_eq!(value(&nightly, "--mainExe"), "flaxative.exe");
        let stable = args(&input(&paths, "stable"));
        assert_eq!(value(&stable, "--channel"), "stable");
    }

    #[test]
    fn aurora_installer_keeps_the_runtime_executable_name() {
        assert_eq!(PACK_TITLE, "Aurora");
        assert_eq!(PACK_ID, "AuroraFluxer");
        assert_eq!(MAIN_EXE, "flaxative.exe");
        assert_eq!(SHORTCUT_AUMID, "AuroraContributors.AuroraFluxer");
    }

    #[test]
    fn shortcut_aumid_is_the_clients_app_user_model_id() {
        let lib = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/flaxative-platform/src/lib.rs"),
        )
        .expect("read flaxative-platform's lib.rs");
        assert!(
            lib.contains(&format!(
                "pub const WINDOWS_APP_USER_MODEL_ID: &str = \"{SHORTCUT_AUMID}\";"
            )),
            "SHORTCUT_AUMID must equal flaxative_platform::WINDOWS_APP_USER_MODEL_ID (#544)"
        );
    }

    #[test]
    fn pack_ids_are_the_ones_the_install_probe_expects() {
        let probe = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../crates/flaxative-platform/src/update/velopack.rs"),
        )
        .expect("read flaxative-platform's update/velopack.rs")
        .replace("\r\n", "\n");
        for (cfg, variant) in [
            ("#[cfg(not(feature = \"preview\"))]", Variant::Standard),
            ("#[cfg(feature = \"preview\")]", Variant::Preview),
        ] {
            let constant = format!(
                "    {cfg}\n    pub(super) const PACK_ID: &str = \"{}\";",
                variant.pack_id()
            );
            assert!(probe.contains(&constant), "{constant}");
        }
    }

    #[test]
    fn check_output_accepts_one_full_package() {
        let dir = vpk_output(false);
        let output =
            check_output(dir.path(), VERSION, "nightly", Variant::Standard).expect("valid output");
        let nupkg = fs::read(fixtures().join("fake-full.nupkg")).unwrap();
        assert_eq!(
            output.setup,
            dir.path().join("AuroraFluxer-nightly-Setup.exe")
        );
        assert_eq!(output.full_nupkg, dir.path().join(NUPKG));
        assert_eq!(output.feed_json, dir.path().join("releases.nightly.json"));
        assert_eq!(
            output.package,
            PackageRef {
                name: NUPKG.to_owned(),
                sha256: "8739c76e681f900923b900c9df0ef75cf421d39cabb54650c4b9ad19b6a76d85"
                    .to_owned(),
                size: nupkg.len() as u64,
            }
        );
    }

    #[test]
    fn check_output_refuses_a_hash_or_size_mismatch() {
        let dir = vpk_output(false);
        edit_feed(dir.path(), |asset| asset["SHA256"] = "AB".repeat(32).into());
        assert!(
            error(check_output(
                dir.path(),
                VERSION,
                "nightly",
                Variant::Standard
            ))
            .contains("SHA-256")
        );

        let dir = vpk_output(false);
        edit_feed(dir.path(), |asset| asset["Size"] = 23.into());
        assert!(
            error(check_output(
                dir.path(),
                VERSION,
                "nightly",
                Variant::Standard
            ))
            .contains("size")
        );

        let dir = vpk_output(false);
        fs::write(dir.path().join(NUPKG), b"changed after packing").unwrap();
        assert!(check_output(dir.path(), VERSION, "nightly", Variant::Standard).is_err());
    }

    #[test]
    fn check_output_refuses_a_path_in_file_name() {
        for name in [
            "../AuroraFluxer-2026.1113.412-nightly-full.nupkg",
            "sub/AuroraFluxer-2026.1113.412-nightly-full.nupkg",
            "sub\\AuroraFluxer-2026.1113.412-nightly-full.nupkg",
            "C:AuroraFluxer-2026.1113.412-nightly-full.nupkg",
            "..",
            "",
        ] {
            let dir = vpk_output(false);
            edit_feed(dir.path(), |asset| asset["FileName"] = name.into());
            let message = error(check_output(
                dir.path(),
                VERSION,
                "nightly",
                Variant::Standard,
            ));
            assert!(message.contains("plain file name"), "{name:?}: {message}");
        }
    }

    #[test]
    fn check_output_refuses_a_version_mismatch() {
        let dir = vpk_output(false);
        assert!(
            error(check_output(
                dir.path(),
                "2026.1113.413",
                "nightly",
                Variant::Standard
            ))
            .contains("version")
        );
        let dir = vpk_output(false);
        assert!(check_output(dir.path(), "0.0.0-dev+abc", "nightly", Variant::Standard).is_err());
        // The feed of another channel is not there.
        let dir = vpk_output(false);
        assert!(check_output(dir.path(), VERSION, "stable", Variant::Standard).is_err());
        // Two full packages: which one is the release is ambiguous.
        let dir = vpk_output(false);
        let path = dir.path().join("releases.nightly.json");
        let mut feed: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let copy = feed["Assets"][0].clone();
        feed["Assets"].as_array_mut().unwrap().push(copy);
        fs::write(&path, feed.to_string()).unwrap();
        assert!(
            error(check_output(
                dir.path(),
                VERSION,
                "nightly",
                Variant::Standard
            ))
            .contains("one Full")
        );
    }

    #[test]
    fn check_output_requires_one_setup_exe() {
        let dir = vpk_output(false);
        fs::remove_file(dir.path().join("AuroraFluxer-nightly-Setup.exe")).unwrap();
        assert!(
            error(check_output(
                dir.path(),
                VERSION,
                "nightly",
                Variant::Standard
            ))
            .contains("Setup.exe")
        );

        let dir = vpk_output(false);
        fs::write(
            dir.path().join("Aurora-2026.1113.412-win-x64-Setup.exe"),
            b"MZ",
        )
        .unwrap();
        assert!(
            error(check_output(
                dir.path(),
                VERSION,
                "nightly",
                Variant::Standard
            ))
            .contains("Setup.exe")
        );

        // The renamed installer is the one.
        let dir = vpk_output(false);
        let setup = rename_setup(dir.path(), "Aurora-2026.1113.412-win-x64-Setup.exe").unwrap();
        assert_eq!(
            setup,
            dir.path().join("Aurora-2026.1113.412-win-x64-Setup.exe")
        );
        assert!(!dir.path().join("AuroraFluxer-nightly-Setup.exe").exists());
        assert_eq!(
            check_output(dir.path(), VERSION, "nightly", Variant::Standard)
                .unwrap()
                .setup,
            setup
        );
    }

    #[test]
    fn portable_zip_is_not_shipped() {
        let dir = vpk_output(true);
        let message = error(check_output(
            dir.path(),
            VERSION,
            "nightly",
            Variant::Standard,
        ));
        assert!(message.contains("Portable.zip"), "{message}");
        remove_portable(dir.path()).unwrap();
        assert!(
            !dir.path()
                .join("AuroraFluxer-nightly-Portable.zip")
                .exists()
        );
        check_output(dir.path(), VERSION, "nightly", Variant::Standard)
            .expect("valid without the zip");
        // Nothing to remove is not an error.
        remove_portable(dir.path()).unwrap();
    }

    /// The real `vpk` packs a tiny app (a stub exe and a DLL) and its output passes
    /// [`check_output`]. Needs the .NET 8 SDK and network access for the tool install, so it
    /// runs only with `FLUXER_VPK_TESTS=1` (the Windows CI job sets it after installing .NET).
    /// Off Windows `vpk` needs its `[win]` directive to pack for Windows.
    #[test]
    fn vpk_pack_of_a_tiny_app_passes_check_output() {
        if std::env::var_os("FLUXER_VPK_TESTS").is_none_or(|value| value != "1") {
            eprintln!("skipped: set FLUXER_VPK_TESTS=1 to pack with the real vpk");
            return;
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask lives directly under the workspace root");
        let tools = crate::package::cargo_target_dir(root)
            .expect("the target directory")
            .join("tools/vpk");
        let vpk = install_vpk(&tools).expect("install vpk");

        let scratch = tempfile::tempdir().expect("scratch directory");
        let app = scratch.path().join("app");
        let out = scratch.path().join("out");
        fs::create_dir_all(&app).unwrap();
        // vpk copies the main exe's resources into its stub: on Windows give it a real PE
        // file (this test binary); elsewhere it logs the failure and carries on.
        if cfg!(windows) {
            fs::copy(std::env::current_exe().unwrap(), app.join("flaxative.exe")).unwrap();
        } else {
            fs::write(app.join("flaxative.exe"), b"MZ stub").unwrap();
        }
        fs::write(app.join("avutil-60.dll"), b"stub").unwrap();
        let icon = root.join("packaging/windows/flaxative.ico");
        let mut cmd = std::process::Command::new(&vpk);
        if !cfg!(windows) {
            cmd.arg("[win]");
        }
        let output = cmd
            .args(vpk_pack_args(&PackInput {
                variant: Variant::Standard,
                app_dir: &app,
                version: VERSION,
                channel: "nightly",
                icon: &icon,
                out_dir: &out,
            }))
            .output()
            .expect("run vpk");
        assert!(
            output.status.success(),
            "vpk pack failed ({}):\n{}{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        remove_portable(&out).unwrap();
        let setup = rename_setup(&out, "Aurora-2026.1113.412-win-x64-Setup.exe").unwrap();
        let checked =
            check_output(&out, VERSION, "nightly", Variant::Standard).expect("vpk's output passes");
        assert_eq!(checked.setup, setup);
        assert_eq!(
            checked.package.name,
            "AuroraFluxer-2026.1113.412-nightly-full.nupkg"
        );
        if cfg!(windows) {
            assert_packed_identity(&checked.full_nupkg);
        }
    }

    /// Prints a real package's entry names and its `.nuspec`, the evidence of vpk's layout,
    /// and checks only the identity in that `.nuspec`.
    fn assert_packed_identity(nupkg: &Path) {
        // Windows' own tar reads ZIP; a GNU tar that Git put on PATH does not.
        let tar = PathBuf::from(std::env::var_os("SystemRoot").expect("SystemRoot"))
            .join("System32/tar.exe");
        let run = |mode: &str, entry: Option<&str>| {
            let output = Command::new(&tar)
                .arg(mode)
                .arg(nupkg)
                .args(entry)
                .output()
                .expect("run tar");
            assert!(
                output.status.success(),
                "tar {mode} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout).expect("UTF-8 from tar")
        };
        let listing = run("-tf", None);
        let mut names: Vec<&str> = listing.lines().collect();
        names.sort_unstable();
        println!("{}", names.join("\n"));
        let nuspecs: Vec<&str> = names
            .into_iter()
            .filter(|name| name.ends_with(".nuspec"))
            .collect();
        let [nuspec] = nuspecs.as_slice() else {
            panic!("expected one .nuspec, found {nuspecs:?}");
        };
        let nuspec = run("-xOf", Some(nuspec));
        println!("{nuspec}");
        for element in [
            format!("<id>{PACK_ID}</id>"),
            format!("<version>{VERSION}</version>"),
            format!("<mainExe>{MAIN_EXE}</mainExe>"),
            format!("<shortcutAumid>{SHORTCUT_AUMID}</shortcutAumid>"),
        ] {
            assert!(nuspec.contains(&element), "{element} not in {nuspec}");
        }
    }
}

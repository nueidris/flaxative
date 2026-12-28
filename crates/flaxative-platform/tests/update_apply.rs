//! Install targets, the AppImage swap and the staging sweep (Text chat 72, update §5.2–5.3), in
//! temporary directories. The Windows rules run on every OS through `detect_install_as` and a
//! fake Velopack probe.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use flaxative_core::update::{BuildInfo, InstallCapability, ManualReason};
use flaxative_platform::APP_NAME;
#[cfg(unix)]
use flaxative_platform::update::appimage;
use flaxative_platform::update::{
    EnvSource, InstallTarget, NoVelopack, TargetOs, VelopackProbe, capability_for,
    detect_install_as, install_location, staging_dir, sweep_except, sweep_leftovers,
};
use fluxer_proto::update::{Asset, AssetKind, Channel, Manifest, PlatformKey, ReleaseVersion};
use url::Url;

#[derive(Default)]
struct FakeEnv(HashMap<&'static str, OsString>);

impl FakeEnv {
    fn with(mut self, key: &'static str, value: impl Into<OsString>) -> Self {
        self.0.insert(key, value.into());
        self
    }
}

impl EnvSource for FakeEnv {
    fn var_os(&self, key: &str) -> Option<OsString> {
        self.0.get(key).cloned()
    }
}

struct FakeProbe(bool);

impl VelopackProbe for FakeProbe {
    fn is_installed(&self) -> bool {
        self.0
    }
}

fn version(text: &str) -> ReleaseVersion {
    text.parse().expect("version")
}

fn asset(kind: AssetKind) -> Asset {
    Asset {
        name: "Flaxative-2026.1113.412-linux-x86_64.AppImage".into(),
        url: Url::parse("https://git.forked.io/charles/fluxer-native/releases/download/x/y")
            .expect("url"),
        sha256: [7; 32],
        size: 10,
        kind,
        velopack: None,
    }
}

fn manifest(minimum: Option<&str>) -> Manifest {
    Manifest {
        schema: 1,
        channel: Channel::Nightly,
        version: version("2026.1113.412"),
        commit: "5817ae6c0d4b".into(),
        branch: None,
        published_at: "2026-11-13T18:02:11Z".into(),
        notes_url: None,
        minimum_version: minimum.map(version),
        assets: BTreeMap::new(),
        changelog: Vec::new(),
    }
}

fn build() -> BuildInfo {
    BuildInfo {
        version: Some(version("2026.1112.400")),
        channel: Channel::Nightly,
        commit: "0123456789ab".into(),
        platform: Some(PlatformKey::LinuxX86_64),
    }
}

/// A fake mounted AppImage: the image file and a mount directory holding the binary.
fn appimage_layout(root: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let image = root.join("Flaxative.AppImage");
    fs::write(&image, b"old image").expect("write image");
    let appdir = root.join("mount");
    let exe = appdir.join("usr/bin/flaxative");
    fs::create_dir_all(exe.parent().expect("parent")).expect("mkdir");
    fs::write(&exe, b"binary").expect("write exe");
    (image, appdir, exe)
}

/// Whether this process can still write into a directory it made read-only (root can).
#[cfg(unix)]
fn read_only_is_enforced(dir: &Path) -> bool {
    let probe = dir.join("probe");
    let enforced = fs::write(&probe, b"x").is_err();
    let _ = fs::remove_file(probe);
    enforced
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod");
}

#[test]
fn appimage_detected_from_appimage_and_appdir() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (image, appdir, exe) = appimage_layout(dir.path());
    let env = FakeEnv::default()
        .with("APPIMAGE", &image)
        .with("APPDIR", &appdir);
    assert_eq!(
        detect_install_as(TargetOs::Linux, &env, &exe, &NoVelopack),
        (
            InstallTarget::AppImage {
                path: image.clone()
            },
            InstallCapability::Restart
        )
    );

    // The binary is not inside APPDIR: an extracted image or another program's variables.
    let elsewhere = dir.path().join("elsewhere/flaxative");
    assert_eq!(
        detect_install_as(TargetOs::Linux, &env, &elsewhere, &NoVelopack),
        (
            InstallTarget::Unsupported,
            InstallCapability::Manual(ManualReason::NotAnAppImage)
        )
    );
    // APPIMAGE names a directory, or nothing.
    let env = FakeEnv::default()
        .with("APPIMAGE", dir.path())
        .with("APPDIR", &appdir);
    assert_eq!(
        detect_install_as(TargetOs::Linux, &env, &exe, &NoVelopack).1,
        InstallCapability::Manual(ManualReason::NotAnAppImage)
    );
    let env = FakeEnv::default()
        .with("APPIMAGE", dir.path().join("missing.AppImage"))
        .with("APPDIR", &appdir);
    assert_eq!(
        detect_install_as(TargetOs::Linux, &env, &exe, &NoVelopack).1,
        InstallCapability::Manual(ManualReason::NotAnAppImage)
    );
    // No APPDIR.
    let env = FakeEnv::default().with("APPIMAGE", &image);
    assert_eq!(
        detect_install_as(TargetOs::Linux, &env, &exe, &NoVelopack).1,
        InstallCapability::Manual(ManualReason::NotAnAppImage)
    );
}

#[cfg(unix)]
#[test]
fn appimage_in_read_only_dir_is_manual() {
    let dir = tempfile::tempdir().expect("temp dir");
    let images = dir.path().join("images");
    fs::create_dir(&images).expect("mkdir");
    let (image, appdir, exe) = appimage_layout(&images);
    set_mode(&images, 0o555);
    if !read_only_is_enforced(&images) {
        set_mode(&images, 0o755);
        eprintln!("skipped: running with permission to write a read-only directory");
        return;
    }
    let env = FakeEnv::default()
        .with("APPIMAGE", &image)
        .with("APPDIR", &appdir);
    let detected = detect_install_as(TargetOs::Linux, &env, &exe, &NoVelopack);
    set_mode(&images, 0o755);
    assert_eq!(
        detected,
        (
            InstallTarget::AppImage { path: image },
            InstallCapability::Manual(ManualReason::ReadOnlyLocation)
        )
    );
    // The probe left nothing behind.
    assert_eq!(fs::read_dir(&images).expect("read").count(), 2);
}

#[test]
fn not_an_appimage_is_manual() {
    let dir = tempfile::tempdir().expect("temp dir");
    let exe = dir.path().join("target/release/flaxative");
    assert_eq!(
        detect_install_as(TargetOs::Linux, &FakeEnv::default(), &exe, &NoVelopack),
        (
            InstallTarget::Unsupported,
            InstallCapability::Manual(ManualReason::NotAnAppImage)
        )
    );
    // Another OS with no installer of its own.
    assert_eq!(
        detect_install_as(TargetOs::Other, &FakeEnv::default(), &exe, &FakeProbe(true)),
        (
            InstallTarget::Unsupported,
            InstallCapability::Manual(ManualReason::Unsupported)
        )
    );
}

#[test]
fn windows_velopack_install_is_restart() {
    let exe = PathBuf::from(r"C:\Users\c\AppData\Local\Flaxative\current\flaxative.exe");
    // APPIMAGE is meaningless on Windows.
    let env = FakeEnv::default().with("APPIMAGE", "/tmp/x.AppImage");
    assert_eq!(
        detect_install_as(TargetOs::Windows, &env, &exe, &FakeProbe(true)),
        (InstallTarget::Velopack, InstallCapability::Restart)
    );
}

/// #614: the install location of an AppImage is the folder of the image file, not the
/// read-only mount the binary runs from.
#[test]
fn install_location_of_an_appimage_is_the_image_folder() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (image, appdir, exe) = appimage_layout(dir.path());
    let env = FakeEnv::default()
        .with("APPIMAGE", &image)
        .with("APPDIR", &appdir);
    let (target, _) = detect_install_as(TargetOs::Linux, &env, &exe, &NoVelopack);
    assert_eq!(
        install_location(&target, &exe).as_deref(),
        Some(dir.path()),
        "not {}",
        exe.parent().expect("parent").display()
    );
}

/// #614: anything else is the folder of the running executable: a Velopack install's
/// `current` folder, a portable exe's folder, `cargo run`'s target folder.
#[test]
fn install_location_of_an_executable_is_its_folder() {
    let velopack = Path::new("/home/c/AppData/Local/Flaxative/current/flaxative.exe");
    assert_eq!(
        install_location(&InstallTarget::Velopack, velopack).as_deref(),
        Some(Path::new("/home/c/AppData/Local/Flaxative/current"))
    );
    let built = Path::new("/home/c/src/fluxer-native/target/debug/fluxer");
    assert_eq!(
        install_location(&InstallTarget::Unsupported, built).as_deref(),
        Some(Path::new("/home/c/src/fluxer-native/target/debug"))
    );
    // `current_exe` failed (an empty path) or names no folder.
    assert_eq!(
        install_location(&InstallTarget::Unsupported, Path::new("")),
        None
    );
    assert_eq!(
        install_location(&InstallTarget::Unsupported, Path::new("fluxer")),
        None
    );
}

/// The same on Windows, with the path `detect_install` sees for a Velopack install.
#[cfg(windows)]
#[test]
fn install_location_of_a_velopack_install_is_current() {
    let exe = PathBuf::from(r"C:\Users\c\AppData\Local\Flaxative\current\flaxative.exe");
    let (target, _) = detect_install_as(
        TargetOs::Windows,
        &FakeEnv::default(),
        &exe,
        &FakeProbe(true),
    );
    assert_eq!(target, InstallTarget::Velopack);
    assert_eq!(
        install_location(&target, &exe),
        Some(PathBuf::from(r"C:\Users\c\AppData\Local\Flaxative\current"))
    );
}

#[test]
fn windows_without_velopack_install_is_package_format_changed() {
    let exe = PathBuf::from(r"C:\Users\c\Downloads\flaxative.exe");
    assert_eq!(
        detect_install_as(
            TargetOs::Windows,
            &FakeEnv::default(),
            &exe,
            &FakeProbe(false)
        ),
        (
            InstallTarget::Unsupported,
            InstallCapability::Manual(ManualReason::PackageFormatChanged)
        )
    );
}

#[test]
fn exe_or_zip_asset_for_a_velopack_install_is_package_format_changed() {
    let changed = InstallCapability::Manual(ManualReason::PackageFormatChanged);
    let target = InstallTarget::Velopack;
    for kind in [AssetKind::Exe, AssetKind::Zip, AssetKind::AppImage] {
        assert_eq!(
            capability_for(&target, &asset(kind.clone()), &build(), &manifest(None)),
            changed,
            "{kind}"
        );
    }
    assert_eq!(
        capability_for(
            &target,
            &asset(AssetKind::Velopack),
            &build(),
            &manifest(None)
        ),
        InstallCapability::Restart
    );
    // A Windows build that is not installed: the Setup.exe is a manual, one-time install;
    // the portable exe (before Text chat 63) a plain verified download.
    let unsupported = InstallTarget::Unsupported;
    assert_eq!(
        capability_for(
            &unsupported,
            &asset(AssetKind::Velopack),
            &build(),
            &manifest(None)
        ),
        changed
    );
    assert_eq!(
        capability_for(
            &unsupported,
            &asset(AssetKind::Exe),
            &build(),
            &manifest(None)
        ),
        InstallCapability::Manual(ManualReason::Unsupported)
    );
}

#[test]
fn velopack_asset_on_linux_target_is_unknown_kind_manual() {
    let target = InstallTarget::AppImage {
        path: PathBuf::from("/home/c/Applications/Flaxative.AppImage"),
    };
    let unknown = InstallCapability::Manual(ManualReason::UnknownKind);
    for kind in [
        AssetKind::Velopack,
        AssetKind::Exe,
        AssetKind::Zip,
        AssetKind::Unknown("deb".into()),
    ] {
        assert_eq!(
            capability_for(&target, &asset(kind.clone()), &build(), &manifest(None)),
            unknown,
            "{kind}"
        );
    }
    assert_eq!(
        capability_for(
            &target,
            &asset(AssetKind::AppImage),
            &build(),
            &manifest(None)
        ),
        InstallCapability::Restart
    );
    // An unknown kind is unknown on every target.
    for target in [InstallTarget::Velopack, InstallTarget::Unsupported] {
        assert_eq!(
            capability_for(
                &target,
                &asset(AssetKind::Unknown("msi".into())),
                &build(),
                &manifest(None)
            ),
            unknown
        );
    }
    // Not an AppImage install, an AppImage asset: download it for the user.
    assert_eq!(
        capability_for(
            &InstallTarget::Unsupported,
            &asset(AssetKind::AppImage),
            &build(),
            &manifest(None)
        ),
        InstallCapability::Manual(ManualReason::NotAnAppImage)
    );
}

#[test]
fn below_minimum_version_is_manual() {
    let target = InstallTarget::AppImage {
        path: PathBuf::from("/home/c/Applications/Flaxative.AppImage"),
    };
    let appimage = asset(AssetKind::AppImage);
    assert_eq!(
        capability_for(&target, &appimage, &build(), &manifest(Some("2026.1113.1"))),
        InstallCapability::Manual(ManualReason::BelowMinimumVersion)
    );
    // At or below the build: in place.
    for minimum in ["2026.1112.400", "2026.0101.1"] {
        assert_eq!(
            capability_for(&target, &appimage, &build(), &manifest(Some(minimum))),
            InstallCapability::Restart,
            "{minimum}"
        );
    }
}

#[test]
fn staging_dir_is_next_to_the_appimage_and_uses_app_name() {
    let target = InstallTarget::AppImage {
        path: PathBuf::from("/home/c/Applications/Flaxative.AppImage"),
    };
    assert_eq!(
        staging_dir(&target, &version("2026.0105.7")),
        PathBuf::from(format!(
            "/home/c/Applications/.{APP_NAME}-update-2026.0105.7"
        ))
    );
    // Manual mode: somewhere the user finds it, never next to the running binary.
    let manual = staging_dir(&InstallTarget::Unsupported, &version("2026.0105.7"));
    assert!(manual.is_absolute(), "{}", manual.display());
}

#[cfg(unix)]
#[test]
fn appimage_apply_replaces_atomically_and_keeps_mode_executable() {
    use std::io::Read;
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("temp dir");
    let image = dir.path().join("Flaxative.AppImage");
    fs::write(&image, b"old image").expect("write");
    set_mode(&image, 0o755);
    let target = InstallTarget::AppImage {
        path: image.clone(),
    };
    let staging = staging_dir(&target, &version("2026.1113.412"));
    fs::create_dir(&staging).expect("mkdir");
    let staged = staging.join("Flaxative-2026.1113.412-linux-x86_64.AppImage");
    fs::write(&staged, b"new image").expect("write");
    set_mode(&staged, 0o644);

    // The running image keeps reading the old inode.
    let mut running = fs::File::open(&image).expect("open");
    appimage::apply(&image, &staged).expect("apply");

    assert_eq!(fs::read(&image).expect("read"), b"new image");
    let mode = fs::metadata(&image).expect("meta").permissions().mode() & 0o777;
    assert_eq!(mode, 0o755);
    assert!(!staged.exists());
    // The emptied staging directory is gone too.
    assert!(!staging.exists());
    let mut old = String::new();
    running.read_to_string(&mut old).expect("read old");
    assert_eq!(old, "old image");
}

#[cfg(unix)]
#[test]
fn appimage_apply_in_read_only_dir_fails_cleanly() {
    let dir = tempfile::tempdir().expect("temp dir");
    let images = dir.path().join("images");
    fs::create_dir(&images).expect("mkdir");
    let image = images.join("Flaxative.AppImage");
    fs::write(&image, b"old image").expect("write");
    let staging = dir.path().join("staging");
    fs::create_dir(&staging).expect("mkdir");
    let staged = staging.join("new.AppImage");
    fs::write(&staged, b"new image").expect("write");

    set_mode(&images, 0o555);
    if !read_only_is_enforced(&images) {
        set_mode(&images, 0o755);
        eprintln!("skipped: running with permission to write a read-only directory");
        return;
    }
    let result = appimage::apply(&image, &staged);
    set_mode(&images, 0o755);
    assert!(result.is_err());
    assert_eq!(fs::read(&image).expect("read"), b"old image");
    assert_eq!(fs::read(&staged).expect("read"), b"new image");
}

#[test]
fn sweep_removes_old_staging_only() {
    let dir = tempfile::tempdir().expect("temp dir");
    let image = dir.path().join("Flaxative.AppImage");
    fs::write(&image, b"image").expect("write");
    let make = |name: &str| {
        let path = dir.path().join(name);
        fs::create_dir(&path).expect("mkdir");
        fs::write(path.join("part"), b"x").expect("write");
        path
    };
    let older = make(&format!(".{APP_NAME}-update-2026.1112.1"));
    let same = make(&format!(".{APP_NAME}-update-2026.1113.412"));
    let newer = make(&format!(".{APP_NAME}-update-2026.1114.1"));
    let garbage = make(&format!(".{APP_NAME}-update-garbage"));
    let other_app = make(".otherapp-update-2026.1112.1");
    let plain = make("Downloads");

    let target = InstallTarget::AppImage {
        path: image.clone(),
    };
    let mut removed = sweep_leftovers(&target, &version("2026.1113.412"));
    removed.sort();
    let mut expected = vec![older.clone(), same.clone()];
    expected.sort();
    assert_eq!(removed, expected);
    assert!(!older.exists() && !same.exists());
    assert!(newer.exists() && garbage.exists() && other_app.exists() && plain.exists());
    assert!(image.exists());

    // Nothing to sweep for Velopack (it keeps its own packages folder) or an unsupported
    // install.
    for target in [InstallTarget::Velopack, InstallTarget::Unsupported] {
        assert!(sweep_leftovers(&target, &version("2027.0101.1")).is_empty());
    }
    assert!(newer.exists());
}

#[test]
fn keeping_one_update_removes_every_other_staging_folder() {
    // #740, #744: the store settled on B (it replaced A); A's folder, a partial download and
    // a withdrawn newer release go. Keeping none removes them all.
    let dir = tempfile::tempdir().expect("temp dir");
    let image = dir.path().join("Flaxative.AppImage");
    fs::write(&image, b"image").expect("write");
    let make = |name: &str| {
        let path = dir.path().join(name);
        fs::create_dir(&path).expect("mkdir");
        fs::write(path.join("Flaxative.AppImage"), b"x").expect("write");
        path
    };
    let a = make(&format!(".{APP_NAME}-update-2026.1113.412"));
    let partial = make(&format!(".{APP_NAME}-update-2026.1113.500"));
    let b = make(&format!(".{APP_NAME}-update-2026.1114.3"));
    let withdrawn = make(&format!(".{APP_NAME}-update-2026.1115.1"));
    let other_app = make(".otherapp-update-2026.1112.1");
    let lock = dir.path().join(format!(".{APP_NAME}-update.lock"));
    fs::write(&lock, b"").expect("write");

    let target = InstallTarget::AppImage {
        path: image.clone(),
    };
    let mut removed = sweep_except(&target, Some(&version("2026.1114.3")));
    removed.sort();
    let mut expected = vec![a.clone(), partial.clone(), withdrawn.clone()];
    expected.sort();
    assert_eq!(removed, expected);
    assert!(b.exists() && other_app.exists() && image.exists() && lock.exists());

    assert_eq!(sweep_except(&target, None), vec![b.clone()]);
    for target in [InstallTarget::Velopack, InstallTarget::Unsupported] {
        assert!(sweep_except(&target, None).is_empty());
    }
}

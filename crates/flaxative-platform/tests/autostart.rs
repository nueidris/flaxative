//! Autostart at login (Desktop shell 19, spec §7.3): the Linux autostart entry in a temporary
//! `XDG_CONFIG_HOME`, the Windows `Run` value through the in-memory registry, and the fake the
//! runtime tests use. Nothing here touches the user's own autostart folder or registry.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use flaxative_core::shell::{AutostartState, AutostartUnavailable};
use flaxative_platform::autostart::{
    AUTOSTART_ARG, Autostart, FakeAutostart, FakeCall, LinuxAutostart, RUN_KEY, RUN_VALUE_NAME,
    STARTUP_APPROVED_KEY, WindowsAutostart, unavailable_reason,
};
use flaxative_platform::desktop_entry::registry::{MemoryRegistry, Registry};
use flaxative_platform::desktop_entry::{Launch, XdgDirs};
use flaxative_platform::update::{EnvSource, TargetOs, VelopackProbe};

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

fn make_executable(path: &Path) {
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(path, b"#!/bin/sh\n").expect("write");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
    }
}

fn dirs(root: &Path) -> XdgDirs {
    XdgDirs {
        data_home: root.join("data"),
        data_dirs: vec![root.join("system")],
        config_home: root.join("config"),
    }
}

fn installed(executable: PathBuf) -> Launch {
    Launch {
        executable,
        appimage: None,
        installed: true,
    }
}

fn entry_path(root: &Path) -> PathBuf {
    root.join("config/autostart/flaxative.desktop")
}

fn linux(root: &Path) -> LinuxAutostart {
    LinuxAutostart::new(dirs(root), None)
}

fn value<'a>(contents: &'a str, key: &str) -> Option<&'a str> {
    contents
        .lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
}

#[test]
fn enable_writes_file_and_state_is_on() {
    // The entry is a Linux desktop file with a POSIX path in it; a Windows path is refused.
    if cfg!(windows) {
        return;
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();
    let exe = root.join("apps/Flaxative.AppImage");
    make_executable(&exe);
    let autostart = linux(root);
    assert_eq!(autostart.state(), AutostartState::Off);

    autostart.enable(&installed(exe.clone())).expect("enable");
    let path = entry_path(root);
    assert_eq!(autostart.path(), path);
    let contents = fs::read_to_string(&path).expect("entry written");
    let exe_text = exe.to_str().expect("utf-8");
    assert!(contents.starts_with("[Desktop Entry]\n"), "{contents}");
    assert_eq!(value(&contents, "Type"), Some("Application"));
    assert_eq!(value(&contents, "Name"), Some("Aurora"));
    assert_eq!(
        value(&contents, "Exec"),
        Some(format!("\"{exe_text}\" {AUTOSTART_ARG}").as_str())
    );
    assert_eq!(value(&contents, "TryExec"), Some(exe_text));
    assert_eq!(value(&contents, "Terminal"), Some("false"));
    assert_eq!(value(&contents, "StartupWMClass"), Some("flaxative"));
    assert_eq!(value(&contents, "X-GNOME-Autostart-enabled"), Some("true"));
    assert_eq!(value(&contents, "StartupNotify"), Some("false"));
    assert_eq!(autostart.state(), AutostartState::On);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o644);
    }

    // Idempotent: the same file again, nothing else in the folder.
    let before = fs::metadata(&path)
        .expect("meta")
        .modified()
        .expect("mtime");
    autostart.enable(&installed(exe)).expect("enable again");
    assert_eq!(fs::read_to_string(&path).expect("read"), contents);
    assert_eq!(
        fs::metadata(&path)
            .expect("meta")
            .modified()
            .expect("mtime"),
        before,
        "an identical entry is not rewritten"
    );
    let names: Vec<_> = fs::read_dir(path.parent().expect("dir"))
        .expect("list")
        .flatten()
        .map(|entry| entry.file_name())
        .collect();
    assert_eq!(names, vec![OsString::from("flaxative.desktop")]);
}

#[test]
fn hidden_is_disabled_by_system_and_missing_command_is_stale() {
    // The entry is a Linux desktop file with a POSIX path in it; a Windows path is refused.
    if cfg!(windows) {
        return;
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();
    let exe = root.join("apps/Flaxative.AppImage");
    make_executable(&exe);
    let autostart = linux(root);
    autostart.enable(&installed(exe.clone())).expect("enable");
    let path = entry_path(root);
    let written = fs::read_to_string(&path).expect("read");

    // Hidden by the desktop's autostart settings: turned off by the system, not off, so the
    // switch does not rewrite it (#926).
    fs::write(&path, format!("{written}Hidden=false\n")).expect("write");
    assert_eq!(autostart.state(), AutostartState::On);
    for disabled in [
        format!("{written}Hidden=true\n"),
        written.replace(
            "X-GNOME-Autostart-enabled=true",
            "X-GNOME-Autostart-enabled=false",
        ),
    ] {
        fs::write(&path, &disabled).expect("write");
        assert_eq!(autostart.state(), AutostartState::DisabledBySystem);
        // Enabling again leaves the desktop's choice alone (`D/Autostart.ts:579-591`).
        autostart.enable(&installed(exe.clone())).expect("enable");
        assert_eq!(fs::read_to_string(&path).expect("read"), disabled);
        assert_eq!(autostart.state(), AutostartState::DisabledBySystem);
    }
    // The switch turned off removes it: it is ours.
    autostart.disable().expect("disable");
    assert!(!path.exists());
    assert_eq!(autostart.state(), AutostartState::Off);

    // The AppImage was moved: stale, and enabling repairs it for the new path.
    fs::write(&path, &written).expect("write");
    fs::remove_file(&exe).expect("move away");
    assert_eq!(autostart.state(), AutostartState::Stale);
    let moved = root.join("elsewhere/Flaxative.AppImage");
    make_executable(&moved);
    autostart.enable(&installed(moved.clone())).expect("repair");
    let repaired = fs::read_to_string(&path).expect("read");
    assert_eq!(
        value(&repaired, "TryExec"),
        Some(moved.to_str().expect("utf-8"))
    );
    assert_eq!(autostart.state(), AutostartState::On);

    // Without `TryExec`, the first word of `Exec` (quoted, with escapes) is the command.
    let spaced = root.join("a b/$x/Flaxative.AppImage");
    make_executable(&spaced);
    let spaced_text = spaced.to_str().expect("utf-8").replace('$', "\\\\$");
    fs::write(
        &path,
        format!("[Desktop Entry]\nType=Application\nExec=\"{spaced_text}\" --autostart\n"),
    )
    .expect("write");
    assert_eq!(autostart.state(), AutostartState::On);
    fs::remove_file(&spaced).expect("remove");
    assert_eq!(autostart.state(), AutostartState::Stale);

    // No command at all: nothing that can start.
    fs::write(&path, "[Desktop Entry]\nType=Application\n").expect("write");
    assert_eq!(autostart.state(), AutostartState::Stale);

    // Gone: off.
    fs::remove_file(&path).expect("remove");
    assert_eq!(autostart.state(), AutostartState::Off);
}

#[test]
fn disable_removes() {
    // The entry is a Linux desktop file with a POSIX path in it; a Windows path is refused.
    if cfg!(windows) {
        return;
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();
    let exe = root.join("apps/Flaxative.AppImage");
    make_executable(&exe);
    let autostart = linux(root);
    autostart.enable(&installed(exe.clone())).expect("enable");
    autostart.disable().expect("disable");
    assert!(!entry_path(root).exists());
    assert_eq!(autostart.state(), AutostartState::Off);
    // Nothing to remove is not an error.
    autostart.disable().expect("disable again");

    // A stale entry the switch wrote is removed too.
    autostart.enable(&installed(exe.clone())).expect("enable");
    fs::remove_file(&exe).expect("move away");
    assert_eq!(autostart.state(), AutostartState::Stale);
    autostart.disable().expect("disable stale");
    assert!(!entry_path(root).exists());
}

#[test]
fn disable_leaves_an_entry_it_did_not_write() {
    // The entry is a Linux desktop file with a POSIX path in it; a Windows path is refused.
    if cfg!(windows) {
        return;
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();
    let exe = root.join("apps/Flaxative.AppImage");
    make_executable(&exe);
    // As the desktop's own autostart settings copy the application's entry.
    let path = entry_path(root);
    fs::create_dir_all(path.parent().expect("dir")).expect("mkdir");
    let foreign = format!(
        "[Desktop Entry]\nType=Application\nName=Flaxative\nExec=\"{}\" %U\n",
        exe.display()
    );
    fs::write(&path, &foreign).expect("write");
    let autostart = linux(root);
    assert_eq!(autostart.state(), AutostartState::On);
    autostart.disable().expect("disable");
    assert_eq!(fs::read_to_string(&path).expect("kept"), foreign);
}

#[test]
fn exec_uses_appimage_path() {
    // The entry is a Linux desktop file with a POSIX path in it; a Windows path is refused.
    if cfg!(windows) {
        return;
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();
    let image = root.join("Apps/Flaxative-x86_64.AppImage");
    make_executable(&image);
    let appdir = root.join("tmp/.mount_Flaxat");
    let inner = appdir.join("usr/bin/flaxative");
    make_executable(&inner);
    let env = FakeEnv::default()
        .with("APPIMAGE", image.as_os_str())
        .with("APPDIR", appdir.as_os_str());
    let launch = Launch::detect_as(TargetOs::Linux, &env, &inner, &FakeProbe(false));
    assert_eq!(unavailable_reason(&launch, true), None);

    let autostart = linux(root);
    autostart.enable(&launch).expect("enable");
    let contents = fs::read_to_string(entry_path(root)).expect("read");
    let image_text = image.to_str().expect("utf-8");
    assert_eq!(
        value(&contents, "Exec"),
        Some(format!("\"{image_text}\" --autostart").as_str())
    );
    assert_eq!(value(&contents, "TryExec"), Some(image_text));
    assert!(!contents.contains(".mount_Flaxat"), "{contents}");
}

#[test]
fn odd_paths_refused() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();
    let autostart = linux(root);
    for bad in [
        "/a\"b/flaxative",
        "/a\nb/flaxative",
        "/a%b/flaxative",
        "relative/flaxative",
    ] {
        let error = autostart
            .enable(&installed(PathBuf::from(bad)))
            .expect_err(bad);
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput, "{bad:?}");
    }
    assert!(!entry_path(root).exists());

    let registry = Arc::new(MemoryRegistry::default());
    let windows = WindowsAutostart::new(registry.clone(), None);
    let error = windows
        .enable(&installed(PathBuf::from("C:\\a\"b\\flaxative.exe")))
        .expect_err("quote");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert_eq!(
        registry.get_string(RUN_KEY, RUN_VALUE_NAME).expect("get"),
        None
    );
}

#[test]
fn development_build_unavailable() {
    let dev = Launch {
        executable: PathBuf::from("/src/target/debug/flaxative"),
        appimage: None,
        installed: false,
    };
    assert_eq!(
        unavailable_reason(&dev, true),
        Some(AutostartUnavailable::DevelopmentBuild)
    );
    assert_eq!(
        unavailable_reason(&dev, false),
        Some(AutostartUnavailable::NotInstalled)
    );
    let reason = unavailable_reason(&dev, true);

    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();
    let autostart = LinuxAutostart::new(dirs(root), reason);
    assert_eq!(
        autostart.state(),
        AutostartState::Unavailable(AutostartUnavailable::DevelopmentBuild)
    );
    let error = autostart.enable(&dev).expect_err("not offered");
    assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
    assert!(!entry_path(root).exists());
    // An installed launch given to an unavailable autostart is still refused.
    let exe = root.join("apps/Flaxative.AppImage");
    make_executable(&exe);
    assert!(autostart.enable(&installed(exe)).is_err());
    assert!(!entry_path(root).exists());

    let registry = Arc::new(MemoryRegistry::default());
    let windows = WindowsAutostart::new(registry.clone(), reason);
    assert_eq!(
        windows.state(),
        AutostartState::Unavailable(AutostartUnavailable::DevelopmentBuild)
    );
    assert!(windows.enable(&dev).is_err());
    assert_eq!(
        registry.get_string(RUN_KEY, RUN_VALUE_NAME).expect("get"),
        None
    );
}

#[test]
fn run_value_written_with_stub_path() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();
    // Joined part by part: the value holds the path with the platform's separators.
    let current = root.join("Flaxative").join("current").join("flaxative.exe");
    make_executable(&current);
    let stub = root.join("Flaxative").join("flaxative.exe");
    make_executable(&stub);
    let launch = Launch::detect_as(
        TargetOs::Windows,
        &FakeEnv::default(),
        &current,
        &FakeProbe(true),
    );
    assert_eq!(launch.executable, stub);

    let registry = Arc::new(MemoryRegistry::default());
    let autostart = WindowsAutostart::new(registry.clone(), None);
    assert_eq!(autostart.state(), AutostartState::Off);
    for _ in 0..2 {
        autostart.enable(&launch).expect("enable");
    }
    assert_eq!(RUN_KEY, r"Software\Microsoft\Windows\CurrentVersion\Run");
    assert_eq!(
        RUN_VALUE_NAME,
        flaxative_platform::WINDOWS_APP_USER_MODEL_ID
    );
    #[cfg(not(feature = "preview"))]
    assert_eq!(RUN_VALUE_NAME, "AuroraContributors.AuroraFluxer");
    let stub_text = stub.to_str().expect("utf-8");
    assert_eq!(
        registry.get_string(RUN_KEY, RUN_VALUE_NAME).expect("get"),
        Some(format!("\"{stub_text}\" --autostart"))
    );
    assert_eq!(autostart.state(), AutostartState::On);

    // The stub was removed (an uninstall left the value): stale.
    fs::remove_file(&stub).expect("remove");
    assert_eq!(autostart.state(), AutostartState::Stale);
    // An unquoted command (written by hand) is judged by its first word.
    registry
        .set_string(RUN_KEY, RUN_VALUE_NAME, current.to_str().expect("utf-8"))
        .expect("set");
    assert_eq!(autostart.state(), AutostartState::On);
}

#[test]
fn startup_approved_disabled_reported() {
    let dir = tempfile::tempdir().expect("temp dir");
    let exe = dir.path().join("Flaxative/flaxative.exe");
    make_executable(&exe);
    let registry = Arc::new(MemoryRegistry::default());
    let autostart = WindowsAutostart::new(registry.clone(), None);
    autostart.enable(&installed(exe.clone())).expect("enable");
    assert_eq!(
        STARTUP_APPROVED_KEY,
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"
    );

    // "Startup apps" turned it off: the first byte 3, then a FILETIME.
    let disabled = [3u8, 0, 0, 0, 0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x01];
    registry
        .set_binary(STARTUP_APPROVED_KEY, RUN_VALUE_NAME, &disabled)
        .expect("set");
    assert_eq!(autostart.state(), AutostartState::DisabledBySystem);
    // Enabling again does not touch the user's choice.
    autostart.enable(&installed(exe.clone())).expect("enable");
    assert_eq!(
        registry
            .get_binary(STARTUP_APPROVED_KEY, RUN_VALUE_NAME)
            .expect("get")
            .as_deref(),
        Some(&disabled[..])
    );
    assert_eq!(autostart.state(), AutostartState::DisabledBySystem);

    // Turned back on there (first byte 2): on.
    let enabled = [2u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    registry
        .set_binary(STARTUP_APPROVED_KEY, RUN_VALUE_NAME, &enabled)
        .expect("set");
    assert_eq!(autostart.state(), AutostartState::On);

    // A value of another type there is ignored, not an error.
    registry
        .set_string(STARTUP_APPROVED_KEY, RUN_VALUE_NAME, "odd")
        .expect("set");
    assert_eq!(autostart.state(), AutostartState::On);

    // Without our `Run` value the approval entry means nothing.
    registry
        .set_binary(STARTUP_APPROVED_KEY, RUN_VALUE_NAME, &disabled)
        .expect("set");
    registry
        .delete_value(RUN_KEY, RUN_VALUE_NAME)
        .expect("delete");
    assert_eq!(autostart.state(), AutostartState::Off);
}

#[test]
fn disable_deletes_only_our_value() {
    let dir = tempfile::tempdir().expect("temp dir");
    let exe = dir.path().join("Flaxative/flaxative.exe");
    make_executable(&exe);
    let registry = Arc::new(MemoryRegistry::default());
    registry
        .set_string(RUN_KEY, "OtherApp", "\"C:\\Other\\other.exe\" --tray")
        .expect("set");
    let old = "Forked.Flaxative";
    let command = r#""C:\Flaxative\flaxative.exe" --autostart"#;
    registry.set_string(RUN_KEY, old, command).expect("set");
    let approval = [3u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    registry
        .set_binary(STARTUP_APPROVED_KEY, RUN_VALUE_NAME, &approval)
        .expect("set");
    let autostart = WindowsAutostart::new(registry.clone(), None);
    autostart.enable(&installed(exe)).expect("enable");
    autostart.disable().expect("disable");
    autostart.disable().expect("disable again");

    assert_eq!(
        registry.get_string(RUN_KEY, RUN_VALUE_NAME).expect("get"),
        None
    );
    assert_eq!(
        registry
            .get_string(RUN_KEY, "OtherApp")
            .expect("get")
            .as_deref(),
        Some("\"C:\\Other\\other.exe\" --tray")
    );
    assert_eq!(
        registry.get_string(RUN_KEY, old).expect("get").as_deref(),
        Some(command)
    );
    // StartupApproved is never written, not even to clean up.
    assert_eq!(
        registry
            .get_binary(STARTUP_APPROVED_KEY, RUN_VALUE_NAME)
            .expect("get")
            .as_deref(),
        Some(&approval[..])
    );
    assert_eq!(autostart.state(), AutostartState::Off);
}

#[test]
fn fake_records_calls_and_follows_them() {
    let fake = FakeAutostart::new(AutostartState::Off);
    let launch = installed(PathBuf::from("/opt/Flaxative.AppImage"));
    fake.enable(&launch).expect("enable");
    assert_eq!(fake.state(), AutostartState::On);
    fake.disable().expect("disable");
    assert_eq!(fake.state(), AutostartState::Off);
    assert_eq!(
        fake.calls(),
        vec![FakeCall::Enable(launch.clone()), FakeCall::Disable]
    );

    // Turned off by the system: writing does not change what is reported.
    fake.set_state(AutostartState::DisabledBySystem);
    fake.enable(&launch).expect("enable");
    assert_eq!(fake.state(), AutostartState::DisabledBySystem);

    // Not offered: refused.
    let unavailable = FakeAutostart::new(AutostartState::Unavailable(
        AutostartUnavailable::NotInstalled,
    ));
    assert!(unavailable.enable(&launch).is_err());
    assert_eq!(
        unavailable.state(),
        AutostartState::Unavailable(AutostartUnavailable::NotInstalled)
    );

    // A failure the next call reports.
    fake.set_state(AutostartState::Off);
    fake.fail_next(std::io::ErrorKind::PermissionDenied);
    assert_eq!(
        fake.enable(&launch).expect_err("fails").kind(),
        std::io::ErrorKind::PermissionDenied
    );
    assert_eq!(fake.state(), AutostartState::Off);
    fake.enable(&launch).expect("next succeeds");
    assert_eq!(fake.state(), AutostartState::On);
}

#[test]
fn trait_is_object_safe_and_shared() {
    let autostart: Arc<dyn Autostart> = Arc::new(FakeAutostart::new(AutostartState::Off));
    let clone = Arc::clone(&autostart);
    std::thread::spawn(move || clone.disable().expect("disable"))
        .join()
        .expect("thread");
    assert_eq!(autostart.state(), AutostartState::Off);
}

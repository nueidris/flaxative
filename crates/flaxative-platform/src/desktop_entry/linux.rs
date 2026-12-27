//! The Linux desktop entry and `xdg-mime`, as the original's `D/LinuxDesktopEntry.ts`
//! (fluxer-soundboard ba98441b4, AGPL-3.0-or-later): the same keys as the packaged
//! `packaging/linux/flaxative.desktop`, a generated marker and a SHA-256 digest of the body so
//! a file the user edited is never overwritten, a stale entry (its `TryExec` gone, or written
//! for another path) repaired, a user entry that would shadow a system one removed, and the
//! entry hidden (`NoDisplay`) when another launcher entry already runs the same file (as
//! AppImageLauncher writes one).
//!
//! It compiles on every OS (the tests run everywhere); only Linux and the BSDs call it.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::{
    DESKTOP_FILE, DISABLE_ENV, LEGACY_SCHEME, Launch, OUR_SCHEME, Outcome, SchemeOwner, SkipReason,
    XdgDirs, may_claim, safe_path, valid_scheme,
};
use crate::update::{EnvSource, ProcessEnv};
use crate::{APP_DISPLAY_NAME, APP_ID};

pub(crate) const GENERATED_MARKER: &str = "# X-Generated-By=flaxative";
const DIGEST_PREFIX: &str = "# X-Generated-Digest=";
/// "Open settings" (`D/MainI18n.ts:99`, `desktop.jumpList.openSettings`).
const OPEN_SETTINGS: &str = "Open settings";
/// "New direct message" (`D/MainI18n.ts:101`, `desktop.jumpList.newDirectMessage`).
const NEW_DIRECT_MESSAGE: &str = "New direct message";
/// `D/MainI18n.ts:132-133`, the packaged file's values.
const GENERIC_NAME: &str = "Instant Messenger";
const COMMENT: &str = "Instant messaging and VoIP";
/// The icon the AppImage carries, installed under `hicolor/scalable/apps`.
const ICON_SVG: &[u8] = crate::APP_ICON_SVG;
/// `(n, the n x n px PNG)` from `packaging/linux/icons/hicolor`.
macro_rules! icon_png {
    ($n:literal) => {
        (
            $n,
            include_bytes!(concat!(
                "../../../../packaging/linux/icons/hicolor/",
                $n,
                "x",
                $n,
                "/apps/flaxative.png"
            )),
        )
    };
}
/// Its PNG renderings (`packaging/linux/icons`, made with `rsvg-convert` as
/// `packaging/logo/README.md` says), installed under `hicolor/<n>x<n>/apps` (#1501): every
/// launcher reads those, also where an SVG is not loaded.
const ICON_PNGS: [(u32, &[u8]); 8] = [
    icon_png!(16),
    icon_png!(24),
    icon_png!(32),
    icon_png!(48),
    icon_png!(64),
    icon_png!(128),
    icon_png!(256),
    icon_png!(512),
];
/// How long `xdg-mime` and `update-desktop-database` may take (the original's 5 s).
const TOOL_TIMEOUT: Duration = Duration::from_secs(5);

/// What [`install_with`] needs from outside the files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstallOptions {
    /// `FLAXATIVE_DISABLE_DESKTOP_FILE=1`: write nothing.
    pub disabled: bool,
    /// List `x-scheme-handler/fluxer` too: no other program holds `fluxer://`.
    pub fluxer_scheme: bool,
}

impl InstallOptions {
    /// The options from the environment and the scheme's current handler.
    #[must_use]
    pub fn detect(env: &impl EnvSource, mime: &dyn MimeTool) -> Self {
        Self {
            disabled: env.var_os(DISABLE_ENV).is_some_and(|value| value == "1"),
            // Never in the Preview build, which leaves `fluxer://` to the daily one.
            fluxer_scheme: super::CLAIMED_SCHEMES.contains(&LEGACY_SCHEME)
                && scheme_owner_with(mime, LEGACY_SCHEME) != SchemeOwner::Other,
        }
    }
}

/// `xdg-mime`, injectable so tests never touch the user's `mimeapps.list`.
pub trait MimeTool {
    /// The desktop file that handles `mime` (`xdg-mime query default`), if any.
    ///
    /// # Errors
    ///
    /// The tool is missing, failed or timed out.
    fn query_default(&self, mime: &str) -> io::Result<Option<String>>;

    /// Makes `desktop_file` the handler of `mime` (`xdg-mime default`).
    ///
    /// # Errors
    ///
    /// The tool is missing, failed or timed out.
    fn set_default(&self, desktop_file: &str, mime: &str) -> io::Result<()>;
}

/// The real `xdg-mime` (from `xdg-utils`), each call bounded by 5 s.
#[derive(Debug, Clone, Copy, Default)]
pub struct XdgMime;

impl MimeTool for XdgMime {
    fn query_default(&self, mime: &str) -> io::Result<Option<String>> {
        let output = run_tool("xdg-mime", &["query", "default", mime])?;
        let answer = output.trim();
        Ok((!answer.is_empty()).then(|| answer.to_owned()))
    }

    fn set_default(&self, desktop_file: &str, mime: &str) -> io::Result<()> {
        run_tool("xdg-mime", &["default", desktop_file, mime]).map(drop)
    }
}

/// Who handles `scheme`, by the real `xdg-mime`.
#[must_use]
pub fn scheme_owner(scheme: &str) -> SchemeOwner {
    scheme_owner_with(&XdgMime, scheme)
}

/// Who handles `scheme`, by `mime`: [`SchemeOwner::None`] when nobody does or it cannot be
/// found out (no `xdg-mime`).
#[must_use]
pub fn scheme_owner_with(mime: &dyn MimeTool, scheme: &str) -> SchemeOwner {
    if !valid_scheme(scheme) {
        return SchemeOwner::None;
    }
    match mime.query_default(&format!("x-scheme-handler/{scheme}")) {
        Ok(Some(desktop)) if desktop == DESKTOP_FILE => SchemeOwner::Ours,
        Ok(Some(_)) => SchemeOwner::Other,
        Ok(None) => SchemeOwner::None,
        Err(error) => {
            tracing::debug!(%error, "xdg-mime could not say who handles a scheme");
            SchemeOwner::None
        }
    }
}

/// [`claim_with`] the real `xdg-mime`.
///
/// # Errors
///
/// As [`claim_with`].
pub fn claim(scheme: &str) -> io::Result<bool> {
    claim_with(&XdgMime, scheme)
}

/// Makes this client the handler of `scheme` when [`may_claim`] allows it and it is not
/// already. `true` when it was set now.
///
/// # Errors
///
/// `scheme` is not a plain scheme (`InvalidInput`, nothing run), or the tool failed.
pub fn claim_with(mime: &dyn MimeTool, scheme: &str) -> io::Result<bool> {
    if !valid_scheme(scheme) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a URL scheme",
        ));
    }
    let owner = scheme_owner_with(mime, scheme);
    if owner == SchemeOwner::Ours || !may_claim(scheme, owner) {
        return Ok(false);
    }
    mime.set_default(DESKTOP_FILE, &format!("x-scheme-handler/{scheme}"))?;
    Ok(true)
}

/// Writes or repairs the desktop entry with the options of this process
/// ([`InstallOptions::detect`] with the real environment and `xdg-mime`), then refreshes the
/// desktop database when it wrote. Blocks on the file system and `xdg-mime`: call it from a
/// blocking thread. The schemes are claimed separately ([`claim`]).
#[must_use]
pub fn install(launch: &Launch, dirs: &XdgDirs) -> Outcome {
    let options = InstallOptions::detect(&ProcessEnv, &XdgMime);
    let outcome = install_with(launch, dirs, &options);
    if outcome == Outcome::Written {
        refresh_database(dirs);
    }
    outcome
}

/// Writes or repairs `$XDG_DATA_HOME/applications/flaxative.desktop` and the icon for
/// `launch` (see the module documentation for when it does nothing).
#[must_use]
pub fn install_with(launch: &Launch, dirs: &XdgDirs, options: &InstallOptions) -> Outcome {
    if !launch.installed {
        return Outcome::Skipped(SkipReason::DevelopmentBuild);
    }
    if options.disabled {
        return Outcome::Skipped(SkipReason::Disabled);
    }
    let Some(exec) = safe_path(&launch.executable).filter(|text| text.starts_with('/')) else {
        return Outcome::Skipped(SkipReason::UnsafePath);
    };
    let file = dirs.applications().join(DESKTOP_FILE);
    let existing = match fs::read_to_string(&file) {
        Ok(contents) => Some(contents),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => {
            tracing::warn!(%error, "cannot read the desktop entry");
            return Outcome::Skipped(SkipReason::Failed(error.kind()));
        }
    };
    let owned = existing
        .as_deref()
        .is_some_and(|contents| is_unmodified_generated(contents) || is_stale(contents));

    if has_system_entry(dirs) {
        if owned {
            match fs::remove_file(&file) {
                Ok(()) => tracing::info!("removed a desktop entry that shadowed the system one"),
                Err(error) => tracing::warn!(%error, "cannot remove the desktop entry"),
            }
        }
        // Our icons would shadow the system package's too.
        if remove_icons(dirs) {
            touch_icon_theme(dirs);
        }
        return Outcome::Skipped(SkipReason::SystemEntry);
    }
    if existing.is_some() && !owned {
        tracing::debug!("the desktop entry was edited by hand; leaving it");
        return Outcome::Skipped(SkipReason::HandEdited);
    }

    // The icons first and the theme directory touched, then the entry: the launcher looks
    // the icon up when it sees the entry (#1501).
    if install_icons(dirs) {
        touch_icon_theme(dirs);
    }
    let hidden = has_other_entry_for(dirs, exec);
    let desired = contents(exec, options.fluxer_scheme, hidden);
    if existing.as_deref() == Some(desired.as_str()) {
        return Outcome::UpToDate;
    }
    match write_atomically(&file, &desired) {
        Ok(()) => {
            tracing::info!("wrote the desktop entry");
            Outcome::Written
        }
        Err(error) => {
            tracing::warn!(%error, "cannot write the desktop entry; links and portals may not find the client");
            Outcome::Skipped(SkipReason::Failed(error.kind()))
        }
    }
}

/// Runs `update-desktop-database` on the user's applications folder so launchers see a new
/// `MimeType` at once. Best effort: a missing tool is fine.
pub fn refresh_database(dirs: &XdgDirs) {
    let applications = dirs.applications();
    let Some(dir) = applications.to_str() else {
        return;
    };
    if let Err(error) = run_tool("update-desktop-database", &[dir]) {
        tracing::debug!(%error, "update-desktop-database did not run");
    }
}

/// The file with its digest line after the marker.
fn contents(exec: &str, fluxer_scheme: bool, hidden: bool) -> String {
    let body = body(exec, fluxer_scheme, hidden);
    let digest = digest(&body);
    body.replacen(
        &format!("{GENERATED_MARKER}\n"),
        &format!("{GENERATED_MARKER}\n{DIGEST_PREFIX}{digest}\n"),
        1,
    )
}

/// The KWin protocols the client uses where KWin grants them (`X-KDE-Wayland-Interfaces`).
pub const KDE_WAYLAND_INTERFACES: &str =
    "org_kde_plasma_window_management,zkde_screencast_unstable_v1";

/// The packaged file's keys (`packaging/linux/flaxative.desktop`) plus what the original
/// adds for an installed client (`D/LinuxDesktopEntry.ts:139-160`).
fn body(exec: &str, fluxer_scheme: bool, hidden: bool) -> String {
    let quoted = quote_exec_arg(exec);
    let mut mime_type = format!("x-scheme-handler/{OUR_SCHEME};");
    if fluxer_scheme {
        mime_type.push_str(&format!("x-scheme-handler/{LEGACY_SCHEME};"));
    }
    let mut lines = vec![
        "[Desktop Entry]".to_owned(),
        GENERATED_MARKER.to_owned(),
        "Type=Application".to_owned(),
        "Version=1.5".to_owned(),
        format!("Name={}", escape_value(APP_DISPLAY_NAME)),
        format!("GenericName={GENERIC_NAME}"),
        format!("Comment={COMMENT}"),
        format!("Exec={}", escape_value(&format!("{quoted} %U"))),
        format!("TryExec={}", escape_value(exec)),
        format!("Icon={APP_ID}"),
        format!("StartupWMClass={APP_ID}"),
        "Categories=Network;InstantMessaging;Chat;".to_owned(),
        "Keywords=chat;im;messaging;messenger;voip;voice;video;call;".to_owned(),
        format!("MimeType={mime_type}"),
        "StartupNotify=true".to_owned(),
        "SingleMainWindow=true".to_owned(),
        "Terminal=false".to_owned(),
        "X-GNOME-UsesNotifications=true".to_owned(),
        // KWin up to 6.7 offers its window list and screencast (the in-app picker and
        // "Stream <game>" on KDE, `flaxative-capture` `desktop::kwin`) only to a client whose
        // executable is this entry's `Exec`; from 6.8 to every unsandboxed client.
        format!("X-KDE-Wayland-Interfaces={KDE_WAYLAND_INTERFACES}"),
    ];
    if hidden {
        lines.push("NoDisplay=true".to_owned());
    }
    // `D/LinuxDesktopEntry.ts` `DESKTOP_ACTIONS`, in its order. Literal groups and keys:
    // `xtask`'s packaging test reads them from this source.
    lines.extend([
        "Actions=open-settings;new-dm;".to_owned(),
        String::new(),
        "[Desktop Action open-settings]".to_owned(),
        format!("Name={OPEN_SETTINGS}"),
        format!(
            "Exec={}",
            escape_value(&format!("{quoted} --task open-settings"))
        ),
        String::new(),
        "[Desktop Action new-dm]".to_owned(),
        format!("Name={NEW_DIRECT_MESSAGE}"),
        format!("Exec={}", escape_value(&format!("{quoted} --task new-dm"))),
        String::new(),
    ]);
    lines.join("\n")
}

fn digest(body: &str) -> String {
    Sha256::digest(body.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A string value of a desktop entry (`D/LinuxDesktopEntry.ts:89-91`).
pub(crate) fn escape_value(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
        .replace('\r', "\\r")
}

/// One quoted argument of `Exec` (`D/LinuxDesktopEntry.ts:93-95`): inside the quotes, `"`,
/// `` ` ``, `$` and `\` are escaped with a backslash.
pub(crate) fn quote_exec_arg(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('"');
    for c in value.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    quoted.push('"');
    quoted
}

/// Our marker, and a digest that matches the rest of the file.
fn is_unmodified_generated(contents: &str) -> bool {
    if !contents.contains(GENERATED_MARKER) {
        return false;
    }
    let mut digest_line = None;
    let mut rest = Vec::new();
    for line in contents.split('\n') {
        match line.strip_prefix(DIGEST_PREFIX) {
            Some(value) if digest_line.is_none() => digest_line = Some(value.trim()),
            _ => rest.push(line),
        }
    }
    digest_line.is_some_and(|expected| digest(&rest.join("\n")) == expected)
}

/// The entry's `TryExec` is an absolute path that is no longer an executable file.
fn is_stale(contents: &str) -> bool {
    main_group_value(contents, "TryExec")
        .filter(|path| path.starts_with('/'))
        .is_some_and(|path| !is_executable_file(Path::new(path)))
}

pub(crate) fn main_group_value<'a>(contents: &'a str, key: &str) -> Option<&'a str> {
    contents
        .lines()
        .map(str::trim)
        .take_while(|line| !line.starts_with("[Desktop Action "))
        .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
        .map(str::trim)
}

pub(crate) fn is_executable_file(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        metadata.is_file()
    }
}

/// A `flaxative.desktop` in one of the system data directories.
fn has_system_entry(dirs: &XdgDirs) -> bool {
    dirs.data_dirs
        .iter()
        .filter(|dir| **dir != dirs.data_home)
        .any(|dir| dir.join("applications").join(DESKTOP_FILE).exists())
}

/// Another desktop entry in the user's applications folder runs `exec`.
fn has_other_entry_for(dirs: &XdgDirs, exec: &str) -> bool {
    let Ok(entries) = fs::read_dir(dirs.applications()) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return false;
        };
        name.ends_with(".desktop")
            && name != DESKTOP_FILE
            && fs::read_to_string(entry.path()).is_ok_and(|contents| contents.contains(exec))
    })
}

/// The icon files for `app_id`, relative to `$XDG_DATA_HOME/icons/hicolor`, with their
/// bytes: the PNGs from 16 to 512 px, then the SVG.
fn icon_files(app_id: &str) -> Vec<(PathBuf, &'static [u8])> {
    let mut files: Vec<(PathBuf, &'static [u8])> = ICON_PNGS
        .iter()
        .map(|&(n, bytes)| (PathBuf::from(format!("{n}x{n}/apps/{app_id}.png")), bytes))
        .collect();
    files.push((
        PathBuf::from(format!("scalable/apps/{app_id}.svg")),
        ICON_SVG,
    ));
    files
}

fn hicolor(dirs: &XdgDirs) -> PathBuf {
    dirs.data_home.join("icons/hicolor")
}

/// Writes each icon under `$XDG_DATA_HOME/icons/hicolor` that differs from ours; `true` when
/// it wrote one. Best effort: the entry works without them (the launcher shows a generic icon).
fn install_icons(dirs: &XdgDirs) -> bool {
    let hicolor = hicolor(dirs);
    let mut wrote = false;
    for (relative, bytes) in icon_files(APP_ID) {
        let path = hicolor.join(relative);
        if fs::read(&path).is_ok_and(|current| current == bytes) {
            continue;
        }
        match write_bytes_atomically(&path, bytes) {
            Ok(()) => wrote = true,
            Err(error) => tracing::debug!(%error, path = %path.display(), "cannot install an icon"),
        }
    }
    if wrote {
        tracing::info!("installed the icons");
    }
    wrote
}

/// Removes the icons under `$XDG_DATA_HOME/icons/hicolor` that are byte for byte ours (one
/// the user replaced is kept); `true` when it removed one.
fn remove_icons(dirs: &XdgDirs) -> bool {
    let hicolor = hicolor(dirs);
    let mut removed = false;
    for (relative, bytes) in icon_files(APP_ID) {
        let path = hicolor.join(relative);
        if !fs::read(&path).is_ok_and(|current| current == bytes) {
            continue;
        }
        match fs::remove_file(&path) {
            Ok(()) => removed = true,
            Err(error) => tracing::debug!(%error, path = %path.display(), "cannot remove an icon"),
        }
    }
    if removed {
        tracing::info!("removed the icons that shadowed the system ones");
    }
    removed
}

/// Changes the modification time of `$XDG_DATA_HOME/icons/hicolor` and of `icons` (a file
/// created and removed in each, so the time is the file system's own). Writing into
/// `hicolor/<size>/apps` changes only that folder's time, but GTK and GNOME Shell compare the
/// theme folder's: an `icon-theme.cache` older than it is ignored (a newer one hides icons
/// added since), and a running shell rescans the theme only when it changes. No
/// `gtk-update-icon-cache` is run. Best effort.
fn touch_icon_theme(dirs: &XdgDirs) {
    let hicolor = hicolor(dirs);
    for dir in [hicolor.as_path(), hicolor.parent().unwrap_or(&hicolor)] {
        let probe = dir.join(format!(".{APP_ID}-touch.{}", std::process::id()));
        let touched = fs::File::create(&probe).and_then(|file| {
            drop(file);
            fs::remove_file(&probe)
        });
        if let Err(error) = touched {
            tracing::debug!(%error, dir = %dir.display(), "cannot touch the icon theme folder");
        }
    }
}

/// Writes `contents` to a temporary file beside `file` (mode 0644) and renames it over.
pub(crate) fn write_atomically(file: &Path, contents: &str) -> io::Result<()> {
    write_bytes_atomically(file, contents.as_bytes())
}

/// [`write_atomically`] for any bytes.
fn write_bytes_atomically(file: &Path, contents: &[u8]) -> io::Result<()> {
    let dir = file
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no parent folder"))?;
    fs::create_dir_all(dir)?;
    let name = file
        .file_name()
        .map_or_else(|| DESKTOP_FILE.into(), |name| name.to_string_lossy());
    let temp: PathBuf = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let result = write_new(&temp, contents).and_then(|()| fs::rename(&temp, file));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn write_new(path: &Path, contents: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o644);
    }
    let mut out = options.open(path)?;
    out.write_all(contents)?;
    out.sync_all()
}

/// Runs `program` with `args`, no shell, no input, and gives its standard output; a non-zero
/// exit or more than [`TOOL_TIMEOUT`] is an error (the child is killed).
fn run_tool(program: &str, args: &[&str]) -> io::Result<String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() > TOOL_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the tool did not answer",
            ));
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut output = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        stdout.read_to_string(&mut output)?;
    }
    if status.success() {
        Ok(output)
    } else {
        Err(io::Error::other("the tool failed"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_declares_the_kwin_protocols_like_the_packaged_file() {
        let generated = body("/opt/Flaxative.AppImage", false, false);
        let line = format!("X-KDE-Wayland-Interfaces={KDE_WAYLAND_INTERFACES}");
        assert!(generated.lines().any(|l| l == line), "{generated}");
        let packaged = include_str!("../../../../packaging/linux/flaxative.desktop");
        assert!(packaged.lines().any(|l| l == line), "{packaged}");
    }

    #[test]
    fn digest_covers_the_body_without_its_own_line() {
        let written = contents("/a/Flaxative.AppImage", true, false);
        assert!(is_unmodified_generated(&written));
        assert!(!is_unmodified_generated(
            &written.replace("Version=1.5", "Version=1.4")
        ));
        assert!(!is_unmodified_generated(&body(
            "/a/Flaxative.AppImage",
            true,
            false
        )));
    }

    #[test]
    fn quoting_matches_the_original() {
        assert_eq!(quote_exec_arg("/a b/$x`y\\z"), "\"/a b/\\$x\\`y\\\\z\"");
        assert_eq!(escape_value("a\\b\nc\td\re"), "a\\\\b\\nc\\td\\re");
    }

    #[test]
    fn stale_only_for_a_missing_absolute_try_exec() {
        assert!(is_stale(
            "[Desktop Entry]\nTryExec=/nonexistent/flaxative\n"
        ));
        assert!(!is_stale("[Desktop Entry]\nTryExec=flaxative\n"));
        assert!(!is_stale("[Desktop Entry]\nName=x\n"));
        assert!(!is_stale(
            "[Desktop Entry]\nName=x\n[Desktop Action a]\nTryExec=/nonexistent/x\n"
        ));
    }

    #[test]
    fn icon_names_follow_the_app_id() {
        for app_id in ["flaxative", "flaxative-preview"] {
            let names: Vec<String> = icon_files(app_id)
                .iter()
                .map(|(path, _)| path.display().to_string())
                .collect();
            assert_eq!(
                names,
                [16, 24, 32, 48, 64, 128, 256, 512]
                    .iter()
                    .map(|n| format!("{n}x{n}/apps/{app_id}.png"))
                    .chain([format!("scalable/apps/{app_id}.svg")])
                    .collect::<Vec<_>>()
            );
        }
        // The Preview build installs the same pictures under its own names.
        assert_eq!(
            icon_files("flaxative-preview")
                .iter()
                .map(|(_, bytes)| *bytes)
                .collect::<Vec<_>>(),
            icon_files("flaxative")
                .iter()
                .map(|(_, bytes)| *bytes)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn missing_tool_is_an_error_not_a_hang() {
        assert!(run_tool("flaxative-no-such-tool-xyz", &[]).is_err());
    }
}

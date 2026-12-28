//! The licence and provenance files of the bundled assets (#1529): every file the crates
//! compile in from an `assets/` directory (`crates/<crate>/assets/…`, `apps/<app>/assets/…`)
//! came from somewhere, and the folder it sits in says where and under which licence. The
//! packages carry those files under `licenses/assets/<crate>/…`, next to FFmpeg's.
//!
//! A notice is a file whose name starts with `LICENSE`, `LICENCE`, `COPYING`, `NOTICE` or
//! `README` (any case), or any file inside a `LICENSES` folder. Every other file of an
//! `assets/` tree must have a notice in its own folder or in a folder above it, up to and
//! including `assets/`; [`collect`] refuses a tree where one has none, so an asset folder
//! added without its licence fails the unit test and the package build.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};

/// The folders whose members may hold an `assets/` directory, relative to the workspace root.
const MEMBER_DIRS: [&str; 2] = ["crates", "apps"];
/// Where the notices go inside the packages' licences folder.
pub(crate) const DEST_DIR: &str = "assets";

/// Explicit notices for the path-pinned vendored crates already present in third_party.
/// Keep the original relative paths below licenses/vendored; never walk the dependency
/// graph or copy tests, models or source files into the licences directory.
const VENDORED_NOTICE_FILES: &[&str] = &[
    "README.md",
    "cosmic-text/LICENSE-APACHE",
    "cosmic-text/LICENSE-MIT",
    "cosmic-text/PATCHES.md",
    "cpal/LICENSE",
    "cpal/PATCHES.md",
    "deep_filter/LICENSE-APACHE",
    "deep_filter/LICENSE-MIT",
    "deep_filter/MODEL-PROVENANCE.md",
    "deep_filter/PATCHES.md",
    "iced_widget/LICENSE",
    "iced_widget/PATCHES.md",
    "image-webp/LICENSE-APACHE",
    "image-webp/LICENSE-MIT",
    "image-webp/PATCHES.md",
    "livekit/LICENSE",
    "livekit/PATCHES.md",
    "rusty_ffmpeg/LICENSE",
    "rusty_ffmpeg/PATCHES.md",
    "webrtc-sys/LICENSE",
    "webrtc-sys/NOTICE.md",
    "webrtc-sys/PATCHES.md",
    "webrtc-sys/src/lazy_load_deps_for/LICENSE.txt",
];

/// One notice to ship: `source` (absolute) is copied to `dest`, relative to the licences
/// folder (`assets/<member>/<path below assets/>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Notice {
    pub source: PathBuf,
    pub dest: PathBuf,
}

/// Whether a file named `name` is a licence or provenance file.
fn is_notice_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    ["LICENSE", "LICENCE", "COPYING", "NOTICE", "README"]
        .iter()
        .any(|prefix| upper.starts_with(prefix))
}

/// The notices of every `assets/` directory under `root`, sorted by destination. Fails, naming
/// each file, when a bundled file has no notice in its folder or above it.
pub(crate) fn collect(root: &Path) -> Result<Vec<Notice>> {
    let mut notices = Vec::new();
    let mut uncovered = Vec::new();
    for parent in MEMBER_DIRS {
        let parent_dir = root.join(parent);
        if !parent_dir.is_dir() {
            continue;
        }
        for member in sorted_entries(&parent_dir)? {
            let assets = member.join("assets");
            if !assets.is_dir() {
                continue;
            }
            let member_name = file_name(&member);
            let dest = Path::new(DEST_DIR).join(&member_name);
            walk(&assets, &dest, false, &mut notices, &mut uncovered)?;
        }
    }
    ensure!(
        uncovered.is_empty(),
        "these bundled files have no licence or provenance file (LICENSE*, COPYING*, NOTICE*, \
         README* or a LICENSES folder) in their folder or above it inside `assets/`; add one \
         saying where they come from and under which licence (#1529):\n  {}",
        uncovered
            .iter()
            .map(|path: &PathBuf| path
                .strip_prefix(root)
                .unwrap_or(path)
                .display()
                .to_string())
            .collect::<Vec<_>>()
            .join("\n  ")
    );
    notices.sort_by(|a, b| a.dest.cmp(&b.dest));
    Ok(notices)
}

/// Collects the notices of `dir` (copied to `dest`) and its subfolders; a file is covered when
/// `covered` (a notice above) or `dir` holds a notice.
fn walk(
    dir: &Path,
    dest: &Path,
    covered: bool,
    notices: &mut Vec<Notice>,
    uncovered: &mut Vec<PathBuf>,
) -> Result<()> {
    let in_licenses = file_name(dir).eq_ignore_ascii_case("LICENSES");
    let entries = sorted_entries(dir)?;
    let (dirs, files): (Vec<_>, Vec<_>) = entries.into_iter().partition(|path| path.is_dir());
    let mut here = Vec::new();
    let mut others = Vec::new();
    for file in files {
        let name = file_name(&file);
        if name.starts_with('.') {
            continue;
        }
        if in_licenses || is_notice_name(&name) {
            here.push(file);
        } else {
            others.push(file);
        }
    }
    // A `LICENSES` folder covers the folder that holds it.
    let licenses_below = dirs.iter().any(|sub| {
        file_name(sub).eq_ignore_ascii_case("LICENSES")
            && sorted_entries(sub).is_ok_and(|files| files.iter().any(|f| f.is_file()))
    });
    let covered = covered || !here.is_empty() || licenses_below;
    if !covered {
        uncovered.extend(others);
    }
    for file in here {
        let name = file_name(&file);
        notices.push(Notice {
            dest: dest.join(name),
            source: file,
        });
    }
    for sub in dirs {
        let name = file_name(&sub);
        if name.starts_with('.') {
            continue;
        }
        walk(&sub, &dest.join(&name), covered, notices, uncovered)?;
    }
    Ok(())
}

/// Every expected vendored licence/provenance file must exist as a regular file.
pub(crate) fn collect_vendored(root: &Path) -> Result<Vec<Notice>> {
    let mut notices = Vec::with_capacity(VENDORED_NOTICE_FILES.len());
    for relative in VENDORED_NOTICE_FILES {
        let source = root.join("third_party").join(relative);
        let metadata = fs::symlink_metadata(&source)
            .with_context(|| format!("read vendored notice {}", source.display()))?;
        ensure!(metadata.file_type().is_file(), "not a regular vendored notice: {}", source.display());
        notices.push(Notice {
            dest: Path::new("vendored").join(relative),
            source,
        });
    }
    notices.sort_by(|a, b| a.dest.cmp(&b.dest));
    Ok(notices)
}

/// Copies the explicit vendored licence/provenance files unchanged.
pub(crate) fn stage_vendored(root: &Path, licenses: &Path) -> Result<usize> {
    copy_notices(&collect_vendored(root)?, licenses)
}

/// Copies the notices of `root`'s `assets/` directories into `licenses` (the packages'
/// licences folder); returns how many were copied.
pub(crate) fn stage(root: &Path, licenses: &Path) -> Result<usize> {
    copy_notices(&collect(root)?, licenses)
}

fn copy_notices(notices: &[Notice], licenses: &Path) -> Result<usize> {
    for notice in notices {
        let to = licenses.join(&notice.dest);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
        }
        fs::copy(&notice.source, &to)
            .with_context(|| format!("copy {} to {}", notice.source.display(), to.display()))?;
    }
    Ok(notices.len())
}

/// The entries of `dir`, sorted by path.
fn sorted_entries(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut entries = fs::read_dir(dir)
        .with_context(|| format!("read {}", dir.display()))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::io::Result<Vec<_>>>()
        .with_context(|| format!("read {}", dir.display()))?;
    entries.sort();
    Ok(entries)
}

/// The last component of `path`, lossily as text.
fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes `files` (paths relative to `root`) with a line of text each.
    fn tree(root: &Path, files: &[&str]) {
        for file in files {
            let path = root.join(file);
            fs::create_dir_all(path.parent().expect("parent")).expect("create folder");
            fs::write(&path, format!("{file}\n")).expect("write file");
        }
    }

    fn dests(notices: &[Notice]) -> Vec<String> {
        notices
            .iter()
            .map(|notice| notice.dest.to_string_lossy().replace('\\', "/"))
            .collect()
    }

    /// The real tree: every bundled asset folder has a licence or provenance file, and the
    /// notices the issue names (#1529) are among those shipped.
    #[test]
    fn every_asset_folder_has_a_licence_file() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let notices = collect(&root).expect("every asset folder has a notice");
        let dests = dests(&notices);
        for expected in [
            "assets/flaxative-ui/flags/LICENSE-flag-icons.txt",
            "assets/flaxative-ui/flags/README.md",
            "assets/flaxative-ui/fonts/LICENSE-IBM-PLEX.txt",
            "assets/flaxative-ui/fonts/NOTICE.md",
            "assets/flaxative-ui/icons/LICENSE-PHOSPHOR.txt",
            "assets/flaxative-ui/syntaxes/LICENSES/bat.txt",
            "assets/flaxative-ui/syntaxes/README.md",
            "assets/flaxative-ui/avatars/README.md",
            "assets/flaxative-audio/sounds/README.md",
        ] {
            assert!(
                dests.iter().any(|dest| dest == expected),
                "{expected} missing from {dests:#?}"
            );
        }
        assert!(
            !dests
                .iter()
                .any(|dest| dest.ends_with(".svgz") || dest.ends_with(".mp3")),
            "an asset itself was taken for a notice: {dests:#?}"
        );
    }

    /// Licence, provenance and `LICENSES/` files are collected under `assets/<member>/`, with
    /// the folders below `assets/` kept; the assets themselves are not.
    #[test]
    fn collects_licence_and_provenance_files_only() {
        let scratch = tempfile::tempdir().expect("scratch");
        let root = scratch.path();
        tree(
            root,
            &[
                "crates/ui/assets/flags/LICENSE-flags.txt",
                "crates/ui/assets/flags/README.md",
                "crates/ui/assets/flags/a.svg",
                "crates/ui/assets/flags/set/b.svgz",
                "crates/ui/assets/syntaxes/LICENSES/one.txt",
                "crates/ui/assets/syntaxes/x.sublime-syntax",
                "crates/ui/assets/fonts/copying",
                "crates/ui/assets/fonts/Licence.md",
                "crates/ui/assets/fonts/NOTICE",
                "crates/ui/assets/fonts/f.ttf",
                "crates/ui/assets/.hidden",
                "crates/plain/src/lib.rs",
                "apps/app/assets/sound/README",
                "apps/app/assets/sound/s.mp3",
                "third_party/x/assets/untracked.jpg",
            ],
        );
        let notices = collect(root).expect("all covered");
        assert_eq!(
            dests(&notices),
            [
                "assets/app/sound/README",
                "assets/ui/flags/LICENSE-flags.txt",
                "assets/ui/flags/README.md",
                "assets/ui/fonts/Licence.md",
                "assets/ui/fonts/NOTICE",
                "assets/ui/fonts/copying",
                "assets/ui/syntaxes/LICENSES/one.txt",
            ]
        );
        assert_eq!(notices[0].source, root.join("apps/app/assets/sound/README"));

        let licenses = root.join("out/licenses");
        assert_eq!(stage(root, &licenses).expect("stage"), 7);
        assert_eq!(
            fs::read_to_string(licenses.join("assets/ui/flags/LICENSE-flags.txt")).expect("copied"),
            "crates/ui/assets/flags/LICENSE-flags.txt\n"
        );
        assert!(
            licenses
                .join("assets/ui/syntaxes/LICENSES/one.txt")
                .is_file()
        );
        assert!(!licenses.join("assets/ui/flags/a.svg").exists());
    }

    #[test]
    fn vendored_notices_are_copied_unchanged_without_models() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let scratch = tempfile::tempdir().expect("scratch");
        let licenses = scratch.path().join("licenses");
        let notices = collect_vendored(&root).expect("vendored notices exist");
        assert_eq!(stage_vendored(&root, &licenses).expect("stage"), VENDORED_NOTICE_FILES.len());
        assert_eq!(notices.len(), VENDORED_NOTICE_FILES.len());
        for notice in notices {
            assert_eq!(
                fs::read(licenses.join(&notice.dest)).expect("staged bytes"),
                fs::read(&notice.source).expect("source bytes"),
                "{}",
                notice.dest.display()
            );
        }
        for expected in [
            "vendored/deep_filter/LICENSE-MIT",
            "vendored/deep_filter/LICENSE-APACHE",
            "vendored/deep_filter/MODEL-PROVENANCE.md",
            "vendored/deep_filter/PATCHES.md",
            "vendored/webrtc-sys/NOTICE.md",
            "vendored/webrtc-sys/src/lazy_load_deps_for/LICENSE.txt",
        ] {
            assert!(licenses.join(expected).is_file(), "{expected}");
        }
        assert!(!licenses.join("vendored/deep_filter/models").exists());
    }

    #[test]
    fn a_missing_vendored_notice_fails_before_copy() {
        let scratch = tempfile::tempdir().expect("scratch");
        let root = scratch.path();
        tree(root, &["third_party/README.md"]);
        let licenses = root.join("out/licenses");
        assert!(stage_vendored(root, &licenses).is_err());
        assert!(!licenses.exists());
    }

    /// A folder of assets with no notice in it or above it fails, naming each file; a notice
    /// in a sibling folder does not cover it.
    #[test]
    fn a_folder_without_a_notice_fails() {
        let scratch = tempfile::tempdir().expect("scratch");
        let root = scratch.path();
        tree(
            root,
            &[
                "crates/ui/assets/fonts/LICENSE.txt",
                "crates/ui/assets/fonts/f.ttf",
                "crates/ui/assets/sounds/a.mp3",
                "crates/ui/assets/sounds/deep/b.mp3",
                "crates/ui/assets/sounds/LICENSES/empty/.keep",
            ],
        );
        let error = format!("{:#}", collect(root).expect_err("sounds are not covered"));
        assert!(error.contains("#1529"), "{error}");
        for file in ["a.mp3", "b.mp3"] {
            assert!(error.contains(file), "{file} not named: {error}");
        }
        assert!(!error.contains("f.ttf"), "{error}");
        let licenses = root.join("out");
        assert!(stage(root, &licenses).is_err());
        assert!(!licenses.exists(), "nothing staged before the check");
    }

    /// A notice directly in `assets/` covers every folder below it.
    #[test]
    fn a_notice_in_assets_covers_its_subfolders() {
        let scratch = tempfile::tempdir().expect("scratch");
        let root = scratch.path();
        tree(
            root,
            &["crates/ui/assets/README.md", "crates/ui/assets/a/b/c.png"],
        );
        assert_eq!(
            dests(&collect(root).expect("covered")),
            ["assets/ui/README.md"]
        );
    }
}

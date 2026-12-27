//! The inherited GitHub mirror of releases (`tools/release/github-mirror.sh`). Upstream
//! formerly copied builds to chdao/flaxative. Aurora does not publish: all publishing
//! workflows are disabled and the offline mirror defaults to nueidris/flaxative.
//! `promote-stable.yaml` makes a promoted one a normal release marked Latest. Here the script
//! runs in its dry-run mode (`GH_MIRROR_DRY_RUN=1`), which prints every API call it would make
//! and reads canned releases from `GH_MIRROR_DRY_RUN_DIR`; nothing reaches the network.
//!
//! The script tests need `bash`, `jq` and coreutils and do not run on Windows; the workflow
//! scans run everywhere.

use std::fs;
use std::path::PathBuf;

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

fn workflow(name: &str) -> String {
    fs::read_to_string(workspace_root().join(".forgejo/workflows").join(name))
        .unwrap_or_else(|e| panic!("read {name}: {e}"))
}

/// The `- name: <name>` step of `text`, up to the next step, and the line it starts at.
fn step<'a>(text: &'a str, name: &str) -> (usize, Vec<&'a str>) {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines
        .iter()
        .position(|line| line.trim() == format!("- name: {name}"))
        .unwrap_or_else(|| panic!("no step `{name}`"));
    let end = (start + 1..lines.len())
        .find(|&at| {
            lines[at].trim_start().starts_with("- name:")
                || (!lines[at].trim().is_empty()
                    && lines[at].len() - lines[at].trim_start().len() <= 2)
        })
        .unwrap_or(lines.len());
    (start, lines[start..end].to_vec())
}

/// What both mirror steps share: the secret reaches the step only as `GH_RELEASE_TOKEN`, a
/// missing secret is a logged skip, a failure is a warning and the step always ends with 0.
fn check_mirror_step(file: &str, block: &[&str]) {
    let text = block.join("\n");
    assert!(
        text.contains("GH_RELEASE_TOKEN: ${{ secrets.GH_RELEASE_TOKEN }}"),
        "{file}: {text}"
    );
    assert!(
        text.contains(r#"if [ -z "${GH_RELEASE_TOKEN:+set}" ]; then"#)
            && text.contains("GitHub mirror: skipped"),
        "{file}: a missing secret is a logged skip: {text}"
    );
    assert!(text.contains("::warning::GitHub mirror"), "{file}: {text}");
    assert_eq!(
        block
            .iter()
            .rev()
            .find(|line| !line.trim().is_empty())
            .map(|line| line.trim()),
        Some("exit 0"),
        "{file}: the mirror never fails the job: {text}"
    );
    for line in block {
        let code = line.trim_start();
        if code.starts_with('#') {
            continue;
        }
        assert!(!code.starts_with("set -e"), "{file}: {line}");
        // The token is only tested for being set, never expanded.
        for expansion in [
            "$GH_RELEASE_TOKEN",
            "${GH_RELEASE_TOKEN}",
            "${GH_RELEASE_TOKEN:-",
            "${GH_RELEASE_TOKEN-",
        ] {
            assert!(!code.contains(expansion), "{file}: {line}");
        }
    }
}

#[test]
fn release_workflow_mirrors_after_the_forgejo_publish() {
    let text = workflow("release.yaml");
    let (publish_at, publish) = step(&text, "Add SHA256SUMS and publish");
    assert!(
        publish.iter().any(|line| line.trim() == "id: publish"),
        "{publish:?}"
    );
    let (mirror_at, mirror) = step(&text, "Mirror to GitHub Releases");
    assert!(mirror_at > publish_at, "the mirror runs after the publish");
    // The publish job's last step is its failure log; the mirror comes right before it.
    let next = text
        .lines()
        .skip(mirror_at + 1)
        .find(|line| line.trim_start().starts_with("- name:"));
    assert_eq!(next.map(str::trim), Some("- name: Publish log on failure"));
    check_mirror_step("release.yaml", &mirror);
    let joined = mirror.join("\n");
    assert!(
        joined.contains("if: ${{ always() && steps.publish.outcome == 'success' }}"),
        "only once the Forgejo release is published: {joined}"
    );
    assert!(
        joined.contains(r#"tools/release/github-mirror.sh mirror "$VERSION" true"#),
        "every build is a GitHub prerelease: {joined}"
    );
    assert!(
        joined.contains("tools/release/github-mirror.sh prune 10"),
        "{joined}"
    );
    // Only the publish job mirrors, and nothing in it promotes.
    let runs: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim_start().starts_with('#') && line.contains("github-mirror.sh"))
        .collect();
    assert_eq!(runs.len(), 2, "{runs:#?}");
    assert!(runs.iter().all(|line| mirror.contains(line)), "{runs:#?}");
    assert!(!text.contains("github-mirror.sh promote"));
}

#[test]
fn promote_workflow_promotes_on_github_after_the_feed_moved() {
    let text = workflow("promote-stable.yaml");
    let (promote_at, _) = step(&text, "Promote");
    let (mirror_at, mirror) = step(&text, "Mirror to GitHub Releases");
    assert!(mirror_at > promote_at, "after the stable feed moved");
    check_mirror_step("promote-stable.yaml", &mirror);
    let joined = mirror.join("\n");
    assert!(
        joined.contains(r#"tools/release/github-mirror.sh promote "$VERSION""#),
        "{joined}"
    );
    assert!(
        !joined.contains("if:"),
        "runs only when Promote succeeded: {joined}"
    );
    assert!(!text.contains("github-mirror.sh mirror") && !text.contains("github-mirror.sh prune"));
}

#[test]
fn no_other_workflow_mirrors() {
    for entry in fs::read_dir(workspace_root().join(".forgejo/workflows")).expect("workflows") {
        let path = entry.expect("entry").path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name == "release.yaml" || name == "promote-stable.yaml" {
            continue;
        }
        let text = fs::read_to_string(&path).expect("read a workflow");
        for needle in ["github-mirror", "GH_RELEASE_TOKEN"] {
            assert!(!text.contains(needle), "{name} names {needle}");
        }
    }
}

/// Every inherited publishing job is disabled, including jobs that run before a script.
#[test]
fn inherited_publishing_jobs_are_off() {
    const OFF: &str = "if: ${{ false }}";
    for (name, expected) in [
        ("release.yaml", &["prepare", "linux", "linux-clean", "windows", "publish"][..]),
        ("preview.yaml", &["prepare", "linux", "linux-clean", "windows", "publish"][..]),
        ("promote-stable.yaml", &["promote"][..]),
    ] {
        let text = workflow(name);
        let lines: Vec<&str> = text.lines().skip_while(|line| *line != "jobs:").skip(1)
            .take_while(|line| line.is_empty() || line.starts_with(' ') || line.starts_with('#'))
            .collect();
        let jobs: Vec<(usize, &str)> = lines.iter().enumerate().filter_map(|(index, line)| {
            let key = line.strip_prefix("  ")?.strip_suffix(':')?;
            (!key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
                .then_some((index, key))
        }).collect();
        assert_eq!(jobs.iter().map(|(_, key)| *key).collect::<Vec<_>>(), expected, "{name} job inventory");
        for (ordinal, (index, key)) in jobs.iter().enumerate() {
            let end = jobs.get(ordinal + 1).map_or(lines.len(), |(index, _)| *index);
            let conditions: Vec<&str> = lines[index + 1..end].iter()
                .filter_map(|line| line.strip_prefix("    ")).filter(|line| line.starts_with("if:")).collect();
            assert_eq!(conditions, [OFF], "{name}: {key} must remain disabled");
        }
    }
    let ci = workflow("ci.yaml");
    let (_, dispatch) = step(&ci, "Dispatch release.yaml");
    assert_eq!(dispatch[1].trim(), OFF, "CI must not dispatch a release");
}

#[cfg(not(windows))]
mod dry_run {
    //! `github-mirror.sh` with `GH_MIRROR_DRY_RUN=1`, the system's `bash` and `jq`.

    use std::path::Path;
    use std::process::{Command, Output};

    use serde_json::{Value, json};

    use super::*;

    const VERSION: &str = "2026.1206.700";
    const TAG: &str = "native-2026.1206.700";
    const SHA: &str = "80dcd4d89dd85c7956647e726032f43d42e52533";
    const API: &str = "https://api.github.com/repos/nueidris/flaxative";
    const UPLOADS: &str = "https://uploads.github.com/repos/nueidris/flaxative";
    const LINUX: &str = "Flaxative-2026.1206.700-linux-x86_64.AppImage";
    const WINDOWS: &str = "Flaxative-2026.1206.700-win-x64-Setup.exe";
    const NOTES: &str = "Flaxative 2026.1206.700, built from 80dcd4d.\n\nLinux: `Flaxative-2026.1206.700-linux-x86_64.AppImage`.";
    const SOURCE: &str = "\n\n---\n\nSource: this build was made from commit [`80dcd4d89`](https://git.forked.io/charles/fluxer-native/src/commit/80dcd4d89dd85c7956647e726032f43d42e52533) of the development repository ([source archive](https://git.forked.io/charles/fluxer-native/archive/80dcd4d89dd85c7956647e726032f43d42e52533.tar.gz)). Updates are delivered by the app itself.\n";

    fn tool(program: &str) -> Command {
        let found = Command::new(program)
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success());
        assert!(
            found,
            "`{program}` must be on PATH for the GitHub mirror tests \
             (Debian/Ubuntu: `apt-get install {program}`)"
        );
        Command::new(program)
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        use std::io::Write;
        let mut child = tool("sha256sum")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("sha256sum");
        child.stdin.take().unwrap().write_all(bytes).unwrap();
        let out = child.wait_with_output().unwrap();
        String::from_utf8(out.stdout).unwrap()[..64].to_owned()
    }

    /// The three assets of one release, SHA256SUMS matching the packages.
    fn write_assets(dir: &Path) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join(LINUX), b"linux package").unwrap();
        fs::write(dir.join(WINDOWS), b"windows installer").unwrap();
        fs::write(
            dir.join("SHA256SUMS"),
            format!(
                "{}  {LINUX}\n{}  {WINDOWS}\n",
                sha256_hex(b"linux package"),
                sha256_hex(b"windows installer")
            ),
        )
        .unwrap();
    }

    /// A scratch dry-run directory: `assets/` (for `publish`), `notes.md`, and
    /// `forgejo/<tag>.json` with `forgejo/<tag>/` (for `mirror` and `promote`).
    struct Fake {
        dir: tempfile::TempDir,
    }

    impl Fake {
        fn new() -> Self {
            let fake = Self {
                dir: tempfile::tempdir().expect("scratch directory"),
            };
            write_assets(&fake.path("assets"));
            fs::write(fake.path("notes.md"), format!("{NOTES}\n\n")).unwrap();
            write_assets(&fake.path(&format!("forgejo/{TAG}")));
            fake.json(
                &format!("forgejo/{TAG}.json"),
                &json!({
                    "html_url": format!("https://git.forked.io/charles/fluxer-native/releases/tag/{TAG}"),
                    "target_commitish": SHA,
                    "draft": false,
                    "prerelease": true,
                    "body": format!("{NOTES}\n\nPromoted to stable on 2026-12-06."),
                }),
            );
            fake
        }

        fn path(&self, rel: &str) -> PathBuf {
            self.dir.path().join(rel)
        }

        fn json(&self, rel: &str, value: &Value) {
            let path = self.path(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, serde_json::to_vec_pretty(value).unwrap()).unwrap();
        }

        /// The GitHub release `native-<version>` exists, with these asset names.
        fn github_release(&self, id: u64, prerelease: bool, assets: &[(u64, &str)]) {
            let assets: Vec<Value> = assets
                .iter()
                .map(|(id, name)| json!({"id": id, "name": name, "state": "uploaded"}))
                .collect();
            self.json(
                &format!("github/tags/{TAG}.json"),
                &json!({"id": id, "tag_name": TAG, "prerelease": prerelease, "draft": false, "assets": assets}),
            );
        }

        fn command(&self, args: &[&str]) -> Command {
            let mut cmd = tool("bash");
            cmd.arg(workspace_root().join("tools/release/github-mirror.sh"))
                .args(args)
                .env("GH_MIRROR_DRY_RUN", "1")
                .env("GH_MIRROR_DRY_RUN_DIR", self.dir.path())
                .env_remove("GITHUB_REPOSITORY_MIRROR")
                .env_remove("GH_RELEASE_TOKEN")
                .env_remove("GITHUB_TOKEN")
                .env_remove("FORGEJO_SOURCE_URL")
                .current_dir(self.dir.path());
            cmd
        }

        fn run(&self, args: &[&str]) -> Output {
            self.command(args).output().expect("run github-mirror.sh")
        }

        fn publish(&self, prerelease: &str) -> Output {
            let assets = self.path("assets");
            let notes = self.path("notes.md");
            self.run(&[
                "publish",
                VERSION,
                assets.to_str().unwrap(),
                notes.to_str().unwrap(),
                SHA,
                prerelease,
            ])
        }
    }

    fn log(output: &Output) -> String {
        format!(
            "status {}\nstdout:\n{}\nstderr:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    }

    /// One API call the dry run printed.
    #[derive(Debug)]
    struct Call {
        method: String,
        url: String,
        rest: String,
    }

    impl Call {
        fn payload(&self) -> Value {
            serde_json::from_str(&self.rest).unwrap_or_else(|e| panic!("{self:?}: {e}"))
        }
    }

    /// The GitHub calls of a successful run (Forgejo reads are left out).
    fn calls(output: &Output) -> Vec<Call> {
        assert!(output.status.success(), "{}", log(output));
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| line.strip_prefix("github-mirror: dry-run: "))
            .filter_map(|line| {
                let mut parts = line.splitn(3, ' ');
                let method = parts.next()?.to_owned();
                let url = parts.next()?.to_owned();
                let rest = parts.next().unwrap_or_default().to_owned();
                (url.starts_with("https://")).then_some(Call { method, url, rest })
            })
            .collect()
    }

    fn uploads(calls: &[Call]) -> Vec<(String, String)> {
        calls
            .iter()
            .filter(|call| call.url.starts_with(UPLOADS))
            .map(|call| {
                assert_eq!(call.method, "POST");
                let name = call.url.split("?name=").nth(1).unwrap().to_owned();
                let kind = call.rest.rsplit(", ").next().unwrap().trim_end_matches(')');
                (name, kind.to_owned())
            })
            .collect()
    }

    fn three_uploads(calls: &[Call], id: u64) {
        let ups = uploads(calls);
        assert_eq!(
            ups,
            vec![
                (LINUX.to_owned(), "application/vnd.appimage".to_owned()),
                (WINDOWS.to_owned(), "application/octet-stream".to_owned()),
                (
                    "SHA256SUMS".to_owned(),
                    "application/octet-stream".to_owned()
                ),
            ],
            "{calls:#?}"
        );
        for call in calls.iter().filter(|call| call.url.starts_with(UPLOADS)) {
            assert!(
                call.url
                    .starts_with(&format!("{UPLOADS}/releases/{id}/assets?name=")),
                "{call:?}"
            );
        }
    }

    #[test]
    fn publish_creates_a_prerelease_and_uploads_three_assets() {
        let fake = Fake::new();
        let calls = calls(&fake.publish("true"));
        assert_eq!(calls[0].method, "GET");
        assert_eq!(calls[0].url, format!("{API}/releases/tags/{TAG}"));
        assert_eq!(calls[1].method, "POST");
        assert_eq!(calls[1].url, format!("{API}/releases"));
        assert_eq!(
            calls[1].payload(),
            json!({
                "tag_name": TAG,
                "target_commitish": "main",
                "name": format!("Flaxative {VERSION}"),
                "body": format!("{NOTES}{SOURCE}"),
                "draft": false,
                "prerelease": true,
            })
        );
        three_uploads(&calls[2..], 1);
        assert_eq!(calls.len(), 5, "{calls:#?}");
    }

    #[test]
    fn publish_as_stable_marks_latest_and_prefixes_the_notes() {
        let fake = Fake::new();
        let calls = calls(&fake.publish("false"));
        let payload = calls[1].payload();
        assert_eq!(payload["prerelease"], false);
        assert_eq!(payload["make_latest"], "true");
        assert_eq!(
            payload["body"],
            format!("**Stable release.**\n\n{NOTES}{SOURCE}")
        );
        three_uploads(&calls[2..], 1);
    }

    #[test]
    fn publish_again_updates_the_notes_and_replaces_the_assets() {
        let fake = Fake::new();
        fake.github_release(
            42,
            true,
            &[
                (7, LINUX),
                (8, WINDOWS),
                (9, "SHA256SUMS"),
                (10, "extra.txt"),
            ],
        );
        let calls = calls(&fake.publish("true"));
        assert!(
            !calls
                .iter()
                .any(|call| call.method == "POST" && call.url == format!("{API}/releases")),
            "no second release: {calls:#?}"
        );
        assert_eq!(calls[1].method, "PATCH");
        assert_eq!(calls[1].url, format!("{API}/releases/42"));
        let payload = calls[1].payload();
        assert_eq!(payload["body"], format!("{NOTES}{SOURCE}"));
        assert_eq!(payload["prerelease"], true);
        assert!(payload.get("tag_name").is_none(), "{payload}");
        let deleted: Vec<&str> = calls
            .iter()
            .filter(|call| call.method == "DELETE")
            .map(|call| call.url.as_str())
            .collect();
        assert_eq!(
            deleted,
            vec![
                format!("{API}/releases/assets/7"),
                format!("{API}/releases/assets/8"),
                format!("{API}/releases/assets/9"),
            ],
            "only the three assets it replaces"
        );
        three_uploads(&calls, 42);
    }

    #[test]
    fn publish_never_turns_a_stable_release_back_into_a_prerelease() {
        let fake = Fake::new();
        fake.github_release(42, false, &[(7, LINUX), (8, WINDOWS), (9, "SHA256SUMS")]);
        let output = fake.publish("true");
        let calls = calls(&output);
        assert_eq!(calls.len(), 1, "only the GET: {calls:#?}");
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("already a stable release"),
            "{}",
            log(&output)
        );
    }

    #[test]
    fn publish_refuses_assets_that_do_not_match_sha256sums() {
        let fake = Fake::new();
        fs::write(fake.path("assets").join(WINDOWS), b"something else").unwrap();
        let output = fake.publish("true");
        assert!(!output.status.success(), "{}", log(&output));
        assert!(
            !String::from_utf8_lossy(&output.stdout).contains("dry-run: POST"),
            "{}",
            log(&output)
        );
        let fake = Fake::new();
        fs::remove_file(fake.path("assets").join(LINUX)).unwrap();
        assert!(!fake.publish("true").status.success());
    }

    #[test]
    fn mirror_publishes_the_forgejo_release() {
        let fake = Fake::new();
        let calls = calls(&fake.run(&["mirror", VERSION, "true"]));
        assert_eq!(calls[1].url, format!("{API}/releases"));
        let payload = calls[1].payload();
        assert_eq!(payload["prerelease"], true);
        assert_eq!(
            payload["body"],
            format!("{NOTES}\n\nPromoted to stable on 2026-12-06.{SOURCE}")
        );
        three_uploads(&calls[2..], 1);
    }

    #[test]
    fn promote_makes_an_existing_release_stable_and_latest() {
        let fake = Fake::new();
        fake.github_release(42, true, &[(7, LINUX), (8, WINDOWS), (9, "SHA256SUMS")]);
        let calls = calls(&fake.run(&["promote", VERSION]));
        assert_eq!(calls.len(), 2, "{calls:#?}");
        assert_eq!(calls[1].method, "PATCH");
        assert_eq!(calls[1].url, format!("{API}/releases/42"));
        assert_eq!(
            calls[1].payload(),
            json!({
                "name": format!("Flaxative {VERSION}"),
                "body": format!("**Stable release.**\n\n{NOTES}\n\nPromoted to stable on 2026-12-06.{SOURCE}"),
                "draft": false,
                "prerelease": false,
                "make_latest": "true",
            })
        );
    }

    #[test]
    fn promote_creates_a_missing_release_from_forgejo() {
        let fake = Fake::new();
        let calls = calls(&fake.run(&["promote", VERSION]));
        let create = calls
            .iter()
            .find(|call| call.method == "POST" && call.url == format!("{API}/releases"))
            .expect("the release is created");
        let payload = create.payload();
        assert_eq!(payload["prerelease"], false);
        assert_eq!(payload["make_latest"], "true");
        assert!(
            payload["body"]
                .as_str()
                .unwrap()
                .starts_with("**Stable release.**\n\n"),
            "{payload}"
        );
        three_uploads(&calls, 1);

        // A release that lacks an asset is completed the same way.
        let fake = Fake::new();
        fake.github_release(42, true, &[(7, LINUX), (9, "SHA256SUMS")]);
        let calls = super::dry_run::calls(&fake.run(&["promote", VERSION]));
        assert_eq!(calls[2].method, "PATCH", "{calls:#?}");
        assert_eq!(calls[2].payload()["prerelease"], false);
        three_uploads(&calls, 42);
    }

    fn release(id: u64, tag: &str, created: &str, prerelease: bool, draft: bool) -> Value {
        json!({"id": id, "tag_name": tag, "created_at": created, "prerelease": prerelease, "draft": draft})
    }

    fn deleted(calls: &[Call]) -> Vec<String> {
        assert!(
            calls
                .iter()
                .all(|call| call.method == "GET" || call.method == "DELETE"),
            "{calls:#?}"
        );
        calls
            .iter()
            .filter(|call| call.method == "DELETE")
            .map(|call| call.url.trim_start_matches(API).to_owned())
            .collect()
    }

    #[test]
    fn prune_keeps_the_newest_nightlies_and_never_a_stable_release() {
        let fake = Fake::new();
        // 13 nightly prereleases, listed out of order; id 100+n is created on day n.
        let mut list: Vec<Value> = [7, 2, 13, 1, 9, 4, 12, 3, 10, 6, 11, 5, 8]
            .iter()
            .map(|&n| {
                release(
                    100 + n,
                    &format!("native-2026.12{n:02}.{n}"),
                    &format!("2026-12-{n:02}T10:00:00Z"),
                    true,
                    false,
                )
            })
            .collect();
        // Older than every nightly, but stable: never touched.
        list.push(release(
            1,
            "native-2026.1101.1",
            "2026-11-01T10:00:00Z",
            false,
            false,
        ));
        list.push(release(
            2,
            "native-2026.1102.2",
            "2026-11-02T10:00:00Z",
            false,
            false,
        ));
        // A draft prerelease and a prerelease of another tag: never touched either.
        list.push(release(
            3,
            "native-2026.1103.3",
            "2026-11-03T10:00:00Z",
            true,
            true,
        ));
        list.push(release(4, "nightly", "2026-11-04T10:00:00Z", true, false));
        fake.json("github/releases.1.json", &Value::Array(list));

        let calls = calls(&fake.run(&["prune", "10"]));
        assert_eq!(calls[0].url, format!("{API}/releases?per_page=100&page=1"));
        assert_eq!(
            deleted(&calls),
            vec![
                "/releases/103",
                "/git/refs/tags/native-2026.1203.3",
                "/releases/102",
                "/git/refs/tags/native-2026.1202.2",
                "/releases/101",
                "/git/refs/tags/native-2026.1201.1",
            ]
        );

        // Ten or fewer: nothing to delete.
        let calls = super::dry_run::calls(&fake.run(&["prune", "13"]));
        assert!(deleted(&calls).is_empty(), "{calls:#?}");
    }

    #[test]
    fn prune_reads_every_page() {
        let fake = Fake::new();
        // Page 1: 100 stable releases (a full page); page 2: 12 nightlies.
        let page1: Vec<Value> = (0..100)
            .map(|n| {
                release(
                    1000 + n,
                    &format!("native-2025.0101.{n}"),
                    "2025-01-01T00:00:00Z",
                    false,
                    false,
                )
            })
            .collect();
        let page2: Vec<Value> = (1..=12)
            .map(|n| {
                release(
                    100 + n,
                    &format!("native-2026.12{n:02}.{n}"),
                    &format!("2026-12-{n:02}T10:00:00Z"),
                    true,
                    false,
                )
            })
            .collect();
        fake.json("github/releases.1.json", &Value::Array(page1));
        fake.json("github/releases.2.json", &Value::Array(page2));
        let calls = calls(&fake.run(&["prune", "10"]));
        assert_eq!(
            deleted(&calls),
            vec![
                "/releases/102",
                "/git/refs/tags/native-2026.1202.2",
                "/releases/101",
                "/git/refs/tags/native-2026.1201.1",
            ]
        );
        assert_eq!(
            calls.iter().filter(|call| call.method == "GET").count(),
            2,
            "page 2 is short, so it is the last: {calls:#?}"
        );
    }

    #[test]
    fn refuses_an_empty_mirror_repository_and_bad_input() {
        let fake = Fake::new();
        let output = fake
            .command(&["prune", "10"])
            .env("GITHUB_REPOSITORY_MIRROR", "")
            .output()
            .unwrap();
        assert!(!output.status.success(), "{}", log(&output));
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("GITHUB_REPOSITORY_MIRROR is empty"),
            "{}",
            log(&output)
        );
        for args in [
            &["prune", "0"][..],
            &["prune", "ten"],
            &["mirror", "2026.12.1", "true"],
            &["mirror", VERSION, "yes"],
            &["promote"],
            &["delete", VERSION],
        ] {
            let output = fake.run(args);
            assert!(!output.status.success(), "{args:?}: {}", log(&output));
        }
        // Without the dry run, no token: refused before any request.
        let output = fake
            .command(&["prune", "10"])
            .env_remove("GH_MIRROR_DRY_RUN")
            .output()
            .unwrap();
        assert!(!output.status.success(), "{}", log(&output));
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("GH_RELEASE_TOKEN must be set"),
            "{}",
            log(&output)
        );
    }

    /// Put executable tripwires first in PATH. No HTTP client, dependency check tool,
    /// package runner, or temporary-file helper may execute before real-run refusal.
    fn blocked_path(cmd: &mut Command, scratch: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let bin = scratch.join("blocked-bin");
        fs::create_dir(&bin).unwrap();
        let marker = scratch.join("unexpected-command");
        for program in ["curl", "wget", "gh", "git", "cargo", "jq", "mktemp", "grep"] {
            let stub = bin.join(program);
            fs::write(&stub, "#!/bin/sh\nprintf '%s\\n' \"$0\" >> \"$AURORA_BLOCKED_COMMAND_MARKER\"\nexit 97\n").unwrap();
            fs::set_permissions(&stub, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let paths = std::iter::once(bin).chain(
            std::env::var_os("PATH").into_iter().flat_map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        );
        cmd.env("PATH", std::env::join_paths(paths).unwrap())
            .env("AURORA_BLOCKED_COMMAND_MARKER", &marker)
            .env_remove("BASH_ENV").env_remove("ENV");
        marker
    }

    #[test]
    fn token_is_never_echoed() {
        const SENTINEL: &str = "sentinel-token-8d41b7";
        let fake = Fake::new();
        let script = workspace_root().join("tools/release/github-mirror.sh");
        // Dry run, traced.
        let cmd = fake.command(&["mirror", VERSION, "true"]);
        let mut traced = tool("bash");
        traced
            .arg("-x")
            .arg(&script)
            .args(["mirror", VERSION, "true"]);
        for (key, value) in cmd.get_envs() {
            match value {
                Some(value) => traced.env(key, value),
                None => traced.env_remove(key),
            };
        }
        traced
            .env("GH_RELEASE_TOKEN", SENTINEL)
            .env("GITHUB_TOKEN", SENTINEL)
            .current_dir(fake.dir.path());
        let output = traced.output().unwrap();
        let all = log(&output);
        assert!(output.status.success(), "{all}");
        assert!(!all.contains(SENTINEL), "{all}");

        // The inherited upstream target must refuse even with a fake token. The tripwire
        // also detects any accidental attempt to reach external tools.
        let mut real = tool("bash");
        real.arg("-x")
            .arg(&script)
            .args(["mirror", VERSION, "true"])
            .env_remove("GH_MIRROR_DRY_RUN")
            .env_remove("GH_MIRROR_DRY_RUN_DIR")
            .env("GITHUB_REPOSITORY_MIRROR", "chdao/flaxative")
            .env("GITHUB_SERVER_URL", "https://invalid.example")
            .env("GITHUB_REPOSITORY", "synthetic/repo")
            .env("GH_RELEASE_TOKEN", SENTINEL)
            .env("GITHUB_TOKEN", SENTINEL)
            .current_dir(fake.dir.path());
        let marker = blocked_path(&mut real, fake.dir.path());
        let output = real.output().unwrap();
        let all = log(&output);
        assert!(!output.status.success(), "{all}");
        assert!(!all.contains(SENTINEL), "{all}");
        assert!(!all.contains("api.github.com"), "{all}");
        assert!(all.contains("refusing chdao/flaxative"), "{all}");
        assert!(!marker.exists(), "{all}: external command executed");
    }

    #[test]
    fn real_runs_are_refused_before_external_commands() {
        for (script, args) in [
            ("github-mirror.sh", "prune 10"),
            ("github-mirror.sh", "publish 2026.1206.700 assets notes.md abcdef0 true"),
            ("github-mirror.sh", "mirror 2026.1206.700 true"),
            ("github-mirror.sh", "promote 2026.1206.700"),
            ("feed-swap.sh", "nightly manifest.json"),
            ("promote-stable.sh", VERSION),
        ] {
            let scratch = tempfile::tempdir().unwrap();
            let mut cmd = tool("bash");
            cmd.arg(workspace_root().join("tools/release").join(script))
                .args(args.split(' '))
                .current_dir(scratch.path())
                .env("GITHUB_SERVER_URL", "https://invalid.example")
                .env("GITHUB_REPOSITORY", "synthetic/repo")
                .env("GITHUB_REPOSITORY_MIRROR", "nueidris/flaxative")
                .env("GITHUB_TOKEN", "sentinel")
                .env("GH_RELEASE_TOKEN", "sentinel")
                .env("GH_MIRROR_DRY_RUN", "0")
                .env_remove("FEED_DRY_RUN")
                .env_remove("PROMOTE_DRY_RUN");
            let marker = blocked_path(&mut cmd, scratch.path());
            let output = cmd.output().unwrap();
            let all = log(&output);
            assert_eq!(output.status.code(), Some(1), "{script}: {all}");
            assert!(all.contains("no approved release channel"), "{script}: {all}");
            assert!(!all.contains("sentinel"), "{script}: token disclosed");
            assert!(!marker.exists(), "{script}: external command executed");
        }
    }
}

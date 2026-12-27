# tools/release

## What it does

The release side of the auto-update (`docs/superpowers/specs/2026-11-13-fluxer-native-autoupdate-design.md`,
§3.2–§3.5): it turns the packages one release run built into the update manifest the client
reads, and moves the channel feeds of the fixed Forgejo release `update-feed`.

**Aurora has no approved release channel and publishes nothing yet.** Every job in the
inherited release, preview and promote workflows is disabled, as is CI's release dispatch.
The feed-swap, mirror and promote scripts refuse real execution before credentials,
dependencies or network commands. Offline packaging, manifest construction and explicitly
enabled dry runs remain available. The mirror defaults to the fork's repository
`nueidris/flaxative` for simulation and refuses any real run. The inherited upstream design,
identifiers and historical examples below are retained only as attribution and fixture
context, not Aurora deployment instructions. Do **not** create an upstream tag/release,
configure upstream credentials, or dispatch a workflow through `tools/fj.sh` (that
general-purpose script remains unchanged).

- `manifest.jq` builds the schema-1 manifest of one release from the two asset fragments
  `cargo xtask package` writes next to each package (`dist/<package>.asset.json`:
  `{"platform","kind","name","sha256","size"}`, plus the `velopack` object of the Windows
  installer). Every asset URL is `<server>/<repo>/releases/download/native-<version>/<name>`: the
  immutable release, never the rolling `nightly` one. `notes_url` is the release page,
  `minimum_version` is `null`. It refuses (jq exit 5) a version that is not `YYYY.MMDD.N`, a
  channel other than `nightly`/`stable`, a commit that is not 7–40 hex digits and a fragment
  without platform, kind, plain file name, SHA-256 or size. It also defines
  `def version_key: split(".") | map(tonumber);`, the release-version order of the client's
  `ReleaseVersion` (spec §3.5), which `feed-swap.sh` reads from this file.
- `changelog.jq` turns `CHANGELOG.md` (its header says how it is written) into the manifest's
  `changelog` and the release body's "What's new": `jq -n -f changelog.jq --rawfile md
  CHANGELOG.md --arg version <YYYY.MMDD.N> --slurpfile history history.json` writes
  `{"changelog": [...], "notes": "..."}`. A line under `## <version>` is that version's; one under
  `## Unreleased` is the oldest `history` version's whose file has it, else `<version>`'s (the
  earliest version wins, never later than `<version>`). Only versions with lines, the newest 60,
  then the oldest dropped until the compact JSON is at most 96 000 bytes (UTF-8). A line is dated by the oldest `history` entry with its key. It refuses (jq
  exit 5) an unknown `## ` heading, a non-blank line in a section that is neither a `- ` line nor
  a heading (a wrapped line, a `* ` bullet), a line over 300 characters and a version that is not
  a release version as the client reads it (`YYYY.MMDD.N`, a real month-day, no leading zero in
  N); older files in `history` are read leniently. Text loses control characters (tabs and line
  breaks become spaces) and invisible direction and zero-width characters (U+061C, U+200B–U+200F,
  U+202A–U+202E, U+2066–U+2069, U+FEFF), as the client's parser does. Its `open` and `present`
  modes serve `changelog-history.sh`. `xtask/tests/release_manifest.rs` runs it on the
  repository's file and on fixtures. `manifest.jq` takes its array as `--slurpfile changelog
  changelog.json`.
- `changelog-history.sh <YYYY.MMDD.N> CHANGELOG.md > history.json` tells `changelog.jq` which
  earlier releases already had which lines of this file's `## Unreleased`: `[{version, keys}]`,
  only the keys of those lines (never whole files), for each `native-*` tag older than the
  version, newest first, at most 300 tags read (`CHANGELOG_HISTORY_MAX_TAGS`). A tag without
  CHANGELOG.md or without any of the lines is skipped, not an end: main, textchat and parity all
  publish `native-*`, so another branch's tag can sit between two that have a line, and a tag of
  any branch that has the line shipped it. Tags come from `git ls-remote`, files from the API's
  `/raw/CHANGELOG.md?ref=<tag>` (curl retries 3 times); the token goes into a header file or
  git's environment only; the tools pass everything in files. It never fails the release: exit
  0 with the whole history, or exit 3 with a warning and what it has (valid JSON, possibly `[]`)
  when anything went wrong; the lines it could not date then count as this build's in this
  build's manifest only, and the workflow leaves "What's new" out of the release body (that text
  would stay wrong for good). Locally, 300 tags of 13 KB take about 7 s; in CI add one HTTP
  request per tag. Dry run for the tests: `CHANGELOG_HISTORY_DRY_RUN=<dir>`
  (`<dir>/<tag>/CHANGELOG.md`).

  The release workflow writes `latest.json` compact and, should it reach 200 000 bytes (the
  client reads at most 256 KiB), leaves out the oldest changelog versions until it fits; without
  any it fails before publishing. The release body's "What's new" is added with a PATCH whose
  failure is only a warning. `promote-stable.sh` writes the stable manifest compact too.

  What changes the versions of lines, and what does not: nothing about the feeds does (a reset,
  a rollback of stable or nightly, a failed or hand-dispatched run): the versions come from the
  tags alone, so every build of the same commit computes the same changelog. Deleting or
  re-pointing a `native-*` tag, rewording a shipped line or removing it from the file changes them
  (a reworded line is new), and so does a line left in `## Unreleased` for more than 300 releases. A rolled-back feed serves an older manifest, whose changelog stops at
  its own version; the client then offers nothing newer and shows the installed version's lines
  only if that manifest has them. Stable: a promoted release's manifest is the nightly's own, so a
  stable user updating from one stable to the next sees every nightly version in between, not a
  summary "since the previous stable" (on purpose, for now). Releases need no serialising for
  the changelog: a publish job reads only tags, which never change, and writes only its own
  release; the feed itself never moves backwards (`feed-swap.sh`). Two runs publishing at once can each miss the other's tag: a line both have may then be dated by the later version in that one manifest, and every build after both tags exist dates it right.
- `feed-swap.sh <nightly|stable> <manifest> [--velopack <releases.json> <package dir>]` moves one
  channel of `update-feed` to that manifest, as spec §3.3 steps 1–6: find or create the release;
  leave a feed that already serves the same or a newer version alone (exit 0, or exit 3 with
  `FEED_REQUIRE_NEWER=1`, which `promote-stable.yaml` sets so that case fails; `FEED_FORCE=1`
  overrides, for `promote-stable.yaml` with `force` only), and stop with an error when the current
  feed cannot be downloaded (only a downloaded one without a release version is replaced); delete a stale `.next` a failed run left; with
  `--velopack`, check Velopack's feed file against the manifest's `velopack` object (exactly one
  `Full` package; `Version`, `FileName`, `SHA256`, `Size` equal; `FileName` a plain name; the
  package file has that size and hash), upload the `.nupkg` (unless an asset of that name and size
  is there) and only then swap `releases.<channel>.json` in; swap `<channel>.json` in (upload
  `.next`, delete the old one, rename); prune every `.nupkg` neither `releases.nightly.json` nor
  `releases.stable.json` lists. Everything is checked before anything changes.
- `promote-stable.sh <YYYY.MMDD.N> [--force]` makes an existing release the stable one (spec
  §3.4): it refuses a version that is not `YYYY.MMDD.N`, a missing or draft `native-<version>`
  release and one without `latest.json`; downloads that `latest.json` (whose `version` must be
  the one asked for), sets `.channel` to `stable` with jq and changes nothing else (the asset URLs
  keep pointing at `native-<version>`), and checks the result with
  `cargo xtask check-manifest --channel stable --feed-base <server>/<repo>/releases/download/update-feed`
  (the client's own parser); when the Windows asset is `velopack`, downloads the release's
  `releases.nightly.json` and the full `.nupkg` it lists (both must be on the release, or it stops
  before any feed changes); runs `feed-swap.sh stable <manifest> --velopack …` with
  `FEED_REQUIRE_NEWER=1`, or `FEED_FORCE=1` with `--force`; and finally appends
  "Promoted to stable on <UTC date>." to the release's body (body only). The nightly feed is never
  touched; `feed-swap.sh` prunes only packages neither feed lists, so nightly's package stays.

Which run moves which feed (decision 1 of the spec): `release.yaml` moves `nightly` after a
CI-started run publishes (`feed-swap.sh nightly latest.json --velopack …`); a hand-dispatched
`release.yaml` moves no feed; only `promote-stable.yaml` (dispatched by hand, running
`promote-stable.sh`) moves `stable`. The xtask
test `no_ci_workflow_writes_the_stable_feed` keeps `ci.yaml` and `release.yaml` that way.

The Flaxative Preview (multi-instance spec §13, `.forgejo/workflows/preview.yaml`) has a feed of
its own, the release `update-feed-preview`, and touches nothing above: `manifest.jq` takes
`--arg release_prefix preview-` (only `native-`, the default, and `preview-` are accepted), so
its URLs point at the release `preview-<version>`, and `feed-swap.sh` runs with
`FEED_RELEASE=update-feed-preview` (only `update-feed`, the default, and `update-feed-preview` are
accepted; any other value stops it before anything changes). `xtask/tests/preview_workflow.rs`
checks that the Preview workflow names no other feed or release and that no nightly workflow
starts it.

## The GitHub mirror

Historically the upstream project also copied each release to the GitHub Releases of
[chdao/flaxative](https://github.com/chdao/flaxative), by `github-mirror.sh`. Aurora does not
perform that copy. In the inherited design it was only a copy:
the Forgejo releases, the update feeds and the updater neither read nor wait for it, and a
mirror failure never fails or rolls back anything on Forgejo (the workflow step logs a warning
and exits 0).

- **When.** `release.yaml`'s publish job, once the Forgejo release is published (also when a
  feed step after it failed): `github-mirror.sh mirror <version> true`, then
  `github-mirror.sh prune 10`. Every build of `release.yaml` is a nightly on GitHub, a
  *prerelease*, whatever its Forgejo prerelease flag (CI marks `main`'s builds as releases on
  Forgejo); only a promotion makes a GitHub release a normal one. `prune 10` keeps the 10 newest
  nightly prereleases (tag `native-YYYY.MMDD.N`, prerelease, not a draft; by creation date) and
  deletes the older ones with their tags; it never touches a normal (stable) release, a draft
  or another tag. `promote-stable.yaml`, after the stable feed moved:
  `github-mirror.sh promote <version>` turns the GitHub release into a normal release marked
  Latest, with "**Stable release.**" above its notes; when it is not on GitHub yet (or lacks an
  asset), it is created then from the Forgejo release.
- **What.** Tag `native-<version>` (created on GitHub's `main`: the GitHub repository has a
  different history), title `Flaxative <version>`, assets the Linux AppImage, the Windows
  `Setup.exe` and `SHA256SUMS` only (not the `.nupkg`, `latest.json` or feed files: GitHub is
  not an update source), checked against `SHA256SUMS` before anything is uploaded. Notes: the
  Forgejo release's body, then a rule and a "Source:" paragraph linking the exact commit on
  Forgejo (`…/src/commit/<sha>`) and its `.tar.gz` archive, the corresponding source the AGPL
  asks for. Publishing again is idempotent: an existing release gets its notes updated and its
  three assets replaced, and a stable one is never turned back into a prerelease.
- **Historical credentials.** Upstream used a fine-grained GitHub personal access token stored
  in its own Forgejo Actions secret. Do not configure an upstream token for Aurora. No
  real release channel or publishing credentials have been approved for this fork.

For offline simulation only, set `GH_MIRROR_DRY_RUN=1` before any mirror command. The default
repository is `nueidris/flaxative`; an explicit synthetic repository can be used for fixtures,
and an empty `GITHUB_REPOSITORY_MIRROR` is rejected. Dry runs make no request and print
the hypothetical method, URL, payload or uploaded file. `GH_MIRROR_DRY_RUN_DIR` then supplies
what it reads (`github/tags/<tag>.json`, `github/releases.<page>.json`,
`forgejo/<tag>.json`, `forgejo/<tag>/<asset>`; the script's header has the details).
`xtask/tests/github_mirror.rs` runs it that way: creating a prerelease and uploading the three
assets with their content types, a stable publish marked Latest, a second publish replacing
the assets, never demoting a stable release, refusing assets that do not match `SHA256SUMS`,
promoting an existing or a missing release, pruning a canned list (the 10 newest nightlies stay,
stable releases, drafts and other tags are never touched, every page is read), an empty
`GITHUB_REPOSITORY_MIRROR` refused, the token never printed, even under `bash -x`; it also
checks both workflow steps (skipped without the secret, a warning on failure, always exit 0).

## How to use it

### Promoting a release to stable

The inherited upstream design applied a stable label to an existing release by manual
workflow dispatch. Aurora's promote workflow and live promote script are disabled: no
stable, nightly or preview feed is authorized, and there is no operational rollback path
until one is approved. The offline fixture below exercises the inherited behavior.

To try a promotion without the server, point `PROMOTE_DRY_RUN` at a directory holding
`native-<version>/` (its plain files are the assets, `.draft` marks a draft, `.body` is the body;
see `xtask/tests/fixtures/release/promote/`); the feed is swapped in `<dir>/update-feed/`:

```sh
cp -r xtask/tests/fixtures/release/promote /tmp/promote
PROMOTE_DRY_RUN=/tmp/promote GITHUB_SERVER_URL=https://git.forked.io \
  GITHUB_REPOSITORY=charles/fluxer-native tools/release/promote-stable.sh 2026.1113.412
```

It runs `cargo xtask check-manifest`, or the binary in `XTASK_BIN` when set. The server URL
and repository in this offline example are simply inherited fixture metadata; no network
request or credential is needed by the dry run. Real promotion is refused.

### Building a manifest and swapping a feed by hand

In the inherited workflow, only `release.yaml` ran these automatically. For an offline
manifest-construction fixture, use the local package asset fragments (the old names and
server URL below are historical example metadata, not approved Aurora release targets):

```sh
jq -n -f tools/release/manifest.jq \
  --argjson linux "$(cat dist/Flaxative-2026.1113.412-linux-x86_64.AppImage.asset.json)" \
  --argjson windows "$(cat dist/Flaxative-2026.1113.412-win-x64-Setup.exe.asset.json)" \
  --arg version 2026.1113.412 --arg channel nightly --arg commit "$(git rev-parse HEAD)" \
  --arg branch main --arg server https://git.forked.io --arg repo charles/fluxer-native \
  --arg now "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > latest.json
```

To try a swap without touching the server, point `FEED_DRY_RUN` at a scratch directory, which
stands in for the release's assets (created when missing); the script logs every upload, delete
and rename it would make:

```sh
FEED_DRY_RUN=/tmp/update-feed tools/release/feed-swap.sh nightly latest.json \
  --velopack dist/releases.nightly.json dist
```

Real server-side feed swaps are refused. Do not configure release credentials or treat
the simulated manifest as an approved Aurora feed.

Tests: `xtask/tests/release_manifest.rs` (fixtures in `xtask/tests/fixtures/release/`) runs
`manifest.jq` and checks its output with the client's own `fluxer_proto::update::parse_manifest`,
compares `version_key` with `ReleaseVersion` on Text chat 69's ordering table, and runs
`feed-swap.sh` in dry-run mode: a newer manifest moves the feed, an equal or newer feed stays,
`FEED_REQUIRE_NEWER=1` turns "left alone" into exit 3, a feed that cannot be downloaded stops
the run with nothing changed, `FEED_FORCE=1` moves it back, a stale `.next` is removed, the package is uploaded before the
Velopack feed file, a feed file that disagrees with the manifest or names a path is refused with
nothing changed, only unreferenced packages are pruned, the token is never printed. They need
`jq` and `bash` and do not run on Windows. `xtask/tests/promote_stable.rs` runs `promote-stable.sh` the same way against the
fake releases of `xtask/tests/fixtures/release/promote/`: the published manifest differs from the
release's only in `.channel`, the Velopack feed file and package are published (package first),
an equal or newer stable fails without `--force` and moves with it, a missing or draft release,
one without `latest.json`, a manifest `check-manifest` refuses and a missing `.nupkg` or feed file
stop the run before any feed changes, the nightly feed and its package are untouched, and the
token never shows up, even traced with `bash -x`. It also checks that `promote-stable.yaml` is
`workflow_dispatch` only, with the inputs `version` and `force`, and that no other workflow runs it.

## What it depends on

Offline fixtures require `bash`, coreutils (`sha256sum`, `wc`, `find`, `mktemp`) and
`jq` (1.6 or newer). The disabled inherited network implementation used `curl` (7.55 or
newer, for `-H @file`) and the GitHub REST API (`api.github.com`:
`GET/POST/PATCH /repos/{repo}/releases[/{id}|/tags/{tag}]`, `DELETE /releases/{id}`,
`DELETE /releases/assets/{id}`, `DELETE /git/refs/tags/{tag}`; `uploads.github.com` for the
assets). The Forgejo API: `GET/POST /releases`,
`GET /releases/tags/update-feed`, `POST/DELETE/PATCH /releases/{id}/assets[/{id}]`, and the
attachment download route `/attachments/<uuid>`; `promote-stable.sh` also `GET /repos/{repo}`
(the public server URL), `GET /releases/tags/native-<version>` and `PATCH /releases/{id}` (the
body), and runs `cargo xtask check-manifest` (or `$XTASK_BIN`), so it needs the Rust toolchain or
a built xtask.

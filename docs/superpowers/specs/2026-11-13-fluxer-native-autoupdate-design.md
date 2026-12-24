# Fluxer Native (Flaxative) — Auto-update design

Date: 2026-11-13. Status: design, revised the same day with Charles's three decisions (§0);
plan tasks in `docs/superpowers/plans/2026-11-12-textchat.md` → "Auto-update (added
2026-11-13)", Text chat 69–75.

Charles, 2026-11-13: "We'll need to also add an auto-update feature with the button top right
like on discord and the original electron client. It will need to point to the nightly builds
right now but eventually we should have a stable branch as well."

## 0. Decisions (2026-11-13)

Charles answered the open questions the same day; the sections they change say
"*(changed 2026-11-13, decision N)*".

1. **Stable is promoted by hand.** "stable isn't going to be for a while, we'll have a specific
   release that we deem stable." The `stable` feed moves **only** when Charles runs the
   hand-dispatched `promote-stable` workflow with the version of an existing `native-<version>`
   release; it re-publishes that release's manifest (and its Velopack feed file) as the stable
   feed and refuses to move stable backwards unless `force` is set. No CI run — including green
   pushes to `main` — touches `stable`; `nightly` stays automatic. The earlier rule "stable = any
   `prerelease=false` release" is removed. (§3.1, §3.3, §3.4, §11)
2. **Install on quit, yes.** A downloaded, verified update installs when the app quits. It is on
   by default; Advanced → Updates has the switch "Install updates automatically when quitting"
   (the parity counterpart of the original's "Disable automatic updates", inverted). The header
   button still installs and restarts at once. (§4.1, §4.5, §6.2, §9)
3. **Windows ships as an installer.** "Why does windows become a zip? I want it to be an
   installer." No zip and no portable exe: Windows gets a **Velopack** `Setup.exe` (per-user
   install under `%LocalAppData%`, Start-menu shortcut, uninstall entry, the exe and the FFmpeg
   DLLs of Text chat 63 in the install folder) and updates through Velopack's Rust SDK (the
   `velopack` crate) against a Velopack feed hosted on the same `update-feed` release. The
   Windows half of the self-made swap helper is dropped. Linux keeps the AppImage and the own
   atomic swap; Velopack on Linux is only a noted future option (§5.4). (§1, §3.2, §3.3, §5.3,
   §5.4, §7, §8, §10)

## 1. Goals and non-goals

Goals:

- The client finds out by itself that a newer build of its channel exists, downloads it in the
  background, verifies it, and shows the original's green update button in the channel header;
  one click restarts into the new version.
- Two channels: `nightly` (today's default: every green CI build) and `stable` (a release
  Charles promotes by hand, decision 1). The channel is a local setting.
- The Linux AppImage updates itself in place; the Windows install (Velopack, decision 3) updates
  through Velopack. Anything that cannot (read-only AppImage, a binary not run from an AppImage,
  a Windows exe not installed by the Setup.exe) gets a verified download plus "install it
  yourself" instructions. *(changed 2026-11-13, decision 3)*
- Never interrupts a voice call: an update is only applied when the user clicks (with a
  confirmation while in a call) or when the user quits.
- Robust to the planned package changes: the client never derives an asset name; it reads names,
  URLs, sizes, kinds and hashes from a manifest (Text chat 62 renames the files, Text chat 63
  turns the Windows exe into a Velopack installer).

Non-goals (now): delta updates (Velopack can make them; off for now, §5.3), macOS, background updates while the app is not
running, forced updates, rollback to an older version, mandatory signatures (designed in §3.6,
marked future).

## 2. What the original does (fork `~/src/fluxer-soundboard`, read-only)

- **Feed.** Fork builds bake `FLUXER_UPDATE_BASE_URL` =
  `https://git.forked.io/charles/fluxer/releases/download/desktop-latest`: one Forgejo release
  with a fixed tag, never moved, whose assets are the feed (`fluxer_desktop/SELF_HOSTING.md`
  "Auto-update from the self-hosted feed"; `src/common/UpdateFeed.ts`). Linux reads
  `latest-linux-x64.json` = `{"version", "pub_date", "files": {"appimage": {"url", "sha256"}}}`;
  file URLs may be relative and **must stay on the feed's origin**
  (`resolveUpdateFeedFileUrl`). Windows Setup.exe installs use Velopack
  (`releases.win.json` + full `.nupkg`); the portable zip only gets a manual prompt. CI
  (`.forgejo/scripts/publish-update-feed.py`) swaps each file in as `.next` → delete old →
  rename, and leaves a platform alone when the feed already serves a newer version.
- **Check and download.** `src/main/FeedShellUpdate.ts` checks at start and every ~90 s
  (`DesktopUpdatePoll.ts`, backoff cap 15 min, 60 s timeout per check) and downloads a newer
  shell **in the background immediately**; AppImage: staged in `.fluxer-update-*` next to the
  installed file, sha256-verified, `chmod 755` (`AppImageUpdate.ts`; refuses when the
  directory is not writable: `directory-not-writable` → manual prompt); stale staging dirs
  are swept at start.
- **Apply.** Clicking the button installs and restarts (`ShellSelfUpdate.runShellSelfUpdate`;
  AppImage: `renameSync(staged, installedPath)` then relaunch). Left alone, the AppImage is
  swapped **on quit** (`will-quit`) and Velopack applies on next start. "Disable automatic
  updates" (Advanced → desktop controls, `AdvancedDesktopControls.tsx`
  `AutomaticUpdatesControl`, parity id `advanced-automatic-updates`) stops the automatic
  install; the button still offers updates.
- **Renderer.** `fluxer_app/src/features/channel/components/channel_header_components/UpdaterIcon.tsx`,
  in the channel header's right-hand toolbar just before the staff-tools and inbox buttons
  (`ChannelHeader.tsx:1152`, hidden on mobile). Affordances: `desktop` (ready/available:
  `DownloadSimpleIcon` when the shell is replaced, else `ArrowClockwiseIcon`, tooltip "Update
  available"), `updating` (`ArrowClockwiseIcon` spinning 1 s linear, button disabled,
  `aria-busy`, tooltip "Updating…"; reduced motion: no spin, opacity 0.6), `manual`
  (`DownloadSimpleIcon`, "Update available", opens the downloads modal). Icon 24 px (1.5rem),
  `weight="bold"`, colour `--channel-header-update-icon-color` = `#22c55e`
  (`ChannelHeader.module.css:9`; `#fff` in the voice call header, `VoiceCallView.module.css:1006`),
  tooltip below. Failures open a dialog ("Couldn't check for updates", "Couldn't download the
  desktop update", `features/updater/commands/UpdaterModalCommands.tsx`, which also has "Desktop
  app is up to date / Installed version: {currentVersion}", "Development build … cannot update
  itself", "Update now" / "Later"). The version is shown in the settings sidebar footer
  (`features/app/components/dialogs/components/ClientInfo.tsx`: "{desktopChannel} Desktop
  {desktopVersion}", click to copy). "Check for updates" lives in the tray and app menus.

## 3. Release side

### 3.1 Where versions come from

`ci.yaml`'s `release` job dispatches `release.yaml` for every green push to `main`, `textchat`,
`camera`, `shell`, `parity` with version `YYYY.MMDD.<ci run number>`, `prerelease=true` except
on `main`, `branch=<branch>`. A hand dispatch picks its own version and `prerelease`. Each run
publishes the immutable release `native-<version>`; a CI-started run also moves the rolling
`nightly` release (deleted and recreated, fixed asset names, for humans).

Today the binary does not know its release version (`CARGO_PKG_VERSION` is `0.1.0`;
`xtask package --version` only names the file). Text chat 70 makes `xtask package` pass
`FLUXER_RELEASE_VERSION=<version>` and `FLUXER_RELEASE_CHANNEL=<nightly|stable>` to the release
build (new flag `--channel`, default `nightly`), and `apps/fluxer/build.rs` bakes them (empty
when unset). *(changed 2026-11-13, decision 1)* `release.yaml` **always** passes `nightly`:
`prerelease` only decides how the Forgejo release is labelled, never a channel. Promoting a
release to stable does not rebuild it (the promoted bytes are exactly the ones nightly users ran),
so a promoted binary still names `nightly` as its *default* channel; a user who wants stable picks
it once in Advanced → Updates (persisted, §4.1). The `--channel stable` flag stays for a possible
future dedicated stable build; nothing uses it today.
`debug_info::RELEASE: Option<(&str, &str)>`. A binary without a release version is a
**development build**: the updater is disabled (§4.6).

### 3.2 The manifest (`schema` 1)

One JSON document per release, attached to `native-<version>` as `latest.json` and copied to the
channel feeds (§3.3):

```json
{
  "schema": 1,
  "channel": "nightly",
  "version": "2026.1113.412",
  "commit": "5817ae6c0d…(40 hex)",
  "branch": "textchat",
  "published_at": "2026-11-13T18:02:11Z",
  "notes_url": "https://git.forked.io/charles/fluxer-native/releases/tag/native-2026.1113.412",
  "minimum_version": null,
  "assets": {
    "linux-x86_64": {
      "name": "Fluxer-Native-2026.1113.412-linux-x86_64.AppImage",
      "url": "https://git.forked.io/charles/fluxer-native/releases/download/native-2026.1113.412/Fluxer-Native-2026.1113.412-linux-x86_64.AppImage",
      "sha256": "…64 lowercase hex…",
      "size": 187654321,
      "kind": "appimage"
    },
    "windows-x86_64": {
      "name": "Flaxative-2026.1113.412-win-x64-Setup.exe",
      "url": "https://git.forked.io/…/native-2026.1113.412/Flaxative-2026.1113.412-win-x64-Setup.exe",
      "sha256": "…",
      "size": 98765432,
      "kind": "velopack",
      "velopack": {
        "version": "2026.1113.412",
        "package": { "name": "Flaxative-2026.1113.412-full.nupkg", "sha256": "…", "size": 97654321 }
      }
    }
  }
}
```

Rules (enforced by `fluxer_proto::update::parse_manifest`, Text chat 69):

- `schema` must be `1`; a higher schema → `ManifestError::UnsupportedSchema(n)`: the client logs
  it and shows nothing (a future client format never breaks an old client; the release workflow
  keeps writing a schema-1 manifest as long as old clients exist, adding fields instead).
  Unknown fields are ignored; unknown `assets` keys are ignored; an unknown `kind` makes that
  one asset unusable (`AssetKind::Unknown(String)` → manual download), never an error.
- `version`: `^\d{4}\.\d{4}\.\d+$` (§4.3). `commit`: 7–40 hex. `published_at`: RFC 3339.
  `channel`: `nightly` | `stable` (and must equal the feed it was read from).
- `sha256`: 64 hex (lowercased); `size`: 1 B ≤ size ≤ 1 GiB. `name`: `[A-Za-z0-9._+-]{1,128}`,
  no leading dot (it becomes the staging file name — the only use of the name).
- `url`: absolute; same **origin** as the feed URL it came from (as the original's
  `resolveUpdateFeedFileUrl`); `https` only, except `http` on a loopback host (devserver).
- `notes_url`: optional; same origin; opened in the browser by "What's new" / manual installs.
- `minimum_version`: optional. A client **older** than it does not auto-apply this release; it
  gets the manual path ("This update must be installed by hand", opens `notes_url`). Reserved
  for format breaks; `null` today.
- Asset URLs point at the immutable `native-<version>` release, never at the moving `nightly`
  copies, so a download is not broken when the nightly release is recreated mid-download.

Platform keys: `linux-x86_64`, `windows-x86_64` (`aarch64` reserved). Kinds: `appimage`,
`exe` (the lone portable exe Windows ships until Text chat 63), `velopack` (the Windows Velopack
`Setup.exe` from Text chat 63 on; *changed 2026-11-13, decision 3*), `zip` (kept parseable, no
longer produced). For `velopack` the asset is the installer — what a manual install or the
one-time switch from the portable exe downloads — and the extra object `velopack` records the
Velopack package version (`ReleaseVersion::velopack_version`, §3.5) and the full `.nupkg`'s
name, SHA-256 and size. The client ignores that object (unknown fields are ignored); the feed
scripts use it to cross-check Velopack's own `releases.<channel>.json` before publishing it
(§3.3). In-place Windows updates never download the Setup.exe: they go through Velopack (§5.3).

**Who writes it.** `cargo xtask package` writes, next to the package, `dist/<package>.asset.json`
= `{ "platform", "kind", "name", "sha256", "size" }` (plus the `velopack` object for kind
`velopack`) — it knows the target and the kind, so no
step parses a file name. The Linux and Windows jobs hand that one-line JSON to `publish` as a job
output (as they hand `sums` today). `publish` builds the manifest with
`jq -n -f tools/release/manifest.jq` (inputs: the two fragments, version, channel, commit,
branch, server URL, repo, time) — jq is already installed there — and attaches it to the draft
as `latest.json` before publishing it. Text chat 62 and 63 change names and kinds inside
`xtask package` only; the manifest follows without any workflow edit beyond theirs. The Windows
job also attaches Velopack's output to `native-<version>`: the Setup.exe, the full `.nupkg` and
`releases.nightly.json` (every build is packed with Velopack channel `nightly`, §3.1).

### 3.3 Channel feeds: one fixed release `update-feed`

The client reads exactly one URL per channel:

```text
https://git.forked.io/charles/fluxer-native/releases/download/update-feed/nightly.json
https://git.forked.io/charles/fluxer-native/releases/download/update-feed/stable.json
```

*(changed 2026-11-13, decision 3)* The same release is also the Velopack feed of the Windows
installs (`HttpSource` base = the `update-feed` download URL, `ExplicitChannel` = the selected
channel). Its assets per channel:

| File | Read by |
|------|---------|
| `<channel>.json` | every client: the manifest (§3.2), version discovery and manual installs |
| `releases.<channel>.json` | Velopack `UpdateManager` on Windows installs (`<feed>/releases.<channel>.json?…`) |
| `<FileName>` from it (the full `.nupkg`) | Velopack's download (size + SHA-256 checked by Velopack) |

Both channels share the release; package file names carry the version, so they never collide,
and a promoted stable release references the very `.nupkg` its nightly run uploaded.
`FileName` entries must be plain names (no `/`, `:` or `..`): Velopack resolves them against the
feed base, so they stay on the feed's origin.

`update-feed` is a Forgejo release with a fixed tag, **never deleted or moved** (title "Update
feed (not a release)", prerelease, body says what it is), created on first use. Why not
`releases/download/nightly/latest.json`: the `nightly` release is deleted and recreated on
every build (its tag must move to the new commit), so its assets 404 for a minute each time,
and every client polling during that minute sees an error. The feed release only swaps one
small file, as the fork's `desktop-latest` does. (Forgejo API alternative —
`/api/v1/repos/…/releases/latest` — was rejected: it cannot express two channels, needs JSON
parsing of a Forgejo-specific shape, and "latest" includes prereleases inconsistently across
Forgejo versions.)

`tools/release/feed-swap.sh <channel> <manifest>` (run by `publish` after the release is
published):

1. Find or create the `update-feed` release (`GET /releases/tags/update-feed`, else `POST`
   with `tag_name: update-feed`, `target_commitish` = the default branch, `prerelease: true`).
2. Download the current `<channel>.json` if any; if its `version` is **newer than or equal to**
   the new one (compared with `manifest.jq`'s `version_key`), stop: out-of-order runs (run 119
   finishing after run 120) never move a feed backwards.
3. *(added 2026-11-13, decision 3)* When the manifest has a `velopack` Windows asset and a
   Velopack feed file is given (`--velopack <releases.json> <dir holding the .nupkg>`): check
   that the feed file lists exactly one `Full` asset whose `Version`, `FileName`, `SHA256` and
   `Size` equal the manifest's `velopack` object and whose `FileName` is a plain name; upload the
   `.nupkg` first (skipped when an asset of that name and size is already there), then swap
   `releases.<channel>.json` the same way as step 4. Order matters: a Velopack feed never lists a
   package that is not uploaded yet (as the fork's `publish-update-feed.py`).
4. Upload the manifest as `<channel>.json.next`, delete the old `<channel>.json` asset, rename
   `.next` → `<channel>.json` (`PATCH /releases/{id}/assets/{asset_id}` `{"name": …}`). The gap
   between delete and rename is one API call; clients treat 404 as "nothing published", silently
   (§4.4). A failure after an upload leaves `.next` behind; the next run deletes any stale
   `.next` first.
5. Prune: delete every `.nupkg` in `update-feed` that neither `releases.nightly.json` nor
   `releases.stable.json` references (so the release holds at most two packages).
6. `FEED_DRY_RUN=<dir>` swaps against a local directory instead of the API (for the xtask test);
   `FEED_FORCE=1` skips step 2's "never backwards" check (used only by `promote-stable` with
   `force`).

Which feeds a run moves *(changed 2026-11-13, decision 1)*:

| Run | `nightly` | `stable` |
|-----|-----------|----------|
| CI-started run (any branch, `main` included, prerelease or not) | yes (if newer) | **never** |
| Hand-dispatched `release.yaml` | no | no |
| Hand-dispatched `promote-stable` with a version | no | yes (if newer, or `force`) |

"Moves a channel" means both its manifest and, when present, its Velopack feed file.

### 3.4 Producing `stable` *(rewritten 2026-11-13, decision 1)*

Stable is a **label on an existing release**, applied by hand. `.forgejo/workflows/promote-stable.yaml`
(`workflow_dispatch` only, inputs `version` (`YYYY.MMDD.N`, required) and `force` (`"false"`
default)) runs on the Linux runner:

1. Check the version format; `GET /releases/tags/native-<version>`; refuse a draft or a missing
   release, and refuse a release without `latest.json`.
2. Download its `latest.json`, set `.channel = "stable"` with jq (nothing else changes: the asset
   URLs keep pointing at the immutable `native-<version>` release), and validate the result
   with `cargo xtask check-manifest <file> --channel stable` (Text chat 69's `parse_manifest`).
3. When the manifest has a `velopack` Windows asset: download the release's
   `releases.nightly.json` and the `.nupkg` it names into a temp dir, as the feed file for the
   stable channel (the content is channel-independent; the client selects the channel with
   `ExplicitChannel`).
4. `feed-swap.sh stable <manifest> [--velopack …]`, with `FEED_FORCE=1` only when `force` is
   `"true"`. Without `force`, a stable feed that already serves the same or a newer version is
   left alone and the run fails with "stable already serves <v>; dispatch with force=true to
   move it back".
5. Edit the release's body to add a line "Promoted to stable on <date>" (never its assets or tag).

Nothing in `ci.yaml` or `release.yaml` writes `stable.json` or `releases.stable.json`, and the
xtask test `no_ci_workflow_writes_the_stable_feed` scans both files to keep it that way.
Rolling stable back to an older release is `promote-stable` with `force=true`; clients do not
downgrade (§4.3), so it only stops further stable users from getting the bad version.

Until a first stable release exists, `stable.json` 404s; the settings show the channel select
with "Stable (no release yet)" disabled (§6.2).

### 3.5 Version ordering on the server

`manifest.jq` defines `version_key: split(".") | map(tonumber)` and the swap compares arrays.
The same ordering as the client's `ReleaseVersion` (§4.3). The CI run number grows across all
branches (one `ci.yaml` counter), so nightlies from different branches order by build time
within a day. A hand dispatch should use N above the day's CI numbers (documented in
`release.yaml`'s header) or it will not move nightly — by design.

*(added 2026-11-13, decision 3)* Velopack needs SemVer 2 versions, which forbid leading zeros
(`2026.0105.412` is invalid). Velopack's package version is therefore
`ReleaseVersion::velopack_version()` = `<year>.<mmdd as a number>.<n>` (`2026.105.412`,
`2026.1113.412`), as the fork already does with its CalVer. The mapping is order-preserving
(`mmdd` is a number either way) and reversible (`ReleaseVersion::from_velopack_version`, which
re-pads `mmdd` to four digits). Everything outside Velopack — tags, file names, manifests — keeps
the padded form.

### 3.6 Signature (optional, future)

Designed, not built in Text chat 69–74. A minisign (Ed25519) signature `<channel>.json.minisig`
next to each feed file, made **outside CI** by Charles with a key that never touches a runner
(`tools/release/sign-feed.sh`, which downloads the current `stable.json`, signs it locally and
uploads the `.minisig`; trusted comment = `version`+`channel`). The public key is baked into the
binary (`FLUXER_UPDATE_PUBKEY` at build time). Client policy: with a baked key, `stable` **requires** a
valid signature whose trusted comment matches; `nightly` verifies when a signature exists and
ignores it otherwise (nightly cannot be signed offline at every push). Verification via the
`minisign-verify` crate (MIT, no deps) in `fluxer-platform::update`. What it protects against
beyond TLS + same-origin + sha256: a compromised CI token or Forgejo account publishing a
malicious stable feed. Interfaces already leave room: `VerifyPolicy { sha256_only | signed(key) }`
in Text chat 72; `Manifest` ignores unknown sibling files.

## 4. Client update core (`fluxer-core::update`, no I/O)

### 4.1 Settings

`LocalSettings.update: UpdateSettings` (TOML table `[update]`, persisted by Text chat 72):

- `channel: Option<Channel>` — `None` = the build's channel (`FLUXER_RELEASE_CHANNEL`, nightly
  for every build today). Parity row: new native-only entry `native-update-channel` (tab
  `advanced_settings`, label "Update channel").
- `automatic: bool` (default `true`) — shown as the switch **"Install updates automatically
  when quitting"** *(changed 2026-11-13, decision 2)*, the inverse of the original's "Disable
  automatic updates" (`advanced-automatic-updates`): on, a newer release downloads in the
  background and installs when the app quits; off, no background download and no install on
  quit; the button still appears when a newer version exists, and clicking it downloads, then
  restarts.

### 4.2 Status

```text
UpdateStatus
  Disabled(DisabledReason)            DevBuild | NoAssetForPlatform | Devserver (dry run, §7)
  Idle { last_checked_ms: Option<u64> }
  Checking { manual: bool }
  UpToDate { checked_ms: u64, latest: Option<ReleaseVersion> }
  Available { release: Box<OfferedRelease>, install: InstallMode }   automatic off, or manual
  Downloading { release, received: u64, total: u64, user_started: bool }
  Ready { release, install: InstallMode }                            staged + verified
  Applying { relaunch: bool }
  Failed { error: UpdateError, during: UpdatePhase, release: Option<Box<OfferedRelease>>, user_started: bool }
```

`InstallMode`: `Restart` (in-place swap + relaunch possible) | `Manual(ManualReason)`
(`ReadOnlyLocation`, `NotAnAppImage`, `PackageFormatChanged` (Windows: running a portable exe or
anything not installed by the Velopack Setup.exe — install once with the Setup.exe; *changed
2026-11-13, decision 3*), `BelowMinimumVersion`, `UnknownKind`). The runtime tells the core the install capability once at start
(`UpdateEvent::Started { build: BuildInfo, install: InstallCapability }`).

`OfferedRelease`: version, channel, commit, notes URL, the chosen `Asset`.

### 4.3 Versions

`ReleaseVersion { year: u16, mmdd: u16, n: u32 }`, parsed strictly from `YYYY.MMDD.N` (the
`MMDD` part as written by `date +%m%d`, so `0105` < `1113`), `Ord` derived in that field order.
Newer = strictly greater. Equal version with a different `commit` → not newer (warn once: two
releases cannot share a tag, so this only happens with a hand-edited feed). If the manifest's
`commit` starts with the build's `GIT_SHA` (12 hex) → up to date whatever the version says. A
development build (`0.0.0-dev+<sha>` or no `FLUXER_RELEASE_VERSION`) is never compared: the
updater is `Disabled(DevBuild)`. Switching channel never offers an older version: a nightly user
switching to stable stays on their build until stable passes it (the settings say so).

### 4.4 Checks

- First check 10 s after start (logged in or not: the login screen also shows nothing, but the
  status is ready for when the main screen appears), then every **2 h** (`CHECK_INTERVAL`), via
  `Effect::Schedule` with the store's own `TimerId`. *(changed 2026-11-16, #740)* The checks go
  on while an update downloads or waits (`Downloading`, `Ready`); only a check in flight or an
  install skips a turn. The original polls every ~90 s; the
  native client's builds come from CI runs that take 30+ minutes, so 2 h with a manual check is
  enough and spares the Forgejo host.
- Manual: "Check for updates" (settings) → `Checking { manual: true }`; result shown inline
  ("You're up to date — 2026.1113.412", "Couldn't check for updates").
- Failure backoff for background checks: 15 min, doubling to the 2 h interval. Background
  failures are logged (no URL query strings, no tokens: the feed is public, no auth header is
  ever sent) and **never shown**; the button stays as it was.
- Feed 404 (`NotPublished`) → `UpToDate { latest: None }` silently.
- A channel change triggers a check immediately (and cancels a running download of the other
  channel's release).

### 4.5 Download and apply rules

- New release found: `automatic && install == Restart` → `Effect::Update(Download)` in the
  background (`user_started: false`, no button until `Ready`, as the original). Otherwise
  `Available` (button visible).
- Button click on `Available` → download with `user_started: true` (spinning button with
  progress), and when `Ready` arrives, apply as if clicked on `Ready`.
- Click on `Ready`:
  - **in a voice call or streaming** (the voice connection state the status API already reads)
    → `confirm_restart` modal: "Restart to update?" / "You'll leave {channel} and come back to
    {product} {version}." / "Restart" / "Later". Never automatic.
  - else → `Applying { relaunch: true }` → `Effect::Update(Apply { relaunch: true })`; the
    runtime shuts down cleanly (same path as closing the window: leave voice, flush the
    settings) and then installs and relaunches.
- `Manual(_)` install: click → download to the user's Downloads folder (verified), then a modal
  "Flaxative {version} is downloaded" + the path + "Show in folder" + "What's new"; for
  `PackageFormatChanged`/`BelowMinimumVersion` the modal explains why.
- **Quit with `Ready` and `automatic`**: `Effect::Update(Apply { relaunch: false })` as part of
  shutdown (the original's install-on-quit; confirmed by Charles, decision 2). Never with
  `automatic` off. Linux: the AppImage swap (§5.2) runs after the clean shutdown, before the
  process exits. Windows: Velopack's `wait_exit_then_apply_updates(silent, restart = false)`
  starts Velopack's updater, which applies once the process has exited (§5.3). Quitting while a
  call is active needs no confirmation: the user is leaving anyway.
- Errors on a user-started action → `Failed { user_started: true }` → the button turns into the
  error affordance (§6.1) and the click opens the error modal ("Couldn't download the update" /
  detail / "Try again" / "Download manually" → `notes_url`). Errors on background work → back to
  the previous state + retry at the next check.
- Verification failure (sha256 or size) deletes the file; three consecutive verification
  failures for the same version stop automatic downloads of that version until the next
  version appears (a broken release is not re-downloaded every 2 h).

### 4.5.1 Always the newest release *(added 2026-11-16, #740; revised after the review of #744)*

Charles, 2026-11-16: "when downloading an update, sometimes there's an update right behind.
Can we make it always download the latest instead?" Nightlies are published several times a
day, so a downloaded update is often stale by the time it is installed. The rules:

- **One source of truth.** The store remembers the last verified in-place download
  (`UpdateState::staged`). `UpdateCommand::Apply { version, relaunch }` names the version the
  store chose; every installer installs exactly that version or fails (`ApplyFailed`), never
  "whatever download finished last". Installers record a download only when it finished and
  was not cancelled (the token is checked after the download, also after hashing, before the
  file is recorded). When the store settles on a new staged update it sends
  `UpdateCommand::Keep { version }`; only then does the installer forget and delete the others
  (`sweep_except` next to the AppImage). `Keep` is sent only between downloads. The staged
  update is dropped when the channel changes.
- **Checks go on while an update downloads or waits** (§4.4). A newer release found while an
  update waits downloads in the background (with `automatic` on, in place, not blocked); the
  staged update stays installable and the header button stays ("Update available"; the
  in-call confirmation names the newer version). Verified, the newer one becomes staged
  (`Keep`). If its download fails, the staged update is `Ready` again.
- **A running download is never replaced or cancelled for a newer release.** A newer manifest
  seen while one runs is remembered and the feed is checked again once it ends. A manifest
  not newer than it, or a missing one (`Ok(None)`, 404), changes nothing about the download or
  the staged update. A manifest *older* than the running download (the feed went back: a
  withdrawn release) marks it: when it finishes it is not staged, the store sends `Keep` with
  the staged update (or none), and every install path installs the staged update.
- **The button and the in-call "Restart"** turn the status `Applying` and check the feed again
  (one request, total limit `MANIFEST_TIMEOUT` = 10 s, as every manifest request). A newer
  release that installs in place and is not blocked is downloaded with the button's progress
  and installed as soon as it is verified. While it downloads, the button stays enabled: a
  click stops the download and installs the staged update ("Updating… 42% — click to install
  {version} now"). No newer release, a failed or timed-out check, a failed download or
  verification: the staged update is installed. A click on `Available` downloads, then goes
  through the same check.
- **Quitting** (`UpdateEvent::Quitting`) is short and bounded. Nothing staged (or `automatic`
  off and no install asked for): nothing happens and nothing is fetched. Otherwise the staged
  update is installed at once without a relaunch: no check and no new download at quit, the
  next run fetches anything newer. Only a newer release's download already running is waited
  for, at most until `QUIT_INSTALL_LIMIT` = 30 s after the quit began; then, or at once when
  the user insists (a second Ctrl-C, SIGTERM; `main`'s supervisor listens from before the
  first and hands its listener to the shutdown, so one that comes before the wait begins
  counts too, #1558), `UpdateEvent::QuitDeadline` stops it and installs the staged update. An install the
  user asked for (button or "Restart") that is still waiting when the window closes is
  carried out without relaunching. Every download the quit does not wait for (nothing staged,
  `automatic` off, a manual download) is cancelled at once, and the runtime cancels whatever
  still runs when it ends. After the wait (or, without one, at that point for a signal that
  came earlier in the shutdown, #1558), Ctrl-C or SIGTERM ends the process at once again,
  with the exit code a shell gives a process the signal killed: 130 for Ctrl-C, 143 for
  SIGTERM, 129 for SIGHUP (#754). `main` ends its tokio runtime with
  `shutdown_timeout(RUNTIME_SHUTDOWN_LIMIT)` (3 s) once the settings, cache writes and the
  install are done, so no blocking task (a Velopack download) can keep a closed app alive
  (#744 W1).
- **Local storage at the end of a run** (#754). The shutdown gives the storage worker (the
  settings, the cache, the voice rejoin state) `SHUTDOWN_TIMEOUT` = 5 s to finish what it
  was given (past that it logs "local storage is still busy; not waiting for it"), then
  closes it (`hand_over_storage`: a write in progress is waited for, no new one starts); `main`
  then ends the runtime within `RUNTIME_SHUTDOWN_LIMIT` (3 s). A write not done within those
  bounds (a very slow disk) is lost: every write replaces
  its file atomically, so the file keeps its previous content, never a half-written one, and
  the next run starts from it. The install and any relaunch come after the hand-over. A
  relaunch without an install releases the instance and update locks first, so the new
  process takes them at once. An install holds both through it and releases them right after
  (#1558): the relaunched process waits for this one to end anyway (`--relaunched-from`), and a
  launch started during the quit wait (told `busy`, waiting for the instance) takes over only
  once the new image is in place. Such a launch compares `$APPIMAGE`'s identity (device and
  inode) from before its wait with the one after: when the quitting client swapped in an
  update, it starts the new image with its own arguments and exits
  (`InstanceStart::Replaced`), instead of running the old version, which would download the
  same update again.
- **One process updates at a time.** Downloads to the staging place, the start-up sweep and
  installs first take `UpdateLock`, an exclusive lock on `.<app>-update.lock` in the
  installer's folder (next to the AppImage; Velopack: `<cache>/updates`), held until the
  process ends (the OS releases it on a crash too). A process that cannot take it gets
  `UpdateError::Busy`, which the store handles silently: no download, no install, no error.
  A click whose download gets `Busy` keeps its button ("Update available", clickable again);
  a background one settles quietly.
- **Never backwards**: a manifest not newer than the running build, the staged update or the
  running download never replaces them; a manual check while `Ready` returns to it, and a
  failed manual check's error, once dismissed, returns to it too. With `automatic` off, a newer
  release keeps the staged update shown (the button checks again and fetches the newer one).
  Every download is verified as before (§5.1, §5.3); "Check for updates" is unchanged.

### 4.6 When the updater is off

- Development build (no `FLUXER_RELEASE_VERSION`): `Disabled(DevBuild)`; settings say "This is a
  development build. It does not update itself." (the original's "Development build" text).
- `--devserver`: the runtime fakes `BuildInfo { version: 2026.0101.1, channel: nightly }`, points
  the feed at the devserver and turns `Apply` into a dry run (logs "would install …", stays
  `Ready`) — so the whole flow runs locally without touching the binary (§7).
- `FLUXER_UPDATE_FEED_BASE=<url>` (environment) overrides the feed base for testing a release
  build against a local feed; logged once at start.

### 4.7 Selectors (pure)

- `update_button(&App) -> Option<UpdateButtonModel { icon: UpdateIcon (Download | Spinning |
  Error), tooltip: String, enabled: bool, progress: Option<f32> }>` — `None` in `Disabled`,
  `Idle`, `Checking`, `UpToDate`, background `Downloading`, background `Failed`.
- `update_settings(&App) -> UpdateSettingsModel { version_line, channel, channel_options
  (with stable disabled + reason when unpublished), automatic, status_line, check_enabled }`.
- `client_info(&App) -> String` — "Nightly Flaxative 2026.1113.412 (5817ae6c0d1e)" for the
  settings footer, click to copy (the product word follows `fluxer_platform::APP_DISPLAY_NAME`
  once Text chat 62 lands; never a literal).

## 5. Platform (`fluxer-platform::update`)

### 5.1 Feed and download

- `UpdateHttp`: one `reqwest::Client` (user agent as `fluxer-api`'s, 15 s connect, 60 s read
  timeout), no cookies, no auth header ever; redirects followed only within the feed origin
  (Forgejo answers a release download with a 302 to `/attachments/<uuid>` on the same host).
- `fetch_manifest(feed: &Url) -> Result<Manifest, FeedError>` — body ≤ 256 KiB; 404 →
  `NotPublished`; parse with `fluxer_proto::update::parse_manifest(bytes, feed)`.
- `Downloader::download(asset, dir, progress) -> Result<StagedFile, DownloadError>`:
  `<dir>/<name>.part`, resume with `Range: bytes=<len>-` + `If-Range` (ETag or Last-Modified
  from the first response, kept in `<name>.part.meta`); `200` instead of `206` → restart from 0;
  never writes past `size`; progress callback at most 10 Hz; then a streaming SHA-256 of the
  whole file, compare, `fsync`, rename `.part` → `<name>`. `StagedFile { path, version }`.
  Errors: `Network`, `Http(u16)`, `TooLarge`, `SizeMismatch`, `Sha256Mismatch`, `NoSpace`,
  `ReadOnly`, `Io(String)` (no URL in any message).
- Staging dir: next to the install (same filesystem → atomic rename): Linux
  `<dir of $APPIMAGE>/.<app>-update-<version>/`; manual mode (both OSes): the Downloads folder
  (`directories::UserDirs::download_dir`, else the cache dir). `<app>` =
  `fluxer_platform::APP_NAME` (renamed by Text chat 62; never a literal).
  `sweep_leftovers(target)` at start removes Linux staging dirs of versions ≤ the running one.
  *(added 2026-11-16, #740, #744)* `sweep_except(target, keep)` removes every staging folder
  but `keep`'s; the AppImage installer runs it for `UpdateCommand::Keep` (§4.5.1), never
  while a download runs. `UpdateLock` (§4.5.1) guards downloads, the sweeps and installs.
  Windows installs never use this downloader for in-place updates: Velopack downloads into its
  own `packages` folder (§5.3). *(changed 2026-11-13, decision 3)*

### 5.2 Linux AppImage

- `InstallTarget::detect(env, current_exe)`: `APPIMAGE` set, an existing regular file, and
  `APPDIR` set with `current_exe` inside it → `AppImage { path }` (the AppImage runtime sets
  both; `packaging/linux/AppRun` does not need to report anything). Directory writable (probe:
  create and delete a file in it) → `Restart`, else `Manual(ReadOnlyLocation)`. Not an AppImage
  (`cargo run`, extracted image, a distro package) → `Manual(NotAnAppImage)`.
- Apply: `chmod 0755` the staged file (preserving the old file's owner-execute bits), `rename`
  it over `$APPIMAGE` (atomic; the running image stays mounted from the old inode), `fsync` the
  directory, then with `relaunch` spawn `$APPIMAGE` with the original arguments (minus
  update-internal ones) in a new session (`setsid`) with stdio detached, and exit. The old file
  is gone once the running instance unmounts it. Kind must be `appimage`, else
  `Manual(UnknownKind)`.

### 5.3 Windows: Velopack install *(rewritten 2026-11-13, decision 3)*

The self-made rename-on-exit helper, its journal and the zip unpacker of the first draft are
dropped. Windows ships only as a Velopack installer (Text chat 63) and updates through the
`velopack` crate.

**What the installer does** (`vpk pack` on the Windows runner, Text chat 63/70): per-user install
to `%LocalAppData%\<packId>\` (`current\` holds `flaxative.exe`, the FFmpeg DLLs and
`licenses\`; Velopack's `Update.exe` sits beside `current\`), a Start-menu shortcut (no desktop
shortcut by default — `--shortcuts StartMenu`), an entry under "Installed apps" that uninstalls
it, no administrator rights. `<packId>` = `fluxer_platform::APP_NAME` (`Flaxative` after Text
chat 62). User data (settings, cache, keyring) lives in the usual `directories` paths, outside
the install folder, so an uninstall or an update never touches it.

**Crate facts (checked 2026-11-13 on docs.rs, velopack 1.2.161):** licence **MIT**; Rust SDK
with `VelopackApp::build()…run()` (must run first in `main`; handles the installer's hook
arguments and may exit or restart the process; `set_auto_apply_on_startup(bool)`),
`UpdateManager::new(source, Option<UpdateOptions>, None)` (errors when the app is not
installed), `sources::HttpSource::new(base_url)` / `new_with_options` (any HTTP base URL, so the
Forgejo `update-feed` download URL works), `UpdateOptions { ExplicitChannel: Option<String>,
AllowVersionDowngrade: bool, MaximumDeltasBeforeFallback: i32 }`, `check_for_updates() ->
UpdateCheck`, `download_updates(&UpdateInfo, Option<Sender<i16>>)` (progress percent; deltas when
present, else the full package; checks size and hash), `get_update_pending_restart()`,
`apply_updates_and_restart[_with_args]`, `apply_updates_and_exit`,
`wait_exit_then_apply_updates(asset, silent, restart, args)` (recommended; waits up to 60 s for
the process to exit), `get_current_version() -> semver::Version`. Dependencies: `ureq` 3,
`zip` 8 (deflate), `sha1`/`sha2`, `semver`, `serde_json`, `xml`, `derivative`, `windows` 0.62 on
Windows. `vpk` (the .NET 8 CLI) is pinned to the same version as the crate.

**Client use** (`fluxer_platform::update::velopack`, Windows only; Text chat 72):

- At the very top of `main` (Text chat 74), before logging or settings:
  `VelopackApp::build().set_auto_apply_on_startup(false).run()` — updates are applied only by
  the paths below, so "install on quit" off really means off.
- `InstallTarget::detect` on Windows: `UpdateManager::new(HttpSource::new(feed_base), …)`
  succeeds → `Velopack` → `Restart`. It fails (a `cargo run` binary, an old portable exe, a
  copied folder) → `Manual(PackageFormatChanged)`: the manual path downloads the manifest's
  Setup.exe to Downloads and says "Run it once to install {product}; after that it updates
  itself". This is also the one-time switch for users of the portable nightly exe.
- `Download` (core command) on a Velopack target: build the manager with
  `ExplicitChannel = Some(<selected channel>)`, `AllowVersionDowngrade = false`,
  `check_for_updates()`; the offered `TargetFullRelease.Version` must equal the manifest
  version's `velopack_version()` (else `UpdateError::Download("the update feeds disagree")` and a
  retry at the next check — both files are swapped by one script, so this only spans a few
  seconds); `download_updates` with the progress channel mapped to `UpdateEvent::Progress`.
  Velopack verifies size and hash against `releases.<channel>.json`, which the feed scripts
  cross-checked against the manifest (§3.3 step 3).
- `Apply { relaunch: true }` (button): clean shutdown as for closing the window, then
  `wait_exit_then_apply_updates(asset, silent = true, restart = true, args)`, then exit.
  `Apply { relaunch: false }` (quit, decision 2): the same with `restart = false`. A pending
  package that was never applied (install on quit off, or the apply gave up) is found again with
  `get_update_pending_restart()` at the next start and offered as `Ready`.
- *(added 2026-11-16, #740, #744)* A newer release while a package waits: the client downloads it
  as any other (§4.5.1). Velopack itself (1.2.161, `UpdateManager::download_updates`) collects
  every `*.nupkg` and `*.partial` in its `packages` folder before downloading and deletes them
  only after the new package is verified and renamed into place; a failed download returns
  early and leaves the waiting package. `download_updates` holds Velopack's packages lock
  (non-blocking `try_get_exclusive_lock`) until it ends and cannot be stopped: a cancelled
  download returns at once and its result is dropped, and the next download first waits for
  the abandoned one to end. Because an abandoned download may still finish and delete the
  waiting package, `prepare` reads again what Velopack holds (`get_update_pending_restart`,
  on a blocking thread) and installs only the version the store named; otherwise the install
  fails (nothing wrong is installed). The wait for an abandoned download polls the new
  download's cancel token, so a cancel or a quit ends it at once (Velopack's own HTTP
  requests have no time limit). Velopack never swaps a waiting package by itself
  (`set_auto_apply_on_startup(false)`, no background checks of its own). Two known outcomes
  on Windows, both logged at INFO, neither installs a wrong version:
  - **After a withdrawal the first install can fail once.** `Keep` is a no-op for Velopack:
    when a withdrawn release C finishes, `download_updates` has already deleted the staged
    A's package, so `prepare(A)` finds C and fails ("the downloaded update is missing"); "Try
    again" downloads A again.
  - **A newer download finishing during the shutdown after the quit deadline means nothing is
    installed this run.** B, still downloading at the deadline, is abandoned; if it finishes
    in the seconds before the process exits, Velopack deletes A's package (and extracts B's
    `Update.exe`), so the install of A fails or `Update.exe` cannot find it. The next start
    finds B pending at once.

### 5.4 Velopack on Linux: not now *(rewritten 2026-11-13, decision 3)*

Linux keeps the AppImage and the own atomic swap of §5.2: it works for an AppImage anywhere the
user put it, needs no install step, and is what the fork's Linux path does too. Velopack can
also package Linux (an AppImage with its own updater); switching would replace §5.2 with the
same `UpdateManager` code as Windows and drop the Linux manifest asset in favour of
`releases.<channel>.json`. Noted as a future option, not planned.

## 6. UI (`fluxer-ui`)

### 6.1 Header button

In `screens/main/header.rs`, the right-hand tool row, **before** the inbox/member-list
buttons, as `ChannelHeader.tsx:1152` (hidden when `update_button` is `None`). 32 px tool
button, 24 px glyph (`IconName::DownloadSimple` / `IconName::ArrowClockwise`, both already in
`theme::icons`), colour `#22c55e` (`--channel-header-update-icon-color`; added to `cargo xtask
gen-theme`'s extraction from `ChannelHeader.module.css` if the generator does not pick it up,
else a token constant citing the line), `#fff` in the call view's header variant; transparent
background, hover as the other tool buttons; tooltip below.

| Model | Glyph | Tooltip | Click |
|-------|-------|---------|-------|
| Available / Ready (`Restart`) | DownloadSimple | "Update available" | download (if needed) and restart |
| Available / Ready (`Manual`) | DownloadSimple | "Update available" | manual modal |
| Downloading (user-started) | ArrowClockwise, spinning 1 s/turn (none with reduced motion: opacity 0.6) | "Updating… 42%" | disabled |
| Applying | ArrowClockwise spinning | "Updating…" | disabled |
| Failed (user-started) | DownloadSimple in `--status-danger` | "Update failed" | error modal |

(The percentage in the tooltip is the native addition Charles asked for; the original only says
"Updating…".)

### 6.2 Settings

- **Settings sidebar footer** (`ClientInfo.tsx` clone): "{Channel} {product} {version}" and the
  OS line, click copies the full build info (version, commit, channel, OS) and shows "Copied".
- **Advanced → "Updates"** section (where the original keeps `AutomaticUpdatesControl`):
  "Current version {version} ({channel})"; "Update channel" select — Nightly ("Every build
  that passes CI. Changes often and may break."), Stable ("Releases marked stable by hand.", disabled with
  "No stable release yet" while `stable.json` is unpublished); "Check for updates" button with
  the status line; switch **"Install updates automatically when quitting"** (on by default,
  `automatic`; helper text "Updates download in the background and install when you quit
  {product}. Off: they download and install only when you click the update button.";
  *changed 2026-11-13, decision 2*) — the original's "Disable automatic updates", inverted; no
  restart needed in the native client: the switch takes effect at once, so the original's
  confirmation modal is dropped — noted in the parity row. Development build: the section shows only the
  development-build text.
- Modals: restart-in-call confirmation, error, manual download (texts from
  `UpdaterModalCommands.tsx` where they exist; for `PackageFormatChanged` on Windows: "Run the
  installer once" with "Show in folder").

## 7. Tests (no network, no GPU)

- `fluxer-proto`: fixtures in `fixtures/update/` — valid nightly/stable, future fields, schema 2,
  bad sha, foreign origin, http non-loopback, unknown kind, missing platform, bad version, huge
  size; version ordering table + proptest (`parse(display(v)) == v`, order matches tuple order).
- `xtask`: fragment written by `package` (fake binary), `manifest.jq` output parsed by
  `fluxer_proto::update::parse_manifest`, `feed-swap.sh` in dry-run against temp dirs (newer
  moves, older/equal skipped, stale `.next` removed, Velopack package before its feed file,
  mismatching Velopack feed refused, unreferenced packages pruned, `FEED_FORCE`), the `vpk pack`
  argument list and the check of Velopack's output on generated metadata (`releases.nightly.json`
  + fake `.nupkg`), the Velopack version mapping, no CI workflow writing the stable feed. On the
  Windows runner only (`FLUXER_VPK_TESTS=1`): a real `vpk pack` of a tiny app folder, checked by
  the same code, and a silent install/uninstall of the release's Setup.exe in `release.yaml`.
- `fluxer-core`: the state machine table (every transition), voice-call confirmation, quit
  apply only when automatic, backoff, channel switch, dev build disabled, selectors; the
  §4.5.1 transitions (pending A and B published → pending B; install with B published → B
  downloaded then installed, or stopped by the user → A; the check or B's download fails →
  A installed; older or missing manifests ignored, also while B downloads; a withdrawn B never
  installed; a running download never replaced; quit installs A at once, waits only for a
  running download, then the deadline installs A; `Busy` silent).
- `fluxer-platform`: `wiremock` feed (200/404/oversize/redirect off-origin), resume with 206,
  `If-Range` mismatch → restart, 200-instead-of-206 → restart, sha/size mismatch deletes,
  AppImage detect/apply in a temp dir (fake `$APPIMAGE`, read-only dir via permissions),
  sweep; Velopack: the version-agreement rule and option building as pure functions on both
  OSes; `detect` of a non-installed exe → `Manual(PackageFormatChanged)` on the Windows runner
  (no install, no network).
- `fluxer-devserver`: `/_update/feed/{channel}.json` and `/_update/assets/{name}` (Range
  support), scenarios `newer` (default), `newest` (a release after `newer`'s, #740), `same`,
  `bad-sha`, `malformed`, `none`.
- `apps/fluxer`: devserver end to end — check → background download → Ready → dry-run apply;
  manual check; channel switch; install on quit with a fake installer that keeps the
  installers' contract (by version, cancel honoured); a second version published while the
  first is ready replaces it and the button installs it; quit with a newer release published
  (no check, no download, quick); quit with a newer download running (installed, or the
  first after the limit or a second signal); a withdrawn release; two runtimes on one lock;
  a cancelled real download finishing late; the AppImage installer refusing a version it
  does not hold.
- `fluxer-ui`: button models and screenshot tests (`update_button_available`,
  `update_button_downloading`, `settings_updates_section`).

## 8. Security notes

TLS (rustls, as the rest of the client) + same-origin asset URLs + mandatory SHA-256 and size
from the manifest; nothing is executed or swapped in before verification; staging names come
only from the sanitised `name`; on Windows, Velopack verifies the package against
`releases.<channel>.json` from the same origin, and the feed scripts publish that file only when
it matches the manifest's recorded `.nupkg` SHA-256 and size; Velopack's `FileName`s are plain
names, so downloads stay on the feed origin; the Setup.exe is unsigned (as the fork's), so
SmartScreen warns on first install — code signing is a separate future decision; no token or auth header goes to the feed; the feed URL is
compiled in (overridable only through the environment). Residual risk (accepted for nightly):
whoever controls Charles's Forgejo or CI token can ship a build — §3.6 closes that for stable.

## 9. Parity

- `advanced-automatic-updates` → `done` (Text chat 74), note: "native: shown inverted as
  'Install updates automatically when quitting' (on by default); takes effect at once, no
  restart prompt".
- New native row `native-update-channel` (tab `advanced_settings`, owner 6) → `done`.
- Tray/app-menu "Check for updates": the native client has no tray yet (shell sub-project);
  the settings button covers it, noted in the shell parity list.

## 10. Soft points with other tasks

- **Text chat 62 (rename)** changes package names, `APP_NAME`, the binary name and the
  `nightly` asset names. The updater reads names from the manifest and `APP_NAME` from
  `fluxer-platform`, so neither waits for the other. Whichever merges second resolves textual
  conflicts in `release.yaml`/`xtask/src/package.rs` by keeping both changes. First update
  across the rename: Linux keeps the user's AppImage path (the file is replaced in place, so a
  user's `~/Applications/Fluxer-Native.AppImage` keeps its name — fine); Windows users of the
  pre-installer portable exe switch once to the Setup.exe (§5.3); the folder/keyring migration of 62 runs on the first start of the
  new binary as for any other start.
- **Text chat 63 (Windows installer)** *(changed 2026-11-13, decision 3)* turns the Windows
  package into the Velopack Setup.exe (`kind: velopack`) and attaches the `.nupkg` and
  `releases.nightly.json`. Text chat 70 now **depends on** 63 (its feed swap publishes Velopack's
  files); 72–74 do not (they only read the manifest and talk to Velopack at run time).
- **Nightly release body / asset names** stay as they are (humans use them); the updater does not
  read them.

## 11. Open questions for Charles

1. ~~`stable` = green pushes to `main`, or a dedicated `stable` branch?~~ Answered 2026-11-13
   (decision 1): neither — a release promoted by hand with `promote-stable` (§3.4).
2. ~~Install on quit when automatic updates are on — keep?~~ Answered 2026-11-13 (decision 2):
   yes, on by default.
3. ~~The exe→zip switch as a one-time manual step?~~ Answered 2026-11-13 (decision 3): no zip;
   Windows becomes a Velopack installer (§5.3). The switch from the portable exe to the
   installer is the one-time manual step.
4. Signatures (§3.6): when stable starts, or never? Until this is answered the client checks
   SHA-256 only (`VerifyPolicy::Sha256Only`), which does not protect against whoever can publish
   the feed. Needed before any verification code is worth adding: who holds the key and its
   backup, how a lost or leaked key is replaced (one baked key, or two), and the order of the
   rollout: the `stable` feed must be signed before a build that requires the signature ships,
   or that build can no longer update.
5. (new) Code-signing the Setup.exe (SmartScreen warns on an unsigned installer, as for the
   fork's), and whether stable installers should default to the stable channel (that needs a
   separate `--channel stable` build at promotion time instead of re-publishing the nightly
   bytes, §3.1).

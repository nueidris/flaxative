#!/usr/bin/env bash
# Promote an existing release to the stable update channel (auto-update spec §3.4, decision 1):
#
#   tools/release/promote-stable.sh <YYYY.MMDD.N> [--force]
#
#   1. Check the version; find the published release native-<version>: refuse a missing one, a
#      draft and one without latest.json.
#   2. Download its latest.json, set `.channel = "stable"` (nothing else changes: the asset URLs
#      keep pointing at native-<version>) and check the result with the client's own parser,
#      `cargo xtask check-manifest <file> --channel stable --feed-base <update-feed URL>`.
#   3. When the manifest has a `velopack` asset: download the release's releases.nightly.json and
#      the full .nupkg it lists (Velopack's feed content is channel-independent); both must be on
#      the release, or the run stops before any feed changes.
#   4. tools/release/feed-swap.sh stable <manifest> [--velopack <feed file> <dir>]: it moves
#      stable.json and releases.stable.json, uploads the package first and prunes packages no
#      feed lists. Without --force, a stable feed that already serves the same or a newer version
#      fails the run ("stable already serves <v>; dispatch with force=true to move it back");
#      --force (FEED_FORCE=1) moves it anyway, back included. Clients never downgrade (§4.3), so
#      moving stable back only stops further installs of a bad stable.
#   5. Append "Promoted to stable on <UTC date>." to the release's body (PATCH, body only; never
#      its assets or tag). This runs after the swap: if it fails, the promotion is done (stable
#      already serves <version>) and only the note is missing. The run fails with a message that
#      says so; add the line to the body by hand. Do not rerun: without --force the rerun refuses
#      ("stable already serves <version>"), and with it the feed is swapped a second time.
#
# The nightly feed is never touched. Only .forgejo/workflows/promote-stable.yaml runs this,
# dispatched by hand; no CI run does.
#
# PROMOTE_DRY_RUN=<dir> reads the release from <dir>/native-<version>/ (every plain file is an
# asset, `.draft` marks a draft, `.body` is the body) and swaps the feed in <dir>/update-feed/
# with feed-swap.sh's FEED_DRY_RUN (the xtask tests; to try a promotion by hand). Otherwise the
# Forgejo API of GITHUB_SERVER_URL / GITHUB_REPOSITORY is used with the token in GITHUB_TOKEN,
# which is only ever handed to curl in a header file and never printed.
#
# XTASK_BIN=<path> runs that xtask binary for check-manifest instead of `cargo xtask` (the
# workflow builds it once; the tests pass their own). Needs bash, coreutils, jq and curl.

set -euo pipefail

die() {
  echo "promote-stable: $*" >&2
  exit 1
}
log() { echo "promote-stable: $*"; }
usage() {
  echo "usage: promote-stable.sh <YYYY.MMDD.N> [--force]" >&2
  exit 2
}

# This fork does not have an approved release channel. Stop before dependency checks,
# temporary files, token handling or any command that might contact a server.
[ -n "${PROMOTE_DRY_RUN:-}" ] || die "real runs are off: Aurora has no approved release channel"

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
command -v jq >/dev/null 2>&1 || die "jq is required"

[ $# -ge 1 ] && [ $# -le 2 ] || usage
version=$1
force=0
if [ $# -eq 2 ]; then
  [ "$2" = --force ] || usage
  force=1
fi
# Also what makes $version safe in file names, URLs and messages below.
printf '%s' "$version" | grep -Eqx '[0-9]{4}\.[0-9]{4}\.[0-9]+' ||
  die "the version must be YYYY.MMDD.N (e.g. 2026.1113.412), got: $version"
tag="native-$version"

for var in GITHUB_SERVER_URL GITHUB_REPOSITORY; do
  [ -n "${!var:-}" ] || die "$var must be set"
done
repo=${GITHUB_REPOSITORY#/}
repo=${repo%/}

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# ---- The release: a directory (PROMOTE_DRY_RUN) or the Forgejo API -----------------------------

if [ -n "${PROMOTE_DRY_RUN:-}" ]; then
  release_dir="$PROMOTE_DRY_RUN/$tag"
  feed_env=(FEED_DRY_RUN="$PROMOTE_DRY_RUN/update-feed")
  server=${GITHUB_SERVER_URL%/}
  load_release() {
    [ -d "$release_dir" ] || die "there is no release $tag"
    [ ! -e "$release_dir/.draft" ] || die "$tag is a draft; publish it first"
  }
  has_asset() { [ -f "$release_dir/$1" ]; }
  fetch_asset() { cp "$release_dir/$1" "$2"; }
  release_body() { cat "$release_dir/.body" 2>/dev/null || true; }
  set_release_body() { printf '%s\n' "$1" >"$release_dir/.body"; }
else
  # `:+set`, so that not even a `bash -x` trace of this test shows the token.
  [ -n "${GITHUB_TOKEN:+set}" ] || die "GITHUB_TOKEN must be set (or PROMOTE_DRY_RUN=<dir> for a dry run)"
  feed_env=()
  api_server=${GITHUB_SERVER_URL%/}
  api="$api_server/api/v1/repos/$repo"
  # The token goes into a header file curl reads, never onto a command line or into the log
  # (not even under `bash -x`).
  auth="$tmp/auth"
  case $- in *x*) traced=1 ;; *) traced=0 ;; esac
  { set +x; } 2>/dev/null
  (umask 077 && printf 'Authorization: token %s\n' "$GITHUB_TOKEN" >"$auth")
  if [ "$traced" = 1 ]; then set -x; fi
  call() { curl -fsS -H "@$auth" "$@"; }
  load_release() {
    local code
    code=$(curl -sS -o "$tmp/release.json" -w '%{http_code}' -H "@$auth" "$api/releases/tags/$tag") ||
      die "GET releases/tags/$tag failed"
    case "$code" in
      200) ;;
      404) die "there is no release $tag (a draft has no tag yet: publish it first)" ;;
      *) die "GET releases/tags/$tag: HTTP $code" ;;
    esac
    [ "$(jq -r '.draft' "$tmp/release.json")" != true ] || die "$tag is a draft; publish it first"
    release_id=$(jq -r '.id' "$tmp/release.json")
    case "$release_id" in '' | *[!0-9]*) die "the release $tag has no id" ;; esac
  }
  has_asset() { jq -e --arg name "$1" 'any(.assets[]?; .name == $name)' "$tmp/release.json" >/dev/null; }
  fetch_asset() {
    local uuid
    uuid=$(jq -r --arg name "$1" '[.assets[]? | select(.name == $name) | .uuid] | first // empty' "$tmp/release.json")
    [ -n "$uuid" ] || die "$tag has no asset $1"
    # Served under /attachments/<uuid> on the runner's own server URL.
    call -L -o "$2" "$api_server/attachments/$uuid"
  }
  release_body() { jq -r '.body // ""' "$tmp/release.json"; }
  set_release_body() {
    call -X PATCH -H 'Content-Type: application/json' -d "$(jq -n --arg body "$1" '{body: $body}')" \
      "$api/releases/$release_id" >/dev/null
  }
  # The public server the clients reach (the repository's html_url), as release.yaml's manifest
  # uses; GITHUB_SERVER_URL may be the runner's internal address.
  html=$(call "$api" | jq -r '.html_url // empty') || die "GET the repository failed"
  server="${html%/"$repo"}"
  if [ -z "$html" ] || [ "$server" = "$html" ]; then server=$api_server; fi
fi
feed_base="$server/$repo/releases/download/update-feed"

# ---- 1. the release ----------------------------------------------------------------------------
load_release
has_asset latest.json || die "$tag has no latest.json (released before the update manifest existed); pick a newer release"

# ---- 2. the stable manifest --------------------------------------------------------------------
fetch_asset latest.json "$tmp/latest.json"
jq -e --arg version "$version" 'type == "object" and .version == $version' "$tmp/latest.json" >/dev/null 2>&1 ||
  die "$tag's latest.json is not a manifest of version $version"
manifest="$tmp/stable.json"
jq -c '.channel = "stable"' "$tmp/latest.json" >"$manifest"
if [ -n "${XTASK_BIN:-}" ]; then
  xtask=("$XTASK_BIN")
else
  xtask=(cargo xtask)
fi
checked=$("${xtask[@]}" check-manifest "$manifest" --channel stable --feed-base "$feed_base") ||
  die "check-manifest refuses $tag's manifest as the stable feed; nothing was changed"
[ "$checked" = "$version" ] || die "check-manifest read version $checked, not $version"
log "$tag's manifest is valid as the stable feed"

# ---- 3. the Velopack feed file and package -----------------------------------------------------
velopack_args=()
if jq -e 'any(.assets[]; .kind == "velopack")' "$manifest" >/dev/null; then
  mkdir "$tmp/velopack"
  has_asset releases.nightly.json || die "$tag has no releases.nightly.json; nothing was changed"
  fetch_asset releases.nightly.json "$tmp/velopack/releases.nightly.json"
  package=$(jq -r '[.Assets[]? | select(.Type == "Full") | .FileName] | if length == 1 then .[0] else empty end' \
    "$tmp/velopack/releases.nightly.json" 2>/dev/null || true)
  printf '%s' "$package" | grep -Eqx '[A-Za-z0-9_+-][A-Za-z0-9._+-]*\.nupkg' ||
    die "$tag's releases.nightly.json does not list one plain Full package; nothing was changed"
  has_asset "$package" || die "$tag has no $package (listed by its releases.nightly.json); nothing was changed"
  fetch_asset "$package" "$tmp/velopack/$package"
  velopack_args=(--velopack "$tmp/velopack/releases.nightly.json" "$tmp/velopack")
fi

# ---- 4. the stable feed ------------------------------------------------------------------------
if [ "$force" = 1 ]; then
  swap_env=(FEED_FORCE=1)
  log "force: stable moves to $version even if it serves the same or a newer version (FEED_FORCE=1)"
else
  swap_env=(FEED_REQUIRE_NEWER=1)
fi
set +e
env -u FEED_DRY_RUN -u FEED_FORCE -u FEED_REQUIRE_NEWER "${feed_env[@]}" "${swap_env[@]}" \
  bash "$here/feed-swap.sh" stable "$manifest" "${velopack_args[@]}" 2>"$tmp/swap.err"
status=$?
set -e
cat "$tmp/swap.err" >&2
if [ "$status" = 3 ]; then
  served=$(sed -n 's/^feed-swap: stable already serves \([0-9.]*\) .*/\1/p' "$tmp/swap.err" | head -1)
  die "stable already serves ${served:-a version not older than $version}; dispatch with force=true to move it back"
fi
[ "$status" = 0 ] || die "feed-swap.sh failed (exit $status)"

# ---- 5. the release body -----------------------------------------------------------------------
line="Promoted to stable on $(date -u +%Y-%m-%d)."
body=$(release_body)
if [ -n "$body" ]; then body="$body"$'\n\n'"$line"; else body=$line; fi
set_release_body "$body" ||
  die "stable now serves $version, but adding \"$line\" to $tag's body failed; add the line by hand (do not rerun: the promotion is done, and a rerun without force refuses because stable already serves $version)"
log "$tag: $line"

#!/usr/bin/env bash
# Move one channel feed of the fixed Forgejo release `update-feed` (or FEED_RELEASE, below) to a new manifest
# (auto-update spec §3.3):
#
#   tools/release/feed-swap.sh <nightly|stable> <manifest.json> [--velopack <releases.json> <package dir>]
#
#   1. Find the release `update-feed`, or create it (prerelease, on the default branch).
#   2. Stop, changing nothing, when <channel>.json already serves the same or a newer version
#      (`version_key` of manifest.jq), so an out-of-order run never moves a feed backwards. This
#      exits 0 ("left alone"), or 3 with FEED_REQUIRE_NEWER=1 (promote-stable.yaml, Text chat 75,
#      which must fail then). FEED_FORCE=1 skips this check (promote-stable.yaml with force only).
#      A <channel>.json that cannot be downloaded stops the run with an error; only one that was
#      downloaded and names no release version is replaced.
#   3. Delete a stale <channel>.json.next / releases.<channel>.json.next a failed run left.
#   4. With --velopack: the feed file must list exactly one `Full` package whose Version,
#      FileName, SHA256 and Size equal the manifest's `velopack` object, FileName a plain name,
#      and the package in <package dir> must have that size and SHA-256. The package is
#      uploaded first (skipped when an asset of that name and size is there), then the feed file
#      is swapped in as releases.<channel>.json: a Velopack feed never lists a missing package.
#   5. Swap the manifest in as <channel>.json: upload `.next`, delete the old asset, rename.
#   6. Prune every `.nupkg` that neither releases.nightly.json nor releases.stable.json lists.
#
# Everything is checked before anything is changed. A manifest with a `velopack` asset needs
# --velopack (the Windows installs read the Velopack feed), and --velopack needs one.
#
# FEED_RELEASE names the feed's release: `update-feed` (the default, the clients' feed) or
# `update-feed-preview`, the Flaxative Preview's own (.forgejo/workflows/preview.yaml,
# multi-instance spec §13). Nothing else is accepted.
#
# FEED_DRY_RUN=<dir> works on the files of <dir> instead of the API (the xtask tests; to try a
# swap by hand); there FEED_DRY_RUN_FAIL_FETCH=<name> makes downloading asset <name> fail. Otherwise the Forgejo API of GITHUB_SERVER_URL / GITHUB_REPOSITORY is used with
# the token in GITHUB_TOKEN, which is only ever passed to curl in a header and never printed.
# Needs bash, coreutils, jq and curl.

set -euo pipefail

die() {
  echo "feed-swap: $*" >&2
  exit 1
}
log() { echo "feed-swap: $*"; }
usage() {
  echo "usage: feed-swap.sh <nightly|stable> <manifest.json> [--velopack <releases.json> <package dir>]" >&2
  exit 2
}

# This fork does not have an approved release channel. Stop before dependency checks,
# temporary files, token handling or any command that might contact a server.
[ -n "${FEED_DRY_RUN:-}" ] || die "real runs are off: Aurora has no approved release channel"

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
command -v jq >/dev/null 2>&1 || die "jq is required"
version_key_def=$(grep -m1 '^def version_key:' "$here/manifest.jq") || die "manifest.jq lacks version_key"
plain_name_re='^[A-Za-z0-9_+-][A-Za-z0-9._+-]{0,127}$'

feed_release=${FEED_RELEASE:-update-feed}
case "$feed_release" in update-feed | update-feed-preview) ;; *) die "FEED_RELEASE must be update-feed or update-feed-preview, got: $feed_release" ;; esac

[ $# -ge 2 ] || usage
channel=$1
manifest=$2
shift 2
velopack_feed=""
package_dir=""
if [ $# -gt 0 ]; then
  [ "$1" = --velopack ] && [ $# -eq 3 ] || usage
  velopack_feed=$2
  package_dir=$3
fi

case "$channel" in nightly | stable) ;; *) die "the channel must be nightly or stable, got: $channel" ;; esac
[ -f "$manifest" ] || die "no manifest at $manifest"
jq -e --arg channel "$channel" '
  .schema == 1 and .channel == $channel and (.assets | type == "object")
  and (.version | type == "string" and test("^[0-9]{4}\\.[0-9]{4}\\.[0-9]+$"))' \
  "$manifest" >/dev/null 2>&1 || die "$manifest is not a schema-1 manifest of channel $channel"
new_version=$(jq -r '.version' "$manifest")

# The manifest's Velopack object, when it has a Velopack asset.
velopack=$(jq -c '[.assets[] | select(.kind == "velopack")]
  | if length == 0 then empty
    elif length > 1 then error("more than one velopack asset")
    else .[0].velopack end' "$manifest" 2>/dev/null) || die "$manifest has more than one velopack asset"
package_name=""
if [ -n "$velopack" ]; then
  jq -e --arg re "$plain_name_re" '
    type == "object" and (.version | type == "string")
    and (.package.name | type == "string" and test($re) and (contains("..") | not))
    and (.package.sha256 | type == "string" and test("^[0-9a-fA-F]{64}$"))
    and (.package.size | type == "number")' <<<"$velopack" >/dev/null 2>&1 ||
    die "the manifest's velopack object is incomplete or names no plain package file"
  [ -n "$velopack_feed" ] || die "the manifest has a velopack asset: pass --velopack <releases.json> <package dir>"
  [ -f "$velopack_feed" ] || die "no Velopack feed file at $velopack_feed"
  problem=$(jq -r --argjson vp "$velopack" --arg re "$plain_name_re" '
    [.Assets[]? | select(.Type == "Full")] as $full
    | if ($full | length) != 1 then "it lists \($full | length) Full packages, not exactly one"
      else $full[0] as $a
      | if ($a.FileName | type != "string" or (test($re) | not) or contains(".."))
          then "its FileName \($a.FileName | tojson) is not a plain file name"
        elif $a.Version != $vp.version then "its Version \($a.Version) disagrees with the manifest (\($vp.version))"
        elif $a.FileName != $vp.package.name then "its FileName \($a.FileName) disagrees with the manifest (\($vp.package.name))"
        elif (($a.SHA256 // "") | ascii_downcase) != ($vp.package.sha256 | ascii_downcase) then "its SHA256 disagrees with the manifest"
        elif $a.Size != $vp.package.size then "its Size \($a.Size) disagrees with the manifest (\($vp.package.size))"
        else "" end
      end' "$velopack_feed" 2>/dev/null) || die "$velopack_feed is not a Velopack feed file"
  [ -z "$problem" ] || die "the Velopack feed file $(basename "$velopack_feed"): $problem"
  package_name=$(jq -r '.package.name' <<<"$velopack")
  package_file="$package_dir/$package_name"
  [ -f "$package_file" ] || die "$package_name is not in $package_dir"
  package_size=$(wc -c <"$package_file" | tr -d ' ')
  [ "$package_size" = "$(jq -r '.package.size' <<<"$velopack")" ] || die "$package_name has size $package_size, the manifest disagrees"
  package_sha=$(sha256sum "$package_file" | cut -d' ' -f1)
  [ "$package_sha" = "$(jq -r '.package.sha256 | ascii_downcase' <<<"$velopack")" ] || die "$package_name's SHA-256 disagrees with the manifest"
elif [ -n "$velopack_feed" ]; then
  die "--velopack was given, but the manifest has no velopack asset"
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# ---- The release's assets: a directory (FEED_DRY_RUN) or the Forgejo API ----------------------

if [ -n "${FEED_DRY_RUN:-}" ]; then
  dir=$FEED_DRY_RUN
  ensure_release() {
    if [ ! -d "$dir" ]; then
      mkdir -p "$dir"
      log "create release $feed_release (dry run in $dir)"
    fi
  }
  asset_names() { find "$dir" -maxdepth 1 -type f -printf '%f\n' | LC_ALL=C sort; }
  asset_size() { wc -c <"$dir/$1" | tr -d ' '; }
  fetch_asset() {
    [ "$1" != "${FEED_DRY_RUN_FAIL_FETCH:-}" ] || return 1
    cp "$dir/$1" "$2"
  }
  put_asset() { cp "$1" "$dir/$2"; }
  remove_asset() { rm -f "$dir/$1"; }
  move_asset() { mv "$dir/$1" "$dir/$2"; }
else
  for var in GITHUB_TOKEN GITHUB_SERVER_URL GITHUB_REPOSITORY; do
    [ -n "${!var:-}" ] || die "$var must be set (or FEED_DRY_RUN=<dir> for a dry run)"
  done
  server=${GITHUB_SERVER_URL%/}
  api="$server/api/v1/repos/$GITHUB_REPOSITORY"
  # The token goes into a header file curl reads, never onto a command line or into the log.
  auth="$tmp/auth"
  (umask 077 && printf 'Authorization: token %s\n' "$GITHUB_TOKEN" >"$auth")
  call() { curl -fsS -H "@$auth" "$@"; }
  release_id=""
  refresh() { call "$api/releases/$release_id" >"$tmp/release.json"; }
  ensure_release() {
    local code
    code=$(curl -sS -o "$tmp/release.json" -w '%{http_code}' -H "@$auth" "$api/releases/tags/$feed_release")
    if [ "$code" = 404 ]; then
      local branch payload
      branch=$(call "$api" | jq -r '.default_branch // "main"')
      payload=$(jq -n --arg branch "$branch" --arg tag "$feed_release" '{
        tag_name: $tag,
        target_commitish: $branch,
        name: (if $tag == "update-feed" then "Update feed (not a release)" else "Flaxative Preview update feed (not a release)" end),
        body: ((if $tag == "update-feed" then "The auto-update feed of Flaxative" else "The auto-update feed of the Flaxative Preview test build (multi-instance spec §13), moved only by preview.yaml" end) + " (auto-update spec §3.3): nightly.json and stable.json are the channel manifests the client reads, releases.<channel>.json and the .nupkg files they list are the Velopack feed of the Windows installs. Moved by the release workflows; never delete or move this tag."),
        draft: false,
        prerelease: true
      }')
      call -X POST -H 'Content-Type: application/json' -d "$payload" "$api/releases" >"$tmp/release.json"
      log "create release $feed_release"
    elif [ "$code" != 200 ]; then
      die "GET releases/tags/$feed_release: HTTP $code"
    fi
    release_id=$(jq -r '.id' "$tmp/release.json")
    case "$release_id" in '' | *[!0-9]*) die "the $feed_release release has no id" ;; esac
  }
  asset_field() { jq -r --arg name "$1" --arg field "$2" '[.assets[]? | select(.name == $name) | .[$field]] | first // empty' "$tmp/release.json"; }
  asset_names() { jq -r '.assets[]?.name' "$tmp/release.json" | LC_ALL=C sort; }
  asset_size() { asset_field "$1" size; }
  fetch_asset() {
    local uuid
    uuid=$(asset_field "$1" uuid)
    [ -n "$uuid" ] || return 1
    # Served under /attachments/<uuid> on the runner's own server URL.
    call -L -o "$2" "$server/attachments/$uuid"
  }
  put_asset() {
    call -X POST -F "attachment=@$1" "$api/releases/$release_id/assets?name=$(jq -rn --arg n "$2" '$n | @uri')" >/dev/null
    refresh
  }
  remove_asset() {
    local id
    id=$(asset_field "$1" id)
    [ -n "$id" ] || die "no asset $1 to delete"
    call -X DELETE "$api/releases/$release_id/assets/$id" >/dev/null
    refresh
  }
  move_asset() {
    local id
    id=$(asset_field "$1" id)
    [ -n "$id" ] || die "no asset $1 to rename"
    call -X PATCH -H 'Content-Type: application/json' -d "$(jq -n --arg name "$2" '{name: $name}')" \
      "$api/releases/$release_id/assets/$id" >/dev/null
    refresh
  }
fi

has_asset() {
  local names
  names=$(asset_names)
  grep -Fqx -- "$1" <<<"$names"
}
upload() {
  log "upload $2"
  put_asset "$1" "$2"
}
delete() {
  log "delete $1"
  remove_asset "$1"
}
rename() {
  log "rename $1 -> $2"
  move_asset "$1" "$2"
}
# Swap <file> in as <name>: upload <name>.next, delete the old <name>, rename. Clients treat the
# short gap (one API call) as "nothing published".
swap_in() {
  upload "$1" "$2.next"
  if has_asset "$2"; then delete "$2"; fi
  rename "$2.next" "$2"
}

# ---- 1. the release ----------------------------------------------------------------------------
ensure_release

# ---- 2. never backwards ------------------------------------------------------------------------
if has_asset "$channel.json"; then
  # A failed download is not "no version": an out-of-order older run would move the feed back.
  fetch_asset "$channel.json" "$tmp/current.json" ||
    die "cannot download $channel.json to compare versions; nothing was changed"
  current=$(jq -r '.version // empty | strings' "$tmp/current.json" 2>/dev/null || true)
  if printf '%s' "$current" | grep -Eqx '[0-9]{4}\.[0-9]{4}\.[0-9]+'; then
    if jq -en --arg a "$current" --arg b "$new_version" "$version_key_def ((\$a | version_key) >= (\$b | version_key))" >/dev/null; then
      if [ "${FEED_FORCE:-}" = 1 ]; then
        log "$channel already serves $current; FEED_FORCE=1 moves it to $new_version"
      elif [ "${FEED_REQUIRE_NEWER:-}" = 1 ]; then
        echo "feed-swap: $channel already serves $current (not older than $new_version); FEED_REQUIRE_NEWER=1, so this fails" >&2
        exit 3
      else
        log "$channel already serves $current (not older than $new_version); left alone"
        exit 0
      fi
    fi
  else
    log "the current $channel.json has no release version; replacing it"
  fi
fi

# ---- 3. stale uploads of a failed run ----------------------------------------------------------
for stale in "$channel.json.next" "releases.$channel.json.next"; do
  if has_asset "$stale"; then delete "$stale"; fi
done

# ---- 4. the Velopack package and feed file -----------------------------------------------------
if [ -n "$package_name" ]; then
  if has_asset "$package_name" && [ "$(asset_size "$package_name")" = "$package_size" ]; then
    log "$package_name is already there ($package_size bytes)"
  else
    if has_asset "$package_name"; then delete "$package_name"; fi
    upload "$package_file" "$package_name"
  fi
  swap_in "$velopack_feed" "releases.$channel.json"
fi

# ---- 5. the manifest ---------------------------------------------------------------------------
swap_in "$manifest" "$channel.json"
log "$channel now serves $new_version"

# ---- 6. prune packages no feed lists -----------------------------------------------------------
referenced="$tmp/referenced"
: >"$referenced"
for feed in releases.nightly.json releases.stable.json; do
  has_asset "$feed" || continue
  if ! fetch_asset "$feed" "$tmp/$feed" || ! jq -r '.Assets[]?.FileName | strings' "$tmp/$feed" >>"$referenced" 2>/dev/null; then
    log "cannot read $feed; nothing is pruned"
    exit 0
  fi
done
for name in $(asset_names | grep -E '\.nupkg$' || true); do
  if ! grep -Fqx -- "$name" "$referenced"; then
    log "prune $name (no feed lists it)"
    delete "$name"
  fi
done

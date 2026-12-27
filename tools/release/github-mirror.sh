#!/usr/bin/env bash
# Copy Flaxative's releases to the GitHub Releases of the public repository
# GITHUB_REPOSITORY_MIRROR (default nueidris/flaxative for offline simulation). The inherited Forgejo
# releases, the update feeds and the updater do not depend on it.
#
#   tools/release/github-mirror.sh publish <YYYY.MMDD.N> <asset dir> <notes file> <commit> <true|false>
#   tools/release/github-mirror.sh mirror  <YYYY.MMDD.N> <true|false>
#   tools/release/github-mirror.sh promote <YYYY.MMDD.N>
#   tools/release/github-mirror.sh prune   <keep>
#
# publish  creates (or, when the tag's release exists, updates) the GitHub release
#          native-<version>, title "Flaxative <version>", target `main`, prerelease as given
#          (`false` also marks it Latest and starts its notes with "**Stable release.**"). Its
#          notes are <notes file> (the Forgejo release's body) followed by a "Source:"
#          paragraph linking <commit> and its .tar.gz on Forgejo (the GitHub repository has a
#          different history; the AGPL wants the corresponding source). Its assets are exactly
#          the three of <asset dir>: Flaxative-<version>-linux-x86_64.AppImage,
#          Flaxative-<version>-win-x64-Setup.exe and SHA256SUMS, which must check out against
#          both packages; assets of those names already on the release are replaced. A release
#          that is already stable on GitHub is never turned back into a prerelease.
# mirror   downloads the Forgejo release native-<version> (body, commit, the three assets) and
#          runs `publish` with them (.forgejo/workflows/release.yaml).
# promote  makes the GitHub release a normal release marked Latest, its notes the Forgejo
#          release's current body (with "Promoted to stable on ...") under "**Stable
#          release.**"; when it is missing, or lacks one of the three assets, it is published
#          from the Forgejo release as with `mirror ... false` (.forgejo/workflows/promote-stable.yaml).
# prune    deletes the nightly prereleases (tag native-YYYY.MMDD.N, prerelease, not a draft)
#          beyond the <keep> newest by creation date, and their tags. A normal (stable) release,
#          a draft and any other tag are never touched.
#
# GitHub: https://api.github.com and https://uploads.github.com, with the token in
# GH_RELEASE_TOKEN (a fine-grained PAT with Contents read/write on the mirror repository). It
# only ever reaches curl through a mode-600 header file (`-H @file`); it is never on a command
# line or in the output, and tracing is switched off for the whole script. Forgejo (mirror,
# promote): GITHUB_SERVER_URL, GITHUB_REPOSITORY and GITHUB_TOKEN, the workflow's own, handled
# the same way. FORGEJO_SOURCE_URL overrides the public repository URL of the "Source:" links
# (by default taken from the Forgejo release's html_url, else https://git.forked.io/charles/fluxer-native).
#
# GH_MIRROR_DRY_RUN=1 makes no network request: every call that would be made is printed as
# `github-mirror: dry-run: <METHOD> <URL> [<JSON payload> | upload <file> ...]`. Reads come
# from GH_MIRROR_DRY_RUN_DIR when set (otherwise nothing exists):
#   github/tags/<tag>.json      the GitHub release of <tag> (absent: 404)
#   github/releases.<N>.json    page N of the release list (absent: an empty page)
#   forgejo/<tag>.json          the Forgejo release (html_url, target_commitish, body, assets)
#   forgejo/<tag>/<asset>       its downloadable files
# A created release gets the id 1 in a dry run. The xtask test xtask/tests/github_mirror.rs
# runs it that way. Exit 0 when done, 1 on an error, 2 on bad usage. Needs bash, coreutils,
# jq and, unless dry-running, curl.

{ set +x; } 2>/dev/null
set -euo pipefail

die() {
  echo "github-mirror: $*" >&2
  exit 1
}
log() { echo "github-mirror: $*"; }
usage() {
  cat >&2 <<'EOF'
usage: github-mirror.sh publish <YYYY.MMDD.N> <asset dir> <notes file> <commit> <true|false>
       github-mirror.sh mirror  <YYYY.MMDD.N> <true|false>
       github-mirror.sh promote <YYYY.MMDD.N>
       github-mirror.sh prune   <keep>
EOF
  exit 2
}

# `-` and not `:-`: set but empty is refused rather than defaulted.
repo=${GITHUB_REPOSITORY_MIRROR-nueidris/flaxative}
dry=0
case "${GH_MIRROR_DRY_RUN:-}" in '' | 0) ;; *) dry=1 ;; esac
# Real publication is disabled; even the fork's repository has no approved release channel.
# Refuse before any external dependency, temporary file, or token is handled.
if [ "$dry" = 0 ]; then
  [ "$repo" = nueidris/flaxative ] || die "refusing $repo: only nueidris/flaxative is Aurora's repository"
  die "real runs are off: Aurora has no approved release channel"
fi

command -v jq >/dev/null 2>&1 || die "jq is required"
[ -n "$repo" ] || die "GITHUB_REPOSITORY_MIRROR is empty; refusing to run"
printf '%s' "$repo" | grep -Eqx '[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+' ||
  die "GITHUB_REPOSITORY_MIRROR must be <owner>/<repo>, got: $repo"
gh_api="https://api.github.com/repos/$repo"
gh_uploads="https://uploads.github.com/repos/$repo"
dry_dir=${GH_MIRROR_DRY_RUN_DIR:-}

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

if [ "$dry" = 0 ]; then
  command -v curl >/dev/null 2>&1 || die "curl is required"
  # `:+set`: not even the test of the variable could show the token.
  [ -n "${GH_RELEASE_TOKEN:+set}" ] || die "GH_RELEASE_TOKEN must be set (or GH_MIRROR_DRY_RUN=1)"
  gh_auth="$tmp/gh-auth"
  (umask 077 && printf 'Authorization: Bearer %s\n' "$GH_RELEASE_TOKEN" >"$gh_auth")
fi
unset GH_RELEASE_TOKEN

version_re='[0-9]{4}\.[0-9]{4}\.[0-9]+'
check_version() {
  printf '%s' "$1" | grep -Eqx "$version_re" || die "the version must be YYYY.MMDD.N, got: $1"
}
check_bool() {
  case "$1" in true | false) ;; *) die "prerelease must be true or false, got: $1" ;; esac
}
asset_names() {
  printf '%s\n' "Flaxative-$1-linux-x86_64.AppImage" "Flaxative-$1-win-x64-Setup.exe" SHA256SUMS
}
content_type() {
  case "$1" in
    *.AppImage) echo application/vnd.appimage ;;
    *) echo application/octet-stream ;;
  esac
}

# ---- GitHub calls ------------------------------------------------------------------------------

# gh <METHOD> <URL> <out file> [json <payload file> | upload <file> <content type>]
# Sets $code to the HTTP status (000 when curl itself failed).
gh() {
  local method=$1 url=$2 out=$3
  shift 3
  if [ "$dry" = 1 ]; then
    gh_dry "$method" "$url" "$out" "$@"
    return 0
  fi
  local args=(-sS -X "$method" -o "$out" -w '%{http_code}' --retry 3 --connect-timeout 30
    -H "@$gh_auth" -H 'Accept: application/vnd.github+json' -H 'X-GitHub-Api-Version: 2022-11-28')
  case "${1:-}" in
    json) args+=(-H 'Content-Type: application/json' --data-binary "@$2") ;;
    upload) args+=(-H "Content-Type: $3" --data-binary "@$2") ;;
  esac
  code=$(curl "${args[@]}" "$url") || code=000
}

gh_dry() {
  local method=$1 url=$2 out=$3
  shift 3
  case "${1:-}" in
    json) log "dry-run: $method $url $(jq -c . "$2")" ;;
    upload) log "dry-run: $method $url upload $(basename "$2") ($(wc -c <"$2") bytes, $3)" ;;
    *) log "dry-run: $method $url" ;;
  esac
  local file=""
  if [ "$method" = GET ]; then
    case "$url" in
      "$gh_api/releases/tags/"*) file="github/tags/${url##*/}.json" ;;
      "$gh_api/releases?"*) file="github/releases.${url##*page=}.json" ;;
    esac
    if [ -n "$dry_dir" ] && [ -n "$file" ] && [ -f "$dry_dir/$file" ]; then
      cp "$dry_dir/$file" "$out"
      code=200
    elif [ "$file" = "${file#github/releases.}" ]; then
      code=404
      echo '{"message":"Not Found"}' >"$out"
    else
      code=200
      echo '[]' >"$out"
    fi
  elif [ "$method" = POST ]; then
    code=201
    echo '{"id":1,"assets":[]}' >"$out"
  elif [ "$method" = DELETE ]; then
    code=204
    : >"$out"
  else
    code=200
    echo '{"id":1,"assets":[]}' >"$out"
  fi
}

expect() {
  local what=$1
  shift
  local ok
  for ok in "$@"; do [ "$code" = "$ok" ] && return 0; done
  local message
  message=$(jq -r '.message? // empty' "$tmp/out" 2>/dev/null | head -c 300 || true)
  die "$what: HTTP $code${message:+ ($message)}"
}

# ---- Forgejo -----------------------------------------------------------------------------------

forgejo_setup() {
  [ -z "${fj_ready:-}" ] || return 0
  fj_ready=1
  if [ "$dry" = 1 ]; then return 0; fi
  for var in GITHUB_SERVER_URL GITHUB_REPOSITORY; do
    [ -n "${!var:-}" ] || die "$var must be set (the Forgejo repository)"
  done
  [ -n "${GITHUB_TOKEN:+set}" ] || die "GITHUB_TOKEN must be set (the Forgejo token)"
  fj_server=${GITHUB_SERVER_URL%/}
  fj_api="$fj_server/api/v1/repos/${GITHUB_REPOSITORY#/}"
  fj_auth="$tmp/fj-auth"
  (umask 077 && printf 'Authorization: token %s\n' "$GITHUB_TOKEN" >"$fj_auth")
}

# The Forgejo release native-<version> into $tmp/forgejo.json; sets fj_sha, fj_source and
# writes its body to $tmp/notes.md.
forgejo_release() {
  local tag="native-$1"
  forgejo_setup
  if [ "$dry" = 1 ]; then
    log "dry-run: GET forgejo releases/tags/$tag"
    [ -n "$dry_dir" ] && [ -f "$dry_dir/forgejo/$tag.json" ] || die "there is no Forgejo release $tag"
    cp "$dry_dir/forgejo/$tag.json" "$tmp/forgejo.json"
  else
    curl -fsS --retry 3 -H "@$fj_auth" -o "$tmp/forgejo.json" "$fj_api/releases/tags/$tag" ||
      die "could not read the Forgejo release $tag"
  fi
  jq -e 'type == "object" and (.draft | not)' "$tmp/forgejo.json" >/dev/null 2>&1 ||
    die "the Forgejo release $tag is missing or a draft"
  fj_sha=$(jq -r '.target_commitish // empty' "$tmp/forgejo.json")
  printf '%s' "$fj_sha" | grep -Eqx '[0-9a-f]{40}' ||
    die "the Forgejo release $tag does not name a full commit: '$fj_sha'"
  jq -r '.body // ""' "$tmp/forgejo.json" >"$tmp/notes.md"
  local html
  html=$(jq -r '.html_url // empty' "$tmp/forgejo.json")
  case "$html" in
    https://*/releases/tag/"$tag") fj_source=${html%/releases/tag/"$tag"} ;;
    *) fj_source="" ;;
  esac
}

# Download the three assets of the Forgejo release (read by forgejo_release) into <dir>.
forgejo_assets() {
  local version=$1 dir=$2 tag="native-$1" name uuid
  mkdir -p "$dir"
  while read -r name; do
    if [ "$dry" = 1 ]; then
      log "dry-run: GET forgejo $tag/$name"
      [ -f "$dry_dir/forgejo/$tag/$name" ] || die "the Forgejo release $tag lacks $name"
      cp "$dry_dir/forgejo/$tag/$name" "$dir/$name"
      continue
    fi
    uuid=$(jq -r --arg name "$name" '[.assets[]? | select(.name == $name) | .uuid] | first // empty' "$tmp/forgejo.json")
    [ -n "$uuid" ] || die "the Forgejo release $tag lacks $name"
    curl -fsSL --retry 3 -H "@$fj_auth" -o "$dir/$name" "$fj_server/attachments/$uuid" ||
      die "could not download $name from the Forgejo release $tag"
  done < <(asset_names "$version")
}

# ---- publish -----------------------------------------------------------------------------------

# compose_body <notes file> <commit> <true|false> > body: "**Stable release.**" (stable only),
# the notes (without a stable prefix of their own or trailing blank lines), then the "Source:"
# paragraph after a rule. The blank line before `---` matters: right after a paragraph, `---`
# would make that paragraph a heading.
compose_body() {
  local notes=$1 sha=$2 pre=$3
  local source=${FORGEJO_SOURCE_URL:-${fj_source:-https://git.forked.io/charles/fluxer-native}}
  jq -rn --rawfile notes "$notes" --arg sha "$sha" --arg source "${source%/}" --arg pre "$pre" '
    ($notes | sub("^\\*\\*Stable release\\.\\*\\*\\s*"; "") | sub("\\s+$"; "")) as $text
    | (if $pre == "false" then "**Stable release.**\n\n" else "" end)
      + (if $text == "" then "" else $text + "\n\n" end)
      + "---\n\nSource: this build was made from commit [`" + $sha[0:9] + "`](" + $source
      + "/src/commit/" + $sha + ") of the development repository ([source archive](" + $source
      + "/archive/" + $sha + ".tar.gz)). Updates are delivered by the app itself."'
}

publish() {
  local version=$1 dir=$2 notes=$3 sha=$4 pre=$5
  check_version "$version"
  check_bool "$pre"
  printf '%s' "$sha" | grep -Eqx '[0-9a-f]{40}' || die "the commit must be 40 hex digits, got: $sha"
  [ -f "$notes" ] || die "no notes file at $notes"
  local tag="native-$version" name
  while read -r name; do
    [ -s "$dir/$name" ] || die "$dir lacks $name (or it is empty)"
  done < <(asset_names "$version")
  # SHA256SUMS must name both packages, and they must match it.
  for name in "Flaxative-$version-linux-x86_64.AppImage" "Flaxative-$version-win-x64-Setup.exe"; do
    grep -Eq "^[0-9a-f]{64}  $(printf '%s' "$name" | sed 's/[.]/\\./g')\$" "$dir/SHA256SUMS" ||
      die "SHA256SUMS does not list $name"
  done
  (cd "$dir" && sha256sum --quiet -c SHA256SUMS >/dev/null 2>&1) || die "the packages in $dir do not match SHA256SUMS"

  compose_body "$notes" "$sha" "$pre" >"$tmp/body.md"
  local payload="$tmp/payload.json"
  jq -n --arg tag "$tag" --arg version "$version" --rawfile body "$tmp/body.md" --argjson pre "$pre" '
    {tag_name: $tag, target_commitish: "main", name: ("Flaxative " + $version), body: $body,
     draft: false, prerelease: $pre}
    + (if $pre then {} else {make_latest: "true"} end)' >"$payload"

  local id
  gh GET "$gh_api/releases/tags/$tag" "$tmp/out"
  expect "GET releases/tags/$tag" 200 404
  if [ "$code" = 200 ]; then
    cp "$tmp/out" "$tmp/existing.json"
    id=$(jq -r '.id' "$tmp/existing.json")
    case "$id" in '' | *[!0-9]*) die "the GitHub release $tag has no id" ;; esac
    if [ "$pre" = true ] && [ "$(jq -r '.prerelease' "$tmp/existing.json")" = false ]; then
      log "$tag is already a stable release on GitHub; left as it is"
      return 0
    fi
    jq 'del(.tag_name, .target_commitish)' "$payload" >"$payload.patch"
    gh PATCH "$gh_api/releases/$id" "$tmp/out" json "$payload.patch"
    expect "PATCH releases/$id" 200
    log "updated the GitHub release $tag ($id)"
    local aid
    while read -r name; do
      aid=$(jq -r --arg name "$name" '[.assets[]? | select(.name == $name) | .id] | first // empty' "$tmp/existing.json")
      [ -n "$aid" ] || continue
      gh DELETE "$gh_api/releases/assets/$aid" "$tmp/out"
      expect "DELETE the old asset $name" 204 404
    done < <(asset_names "$version")
  else
    gh POST "$gh_api/releases" "$tmp/out" json "$payload"
    expect "POST releases ($tag)" 201
    id=$(jq -r '.id' "$tmp/out")
    case "$id" in '' | *[!0-9]*) die "the GitHub release $tag was not created" ;; esac
    log "created the GitHub release $tag ($id)"
  fi

  while read -r name; do
    gh POST "$gh_uploads/releases/$id/assets?name=$name" "$tmp/out" upload "$dir/$name" "$(content_type "$name")"
    expect "upload $name" 201
    log "uploaded $name"
  done < <(asset_names "$version")
  if [ "$pre" = true ]; then
    log "$tag is on GitHub as a prerelease"
  else
    log "$tag is on GitHub as a stable release, marked Latest"
  fi
}

# ---- mirror, promote ---------------------------------------------------------------------------

mirror() {
  local version=$1 pre=$2
  check_version "$version"
  check_bool "$pre"
  forgejo_release "$version"
  forgejo_assets "$version" "$tmp/assets"
  publish "$version" "$tmp/assets" "$tmp/notes.md" "$fj_sha" "$pre"
}

promote() {
  local version=$1 tag="native-$1" name
  check_version "$version"
  forgejo_release "$version"
  gh GET "$gh_api/releases/tags/$tag" "$tmp/out"
  expect "GET releases/tags/$tag" 200 404
  local complete=0
  if [ "$code" = 200 ]; then
    complete=1
    while read -r name; do
      jq -e --arg name "$name" 'any(.assets[]?; .name == $name and .state == "uploaded")' "$tmp/out" >/dev/null ||
        complete=0
    done < <(asset_names "$version")
  fi
  if [ "$complete" = 0 ]; then
    log "$tag is not (completely) on GitHub; publishing it from the Forgejo release"
    forgejo_assets "$version" "$tmp/assets"
    publish "$version" "$tmp/assets" "$tmp/notes.md" "$fj_sha" false
    return 0
  fi
  local id
  id=$(jq -r '.id' "$tmp/out")
  case "$id" in '' | *[!0-9]*) die "the GitHub release $tag has no id" ;; esac
  compose_body "$tmp/notes.md" "$fj_sha" false >"$tmp/body.md"
  jq -n --arg version "$version" --rawfile body "$tmp/body.md" \
    '{name: ("Flaxative " + $version), body: $body, draft: false, prerelease: false, make_latest: "true"}' >"$tmp/payload.json"
  gh PATCH "$gh_api/releases/$id" "$tmp/out" json "$tmp/payload.json"
  expect "PATCH releases/$id" 200
  log "$tag is now a stable release on GitHub, marked Latest"
}

# ---- prune -------------------------------------------------------------------------------------

prune() {
  local keep=$1
  printf '%s' "$keep" | grep -Eqx '[1-9][0-9]{0,3}' || die "keep must be a number from 1, got: $keep"
  echo '[]' >"$tmp/all.json"
  local page
  for page in $(seq 1 50); do
    gh GET "$gh_api/releases?per_page=100&page=$page" "$tmp/out"
    expect "GET releases (page $page)" 200
    jq -e 'type == "array"' "$tmp/out" >/dev/null || die "the release list is not an array"
    jq -s '.[0] + .[1]' "$tmp/all.json" "$tmp/out" >"$tmp/all.next" && mv "$tmp/all.next" "$tmp/all.json"
    [ "$(jq 'length' "$tmp/out")" -ge 100 ] || break
  done
  # Newest first by creation date (ties: the higher id); only nightly prereleases.
  jq -r --argjson keep "$keep" --arg re "^native-$version_re\$" '
    [.[] | select(.prerelease == true and .draft != true and (.tag_name | type == "string" and test($re)))]
    | sort_by([.created_at, .id]) | reverse | .[$keep:][] | "\(.id) \(.tag_name)"' \
    "$tmp/all.json" >"$tmp/prune.txt"
  local total
  total=$(jq --arg re "^native-$version_re\$" '[.[] | select(.prerelease == true and .draft != true and (.tag_name | type == "string" and test($re)))] | length' "$tmp/all.json")
  if [ ! -s "$tmp/prune.txt" ]; then
    log "prune: $total nightly prerelease(s) on GitHub, keeping up to $keep: nothing to delete"
    return 0
  fi
  local failed=0 id tag
  while read -r id tag; do
    gh DELETE "$gh_api/releases/$id" "$tmp/out"
    if [ "$code" != 204 ] && [ "$code" != 404 ]; then
      echo "github-mirror: warning: DELETE the release $tag ($id): HTTP $code" >&2
      failed=1
      continue
    fi
    gh DELETE "$gh_api/git/refs/tags/$tag" "$tmp/out"
    if [ "$code" != 204 ] && [ "$code" != 404 ] && [ "$code" != 422 ]; then
      echo "github-mirror: warning: DELETE the tag $tag: HTTP $code" >&2
      failed=1
      continue
    fi
    log "prune: deleted $tag"
  done <"$tmp/prune.txt"
  [ "$failed" = 0 ] || die "prune: some old nightlies could not be deleted"
}

# ---- main --------------------------------------------------------------------------------------

[ $# -ge 1 ] || usage
command=$1
shift
case "$command" in
  publish) [ $# -eq 5 ] || usage; publish "$@" ;;
  mirror) [ $# -eq 2 ] || usage; mirror "$@" ;;
  promote) [ $# -eq 1 ] || usage; promote "$@" ;;
  prune) [ $# -eq 1 ] || usage; prune "$@" ;;
  *) usage ;;
esac

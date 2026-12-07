#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# scripts/checks/family-scripts.sh
#
# The scripts one FerroHEALTH repository owns and the others vendor verbatim
# (FerroHEALTH/FerroSYS#584). Each copy has a row in the "Family scripts"
# table of docs/VERSIONS.md: its path, the repository that holds the master
# copy at the same path, and the pin, the master's commit and the sha256 of
# the file at that commit. A row whose pin reads `master` names a script this
# repository owns. The master copy of this file lives in FerroHEALTH/FerroSYS.
#
#   scripts/checks/family-scripts.sh [PATH...]   re-vendor each copy (or every
#                                                pinned row) from the newest
#                                                master commit that touched it,
#                                                and move its pin
#   scripts/checks/family-scripts.sh --check     fail when a copy's sha256
#                                                differs from its pin
#   scripts/checks/family-scripts.sh --self-test
#
# A copy is never fixed in place: fix the master, then re-vendor. The refresh
# reads the master through the authenticated GitHub API (`gh api`), since the
# family repositories are private; --check and --self-test need no network.
# Requires bash, awk, shasum, and gh for a refresh.
#
# No specification governs this file: our own design.
set -euo pipefail

readonly TABLE_HEADING='## Family scripts'

die() {
  echo "family-scripts: $*" >&2
  exit 1
}

sha256_of() {
  local file="$1"
  shasum -a 256 "$file" | awk '{ print $1 }'
}

# Prints `path<TAB>repository<TAB>commit<TAB>sha256` for each row of the table
# in VERSIONS file $1, with `master` in both pin fields for a script this
# repository owns. Fails on a row it cannot read.
family_rows() {
  local versions="$1"
  awk -v heading="$TABLE_HEADING" '
    $0 == heading { inside = 1; next }
    inside && /^#/ { exit }
    !inside || !/^\| `/ { next }
    {
      n = split($0, cell, "|")
      if (n < 5) { printf "a row has %d cells: %s\n", n - 2, $0 > "/dev/stderr"; bad = 1; exit }
      path = cell[2]; repo = cell[3]; pin = cell[4]
      gsub(/[` ]/, "", path); gsub(/[` ]/, "", repo)
      if (pin ~ /`master`/) { print path "\t" repo "\tmaster\tmaster"; next }
      commit = ""; sha = ""; rest = pin
      while (match(rest, /[0-9a-f]+/)) {
        token = substr(rest, RSTART, RLENGTH)
        if (length(token) == 40 && commit == "") commit = token
        if (length(token) == 64 && sha == "") sha = token
        rest = substr(rest, RSTART + RLENGTH)
      }
      if (path == "" || repo !~ /^[A-Za-z0-9-]+\/[A-Za-z0-9._-]+$/ || commit == "" || sha == "") {
        printf "a row names no path, repository, commit or sha256: %s\n", $0 > "/dev/stderr"; bad = 1; exit
      }
      print path "\t" repo "\t" commit "\t" sha
    }
    END { exit bad }
  ' "$versions"
}

# Checks every copy under root $1 against its pin; prints each mismatch.
check() {
  local root="$1" path repo commit want got failures=0 rows
  rows="$(family_rows "$root/docs/VERSIONS.md")" || die "docs/VERSIONS.md has an unreadable '$TABLE_HEADING' row"
  [[ -n "$rows" ]] || die "docs/VERSIONS.md has no '$TABLE_HEADING' table"
  while IFS=$'\t' read -r path repo commit want; do
    if [[ ! -f "$root/$path" ]]; then
      echo "family-scripts: $path is in docs/VERSIONS.md and missing from the tree" >&2
      failures=$((failures + 1))
      continue
    fi
    [[ "$commit" != master ]] || continue
    got="$(sha256_of "$root/$path")"
    if [[ "$got" != "$want" ]]; then
      echo "family-scripts: $path has sha256 $got, and docs/VERSIONS.md pins $want ($repo at $commit)." >&2
      echo "  $repo owns this file: fix it there, then run scripts/checks/family-scripts.sh $path to re-vendor it and move the pin." >&2
      failures=$((failures + 1))
    fi
  done <<< "$rows"
  [[ "$failures" -eq 0 ]]
}

# Rewrites the commit and sha256 of the row for path $2 in VERSIONS file $1.
move_pin() {
  local versions="$1" path="$2" commit="$3" sha="$4" tmp
  tmp="$(mktemp)"
  awk -v heading="$TABLE_HEADING" -v want="| \`$path\` |" -v commit="$commit" -v sha="$sha" '
    $0 == heading { inside = 1 }
    inside && /^#/ && $0 != heading { inside = 0 }
    inside && index($0, want) == 1 {
      out = ""; rest = $0
      while (match(rest, /[0-9a-f]+/)) {
        token = substr(rest, RSTART, RLENGTH)
        if (length(token) == 40) token = commit
        else if (length(token) == 64) token = sha
        out = out substr(rest, 1, RSTART - 1) token
        rest = substr(rest, RSTART + RLENGTH)
      }
      $0 = out rest
    }
    { print }
  ' "$versions" > "$tmp"
  cat "$tmp" > "$versions"
  rm -f "$tmp"
}

# Re-vendors path $2 from its master under root $1 and moves its pin.
refresh_one() {
  local root="$1" path="$2" repo="$3" commit fresh sha
  commit="$(gh api "repos/$repo/commits?path=$path&sha=main&per_page=1" --jq '.[0].sha')" ||
    die "cannot read the newest commit of $path in $repo"
  [[ "$commit" =~ ^[0-9a-f]{40}$ ]] || die "$repo has no commit that touches $path"
  fresh="$(mktemp)"
  gh api -H 'Accept: application/vnd.github.raw' "repos/$repo/contents/$path?ref=$commit" > "$fresh" ||
    die "cannot read $path at $repo $commit"
  [[ -s "$fresh" ]] || die "$path at $repo $commit is empty"
  sha="$(sha256_of "$fresh")"
  # A new inode, so a refresh of this very script leaves the running copy whole.
  chmod 0644 "$fresh"
  [[ ! -x "$root/$path" ]] || chmod 0755 "$fresh"
  mv "$fresh" "$root/$path"
  move_pin "$root/docs/VERSIONS.md" "$path" "$commit" "$sha"
  echo "family-scripts: $path at $repo $commit, sha256 $sha"
}

refresh() {
  local root="$1" path repo commit want rows done=0
  shift
  rows="$(family_rows "$root/docs/VERSIONS.md")" || die "docs/VERSIONS.md has an unreadable '$TABLE_HEADING' row"
  while IFS=$'\t' read -r path repo commit want; do
    [[ "$commit" != master ]] || continue
    if [[ "$#" -gt 0 ]] && ! grep -qxF -- "$path" < <(printf '%s\n' "$@"); then
      continue
    fi
    refresh_one "$root" "$path" "$repo"
    done=$((done + 1))
  done <<< "$rows"
  [[ "$done" -gt 0 ]] || die "no pinned row matches ${*:-any path}"
}

self_test() {
  local work out sha tick='`'
  work="$(mktemp -d)"
  # shellcheck disable=SC2064 # expand $work now
  trap "rm -rf -- '$work'" RETURN
  mkdir -p "$work/scripts/checks"
  printf 'echo master\n' > "$work/scripts/checks/copy.sh"
  printf 'echo owned\n' > "$work/scripts/checks/owned.sh"
  sha="$(sha256_of "$work/scripts/checks/copy.sh")"
  {
    printf '# Pins\n\n%s\n\n| Script | Master | Pin |\n|---|---|---|\n' "$TABLE_HEADING"
    printf '| %sscripts/checks/copy.sh%s | %sFerroHEALTH/Upstream%s | commit %s%s%s, sha256 %s%s%s |\n' \
      "$tick" "$tick" "$tick" "$tick" "$tick" "$(printf 'a%.0s' {1..40})" "$tick" "$tick" "$sha" "$tick"
    printf '| %sscripts/checks/owned.sh%s | %sFerroHEALTH/Here%s | %smaster%s |\n\n## Next\n\n' \
      "$tick" "$tick" "$tick" "$tick" "$tick" "$tick"
    printf '| %snot/a/row.sh%s | %sx%s | nothing |\n' "$tick" "$tick" "$tick" "$tick"
  } > "$work/docs.md"
  mkdir -p "$work/docs"
  mv "$work/docs.md" "$work/docs/VERSIONS.md"

  check "$work" 2> /dev/null || { echo "family-scripts: self-test FAILED: a copy at its pin is refused" >&2; return 1; }

  printf 'echo forked\n' > "$work/scripts/checks/copy.sh"
  if out="$(check "$work" 2>&1)"; then
    echo "family-scripts: self-test FAILED: a forked copy passes" >&2
    return 1
  fi
  grep -qF "FerroHEALTH/Upstream owns this file: fix it there" <<< "$out" ||
    { printf 'family-scripts: self-test FAILED: the refusal says\n%s\n' "$out" >&2; return 1; }

  # A refresh takes the master's newest commit and bytes and moves the pin.
  gh() {
    case "$*" in
      *commits\?path=*) printf '%s\n' "$(printf 'b%.0s' {1..40})" ;;
      *contents/*) printf 'echo master v2\n' ;;
      *) return 1 ;;
    esac
  }
  refresh "$work" scripts/checks/copy.sh > /dev/null
  unset -f gh
  grep -qxF 'echo master v2' "$work/scripts/checks/copy.sh" ||
    { echo "family-scripts: self-test FAILED: the refresh did not write the master's bytes" >&2; return 1; }
  grep -qF "commit $tick$(printf 'b%.0s' {1..40})$tick, sha256 $tick$(sha256_of "$work/scripts/checks/copy.sh")$tick" "$work/docs/VERSIONS.md" ||
    { echo "family-scripts: self-test FAILED: the refresh did not move the pin" >&2; return 1; }
  check "$work" 2> /dev/null || { echo "family-scripts: self-test FAILED: a refreshed copy is refused" >&2; return 1; }

  rm "$work/scripts/checks/owned.sh"
  if check "$work" 2> /dev/null; then
    echo "family-scripts: self-test FAILED: a missing owned script passes" >&2
    return 1
  fi

  printf '\n%s\n\n| %sscripts/checks/copy.sh%s | %sFerroHEALTH/Upstream%s | sha256 only |\n' \
    "$TABLE_HEADING" "$tick" "$tick" "$tick" "$tick" > "$work/docs/VERSIONS.md"
  if (check "$work") 2> /dev/null; then
    echo "family-scripts: self-test FAILED: a row with no commit passes" >&2
    return 1
  fi
  echo "family-scripts: self-test OK"
}

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
case "${1:-}" in
  --check) check "$root" ;;
  --self-test) self_test ;;
  -*) die "usage: scripts/checks/family-scripts.sh [--check | --self-test | PATH...]" ;;
  *)
    command -v gh > /dev/null 2>&1 || die "gh is not installed"
    refresh "$root" "$@"
    ;;
esac

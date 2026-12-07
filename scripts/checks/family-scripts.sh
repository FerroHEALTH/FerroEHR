#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# scripts/checks/family-scripts.sh
#
# The scripts one FerroHEALTH repository owns and the others vendor verbatim
# (FerroHEALTH/FerroSYS#584). Each copy has a row in the "Family scripts"
# table of docs/VERSIONS.md: its path, the repository that holds the master
# copy at the same path, and the pin, the master's commit and the sha256 of
# the file at that commit. A path ending in `/` pins a whole directory: its
# sha256 is that of one `<sha256>  <name>` line per file, sorted by name. A
# row whose pin reads `master` names a script this repository owns. The
# master copy of this file lives in FerroHEALTH/FerroSYS.
#
#   scripts/checks/family-scripts.sh [PATH...]   re-vendor each copy (or every
#                                                pinned row) from the newest
#                                                master commit that touched it,
#                                                and move its pin
#   scripts/checks/family-scripts.sh --check     fail when a copy's sha256
#                                                differs from its pin
#   scripts/checks/family-scripts.sh --stale     a STALE line for each pin
#                                                behind its master's newest
#                                                commit, for pin-freshness.sh
#   scripts/checks/family-scripts.sh --self-test
#
# A copy is never fixed in place: fix the master, then re-vendor. A refresh and
# --stale read the masters through the GitHub API (`gh api`); --check and
# --self-test need no network. Requires bash, awk, shasum, and gh for a
# refresh or --stale.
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

# The sha256 of directory $1: one `<sha256>  <name>` line per file in it, by
# name, dot files left out.
dir_digest() {
  local dir="$1" file
  while IFS= read -r -d '' file; do
    printf '%s  %s\n' "$(sha256_of "$file")" "${file##*/}"
  done < <(find "$dir" -mindepth 1 -maxdepth 1 -type f ! -name '.*' -print0 | LC_ALL=C sort -z) |
    shasum -a 256 | awk '{ print $1 }'
}

# The sha256 of the copy at path $2 under root $1, a file or a directory.
copy_digest() {
  local root="$1" path="$2"
  if [[ "$path" == */ ]]; then
    dir_digest "$root/$path"
  else
    sha256_of "$root/$path"
  fi
}

# The newest commit of repository $1 on main that touches path $2.
newest_commit() {
  local repo="$1" path="$2"
  gh api "repos/$repo/commits?path=${path%/}&sha=main&per_page=1" --jq '.[0].sha'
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
    if [[ ! -e "$root/$path" ]]; then
      echo "family-scripts: $path is in docs/VERSIONS.md and missing from the tree" >&2
      failures=$((failures + 1))
      continue
    fi
    [[ "$commit" != master ]] || continue
    got="$(copy_digest "$root" "$path")"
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

# Re-vendors directory path $2 from repository $3 at commit $4 under root $1:
# every file of the master's directory, and no other.
refresh_dir() {
  local root="$1" path="$2" repo="$3" commit="$4" names name staging mode
  names="$(gh api "repos/$repo/contents/${path%/}?ref=$commit" --jq '.[] | select(.type == "file") | .name')" ||
    die "cannot list $path at $repo $commit"
  [[ -n "$names" ]] || die "$path at $repo $commit holds no file"
  staging="$(mktemp -d)"
  while IFS= read -r name; do
    gh api -H 'Accept: application/vnd.github.raw' "repos/$repo/contents/$path$name?ref=$commit" > "$staging/$name" ||
      die "cannot read $path$name at $repo $commit"
  done <<< "$names"
  mkdir -p "$root/$path"
  while IFS= read -r -d '' name; do
    grep -qxF -- "${name##*/}" <<< "$names" || rm -f -- "$name"
  done < <(find "$root/$path" -mindepth 1 -maxdepth 1 -type f ! -name '.*' -print0)
  while IFS= read -r name; do
    mode=0644
    [[ ! -x "$root/$path$name" ]] || mode=0755
    chmod "$mode" "$staging/$name"
    mv "$staging/$name" "$root/$path$name"
  done <<< "$names"
  rmdir "$staging"
}

# Re-vendors path $2 from its master under root $1 and moves its pin.
refresh_one() {
  local root="$1" path="$2" repo="$3" commit fresh sha
  commit="$(newest_commit "$repo" "$path")" || die "cannot read the newest commit of $path in $repo"
  [[ "$commit" =~ ^[0-9a-f]{40}$ ]] || die "$repo has no commit that touches $path"
  if [[ "$path" == */ ]]; then
    refresh_dir "$root" "$path" "$repo" "$commit"
    sha="$(dir_digest "$root/$path")"
    move_pin "$root/docs/VERSIONS.md" "$path" "$commit" "$sha"
    echo "family-scripts: $path at $repo $commit, sha256 $sha"
    return
  fi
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

# Prints a current, STALE or UNREADABLE line per pinned row under root $1, in
# the form of pin-freshness.sh; exits 2 when a master could not be read, 1
# when a pin is behind, 0 otherwise.
stale() {
  local root="$1" path repo commit want rows newest behind=0 unreadable=0
  rows="$(family_rows "$root/docs/VERSIONS.md")" || die "docs/VERSIONS.md has an unreadable '$TABLE_HEADING' row"
  while IFS=$'\t' read -r path repo commit want; do
    [[ "$commit" != master ]] || continue
    if ! newest="$(newest_commit "$repo" "$path" 2> /dev/null)" || [[ ! "$newest" =~ ^[0-9a-f]{40}$ ]]; then
      printf 'UNREADABLE %s: could not read the newest commit of %s in %s\n' "$path" "$path" "$repo"
      unreadable=1
    elif [[ "$newest" = "$commit" ]]; then
      printf 'current    %s %s@%s\n' "$path" "$repo" "${commit:0:12}"
    else
      printf 'STALE      %s: pinned %s@%s, the master has %s (https://github.com/%s/commits/main/%s); run scripts/checks/family-scripts.sh\n' \
        "$path" "$repo" "${commit:0:12}" "${newest:0:12}" "$repo" "${path%/}"
      behind=1
    fi
  done <<< "$rows"
  [[ "$unreadable" -eq 0 ]] || return 2
  return "$behind"
}

self_test() {
  local work out sha rc tick='`'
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

  # A directory row pins every file of the directory, and a refresh mirrors it.
  mkdir -p "$work/scripts/checks/logos" "$work/scripts/checks/owned-dir"
  printf 'a\n' > "$work/scripts/checks/logos/a.svg"
  printf 'old\n' > "$work/scripts/checks/logos/gone.svg"
  printf 'echo owned\n' > "$work/scripts/checks/owned.sh"
  {
    printf '%s\n\n| Script | Master | Pin |\n|---|---|---|\n' "$TABLE_HEADING"
    printf '| %sscripts/checks/logos/%s | %sFerroHEALTH/Upstream%s | commit %s%s%s, sha256 %s%s%s |\n' \
      "$tick" "$tick" "$tick" "$tick" "$tick" "$(printf 'c%.0s' {1..40})" "$tick" "$tick" "$(dir_digest "$work/scripts/checks/logos")" "$tick"
  } > "$work/docs/VERSIONS.md"
  check "$work" 2> /dev/null || { echo "family-scripts: self-test FAILED: a directory at its pin is refused" >&2; return 1; }
  printf 'b\n' > "$work/scripts/checks/logos/a.svg"
  if check "$work" 2> /dev/null; then
    echo "family-scripts: self-test FAILED: a directory with a changed file passes" >&2
    return 1
  fi
  gh() {
    case "$*" in
      *commits\?path=*) printf '%s\n' "$(printf 'd%.0s' {1..40})" ;;
      *raw*contents/scripts/checks/logos/a.svg*) printf 'a v2\n' ;;
      *raw*contents/scripts/checks/logos/new.svg*) printf 'new\n' ;;
      *contents/scripts/checks/logos\?ref=*) printf 'a.svg\nnew.svg\n' ;;
      *) return 1 ;;
    esac
  }
  refresh "$work" scripts/checks/logos/ > /dev/null
  [[ "$(cat "$work/scripts/checks/logos/a.svg")" == 'a v2' && -f "$work/scripts/checks/logos/new.svg" && ! -e "$work/scripts/checks/logos/gone.svg" ]] ||
    { echo "family-scripts: self-test FAILED: a directory refresh did not mirror the master" >&2; return 1; }
  check "$work" 2> /dev/null || { echo "family-scripts: self-test FAILED: a refreshed directory is refused" >&2; return 1; }

  # --stale reads each pin against the master's newest commit.
  out="$(stale "$work")" || { echo "family-scripts: self-test FAILED: a pin at the master's newest commit reads stale" >&2; return 1; }
  [[ "$out" == current* ]] || { echo "family-scripts: self-test FAILED: --stale said $out" >&2; return 1; }
  gh() { case "$*" in *commits\?path=*) printf '%s\n' "$(printf 'e%.0s' {1..40})" ;; *) return 1 ;; esac; }
  if out="$(stale "$work")"; then
    echo "family-scripts: self-test FAILED: a pin behind the master passes --stale" >&2
    return 1
  fi
  [[ "$out" == "STALE      scripts/checks/logos/: pinned FerroHEALTH/Upstream@dddddddddddd, the master has eeeeeeeeeeee"* ]] ||
    { echo "family-scripts: self-test FAILED: --stale said $out" >&2; return 1; }
  gh() { return 1; }
  out="$(stale "$work")" && rc=0 || rc=$?
  [[ "$rc" -eq 2 && "$out" == UNREADABLE* ]] || { echo "family-scripts: self-test FAILED: an unreadable master gave $rc: $out" >&2; return 1; }
  unset -f gh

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
  --stale)
    command -v gh > /dev/null 2>&1 || die "gh is not installed"
    stale "$root"
    ;;
  --self-test) self_test ;;
  -*) die "usage: scripts/checks/family-scripts.sh [--check | --stale | --self-test | PATH...]" ;;
  *)
    command -v gh > /dev/null 2>&1 || die "gh is not installed"
    refresh "$root" "$@"
    ;;
esac

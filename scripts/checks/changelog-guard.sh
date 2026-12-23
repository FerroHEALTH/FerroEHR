#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The changelog guard (no specification governs it: our own design): a pull
# request that changes a user-visible surface records its effect in the
# changelog, as a fragment under changelog.d/ (any file there but the README).
# scripts/release/changelog.sh --check judges the fragment's form; this guard
# asks whether there is one, and refuses a change that writes an entry under
# [Unreleased] in CHANGELOG.md, the section two open pull requests would
# conflict on.
#
#   changelog-guard.sh [--waived] <base-ref> [head-ref]
#   changelog-guard.sh --self-test
#
# The user-visible surfaces are app/, crates/, deploy/, docker/, the compose
# files and the Cargo manifests; a change that touches none needs no entry. An
# edit of CHANGELOG.md outside [Unreleased] (the release cut, or a correction
# of a released section) counts as the change's record. --waived is the CI
# form when the `no-changelog` label is set: the entry is not required, and an
# entry written under [Unreleased] is still refused. This script reads no
# labels.
#
# The cut of a pre-release needs no entry: its notes are composed at the tag
# from the fragments, which it leaves alone (docs/release.md). It is known by
# its diff: it stamps a new vX.Y.Z-<pre> workspace version, and of the surfaces
# it changes the version lines of the Cargo manifests and the chart's version
# facts alone.
#
# The change is what the head added since it forked from the base, read from
# the diff against the merge base of the two, so a fragment that reached the
# base after the fork is never counted as the change's own.
#
# Exit 0 when the change passes, 1 when it carries no entry or writes under
# [Unreleased], and 2 on a usage error or a base and head with no merge base.
set -euo pipefail

readonly SURFACES='^(app/|crates/|deploy/|docker/|docker-compose|Cargo\.toml|Cargo\.lock)'
# The surfaces a pre-release cut stamps.
readonly STAMPED='^(Cargo\.toml|Cargo\.lock|deploy/helm/ferroehr/(Chart\.yaml|README\.md)|deploy/helm/golden/[^/]+\.yaml)$'

# The self-test builds a stub repository in a temporary directory, with a copy
# of this script in it, and runs the guard there as CI does: the base is
# main's tip and the head is the branch.
self_test() {
  local script status cut name version dependency
  # Global, so the EXIT trap still sees it after the function returns.
  work="$(mktemp -d)"
  # git writes its objects read-only, so the tree is made writable before it
  # is removed.
  trap 'chmod -R u+w "$work" && rm -r -- "$work"' EXIT
  script="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/$(basename "${BASH_SOURCE[0]}")"
  mkdir -p "$work/scripts/checks" "$work/changelog.d" "$work/app" "$work/docs"
  cp "$script" "$work/scripts/checks/changelog-guard.sh"

  # A repository of its own, so no global hook, signing key or identity of the
  # caller's reaches it.
  stub_git() {
    git -C "$work" -c user.name=self-test -c user.email=self-test@example.org \
      -c commit.gpgsign=false -c core.hooksPath=/dev/null "$@"
  }
  commit() {
    local message="$1"
    stub_git add -A
    stub_git commit -q -m "$message"
  }
  branch() {
    local name="$1"
    stub_git checkout -q main
    stub_git checkout -q -b "$name"
  }
  code() { echo 'more code' >> "$work/app/code.txt"; }
  # unreleased TEXT: CHANGELOG.md with TEXT as the body of [Unreleased].
  unreleased() {
    printf '# Changelog\n\n## [Unreleased]\n%s\n## [1.0.0] - 2026-10-01\n\n### Added\n\n- The first release.\n\n[unreleased]: https://example.org/r/compare/v1.0.0...HEAD\n' \
      "$1" > "$work/CHANGELOG.md"
  }
  # expect NAME WANT BRANCH [FLAG]: the guard over BRANCH against main exits
  # WANT.
  expect() {
    local name=$1 want=$2 branch=$3 flag=${4:-}
    status=0
    (cd "$work" && bash scripts/checks/changelog-guard.sh ${flag:+"$flag"} "${base_ref:-main}" "$branch") > "$work/out" 2>&1 || status=$?
    if [[ "$status" -ne "$want" ]]; then
      echo "changelog-guard: self-test failed: $name exited $status, wanted $want." >&2
      cat "$work/out" >&2
      exit 1
    fi
  }
  says() {
    local name=$1 text=$2
    grep -q "$text" "$work/out" || {
      echo "changelog-guard: self-test failed: $name did not say \"$text\"." >&2
      cat "$work/out" >&2
      exit 1
    }
  }

  stub_git init -q -b main
  unreleased ''
  printf 'The fragment format.\n' > "$work/changelog.d/README.md"
  printf -- '- An entry already released.\n' > "$work/changelog.d/1-old.added.md"
  echo 'code' > "$work/app/code.txt"
  echo 'a page' > "$work/docs/page.md"
  commit "the fork point"

  branch fragment
  code
  printf -- '- An entry.\n' > "$work/changelog.d/2-new.added.md"
  commit "a change with a fragment"
  branch unreleased
  code
  printf -- '- An entry.\n' > "$work/changelog.d/2-new.added.md"
  unreleased $'\n### Added\n\n- An entry written into CHANGELOG.md.\n'
  commit "a change with a fragment that also writes under [Unreleased]"
  branch cut
  code
  stub_git rm -q -- changelog.d/1-old.added.md
  printf '# Changelog\n\n## [Unreleased]\n\n## [1.1.0] - 2026-10-02\n\n### Added\n\n- An entry already released.\n\n## [1.0.0] - 2026-10-01\n\n### Added\n\n- The first release.\n\n[unreleased]: https://example.org/r/compare/v1.1.0...HEAD\n' \
    > "$work/CHANGELOG.md"
  commit "the release cut"
  branch none
  code
  commit "a change with no entry"
  branch invisible
  echo 'a clearer page' >> "$work/docs/page.md"
  commit "a change to no user-visible surface"
  branch readme
  code
  echo 'A clearer note.' >> "$work/changelog.d/README.md"
  commit "a change to the README alone"
  branch reworded
  code
  printf -- '- An entry, reworded.\n' > "$work/changelog.d/1-old.added.md"
  commit "a change that rewords a fragment it did not add"
  branch removed
  code
  stub_git rm -q -- changelog.d/1-old.added.md
  commit "a change that removes a fragment"
  branch moved
  unreleased $'\n### Fixed\n\n- An entry a change moves out.\n'
  commit "an entry under [Unreleased]"
  stub_git checkout -q -b moved-out
  code
  unreleased ''
  printf -- '- An entry a change moves out.\n' > "$work/changelog.d/3-moved.fixed.md"
  commit "the entry moves into a fragment"
  # A CHANGELOG.md whose [Unreleased] heading is its last line, and the cut
  # that adds a blank line under it before the new version's section (#5367).
  branch bare
  printf '# Changelog\n\n## [Unreleased]\n' > "$work/CHANGELOG.md"
  commit "an empty [Unreleased] as the last line"
  stub_git checkout -q -b bare-cut
  printf '# Changelog\n\n## [Unreleased]\n\n## [1.0.0] - 2026-10-01\n\n### Added\n\n- The first release.\n' > "$work/CHANGELOG.md"
  commit "the cut under an empty [Unreleased]"

  # The cut of a pre-release, and what is no such cut.
  # stamped VERSION DEPENDENCY: the two Cargo files with both versions.
  stamped() {
    local version=$1 dependency=$2
    printf '[workspace]\nmembers = ["app/*"]\n\n[workspace.package]\nversion = "%s"\n\n[workspace.dependencies]\nother = "%s"\n' \
      "$version" "$dependency" > "$work/Cargo.toml"
    printf '[[package]]\nname = "app"\nversion = "%s"\n\n[[package]]\nname = "other"\nversion = "%s"\n' \
      "$version" "$dependency" > "$work/Cargo.lock"
    mkdir -p "$work/deploy/helm/ferroehr" "$work/deploy/helm/golden"
    printf 'version: %s\ntype: application\n' "$version" | tee "$work/deploy/helm/ferroehr/Chart.yaml" > "$work/deploy/helm/golden/default.yaml"
  }
  branch stable-tree
  stamped 1.0.0 3.0.0
  commit "the tree of a stable release"
  stub_git checkout -q -b rc1
  stamped 1.1.0-rc1 3.0.0
  commit "the tree of a pre-release"
  for cut in "rc2 1.1.0-rc2 3.0.0" "rc2-code 1.1.0-rc2 3.0.0" "rc2-chart 1.1.0-rc2 3.0.0" \
    "rc2-dependency 1.1.0-rc2 3.1.0" "rc2-removed 1.1.0-rc2 3.0.0" "rc2-chart-line 1.1.0-rc2 3.0.0" \
    "rc2-chart-less 1.1.0-rc2 3.0.0" "stable 1.1.0 3.0.0" "golden 1.1.0-rc1 3.0.0" "dependency 1.1.0-rc1 3.1.0"; do
    read -r name version dependency <<<"$cut"
    stub_git checkout -q rc1
    stub_git checkout -q -b "$name"
    stamped "$version" "$dependency"
    case "$name" in
      rc2-code) code ;;
      rc2-chart) printf 'replicas: 2\n' > "$work/deploy/helm/ferroehr/values.yaml" ;;
      rc2-chart-line) printf 'version: %s\ntype: library\n' "$version" > "$work/deploy/helm/ferroehr/Chart.yaml" ;;
      rc2-chart-less) printf 'version: %s\n' "$version" > "$work/deploy/helm/ferroehr/Chart.yaml" ;;
      # The manifests alone, so the chart does not speak for the version.
      stable) stub_git checkout -q rc1 -- deploy ;;
      golden) echo 'replicas: 2' >> "$work/deploy/helm/golden/default.yaml" ;;
      rc2-removed) printf '[workspace]\nmembers = ["app/*"]\n\n[workspace.package]\nversion = "%s"\n' "$version" > "$work/Cargo.toml" ;;
      *) ;;
    esac
    commit "$name"
  done

  stub_git checkout -q main
  printf -- '- An entry from main.\n' > "$work/changelog.d/4-main.fixed.md"
  commit "main gains a fragment after every branch forked"

  expect "a change that adds a fragment" 0 fragment
  expect "a change that writes under [Unreleased]" 1 unreleased
  says "the [Unreleased] refusal" 'writes under \[Unreleased\]'
  expect "a waived change that writes under [Unreleased]" 1 unreleased --waived
  expect "the release cut" 0 cut
  expect "a change with no entry, behind a main that gained a fragment" 1 none
  says "the refusal" 'no changelog entry'
  expect "a waived change with no entry" 0 none --waived
  expect "a change to no user-visible surface" 0 invisible
  expect "a change to the README alone" 1 readme
  expect "a change that rewords a fragment it did not add" 1 reworded
  expect "a change that removes a fragment" 1 removed
  base_ref=moved expect "a change that moves an [Unreleased] entry into a fragment" 0 moved-out
  says "the moved entry" "adds the fragment"
  base_ref=bare expect "a cut that adds a blank line under an empty [Unreleased]" 0 bare-cut --waived
  base_ref=rc1 expect "the cut of a pre-release" 0 rc2
  says "the pre-release cut" "cuts the pre-release 1.1.0-rc2"
  base_ref=stable-tree expect "the first pre-release after a stable release" 0 rc1
  base_ref=rc1 expect "a pre-release cut that also changes code" 1 rc2-code
  base_ref=rc1 expect "a pre-release cut that also changes the chart" 1 rc2-chart
  base_ref=rc1 expect "a pre-release cut that also moves a dependency" 1 rc2-dependency
  base_ref=rc1 expect "a pre-release cut that also removes a dependency" 1 rc2-removed
  base_ref=rc1 expect "a pre-release cut that also changes the chart's own facts" 1 rc2-chart-line
  base_ref=rc1 expect "a pre-release cut that also drops one of the chart's facts" 1 rc2-chart-less
  base_ref=rc1 expect "a golden changed under the same pre-release version" 1 golden
  base_ref=rc1 expect "a stable version stamped without its section" 1 stable
  base_ref=rc1 expect "a dependency moved under a pre-release version" 1 dependency
  echo "changelog-guard: self-test passed."
}

if [[ "${1:-}" = "--self-test" && $# -eq 1 ]]; then
  self_test
  exit 0
fi

cd "$(dirname "$0")/../.."

waived=0
if [[ "${1:-}" = "--waived" ]]; then
  waived=1
  shift
fi
if [[ $# -lt 1 || $# -gt 2 || -z "${1:-}" || "${1:-}" = -* ]]; then
  echo "usage: changelog-guard.sh [--waived] <base-ref> [head-ref] | --self-test" >&2
  exit 2
fi
base="$1"
head="${2:-HEAD}"

if ! fork="$(git merge-base "$base" "$head")"; then
  echo "changelog-guard: $base and $head have no merge base; check out the full history (fetch-depth: 0)." >&2
  exit 2
fi

# The lines the change adds to the [Unreleased] body of the head's
# CHANGELOG.md: the body runs from its heading to the next version heading or
# the link reference block, and a blank line is no entry.
written=""
if git cat-file -e "$head:CHANGELOG.md" 2> /dev/null; then
  read -r first last < <(git show "$head:CHANGELOG.md" | awk '
    !start && /^## \[Unreleased\][[:space:]]*$/ { start = NR; next }
    start && (/^## \[/ || /^\[[^]]+\]: /) { print start + 1, NR - 1; found = 1; exit }
    END { if (!found) print (start ? start + 1 : 0), (start ? NR : -1) }
  ')
  written="$(git diff --no-renames -U0 "$fork" "$head" -- CHANGELOG.md | awk -v first="$first" -v last="$last" '
    /^@@ / {
      split($3, range, ",")
      line = substr(range[1], 2) + 0
      next
    }
    /^\+\+\+ / { next }
    /^\+/ {
      text = substr($0, 2)
      if (line >= first && line <= last && text ~ /[^[:space:]]/) print "  CHANGELOG.md:" line ": " text
      line++
    }
  ')"
fi
if [[ -n "$written" ]]; then
  echo "::error::the change writes under [Unreleased] in CHANGELOG.md; move each entry into a fragment, changelog.d/<issue>-<kebab-slug>.<section>.md, as changelog.d/README.md describes:" >&2
  echo "$written" >&2
  exit 1
fi

if [[ "$waived" -eq 1 ]]; then
  echo "changelog-guard: waived; the change writes nothing under [Unreleased]."
  exit 0
fi

touched=$(git diff --no-renames --name-only "$fork" "$head")
if ! grep -qE "$SURFACES" <<<"$touched"; then
  echo "changelog-guard: the change touches no user-visible surface; no entry is required."
  exit 0
fi

# workspace_version REF: the version of [workspace.package] in REF's Cargo.toml.
workspace_version() {
  local ref=$1
  git show "$ref:Cargo.toml" 2> /dev/null | awk -F'"' '
    /^\[/ { inside = ($0 == "[workspace.package]") }
    inside && /^version = "/ && !seen { print $2; seen = 1 }'
}

# pre_release_cut: whether the change only stamps a new pre-release version.
pre_release_cut() {
  local version old others changed added removed
  version="$(workspace_version "$head")"
  [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+-[0-9A-Za-z.-]+$ ]] || return 1
  old="$(workspace_version "$fork")"
  [[ -n "$old" && "$version" != "$old" ]] || return 1
  others="$(grep -E "$SURFACES" <<<"$touched" | grep -vE "$STAMPED" || true)"
  [[ -z "$others" ]] || return 1
  # Every other line, such as a dependency added, moved or removed, is a change
  # of its own. The README and the goldens are rendered from the chart.
  changed="$(git diff --no-renames -U0 "$fork" "$head" -- Cargo.toml Cargo.lock | grep -E '^[-+][^-+]' |
    grep -vxF -e "+version = \"$version\"" -e "-version = \"$old\"" || true)"
  [[ -z "$changed" ]] || return 1
  read -r added removed _ < <(git diff --no-renames --numstat "$fork" "$head" -- deploy/helm/ferroehr/Chart.yaml)
  [[ "${added:-0}" == "${removed:-0}" ]] || return 1
  changed="$(git diff --no-renames -U0 "$fork" "$head" -- deploy/helm/ferroehr/Chart.yaml | grep -E '^[+][^+]' |
    grep -vF -e "-${version#*-}" || true)"
  [[ -z "$changed" ]]
}
if pre_release_cut; then
  echo "changelog-guard: the change cuts the pre-release $(workspace_version "$head"), whose notes the tag composes from the fragments; no entry is required."
  exit 0
fi

# A rename is read as a removal and an addition, so a fragment renamed into
# place counts as added and one renamed away does not.
added="$(git diff --no-renames --name-only --diff-filter=A "$fork" "$head" -- 'changelog.d/*' ':!changelog.d/README.md')"
if [[ -n "$added" ]]; then
  echo "changelog-guard: the change adds the fragment(s):"
  while IFS= read -r path; do echo "  $path"; done <<<"$added"
  exit 0
fi
if [[ -n "$(git diff --name-only "$fork" "$head" -- CHANGELOG.md)" ]]; then
  echo "changelog-guard: the change edits CHANGELOG.md outside [Unreleased]."
  exit 0
fi
echo "::error::no changelog entry: the change touches a user-visible surface (app/, crates/, deploy/, docker/, the compose files, the Cargo manifests); add a fragment, changelog.d/<issue>-<kebab-slug>.<section>.md, as changelog.d/README.md describes, or apply the 'no-changelog' label when the change has no user-visible effect." >&2
exit 1

#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
#
# The facts of a release the packaged Helm chart carries and the committed one
# does not: its Artifact Hub change list, its image tags and, for a
# pre-release, the pre-release mark (no specification governs this: our own
# design). build-chart.yml runs it before `helm package`; the release plan and
# the preflight run it over a copy of the tree, so a chart that cannot be
# annotated stops a release before anything is built (#8094).
#
#   chart-annotations.sh release <version>
#       Annotates the chart of the release <version>.
#   chart-annotations.sh between <version>
#       Annotates a chart published between releases, <version> its appVersion.
#   chart-annotations.sh check <version>
#       Runs `release <version>` over a copy of the tree and reads the result
#       back with helm. Changes nothing.
#   chart-annotations.sh --self-test
#       Proves each mode over a stub tree.
#
# Where the changes come from: a stable release has its `## [X.Y.Z]` section in
# CHANGELOG.md. A pre-release has none, and its changes are the fragments under
# changelog.d/, which `changelog.sh --preview` folds into [Unreleased], as the
# release notes read them (docs/release.md). Between releases they are the
# fragments too, or the section of <version> when there is no fragment.
#
# The tree is the caller's working directory, not this script's: the recovery of
# an older tag runs main's script over the tag's tree. Exit 1 when a fact is
# missing, 2 on a usage error.
set -euo pipefail

usage() {
  echo "usage: chart-annotations.sh release <version> | between <version> | check <version> | --self-test" >&2
  exit 2
}

die() {
  echo "::error::chart-annotations: $*" >&2
  exit 1
}

readonly CHART=deploy/helm/ferroehr/Chart.yaml

# prerelease VERSION: any suffix after a hyphen marks one, as
# .github/actions/release-kind has it.
prerelease() { [[ "$1" == *-* ]]; }

# annotate MODE VERSION: writes the facts into the chart of the tree.
annotate() {
  local mode="$1" version="$2" section="$2" preview=""
  [[ -f "$CHART" ]] || die "$PWD holds no $CHART"
  if [[ "$mode" == between ]] || prerelease "$version"; then
    preview="$(mktemp)"
    bash scripts/release/changelog.sh --preview >"$preview" || die "the changelog's preview did not compose"
    if awk '/^## \[Unreleased\]/ { on = 1; next } /^## \[/ { exit } on && /^- / { found = 1 } END { exit !found }' "$preview"; then
      section=Unreleased
    elif prerelease "$version"; then
      die "no fragment under changelog.d/, so $version would list no change"
    else
      echo "no fragment under changelog.d/: the chart lists the section of $version"
    fi
  fi
  if [[ "$section" == Unreleased ]]; then
    CHANGELOG="$preview" bash deploy/helm/artifacthub-changes.sh "$section" --inject
  else
    bash deploy/helm/artifacthub-changes.sh "$section" --inject
  fi
  [[ -z "$preview" ]] || rm -- "$preview"
  bash deploy/helm/release-facts.sh "$version"
  if [[ "$mode" == release ]] && prerelease "$version"; then
    printf '  artifacthub.io/prerelease: "true"\n' >>"$CHART"
  fi
}

# check VERSION: annotates a copy of the tree and has helm read it.
check() {
  local version="$1" copy shown
  copy="$(mktemp -d)"
  # shellcheck disable=SC2064 # expand now: $copy is local and gone at EXIT time
  trap "rm -r -- '$copy'" EXIT
  tar -cf - CHANGELOG.md changelog.d deploy/helm scripts/lib scripts/release | tar -xf - -C "$copy"
  (cd "$copy" && annotate release "$version")
  shown="$(helm show chart "$copy/deploy/helm/ferroehr")" || die "helm does not read the annotated chart"
  grep -q '^  artifacthub.io/changes: ' <<<"$shown" || die "the annotated chart lists no changes"
  if prerelease "$version"; then
    grep -q '^  artifacthub.io/prerelease: "true"$' <<<"$shown" || die "the chart of $version is not marked a pre-release"
  fi
  echo "chart-annotations: the chart takes the facts of $version, with $(grep -c '^    - kind: ' <<<"$shown") changes."
}

self_test() {
  local here root fails=0 out rc
  here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
  root="$(cd "$here/../.." && pwd)"
  stub="$(mktemp -d)"
  trap 'rm -r -- "$stub"' EXIT
  # tree FRAGMENTS: a fresh stub tree with the repository's own scripts and
  # chart facts, a changelog with 1.0.0 as its one release, and a fragment
  # when FRAGMENTS is `fragments`.
  tree() {
    local fragments="$1"
    rm -rf "${stub:?}/tree"
    mkdir -p "$stub/tree/changelog.d" "$stub/tree/scripts" "$stub/tree/deploy/helm"
    cp -R "$root/scripts/release" "$root/scripts/lib" "$stub/tree/scripts/"
    cp "$root"/deploy/helm/artifacthub-changes.{sh,awk} "$root/deploy/helm/release-facts.sh" "$stub/tree/deploy/helm/"
    mkdir -p "$stub/tree/deploy/helm/ferroehr"
    cp "$root"/deploy/helm/ferroehr/{Chart.yaml,README.md} "$stub/tree/deploy/helm/ferroehr/"
    printf 'The fragment format.\n' >"$stub/tree/changelog.d/README.md"
    [[ "$fragments" != fragments ]] || printf -- '- A change still in a fragment.\n' >"$stub/tree/changelog.d/7-new.added.md"
    printf '%s\n' '# Changelog' '' '## [Unreleased]' '' '## [1.0.0] - 2026-10-12' '' '### Fixed' '' '- A change of the release.' '' \
      '[unreleased]: https://example.org/r/compare/v1.0.0...HEAD' '[1.0.0]: https://example.org/r/releases/tag/v1.0.0' \
      >"$stub/tree/CHANGELOG.md"
  }
  # expect NAME WANT_RC WANT ABSENT -- ARGUMENTS...: runs this script over the
  # stub tree; WANT stands in the chart or, on a refusal, in the output, and
  # ABSENT does not.
  expect() {
    local name="$1" want_rc="$2" want="$3" absent="$4" text
    shift 5
    rc=0
    out="$(cd "$stub/tree" && bash "$here/chart-annotations.sh" "$@" 2>&1)" || rc=$?
    text="$out"
    [[ "$want_rc" -ne 0 ]] || text="$(cat "$stub/tree/$CHART")"
    if [[ "$rc" -ne "$want_rc" || "$text" != *"$want"* || (-n "$absent" && "$text" == *"$absent"*) ]]; then
      echo "FAIL: $name (exit $rc): $out" >&2
      fails=$((fails + 1))
    else
      echo "ok: $name"
    fi
  }
  tree fragments
  expect "a pre-release without a section lists the fragments" 0 "A change still in a fragment" "A change of the release" -- release 1.1.0-rc1
  tree fragments
  expect "a pre-release is marked one" 0 'artifacthub.io/prerelease: "true"' "" -- release 1.1.0-rc1
  tree fragments
  expect "a pre-release's image tags are its own" 0 "ghcr.io/ferrohealth/ferroehr:1.1.0-rc1 " "" -- release 1.1.0-rc1
  tree none
  expect "a pre-release without a fragment is refused" 1 "would list no change" "" -- release 1.1.0-rc1
  tree none
  expect "a stable release lists its section" 0 "A change of the release" 'artifacthub.io/prerelease: "true"' -- release 1.0.0
  tree none
  expect "a stable release without a section is refused" 1 "no '## [1.1.0]' section" "" -- release 1.1.0
  tree fragments
  expect "a chart between releases lists the fragments" 0 "A change still in a fragment" 'artifacthub.io/prerelease: "true"' -- between 1.0.0
  tree none
  expect "a chart between releases without a fragment lists its release" 0 "A change of the release" "" -- between 1.0.0
  expect "an annotated chart is not annotated twice" 1 "already carries artifacthub.io/changes" "" -- between 1.0.0
  if [[ "$fails" -ne 0 ]]; then
    echo "chart-annotations: self-test FAILED ($fails)" >&2
    return 1
  fi
  echo "chart-annotations: self-test OK."
}

case "${1:-}" in
  release | between)
    [[ $# -eq 2 ]] || usage
    annotate "$1" "$2"
    ;;
  check)
    [[ $# -eq 2 ]] || usage
    check "$2"
    ;;
  --self-test)
    [[ $# -eq 1 ]] || usage
    self_test
    ;;
  *) usage ;;
esac

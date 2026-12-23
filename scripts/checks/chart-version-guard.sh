#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
#
# A change to PACKAGED chart content (`deploy/helm/ferroehr/**`) carries a
# chart version nobody has: one higher than the newest release tag's.
#
#   scripts/checks/chart-version-guard.sh <base> [head]
#   scripts/checks/chart-version-guard.sh --self-test
#
# Between two release tags the chart may change under one unchanged version, so
# two pull requests never fight over the number. Once a release tag carries a
# version, the next change to the chart takes a higher one. The answer comes
# from the tags alone, so the guard works offline. The newest release tag is
# the highest `vX.Y.Z` or `vX.Y.Z-rcN` by version.
#
# What the tags cannot show is a chart published between releases without a
# tag (`publish-chart.yml`): whoever publishes one raises the chart version on
# main in the next pull request. When that is forgotten, nothing is
# overwritten. The release preflight asks the registry and refuses
# (`scripts/release/plan.sh`, check_chart_unpublished), and so does the publish
# lane.
#
# The value overlays, the golden renders, the validator and the helm pin live
# one level up and ship in nothing, so a change to those needs no version. No
# specification governs this: our own design. Exit 0 when the change stands, 1
# when it does not or when no release tag can be read, 2 on a usage error.
set -euo pipefail

readonly CHART=deploy/helm/ferroehr

# shellcheck source=scripts/lib/changed-paths.sh
. "$(dirname "${BASH_SOURCE[0]}")/../lib/changed-paths.sh"

# version_key: each version on stdin as a sortable line, "<key> <version>": the
# three numbers, then a stable version above its candidates, then the
# candidate's number. A version of another shape is left out.
version_key() {
  sed -nE 's/^(v?([0-9]+)\.([0-9]+)\.([0-9]+)(-rc([0-9]+))?)$/\2 \3 \4 \6 \1/p' \
    | awk 'NF == 4 { print $1, $2, $3, 1, 0, $4; next } { print $1, $2, $3, 0, $4, $5 }'
}

# highest: the highest version on stdin, or nothing.
highest() {
  version_key | sort -k1,1n -k2,2n -k3,3n -k4,4n -k5,5n | awk '{ last = $6 } END { print last }'
}

# chart_version REV: the chart's `version` at REV.
chart_version() {
  local rev="$1"
  git show "$rev:$CHART/Chart.yaml" | awk '$1 == "version:" { print $2; exit }'
}

guard() {
  local base="$1" head="$2" changed tag taken version
  changed="$(change_paths "$base" "$head" "$CHART")" || return 1
  if [[ -z "$changed" ]]; then
    echo "chart-version-guard: no packaged chart content changed."
    return 0
  fi
  tag="$(git tag --list 'v*' | highest)"
  if [[ -z "$tag" ]]; then
    echo "::error::chart-version-guard: no release tag can be read, so nothing says which chart version is taken. Check out with the tags (fetch-tags: true)." >&2
    return 1
  fi
  taken="$(chart_version "$tag")"
  version="$(chart_version "$head")"
  if [[ -z "$(version_key <<<"$version")" || -z "$(version_key <<<"$taken")" ]]; then
    echo "::error::chart-version-guard: the chart version '$version', or '$taken' at $tag, is not X.Y.Z or X.Y.Z-rcN." >&2
    return 1
  fi
  if [[ "$version" == "$taken" || "$(printf '%s\n' "$version" "$taken" | highest)" != "$version" ]]; then
    echo "::error::chart-version-guard: this change touches packaged chart content ($CHART/) under chart version $version, and release $tag carries $taken. Raise \`version\` in $CHART/Chart.yaml above it (SemVer over the chart's values schema and rendered output) and run deploy/helm/validate.sh --update." >&2
    return 1
  fi
  echo "chart-version-guard: chart $version is above $taken, which release $tag carries."
}

# Drives the guard over a scratch repository: one release tag at chart
# 2.0.0-rc9, then one branch per case.
self_test() {
  local tmp failures=0 script
  script="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/$(basename "${BASH_SOURCE[0]}")"
  tmp="$(mktemp -d)"
  # shellcheck disable=SC2064 # expand $tmp now, while it is still in scope
  trap "rm -rf '$tmp'" RETURN
  commit() { git add -A && git -c user.name=t -c user.email=t@invalid -c commit.gpgsign=false commit -qm "$1"; }
  # $1 = case, $2 = exit wanted, $3 = text wanted, $4 = chart version, $5 = file changed
  expect() {
    local name="$1" want="$2" text="$3" version="$4" file="$5" out rc=0
    git checkout -q -B change main
    printf 'version: %s\n' "$version" >"$CHART/Chart.yaml"
    echo changed >>"$file"
    commit "$name"
    out="$(bash "$script" main change 2>&1)" || rc=$?
    if [[ "$rc" -eq "$want" && "$out" == *"$text"* ]]; then
      echo "ok: $name"
    else
      echo "FAIL: $name (exit $rc, wanted $want): $out" >&2
      failures=$((failures + 1))
    fi
  }
  pushd "$tmp" >/dev/null
  git init -q -b main .
  mkdir -p "$CHART" deploy/helm/golden
  printf 'version: 2.0.0-rc8\n' >"$CHART/Chart.yaml"
  touch "$CHART/values.yaml" deploy/helm/golden/default.yaml
  commit "the release before"
  git -c tag.gpgsign=false tag v1.0.0-rc9
  printf 'version: 2.0.0-rc9\n' >"$CHART/Chart.yaml"
  commit "the newest release"
  git -c tag.gpgsign=false tag v1.0.0-rc10
  expect "changed content under the newest tag's version is refused" 1 \
    "release v1.0.0-rc10 carries 2.0.0-rc9" 2.0.0-rc9 "$CHART/values.yaml"
  expect "changed content under a higher, unpublished version passes" 0 \
    "2.0.0-rc10 is above 2.0.0-rc9" 2.0.0-rc10 "$CHART/values.yaml"
  expect "changed content under a lower version is refused" 1 \
    "under chart version 2.0.0-rc8" 2.0.0-rc8 "$CHART/values.yaml"
  expect "a change outside the packaged chart passes" 0 \
    "no packaged chart content changed" 2.0.0-rc9 deploy/helm/golden/default.yaml
  # A second change under the version main already raised.
  git checkout -q main
  printf 'version: 2.0.0\n' >"$CHART/Chart.yaml"
  commit "main raised the version"
  expect "a second change under the version main raised passes" 0 \
    "2.0.0 is above 2.0.0-rc9" 2.0.0 "$CHART/values.yaml"
  git tag -d v1.0.0-rc9 v1.0.0-rc10 >/dev/null
  expect "a checkout without release tags says so" 1 "no release tag can be read" 2.0.0 "$CHART/values.yaml"
  popd >/dev/null
  if [[ "$failures" -gt 0 ]]; then
    echo "chart-version-guard: self-test FAILED ($failures)" >&2
    return 1
  fi
  echo "chart-version-guard: self-test OK."
}

case "${1:-}" in
  --self-test) self_test ;;
  "" | -*)
    echo "usage: scripts/checks/chart-version-guard.sh <base> [head] | --self-test" >&2
    exit 2
    ;;
  *) guard "$1" "${2:-HEAD}" ;;
esac

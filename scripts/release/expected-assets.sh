#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The release-wide assets `finalize-release` refuses to publish without, each
# with the job of .github/workflows/release.yml that attaches it. The publish
# check reads the list from here, so the list and its producers are one.
#
# A job that is advisory on a release candidate (its steps continue past a
# failure on a pre-release, docs/release.md) must attach its asset whatever
# it reached, or a candidate it judged unfavourably is never published. The
# self-test holds that: it finds the advisory jobs in release.yml, refuses an
# asset of one that has no record writer, and runs the performance job's
# writer as an unjudged candidate run would. No specification governs this:
# our own design.
#
# Usage:
#   scripts/release/expected-assets.sh list <tag>       the asset names, one a line
#   scripts/release/expected-assets.sh producers <tag>  "<asset> <job>" a line
#   scripts/release/expected-assets.sh --self-test
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

usage() {
  sed -n '/^# Usage:$/,/^[^#]/p' "${BASH_SOURCE[0]}" | sed -n '/^#/s/^# \{0,1\}//p' >&2
  exit 2
}

producers() {
  local tag="$1"
  cat <<EOF
ferroehr-${tag}.spdx.json github-release
docker-compose.yml github-release
docker-compose.yml.sha256sum github-release
docker-compose.keycloak.yml github-release
docker-compose.caddy.yml github-release
Caddyfile github-release
docker-compose.observability.yml github-release
docker-compose.db-publish.yml github-release
ferroehr-${tag}-information-sheet.md github-release
ferroehr-${tag}-instructions-for-use.md github-release
ferroehr-${tag}-logging-performance.md performance
ferroehr-${tag}-vulnerability-record.json vulnerability-record
ferroehr-${tag}-trivy-reports.tar.gz vulnerability-record
ferroehr-${tag}-image-amd64.debug debug-symbols
ferroehr-${tag}-image-arm64.debug debug-symbols
EOF
}

# advisory_jobs: the jobs of release.yml with a step that continues past a
# failure on a pre-release, or that a reusable call marks advisory.
advisory_jobs() {
  awk '
    /^  [a-z0-9_-]+:$/ { job = $1; sub(/:$/, "", job) }
    /continue-on-error: \$\{\{ needs\.plan\.outputs\.is-prerelease == .true. \}\}/ { print job }
  ' "$ROOT/.github/workflows/release.yml" | sort -u
}

self_test() {
  local tag=v9.9.9-rc1 fails=0 dir asset job advisory
  dir="$(mktemp -d)"
  advisory="$(advisory_jobs)"
  if ! grep -qx performance <<<"$advisory"; then
    echo "expected-assets self-test: release.yml no longer makes the performance job advisory on a pre-release; review this list" >&2
    fails=$((fails + 1))
  fi
  while read -r asset job; do
    grep -qx "$job" <<<"$advisory" || continue
    case "$job" in
    performance)
      # An unjudged candidate run: the evaluation did not complete and the
      # gate gave no verdict, and the record must still carry the name.
      (cd "$dir" && AUDIT_OUTCOME=failure bash "$ROOT/scripts/perf/logging-record.sh" \
        "$tag" true "$dir/none" "$dir/none" "$dir/$asset") >/dev/null 2>&1 || true
      if [[ ! -s "$dir/$asset" ]]; then
        echo "expected-assets self-test: an unjudged candidate run does not write $asset" >&2
        fails=$((fails + 1))
      fi
      ;;
    *)
      echo "expected-assets self-test: $asset comes from $job, which is advisory on a pre-release and has no record writer" >&2
      fails=$((fails + 1))
      ;;
    esac
  done < <(producers "$tag")
  if ! grep -q 'scripts/perf/logging-record.sh' "$ROOT/.github/workflows/release.yml"; then
    echo "expected-assets self-test: the performance job does not write its record with scripts/perf/logging-record.sh" >&2
    fails=$((fails + 1))
  fi
  if ! grep -q 'scripts/release/expected-assets.sh list' "$ROOT/.github/workflows/release.yml"; then
    echo "expected-assets self-test: finalize-release does not read this list" >&2
    fails=$((fails + 1))
  fi
  rm -rf "${dir:?}"
  [[ "$fails" == 0 ]] || { echo "expected-assets self-test FAILED ($fails)" >&2; exit 1; }
  echo "expected-assets: self-test OK (every asset of a job advisory on a pre-release is written by an unjudged candidate run)"
}

case "${1:-}" in
list) [[ "$#" -eq 2 ]] || usage; producers "$2" | awk '{ print $1 }' ;;
producers) [[ "$#" -eq 2 ]] || usage; producers "$2" ;;
--self-test) self_test ;;
*) usage ;;
esac

#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The performance guard's A/B run: the release candidate against the previous
# release, on one machine, with the same workload and data.
#
# Each side runs from its own quickstart file (the candidate from this
# checkout's docker-compose.yml, the previous release from the file at its
# tag), so each is measured in the posture it ships. Every run starts on fresh
# volumes, seeds the same records and drives the same fixed operation count
# with the load test (tools/loadtest); the order of the two sides alternates
# between runs so a runner that slows over the job penalises neither. The
# verdict is scripts/perf/compare.sh over the medians. After the mix each run
# takes 60 operations of each kind alone at a fixed rate, reported beside the
# verdict and never judged (#8471). No openEHR spec governs
# this: our own design.
#
# Usage: scripts/perf/ab.sh <previous-tag> <candidate-image> <candidate-postgres-image> <out-dir>
#        scripts/perf/ab.sh --self-test
#   <previous-tag> is a release (vX.Y.Z) or a release candidate (vX.Y.Z-rcN).
#   LOADTEST_BIN  the built load test binary (default target/release/loadtest)
#   PERF_RUNS     runs per side, odd (default 3)
#   Writes <out-dir>/{previous,candidate}/run-N.json and <out-dir>/summary.md.
#   Exit 0 within budget, 1 on a regression, 2 on a usage error or a run that
#   could not be measured.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
readonly ROOT_DIR
readonly TAG_RE='^v[0-9]+\.[0-9]+\.[0-9]+(-rc[1-9][0-9]*)?$'
readonly PROJECT=ferroehr-perf
readonly BASE_URL="http://localhost:8080/ferroehr/rest/openehr/v1"

usage() {
  echo "usage: $0 <previous-tag> <candidate-image> <candidate-postgres-image> <out-dir> | --self-test" >&2
  exit 2
}

# Holds which tags name a previous release: a release and a candidate, no other form.
self_test() {
  local tag
  for tag in v5.7.0 v6.0.0-rc1 v6.0.0-rc20; do
    [[ "$tag" =~ $TAG_RE ]] || { echo "::error::self-test: '$tag' is refused" >&2; exit 1; }
  done
  for tag in "" 6.0.0 v6.0 v6.0.0-rc v6.0.0-rc0 v6.0.0-rc20-1 v6.0.0-beta1 "v6.0.0 " main; do
    [[ ! "$tag" =~ $TAG_RE ]] || { echo "::error::self-test: '$tag' is admitted" >&2; exit 1; }
  done
  echo "ab: self-test OK (a release or a release candidate names the previous side)"
}

if [[ "${1:-}" == "--self-test" ]]; then
  self_test
  exit 0
fi

[[ "$#" -eq 4 ]] || usage
prev_tag="$1"
cand_image="$2"
cand_pg_image="$3"
out="$4"
[[ "$prev_tag" =~ $TAG_RE ]] || {
  echo "error: '$prev_tag' is not a vX.Y.Z or vX.Y.Z-rcN release tag" >&2
  exit 2
}
runs="${PERF_RUNS:-3}"
if ! [[ "$runs" =~ ^[1-9][0-9]*$ ]] || ((runs % 2 == 0)); then
  echo "error: PERF_RUNS must be an odd positive number (got '$runs')" >&2
  exit 2
fi
loadtest="${LOADTEST_BIN:-$ROOT_DIR/target/release/loadtest}"
[[ -x "$loadtest" ]] || {
  echo "error: no load test binary at $loadtest (cargo build --release -p loadtest)" >&2
  exit 2
}

# A test instance sends no usage report (the quickstart reads this switch).
export FERROEHR__USAGE_REPORT__ENABLED=false
export COMPOSE_PROJECT_NAME="$PROJECT"
prev_version="${prev_tag#v}"
mkdir -p "$out/previous" "$out/candidate"

# The previous release's quickstart file, read at its tag. The file needs no
# checkout beside it, so it runs from the output directory.
if ! git -C "$ROOT_DIR" rev-parse -q --verify "refs/tags/$prev_tag^{commit}" >/dev/null; then
  git -C "$ROOT_DIR" fetch --no-tags --depth=1 origin "+refs/tags/$prev_tag:refs/tags/$prev_tag"
fi
git -C "$ROOT_DIR" show "$prev_tag:docker-compose.yml" >"$out/previous-compose.yml"

compose_of() {
  local side="$1"
  case "$side" in
  previous) echo "$out/previous-compose.yml" ;;
  candidate) echo "$ROOT_DIR/docker-compose.yml" ;;
  *) echo "ab: no compose file for side '$side'" >&2; return 1 ;;
  esac
}

down() {
  local file="$1"
  docker compose -f "$file" down -v --remove-orphans >/dev/null 2>&1 || true
}

# measure SIDE N: one run of SIDE on fresh volumes, its report at SIDE/run-N.json.
measure() {
  local side="$1" n="$2" file image pg_image
  file="$(compose_of "$side")"
  if [[ "$side" == "previous" ]]; then
    image="ghcr.io/ferrohealth/ferroehr:$prev_version"
    pg_image="ghcr.io/ferrohealth/ferroehr-postgres:$prev_version"
  else
    image="$cand_image"
    pg_image="$cand_pg_image"
  fi
  echo "==> run $n: $side ($image)"
  down "$file"
  if ! FERROEHR_IMAGE="$image" FERROEHR_POSTGRES_IMAGE="$pg_image" \
    docker compose -f "$file" up -d --wait --wait-timeout 300 \
    ferroehr-postgres ferroehr ferroehr-provision; then
    echo "::error::the $side stack did not become healthy" >&2
    docker compose -f "$file" logs ferroehr >&2 || true
    down "$file"
    exit 2
  fi
  if ! "$loadtest" --base-url "$BASE_URL" --alone 60 --out "$out/$side/run-$n.json"; then
    echo "::error::the load test failed against the $side release" >&2
    docker compose -f "$file" logs --tail 200 ferroehr >&2 || true
    down "$file"
    exit 2
  fi
  down "$file"
  jq -r '"    \(.throughput_ops_per_second * 10 | round / 10) op/s, p95 \(.p95_ms * 10 | round / 10) ms, p99 \(.p99_ms * 10 | round / 10) ms"' \
    "$out/$side/run-$n.json"
}

for n in $(seq 1 "$runs"); do
  if ((n % 2 == 1)); then
    measure previous "$n"
    measure candidate "$n"
  else
    measure candidate "$n"
    measure previous "$n"
  fi
done

status=0
bash "$ROOT_DIR/scripts/perf/compare.sh" "$out/previous" "$out/candidate" >"$out/summary.md" || status=$?
{
  cat "$out/summary.md"
  printf "\nprevious release: \`%s\`; candidate: \`%s\`\n" "$prev_tag" "$cand_image"
} | tee "$out/summary.full.md"
mv "$out/summary.full.md" "$out/summary.md"
exit "$status"

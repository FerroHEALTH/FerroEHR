#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Render the pre-final release benchmark for the book FROM the committed
# record, docs/benchmarks/cdr-benchmark/6.0.0-rc4.json (#6815): cdr-benchmark
# against the release candidate and the previous release on the reference
# host, and the capacity harness against the candidate.
#
# The stale-numbers gate (scripts/checks/conformance-numbers.sh) forbids a
# hand-typed rate or latency in the site sources, so the performance page
# includes this output instead; website/book/generated/ is render output and
# gitignored.
#
# Usage: scripts/render/release-benchmark.sh [record.json] [out.md]
set -euo pipefail
cd "$(dirname "$0")/../.."
command -v jq >/dev/null || { echo "error: jq is required" >&2; exit 1; }

RECORD="${1:-docs/benchmarks/cdr-benchmark/6.0.0-rc4.json}"
OUT="${2:-website/book/generated/release-benchmark.md}"
[[ -f "$RECORD" ]] || { echo "release-benchmark: $RECORD missing" >&2; exit 1; }
mkdir -p "$(dirname "$OUT")"

jq -r '
  def f1: (. * 10 | round) / 10 | tostring;
  def f2: (. * 100 | round) / 100 | tostring;
  def pct: (. * 1000 | round) / 10 | tostring + "%";
  def med: sort | if length % 2 == 1 then .[length / 2 | floor] else (.[length / 2 - 1] + .[length / 2]) / 2 end;
  def ref24($arm): [.cdr_benchmark.runs[$arm][] | select(.workers == 24)];
  . as $r
  | ($r.capacity.runs | map(select(.offered_rps == 3000).answered_rps) | add / length) as $at3000
  | "Measured on \($r.date) on the reference host: an \($r.host.cpu) with \($r.host.host_cores) cores holding a \($r.host.vm) of \($r.host.vm_vcpus) vCPU and \($r.host.vm_memory_gib) GiB, the load generators on the host. The server under test is the release candidate 6.0.0-rc4, beside 5.7.0, the last release before it. \($r.quiet_gate | (.[:1] | ascii_upcase) + .[1:]).",
    "",
    "### cdr-benchmark: 6.0.0-rc4 beside 5.7.0",
    "",
    "\($r.cdr_benchmark.tool). Method: \($r.cdr_benchmark.method). \($r.cdr_benchmark.differences | join("; ")). Columns: \($r.cdr_benchmark.columns).",
    "",
    "| release | run | workers | validity | op/s | GET composition p50 / p99 ms | POST composition p99 ms | POST contribution p99 ms | server / PostgreSQL cores | server / PostgreSQL peak memory MB | host load at start |",
    "|---|---|---:|---|---:|---|---:|---:|---|---|---:|",
    ( [["6.0.0-rc4", "rc4"], ["5.7.0", "v570"]][] as [$label, $arm]
      | $r.cdr_benchmark.runs[$arm][]
      | "| \($label) | \(.run) | \(.workers) | \(.validity) | \(.ops_per_s) | \(.composition_get_p50_ms) / \(.composition_get_p99_ms) | \(.composition_post_p99_ms) | \(.contribution_post_p99_ms) | \(.server_cores) / \(.postgres_cores) | \(.server_memory_max_mb) / \(.postgres_memory_max_mb) | \(.host_load_1m_at_start) |" ),
    "",
    "At 24 workers, the median of three runs each:",
    "",
    "| measure | 5.7.0 | 6.0.0-rc4 | change |",
    "|---|---:|---:|---:|",
    ( ["op/s", "ops_per_s"], ["GET composition p50 ms", "composition_get_p50_ms"], ["GET composition p99 ms", "composition_get_p99_ms"], ["POST composition p99 ms", "composition_post_p99_ms"], ["POST contribution p99 ms", "contribution_post_p99_ms"], ["PostgreSQL peak memory MB", "postgres_memory_max_mb"]
      | . as [$name, $key]
      | ($r | ref24("v570") | map(.[$key]) | med) as $old
      | ($r | ref24("rc4") | map(.[$key]) | med) as $new
      | "| \($name) | \($old) | \($new) | \(if $new >= $old then "+" else "" end)\(($new / $old - 1) | pct) |" ),
    "",
    "### Capacity harness: 6.0.0-rc4",
    "",
    "\($r.capacity.tool). Method: \($r.capacity.method). Not measured: \($r.capacity.not_measured). The previous record is the campaign of \($r.capacity.previous_record.date) at main `\($r.capacity.previous_record.revision)` with the same harness on the same host.",
    "",
    "| offered rps | answered rps, run 1 / run 2 | previous record, run 1 / run 2 | failed (all `503`), run 1 / run 2 | server / PostgreSQL CPU ms per request | transactions per request | host load (1 min) |",
    "|---:|---|---|---|---|---:|---|",
    ( $r.capacity.runs | group_by(.offered_rps)[]
      | . as $runs | ($runs[0].offered_rps | tostring) as $rate
      | "| \($rate) | \($runs | map(.answered_rps | f1) | join(" / ")) | \($r.capacity.previous_record.answered_rps[$rate] | map(tostring) | join(" / ")) | \($runs | map(.failed | tostring) | join(" / ")) | \($runs | map(.server_cpu_ms_per_request) | add / length | f2) / \($runs | map(.postgres_cpu_ms_per_request) | add / length | f2) | \($runs | map(.transactions_per_request) | add / length | f2) | \($runs | map(.host_load_1m | tostring) | join(" / ")) |" ),
    "",
    ( [4000, 5000][] as $rate
      | ($r.capacity.runs | map(select(.offered_rps == $rate).answered_rps) | add / length) as $at
      | "At \($rate) rps the harness answers \(($at / $at3000) | pct) of what it answers at 3000 (\($at | f1) against \($at3000 | f1)); the criterion carried from #6325 asks at least 95%.", "" )
' "$RECORD" > "$OUT"
echo "release-benchmark: wrote $OUT from $RECORD"

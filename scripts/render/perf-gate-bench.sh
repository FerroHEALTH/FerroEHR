#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Render the performance gate's A/B measurement for the book FROM the committed
# record, docs/benchmarks/perf-gate/record.json (#6876).
#
# The stale-numbers gate (scripts/checks/conformance-numbers.sh) forbids a
# hand-typed latency in the site sources, so the performance page includes this
# output instead; website/book/generated/ is render output and gitignored. The
# record holds one nightly run of scripts/perf/gate.sh ab with two instances an
# arm, and the one-instance runs of identical code that led to it.
#
# Usage: scripts/render/perf-gate-bench.sh [record.json] [out.md]
set -euo pipefail
cd "$(dirname "$0")/../.."
command -v jq >/dev/null || { echo "error: jq is required" >&2; exit 1; }

RECORD="${1:-docs/benchmarks/perf-gate/record.json}"
OUT="${2:-website/book/generated/perf-gate-bench.md}"
[[ -f "$RECORD" ]] || { echo "perf-gate-bench: $RECORD missing" >&2; exit 1; }
mkdir -p "$(dirname "$OUT")"

jq -r '
  def ms: if . >= 10 then ((. * 10 | round) / 10 | tostring) + " ms"
          else ((. * 100 | round) / 100 | tostring) + " ms" end;
  def mb: ((. / 100000 | round) / 10 | tostring) + " MB";
  def r: (. * 100 | round) as $n | ($n / 100 | floor | tostring) + "." + ($n % 100 | tostring | if length < 2 then "0" + . else . end);
  def value($name): if $name | test("_ms$") then ms
                    elif $name | test("bytes") then mb
                    elif $name == "throughput_rps" then (r + " req/s")
                    else r end;
  def metric_label: if test("^[a-z_]+\\.p[0-9]+_ms$") then (capture("^(?<g>[a-z_]+)\\.(?<q>p[0-9]+)_ms$") | "`\(.g)` \(.q)")
             else "`\(.)`" end;

  "With one instance an arm, the median head/base p50 ratio of `access_log_read` over four runs with the same server code on both arms was \(.one_instance_runs | map("\(.access_log_read_p50_ratio | r) (\(.cpu_model))") | join(", ")).",
  "",
  "The run below is nightly run \(.run.id) on #\(.run.pull_request), whose head changes no server code against its base on `main` (commit `\(.run.base[0:12])`), on an \(.host.cpu_model) with \(.host.vcpus) vCPUs, `ferrohealth-perf` \(.ferrohealth_perf), \(.instances_per_arm) instances an arm. It measured \(.pairs_measured) pairs: \(.pairs_judged) judged and \(.pairs_refused_unsteady) refused as not steady. Outcome: \(.outcome). Head over base, each the median of the pair ratios:",
  "",
  "| Metric | Base | Head | Ratio | Noise floor | Pairs breached | Result |",
  "|---|---:|---:|---:|---:|---:|---|",
  (.checks[] | . as $c |
    "| \($c.name | metric_label) | \($c.base | value($c.name)) | \($c.head | value($c.name)) | \($c.ratio | r) | \($c.floor | r) | \($c.breached_pairs) | \(if $c.passed then "pass" else "**breach**" end) |")
' "$RECORD" > "$OUT"
echo "perf-gate-bench: wrote $OUT from $RECORD"

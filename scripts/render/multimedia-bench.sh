#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Render the blob store measurement for the book FROM the committed record,
# docs/benchmarks/multimedia/record.json (#5955), which
# `scripts/perf/capacity.sh blob-record` writes: DV_MULTIMEDIA commits and
# expanded reads at three sizes, the server's memory per size, and the mix
# with the blob traffic beside it against the mix alone.
#
# The stale-numbers gate (scripts/checks/conformance-numbers.sh) forbids a
# hand-typed size or latency in the site sources, so the S3 multimedia page
# includes this output instead; website/book/generated/ is render output and
# gitignored. No openEHR spec governs the blob store or its throughput: our
# own measurement.
#
# Usage: scripts/render/multimedia-bench.sh [record.json] [out.md]
set -euo pipefail
cd "$(dirname "$0")/../.."
command -v jq >/dev/null || { echo "error: jq is required" >&2; exit 1; }

RECORD="${1:-docs/benchmarks/multimedia/record.json}"
OUT="${2:-website/book/generated/multimedia-bench.md}"
[[ -f "$RECORD" ]] || { echo "multimedia-bench: $RECORD missing" >&2; exit 1; }
mkdir -p "$(dirname "$OUT")"

jq -r '
  def size: if . == null then "-"
            elif . >= 1048576 then ((. / 104857.6 | round) / 10 | tostring) + " MiB"
            elif . >= 1024 then ((. / 102.4 | round) / 10 | tostring) + " KiB"
            else (round | tostring) + " B" end;
  def ms: if . == null then "-"
          elif . >= 1000 then ((. / 100 | round) / 10 | tostring) + " s"
          elif . >= 10 then (round | tostring) + " ms"
          else ((. * 10 | round) / 10 | tostring) + " ms" end;
  def rps: if . == null then "-" else ((. * 10 | round) / 10 | tostring) end;
  def spread: if . == null or .[0] == null then "" else " (\(.[0] | ms) to \(.[1] | ms))" end;
  def verdict($v; $slo): if $v == null then "-" elif $v <= $slo then "within \($slo | ms)" else "**over \($slo | ms)**" end;
  def pct: (if . >= 0 then "+" else "" end) + ((. * 1000 | round) / 10 | tostring) + " %";
  def tail($q): if $q.p99 != null then ($q.p99 | ms) + ($q.p99_spread | spread) elif $q.p95 != null then "p95 " + ($q.p95 | ms) + ", too few for a p99" else "-" end;
  . as $r
  | ($r.sizes | map(select(.size == "64k"))[0].server_rss_peak_bytes) as $base

  | "Measured on \($r.measured_on) with `ferrohealth-perf` \($r.ferrohealth_perf), the \($r.topology) topology of the capacity harness, image `\($r.image)` (commit `\($r.revision[0:12])`), and the S3 store `\($r.store)`. The offload threshold is \($r.threshold), so every size goes to the store. The host was shared: its one-minute load reached \([$r.sizes[].host_load_1m, $r.beside.host_load_1m] | max) on \($r.sizes[0].host_cores) cores. Read the absolute figures as indicative; every comparison below is between runs of one session.",
    "",
    "### Commits and expanded reads",
    "",
    "Each size ran on its own at the rate shown, half commits and half reads with `?expand_multimedia=true`, each run from the seeded store with the server freshly started; the latency is the median over the runs, with the spread of the p99.",
    "",
    "| Blob | Rate (rps) | Runs | Commit p50 | Commit p99 | Commit target | Read p50 | Read p99 | Read target |",
    "|---|---:|---:|---:|---:|---|---:|---:|---|",
    ($r.sizes[] | "| \(.bytes | size) | \(.rate) | \(.runs) | \(.commit.p50 | ms) | \(tail(.commit)) | \(verdict(.commit.p99 // .commit.p95; .commit.slo)) | \(.read.p50 | ms) | \(tail(.read)) | \(verdict(.read.p99 // .read.p95; .read.slo)) |"),
    "",
    "### Server memory per size",
    "",
    "The server'"'"'s peak resident set over each size'"'"'s runs, against the smallest size, beside the base64 text one request body carries:",
    "",
    "| Blob | Peak resident set | Above the 64 KiB runs | Base64 of one blob | Server CPU per request |",
    "|---|---:|---:|---:|---:|",
    ($r.sizes[] | "| \(.bytes | size) | \(.server_rss_peak_bytes | size) | \(if $base == null or .server_rss_peak_bytes == null then "-" else (.server_rss_peak_bytes - $base | size) end) | \(.base64_bytes | size) | \(.server_cpu_ms_per_request | ms) |"),
    "",
    (if $r.beside == null then "No run measured the mix beside the blob traffic." else
      "### The mix beside the blob traffic",
      "",
      "The \($r.beside.what) at \($r.beside.rate) rps, \($r.beside.runs) runs alone and \($r.beside.runs) with a second generator sending `\($r.beside.set)` at \($r.beside.set_rate) rps beside it, interleaved, each from the seeded store, in a session of their own on the same day and host. The p99 of each group, the median over the runs with its spread:",
      "",
      "| Group | Alone | Beside the blobs | Change |",
      "|---|---:|---:|---:|",
      ($r.beside.groups[] | "| `\(.group)` | \(.alone_p99 | ms)\(.alone_spread | spread) | \(.beside_p99 | ms)\(.beside_spread | spread) | \(if .ratio == null then "-" else ((.ratio - 1) | pct) end) |"),
      "",
      (if $r.topology == "docker" then "These runs used the docker topology on Podman'"'"'s virtual machine under macOS, where every blob body crosses the machine'"'"'s port forwarding beside the mix. That forwarding shares the virtual machine'"'"'s cores with the server, so the rise above overstates the server'"'"'s own interference. A native run on the same host rose by much less (#7225), and the release benchmark campaign re-measures it natively (#5955)." else empty end),
      "",
      "The blob traffic itself, in the same runs:",
      "",
      "| Group | p50 | p99 | Target |",
      "|---|---:|---:|---|",
      ($r.beside.blob_groups[] | "| `\(.group)` | \(.p50 | ms) | \(tail(.)) | \(verdict(.p99 // .p95; .slo)) |")
    end)
' "$RECORD" >"$OUT"

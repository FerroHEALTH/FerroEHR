#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Render the PostgreSQL memory sizing figures for the book FROM the committed
# record, docs/benchmarks/cdr-benchmark/postgres-memory-6.0.0-rc4.json
# (#7156): what a backend holds, and what the quickstart's database
# container holds at the benchmark's pool and at its own.
#
# The stale-numbers gate (scripts/checks/conformance-numbers.sh) forbids a
# hand-typed size in the site sources, so the server configuration page
# includes this output instead; website/book/generated/ is render output and
# gitignored. No openEHR spec governs this: our own measurement.
#
# Usage: scripts/render/postgres-memory.sh [record.json] [out.md]
set -euo pipefail
cd "$(dirname "$0")/../.."
command -v jq >/dev/null || { echo "error: jq is required" >&2; exit 1; }

RECORD="${1:-docs/benchmarks/cdr-benchmark/postgres-memory-6.0.0-rc4.json}"
OUT="${2:-website/book/generated/postgres-memory.md}"
[[ -f "$RECORD" ]] || { echo "postgres-memory: $RECORD missing" >&2; exit 1; }
mkdir -p "$(dirname "$OUT")"

jq -r '
  def range($k): map(.[$k]) | "\(min) to \(max)";
  def mib_of: if test("GB$") then (.[:-2] | tonumber * 1024) elif test("MB$") then (.[:-2] | tonumber) else error("unread size \(.)") end;
  def gib: . / 1024 * 10 | round / 10 | tostring;
  . as $r
  | [.runs[] | select(.release == "6.0.0-rc4")] as $new
  | [.runs[] | select(.release == "5.7.0")] as $old
  | (.memory_contexts[] | select(.release == "6.0.0-rc4")) as $c
  | ($new | map(.client_backends // empty) | max) as $conns
  | ($new | map(.anon_max_mib) | max) as $anon
  | ($old | map(.file_max_mib) | max) as $cache
  | ($new[0].shared_buffers | mib_of) as $sb
  | "Measured on 6.0.0-rc4 on \($r.date) with \($r.tool) (\($r.host)): a backend'"'"'s memory contexts held about \($c.contexts_per_backend_mib) MiB, \($c.cached_plans_per_backend_mib) MiB of it cached plans, and its anonymous resident set was about \($r.anon_per_connection_mib) MiB, so plan on about \($r.anon_per_connection_mib) MiB per connection.",
    "",
    "| PostgreSQL container, \($r.container_memory_limit_mib | gib) GiB limit | 5.7.0 | 6.0.0-rc4 |",
    "|---|---:|---:|",
    "| anonymous memory, MiB | \($old | range("anon_max_mib")) | \($new | range("anon_max_mib")) |",
    "| shared buffers touched (shmem), MiB | \($old | range("shmem_max_mib")) | \($new | range("shmem_max_mib")) |",
    "| page cache (file), MiB | \($old | range("file_max_mib")) | \($new | range("file_max_mib")) |",
    "| peak, MiB | \($old | range("peak_mib")) | \($new | range("peak_mib")) |",
    "",
    "At \($conns) connections (pools of 20 within a budget of 70) and `shared_buffers` of \($new[0].shared_buffers), PostgreSQL holds about \($anon | gib) GiB of anonymous memory beside its shared buffers before any page cache, and the \($r.container_memory_limit_mib | gib) GiB container runs at its limit with the page cache giving way. Keeping the page cache 5.7.0 had for the same store (up to \($cache | gib) GiB) takes about \((($anon + $sb + $cache) / 1024) | ceil) GiB (`FERROEHR_DB_MEM=\((($anon + $sb + $cache) / 1024) | ceil)G`). At the quickstart'"'"'s own pool of 10 (35 connections), the backends hold about \(35 * $r.anon_per_connection_mib / 1024 * 10 | round / 10) GiB, and the default limit leaves the rest to the page cache."
' "$RECORD" >"$OUT"

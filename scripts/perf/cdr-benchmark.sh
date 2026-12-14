#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The cdr-benchmark campaign (#6237, #7157): cdr-benchmark, at the version
# docs/VERSIONS.md pins, against a published FerroEHR image on its own tag's
# quickstart, one run at a time, with what each run cost the server and
# PostgreSQL. The records it feeds live under docs/benchmarks/cdr-benchmark/.
# No openEHR spec governs this: our own measurement procedure.
#
# Each run is the warm-store method: a fresh store from `compose down -v`, an
# unmeasured warm-up (`--ehrs 100 --seed 1`), ANALYZE and CHECKPOINT as the
# superuser, then the measured run (`--ehrs 200 --seed 17112026`). With
# CDR_BENCH_QUIET=1 the measured run waits until the host is quiet: at least
# 85 % CPU idle over 2 s, no cargo or rustc process and no container outside
# this compose project.
#
# Every server setting the campaign changes is set here and nowhere else:
#   - the quickstart of <git-ref> with `[server.caller_rate]` removed (the
#     benchmark's "rate limiter off");
#   - the local subject index (FERROEHR_EHR_INDEX=local);
#   - `database.max_connections` 20 and the request log at `warn`;
#   - `database.connection_budget` 70, where <git-ref> has the key;
#   - `[api] basic_issuer = "ferroehr"`, where <git-ref> has the key:
#     cdr-benchmark's FerroEHR preset states each contribution's committer as
#     the placeholder DV_IDENTIFIER{issuer: "ferroehr"}, which FerroEHR 6
#     accepts only under its own Basic issuer and otherwise refuses 403;
#   - the usage report off.
#
# While the measured run lasts it samples, every 2 s, each container's cgroup
# (memory.current, and the anon, file and shmem of memory.stat, and the CPU
# of cpu.stat) and, at 10 Hz, PostgreSQL's client backends by state and wait
# event. memory.current counts the page cache and the shared buffers a
# backend touched (file and shmem), so the figure a release is compared on is
# anon, the memory the processes themselves hold (#7156). After the run it
# reads each cgroup's memory.peak and the anonymous and shared resident set
# of every PostgreSQL process, and the memory contexts of every client
# backend. scripts/perf/cdr-benchmark-profile.sh adds what PostgreSQL did per
# request over the window and the plans of a short sampled run after it
# (#7551).
#
# Usage:
#   scripts/perf/cdr-benchmark.sh install
#       build the pinned cdr-benchmark into target/tools/cdr-benchmark
#   scripts/perf/cdr-benchmark.sh arm <label> <git-ref> <image> <pg-image> <name>:<workers>...
#       one run per <name>:<workers>, each from a fresh store, on the
#       quickstart of <git-ref>
#   scripts/perf/cdr-benchmark.sh summary <label>...
#       one Markdown row per run of each arm
#   scripts/perf/cdr-benchmark.sh capacity <label> <image> <pg-image> [<rate>...]
#       the capacity harness's campaign sequence against one image: up, seed,
#       snapshot, then every rate CAPACITY_REPEAT times (default 2) from the
#       snapshot, under CAPACITY_GENERATOR (default network)
#   scripts/perf/cdr-benchmark.sh compare <label> <git-ref> <image> <pg-image> [<workers>]
#       one FerroEHR run (as `arm`, named ferroehr) and one EHRbase run
#       (docker/cdr-benchmark-ehrbase.yml, named ehrbase) at <workers>
#       (default 24), then <label>/compare.json and its table
#   scripts/perf/cdr-benchmark.sh targets <label> [<baseline-label>]
#       the compare run under <label> against docs/benchmarks/cdr-benchmark/targets-6.0.0.json
#   scripts/perf/cdr-benchmark.sh campaign <version> [<baseline-version>]
#       the v6.0.0 campaign: compare on a quiet host, the baseline arm, the targets
#
# Environment:
#   CDR_BENCH_OUT     the output directory (default target/cdr-benchmark)
#   CDR_BENCH_BIN     a cdr-benchmark binary (default
#                     target/tools/cdr-benchmark/bin/cdr-benchmark)
#   CDR_BENCH_QUIET   1: wait for a quiet host before each measured run
#   CDR_BENCH_PROJECT the compose project (default ferroehr-cdrbench)
#   CDR_BENCH_SERVER_ENV  extra server settings for an arm, as
#                     space-separated FERROEHR__KEY=value pairs, recorded in
#                     the run's server_env
#
# Exit codes: 0 done, 1 a run failed, 2 a usage or set-up error.
set -euo pipefail
shopt -s inherit_errexit

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
readonly ROOT
OUT="${CDR_BENCH_OUT:-$ROOT/target/cdr-benchmark}"
readonly OUT
readonly TOOLS="$ROOT/target/tools/cdr-benchmark"
readonly BIN="${CDR_BENCH_BIN:-$TOOLS/bin/cdr-benchmark}"
readonly PROJECT="${CDR_BENCH_PROJECT:-ferroehr-cdrbench}"
readonly EHRBASE_COMPOSE="$ROOT/docker/cdr-benchmark-ehrbase.yml"
readonly SAMPLER_APP=cdrbench-sampler

die() {
  echo "cdr-benchmark: $*" >&2
  exit 2
}
cap_die() { die "$@"; }

# kernel_sh and KERNEL_CG: the containers' kernel and a container's cgroup.
# shellcheck source=scripts/perf/capacity-measure.sh
source "$ROOT/scripts/perf/capacity-measure.sh"
# shellcheck source=scripts/perf/cdr-benchmark-profile.sh
source "$ROOT/scripts/perf/cdr-benchmark-profile.sh"

# The CDR a run measures: its containers, its database and cdr-benchmark's
# arguments for it, set by use_ferroehr or use_ehrbase.
PG_SVC="" PG_CTR="" SRV_CTR="" PG_DB="" BENCH_ARGS=() COMPOSE=()

# use_ferroehr <dir>: FerroEHR on the quickstart written into <dir>.
use_ferroehr() {
  PG_SVC=ferroehr-postgres PG_CTR="$PROJECT-ferroehr-postgres-1" SRV_CTR="$PROJECT-ferroehr-1" PG_DB=ferroehr
  BENCH_ARGS=(--url http://127.0.0.1:8080/ferroehr/rest/openehr/v1 --target ferroehr)
  COMPOSE=(docker compose -p "$PROJECT" -f "$1/docker-compose.yml" -f "$1/override.yml")
}

# use_ehrbase: EHRbase on docker/cdr-benchmark-ehrbase.yml, with the Basic
# and admin users that file configures.
use_ehrbase() {
  PG_SVC=ehrdb PG_CTR="$PROJECT-ehrdb-1" SRV_CTR="$PROJECT-ehrbase-1" PG_DB=ehrbase
  BENCH_ARGS=(--url http://127.0.0.1:8080/ehrbase/rest/openehr/v1 --target ehrbase
    --basic-user ehrbase-user --basic-password SuperSecretPassword
    --admin-user ehrbase-admin --admin-password EIGHT_CHARS_PASSWORD)
  COMPOSE=(docker compose -p "$PROJECT" -f "$EHRBASE_COMPOSE")
}

# pin: the tag and commit of cdr-benchmark docs/VERSIONS.md pins.
pin() {
  local tag commit
  read -r tag commit < <(awk -F'|' '$2 ~ /`cdr-benchmark`/ { n = split($3, c, "`"); print c[2], c[4] }' "$ROOT/docs/VERSIONS.md")
  [[ "${tag:-}" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ && "${commit:-}" =~ ^[0-9a-f]{40}$ ]] \
    || die "docs/VERSIONS.md pins no cdr-benchmark tag and commit"
  echo "$tag $commit"
}

# install: cdr-benchmark built from its pinned tag with its own container
# toolchain (its Makefile's `build`), the commit checked against the pin.
install() {
  local tag commit src="$TOOLS/src"
  read -r tag commit < <(pin)
  rm -rf "$src"
  git clone --quiet --depth 1 --branch "$tag" https://github.com/Cadasto/cdr-benchmark.git "$src"
  [[ "$(git -C "$src" rev-parse HEAD)" == "$commit" ]] || die "tag $tag is not commit $commit"
  make -C "$src" build COMPOSE="docker compose"
  mkdir -p "$TOOLS/bin"
  cp "$src/bin/cdr-benchmark" "$TOOLS/bin/cdr-benchmark"
  echo "$tag $commit" >"$TOOLS/bin/cdr-benchmark.pin"
}

# binary: the cdr-benchmark to run, refused when it was not built from the pin.
binary() {
  [[ -x "$BIN" ]] || die "no cdr-benchmark at $BIN: run scripts/perf/cdr-benchmark.sh install"
  [[ "$(cat "$BIN.pin" 2>/dev/null)" == "$(pin)" ]] \
    || die "$BIN was not built from the cdr-benchmark docs/VERSIONS.md pins ($(pin)): run install"
  echo "$BIN"
}

# quiet_host: the host's CPU idle over 2 s, and whether it is quiet.
quiet_host() {
  local idle procs ctrs
  if [[ "$(uname -s)" == Darwin ]]; then
    idle=$(top -l 2 -s 2 -n 0 | awk '/CPU usage/ { v = $7 } END { sub("%", "", v); print v }')
  else
    idle=$(vmstat 2 2 | awk 'END { print $15 }')
  fi
  procs=$(pgrep -x 'cargo|rustc|cargo-nextest|clippy-driver' || true)
  ctrs=$(docker ps --format '{{.Names}}' | grep -v "^$PROJECT-" || true)
  echo "idle=$idle"
  awk -v i="$idle" 'BEGIN { exit !(i >= 85) }' && [[ -z "$procs" && -z "$ctrs" ]]
}

wait_quiet() {
  local i
  for ((i = 0; i < 90; i++)); do
    quiet_host && return 0
    sleep 10
  done
  echo "cdr-benchmark: the host stayed busy for 15 minutes" >&2
  return 1
}

# has_key <git-ref> <key>: whether the server of <git-ref> knows a key.
has_key() {
  git -C "$ROOT" grep -q "$2" "$1" -- app/ferroehr/src/config
}

pg_sql() {
  prof_sql "$PG_CTR" "$PG_DB" "$1"
}

# sample_cgroups <out> <server-id> <pg-id>: every 2 s, one line per container:
# epoch, role, memory.current, anon, file, shmem, CPU microseconds.
sample_cgroups() {
  local out="$1" script
  # shellcheck disable=SC2016 # the script runs in the containers' kernel, which expands it
  script="$KERNEL_CG"'; for x in server:'"$2"' postgres:'"$3"'; do d=$(cg "${x#*:}"); [ -n "$d" ] || continue
    printf "%s %s %s " "$(date +%s)" "${x%%:*}" "$(cat "$d/memory.current")"
    awk '\''$1 == "anon" || $1 == "file" || $1 == "shmem" { v[$1] = $2 } END { printf "%s %s %s ", v["anon"], v["file"], v["shmem"] }'\'' "$d/memory.stat"
    awk '\''$1 == "usage_usec" { print $2 }'\'' "$d/cpu.stat"; done'
  while :; do
    kernel_sh "$script" >>"$out" 2>/dev/null || true
    sleep 2
  done
}

# peaks <server-id> <pg-id>: each cgroup's memory.peak, as `role bytes`.
peaks() {
  # shellcheck disable=SC2016 # the script runs in the containers' kernel, which expands it
  kernel_sh "$KERNEL_CG"'; for x in server:'"$1"' postgres:'"$2"'; do d=$(cg "${x#*:}"); echo "${x%%:*} $(cat "$d/memory.peak" 2>/dev/null || echo null)"; done'
}

# pg_processes: the PostgreSQL processes' count and anonymous and shared
# resident set (RssAnon, RssShmem of /proc/<pid>/status), as JSON.
pg_processes() {
  # shellcheck disable=SC2016 # the script runs in the container, which expands it
  docker exec "$PG_CTR" sh -c 'for s in /proc/[0-9]*/status; do
      awk '\''$1 == "RssAnon:" { a = $2 } $1 == "RssShmem:" { h = $2 } END { if (a != "") print a * 1024, h * 1024 }'\'' "$s"; done' \
    | jq -Rs 'split("\n") | map(select(length > 0) | split(" ") | map(tonumber))
        | {processes: length, rss_anon_bytes_sum: (map(.[0]) | add), rss_anon_bytes_max: (map(.[0]) | max),
           rss_shmem_bytes_max: (map(.[1]) | max)}'
}

# pg_log: the lines of PostgreSQL's jsonlog files (prof_prepare turns the
# collector on), oldest first.
pg_log() {
  # shellcheck disable=SC2016 # the script runs in the container, which expands it
  docker exec "$PG_CTR" sh -c 'cat "$PGDATA"/log/cdrbench-*.json 2>/dev/null' || true
}

# pg_contexts: every client backend's memory contexts, which
# pg_log_backend_memory_contexts writes to the server log (PostgreSQL
# documentation, Server Signaling Functions), read back as each backend's
# grand total and the bytes of the ten largest contexts by name over them all,
# as JSON.
pg_contexts() {
  local mark asked logged i
  mark=$(pg_log | wc -l)
  asked=$(pg_sql "SELECT count(*) FILTER (WHERE pg_log_backend_memory_contexts(pid)) FROM pg_stat_activity
      WHERE backend_type = 'client backend' AND pid <> pg_backend_pid()")
  # Each backend writes its contexts when it next handles an interrupt.
  for ((i = 0; i < 30; i++)); do
    sleep 1
    logged=$(pg_log | tail -n "+$((mark + 1))" | grep -c 'Grand total: ' || true)
    ((logged < asked)) || break
  done
  pg_log | tail -n "+$((mark + 1))" \
    | awk '/Grand total: [0-9]+ bytes/ { for (i = 1; i < NF; i++) if ($i == "total:") print "total", $(i + 1) }
        /level: [0-9]+; / && match($0, /: [0-9]+ total in/) { b = substr($0, RSTART + 2, RLENGTH - 11); n = substr($0, 1, RSTART - 1)
          sub(/.*level: [0-9]+; /, "", n); gsub(/ /, "_", n); print "ctx", n, b }
        / more child contexts containing [0-9]+ total in/ { match($0, /containing [0-9]+ total/); print "ctx", "(more_child_contexts)", substr($0, RSTART + 11, RLENGTH - 17) }' \
    | jq -Rs --argjson asked "$asked" 'split("\n") | map(select(length > 0) | split(" ")) as $l
        | ($l | map(select(.[0] == "total") | .[1] | tonumber)) as $t
        | {backends_asked: $asked, backends_logged: ($t | length), grand_total_bytes_sum: ($t | add), grand_total_bytes_max: ($t | max),
           largest_contexts: ($l | map(select(.[0] == "ctx")) | group_by(.[1])
             | map({name: .[0][1], bytes: (map(.[2] | tonumber) | add)}) | sort_by(-.bytes) | .[:10])}'
}

# up_cdr <dir> <name>: the CDR use_ferroehr or use_ehrbase chose, from an
# empty store: PostgreSQL first, prof_prepare and its restart, then the rest,
# so the server never sees the restart, and the server answering.
up_cdr() {
  local dir="$1" name="$2" i
  "${COMPOSE[@]}" down -v --remove-orphans >/dev/null 2>&1 || true
  if "${COMPOSE[@]}" up -d --wait --wait-timeout 300 "$PG_SVC" >"$dir/$name.up.log" 2>&1 \
    && prof_prepare "$PG_CTR" "$PG_DB" \
    && "${COMPOSE[@]}" up -d --wait --wait-timeout 300 >>"$dir/$name.up.log" 2>&1; then
    for ((i = 0; i < 150; i++)); do
      "$(binary)" health "${BENCH_ARGS[@]}" >>"$dir/$name.up.log" 2>&1 && return 0
      sleep 2
    done
  fi
  "${COMPOSE[@]}" down -v --remove-orphans >/dev/null 2>&1 || true
  echo "cdr-benchmark: $name: the CDR did not come up ($dir/$name.up.log)" >&2
  return 1
}

# run_one <dir> <name> <workers> <server-env-json> <meta>: one warm-store run
# of the CDR use_ferroehr or use_ehrbase chose, and its record,
# <dir>/<name>.record.json, with what PostgreSQL did per request
# (<name>.pg-profile.json) and, from a short sampled run after it, the plans
# (<name>.plans.json); a FerroEHR run also groups its statements and keeps
# the plans the targets name (<name>.groups.json).
run_one() {
  local dir="$1" name="$2" workers="$3" server_env="$4" meta="$5" bin srv pg sampler waits start end requests rc=0
  bin=$(binary)
  up_cdr "$dir" "$name" || return 1
  "$bin" "${BENCH_ARGS[@]}" --ehrs 100 --seed 1 --workers "$workers" --skip-db-stats \
    >"$dir/$name.warm.txt" 2>&1 || echo "cdr-benchmark: $name: the warm-up exited non-zero" >&2
  pg_sql 'ANALYZE' >/dev/null 2>&1
  pg_sql 'CHECKPOINT'
  pg_sql "SELECT json_object_agg(name, current_setting(name)) FROM pg_settings
      WHERE name IN ('server_version', 'shared_buffers', 'work_mem', 'maintenance_work_mem', 'max_connections',
                     'huge_pages', 'io_method', 'ssl', 'effective_cache_size')" >"$dir/$name.pg-settings.json"
  if [[ "${CDR_BENCH_QUIET:-0}" == 1 ]]; then wait_quiet || { "${COMPOSE[@]}" down -v >/dev/null 2>&1; return 1; }; fi
  srv=$(docker inspect -f '{{.Id}}' "$SRV_CTR")
  pg=$(docker inspect -f '{{.Id}}' "$PG_CTR")
  : >"$dir/$name.cgroups"
  sample_cgroups "$dir/$name.cgroups" "$srv" "$pg" &
  sampler=$!
  docker exec -i -e PGAPPNAME="$SAMPLER_APP" "$PG_CTR" \
    psql -U postgres -d "$PG_DB" -qAtX -F' ' >"$dir/$name.waits" 2>/dev/null <<'SQL' &
SELECT extract(epoch FROM now())::numeric(16, 3), state,
       coalesce(wait_event_type || ':' || wait_event, 'CPU')
  FROM pg_stat_activity WHERE backend_type = 'client backend' AND pid <> pg_backend_pid()
\watch 0.1
SQL
  waits=$!
  prof_start "$PG_CTR" "$PG_DB" "$dir/$name"
  start=$(date +%s)
  echo "$(date +%T) $name workers=$workers load $(load_averages)"
  "$bin" "${BENCH_ARGS[@]}" --ehrs 200 --seed 17112026 --workers "$workers" --skip-db-stats \
    --json "$dir/$name.json" >"$dir/$name.txt" 2>"$dir/$name.err" || rc=$?
  end=$(date +%s)
  kill "$sampler"
  wait "$sampler" 2>/dev/null || true
  pg_sql "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE application_name = '$SAMPLER_APP'" >/dev/null
  wait "$waits" 2>/dev/null || true
  prof_finish "$PG_CTR" "$PG_DB" "$dir/$name"
  peaks "$srv" "$pg" >"$dir/$name.peaks"
  pg_processes >"$dir/$name.pg-processes.json"
  pg_contexts >"$dir/$name.pg-contexts.json"
  prof_plans "$PG_CTR" "$PG_DB" "$dir/$name" "$bin" "${BENCH_ARGS[@]}" --ehrs 12 --seed 4242 --workers 4 \
    --skip-db-stats >"$dir/$name.sampled.txt" 2>&1 || echo "cdr-benchmark: $name: the sampled run exited non-zero" >&2
  "${COMPOSE[@]}" down -v --remove-orphans >/dev/null 2>&1 || true
  requests=$(jq '[.stats[].count] | add' "$dir/$name.json" 2>/dev/null || echo 0)
  if [[ "$PG_DB" == ferroehr ]]; then
    prof_ferroehr_groups "$dir/$name.pg-profile.json" "$dir/$name.plans.json" "$requests" >"$dir/$name.groups.json"
  else
    echo '{}' >"$dir/$name.groups.json"
  fi
  record "$dir" "$name" "$workers" "$start" "$end" "$server_env" "$meta" "$requests" >"$dir/$name.record.json"
  jq -r '"\(.run): validity \(.validity), \(.ops_per_s) op/s, \(.postgres_per_request.statement_ms) ms and \(.postgres_per_request.buffers) buffers of PostgreSQL a request"' "$dir/$name.record.json"
  return "$rc"
}

# record <dir> <name> <workers> <start> <end> <server-env-json> <meta> <requests>:
# one run's figures as JSON, the samplers read over the measured window
# alone, with PostgreSQL's work per request and FerroEHR's statement groups.
record() {
  local dir="$1" name="$2" workers="$3" start="$4" end="$5" server_env="$6" meta="$7" requests="$8" ops cgroups waits per_request
  per_request=$(prof_per_request "$dir/$name.pg-profile.json" "$requests")
  ops=$(awk '/──── total ────/ { for (i = 1; i < NF; i++) if ($(i + 1) == "op/s") print $i }' "$dir/$name.txt")
  cgroups=$(awk -v s="$start" -v e="$end" '
      NF == 7 && $1 >= s && $1 <= e {
        r = $2; n[r]++
        if ($3 > cur[r]) cur[r] = $3; if ($4 > an[r]) an[r] = $4; if ($5 > fi[r]) fi[r] = $5; if ($6 > sh[r]) sh[r] = $6
        if (!(r in t0)) { t0[r] = $1; u0[r] = $7 }; t1[r] = $1; u1[r] = $7 }
      END {
        printf "{"; sep = ""
        for (r in n) {
          dt = t1[r] - t0[r]
          printf "%s\"%s\":{\"samples\":%d,\"current_max_bytes\":%.0f,\"anon_max_bytes\":%.0f,\"file_max_bytes\":%.0f,\"shmem_max_bytes\":%.0f,\"cores\":%s}", sep, r, n[r], cur[r], an[r], fi[r], sh[r], (dt > 0 ? sprintf("%.2f", (u1[r] - u0[r]) / 1e6 / dt) : "null")
          sep = ","
        }
        printf "}\n" }' "$dir/$name.cgroups")
  waits=$(awk -v s="$start" -v e="$end" '
      $1 >= s && $1 <= e { if ($1 != last) { samples++; last = $1; if (c > cmax) cmax = c; c = 0 }; c++; csum++
        if ($2 == "active") w[$3]++ }
      END {
        if (c > cmax) cmax = c
        printf "{\"samples\":%d,\"connections_max\":%d,\"connections_mean\":%.1f,\"active\":{", samples, cmax, (samples ? csum / samples : 0)
        sep = ""; for (k in w) { printf "%s\"%s\":%.2f", sep, k, (samples ? w[k] / samples : 0); sep = "," }
        printf "}}\n" }' "$dir/$name.waits")
  jq -n --slurpfile bench "$dir/$name.json" --slurpfile settings "$dir/$name.pg-settings.json" \
    --slurpfile procs "$dir/$name.pg-processes.json" --slurpfile contexts "$dir/$name.pg-contexts.json" \
    --argjson cgroups "$cgroups" --argjson waits "$waits" --argjson server_env "$server_env" \
    --rawfile peaks "$dir/$name.peaks" --rawfile meta "$meta" --argjson per_request "$per_request" \
    --slurpfile groups "$dir/$name.groups.json" \
    --arg run "$name" --argjson workers "$workers" --arg ops "$ops" '
    ($meta | split("\n") | map(select(length > 0) | capture("^(?<key>[a-z_]+) (?<value>.*)$")) | from_entries) as $m
    | ($peaks | split("\n") | map(select(length > 0) | split(" ") | {key: .[0], value: (.[1] | tonumber? // null)}) | from_entries) as $p
    | $bench[0] as $b
    | {label: $m.label, run: $run, workers: $workers, git_ref: $m.git_ref, harness_revision: $m.harness_revision,
       image: $m.image, image_id: $m.image_id, pg_image: $m.pg_image, pg_image_id: $m.pg_image_id,
       cdr_benchmark: $m.cdr_benchmark, server_env: $server_env, postgres_settings: $settings[0],
       validity: $b.run.validity, jobs_failed: $b.workload.jobs.failed, ops_per_s: ($ops | tonumber? // null),
       memory: {server: ($cgroups.server + {peak_bytes: $p.server}), postgres: ($cgroups.postgres + {peak_bytes: $p.postgres})},
       postgres_processes: $procs[0], postgres_memory_contexts: $contexts[0], postgres_backends: $waits,
       postgres_per_request: $per_request, statement_groups: ($groups[0].groups // null)}'
}

arm() {
  (($# >= 5)) || die "usage: arm <label> <git-ref> <image> <pg-image> <name>:<workers>..."
  local label="$1" ref="$2" image="$3" pg_image="$4" dir spec rc=0 server_env
  shift 4
  [[ "$label" =~ ^[A-Za-z0-9._-]+$ ]] || die "a label is letters, digits, dot, dash and underscore"
  git -C "$ROOT" rev-parse -q --verify "$ref^{commit}" >/dev/null || die "no commit $ref in this clone"
  dir="$OUT/$label"
  mkdir -p "$dir"
  git -C "$ROOT" show "$ref:docker-compose.yml" \
    | sed -E '/^      \[server\.caller_rate\]$/d; /^      (requests_per_second|burst) = /d' >"$dir/docker-compose.yml"
  ! grep -q 'caller_rate' "$dir/docker-compose.yml" || die "the quickstart of $ref keeps a [server.caller_rate] this driver cannot remove"
  export FERROEHR_IMAGE="$image" FERROEHR_POSTGRES_IMAGE="$pg_image" FERROEHR_EHR_INDEX=local
  export FERROEHR__DATABASE__MAX_CONNECTIONS=20 FERROEHR__TELEMETRY__FILTER=warn FERROEHR__USAGE_REPORT__ENABLED=false
  server_env='{"FERROEHR_EHR_INDEX":"local","FERROEHR__DATABASE__MAX_CONNECTIONS":"20","FERROEHR__TELEMETRY__FILTER":"warn","FERROEHR__USAGE_REPORT__ENABLED":"false"}'
  {
    echo "services:"
    echo "  ferroehr:"
    echo "    environment:"
    echo "      FERROEHR__USAGE_REPORT__ENABLED: \"false\""
    if has_key "$ref" connection_budget; then
      echo "      FERROEHR__DATABASE__CONNECTION_BUDGET: \"70\""
      server_env=$(jq -c '. + {FERROEHR__DATABASE__CONNECTION_BUDGET: "70"}' <<<"$server_env")
    fi
    if has_key "$ref" basic_issuer; then
      echo "      FERROEHR__API__BASIC_ISSUER: ferroehr"
      server_env=$(jq -c '. + {FERROEHR__API__BASIC_ISSUER: "ferroehr"}' <<<"$server_env")
    fi
    local pair
    for pair in ${CDR_BENCH_SERVER_ENV:-}; do
      [[ "$pair" =~ ^(FERROEHR__[A-Z0-9_]+)=([A-Za-z0-9._-]+)$ ]] || die "CDR_BENCH_SERVER_ENV takes FERROEHR__KEY=value pairs, not $pair"
      echo "      ${BASH_REMATCH[1]}: \"${BASH_REMATCH[2]}\""
      server_env=$(jq -c --arg k "${BASH_REMATCH[1]}" --arg v "${BASH_REMATCH[2]}" '. + {($k): $v}' <<<"$server_env")
    done
  } >"$dir/override.yml"
  for spec in "$image" "$pg_image"; do
    docker image inspect "$spec" >/dev/null 2>&1 || docker pull -q "$spec" >/dev/null || die "cannot pull $spec"
  done
  {
    echo "label $label"
    echo "git_ref $ref"
    echo "harness_revision $(git -C "$ROOT" rev-parse HEAD)"
    echo "image $image"
    echo "image_id $(docker image inspect -f '{{.Id}}' "$image")"
    echo "pg_image $pg_image"
    echo "pg_image_id $(docker image inspect -f '{{.Id}}' "$pg_image")"
    echo "cdr_benchmark $(pin)"
  } >"$dir/arm.meta"
  for spec in "$@"; do
    [[ "$spec" =~ ^([A-Za-z0-9._-]+):([1-9][0-9]*)$ ]] || die "a run is <name>:<workers>, not $spec"
    use_ferroehr "$dir"
    run_one "$dir" "${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}" "$server_env" "$dir/arm.meta" || rc=1
  done
  return "$rc"
}

# ehrbase_meta <dir> <label>: the EHRbase arm's images, as arm.meta names
# FerroEHR's, in <dir>/ehrbase.meta.
ehrbase_meta() {
  local dir="$1" label="$2" image pg_image spec
  image=$(awk '$1 == "image:" && $2 ~ /\/ehrbase\/ehrbase:/ { print $2 }' "$EHRBASE_COMPOSE")
  pg_image=$(awk '$1 == "image:" && $2 ~ /\/ehrbase\/ehrbase-v2-postgres:/ { print $2 }' "$EHRBASE_COMPOSE")
  for spec in "$image" "$pg_image"; do
    docker image inspect "$spec" >/dev/null 2>&1 || docker pull -q "$spec" >/dev/null || die "cannot pull $spec"
  done
  {
    echo "label $label"
    echo "git_ref none"
    echo "harness_revision $(git -C "$ROOT" rev-parse HEAD)"
    echo "image $image"
    echo "image_id $(docker image inspect -f '{{.Id}}' "$image")"
    echo "pg_image $pg_image"
    echo "pg_image_id $(docker image inspect -f '{{.Id}}' "$pg_image")"
    echo "cdr_benchmark $(pin)"
  } >"$dir/ehrbase.meta"
}

# compare <label> <git-ref> <image> <pg-image> [<workers>]: the FerroEHR arm
# and the EHRbase arm back to back, one warm-store run each at <workers>
# (default 24), then <label>/compare.json and its table.
compare() {
  (($# == 4 || $# == 5)) || die "usage: compare <label> <git-ref> <image> <pg-image> [<workers>]"
  local label="$1" workers="${5:-24}" dir rc=0
  [[ "$workers" =~ ^[1-9][0-9]*$ ]] || die "workers is a positive count, not $workers"
  arm "$1" "$2" "$3" "$4" "ferroehr:$workers" || rc=1
  dir="$OUT/$label"
  ehrbase_meta "$dir" "$label"
  use_ehrbase
  run_one "$dir" ehrbase "$workers" '{}' "$dir/ehrbase.meta" || rc=1
  jq -n --slurpfile f "$dir/ferroehr.record.json" --slurpfile e "$dir/ehrbase.record.json" '
    def arm: {image: .image, image_id: .image_id, pg_image: .pg_image, validity: .validity, ops_per_s: .ops_per_s,
              cores: {server: .memory.server.cores, postgres: .memory.postgres.cores},
              postgres_per_request: .postgres_per_request, statement_groups: .statement_groups};
    {label: $f[0].label, harness_revision: $f[0].harness_revision, cdr_benchmark: $f[0].cdr_benchmark,
     workers: $f[0].workers, ferroehr: ($f[0] | arm), ehrbase: ($e[0] | arm)}' >"$dir/compare.json"
  compare_table "$dir/compare.json"
  return "$rc"
}

# compare_table <compare.json>: the comparison as Markdown, per request.
compare_table() {
  jq -r '
    def row(name; f): "| \(name) | \(.ferroehr.postgres_per_request | f) | \(.ehrbase.postgres_per_request | f) |";
    "| per request | FerroEHR | EHRbase |", "|---|---:|---:|",
    row("PostgreSQL statement time, ms"; .statement_ms), row("statements"; .statements),
    row("shared buffers"; .buffers), row("WAL commit records"; .wal_commit_records),
    row("transactions committed"; .transactions_committed), row("WAL, B"; .wal_bytes),
    row("server to PostgreSQL, B"; .to_postgres_bytes), row("PostgreSQL to server, B"; .from_postgres_bytes),
    "| throughput, op/s | \(.ferroehr.ops_per_s) | \(.ehrbase.ops_per_s) |",
    "", "| FerroEHR group | statements | ms | buffers | buffers a call | WAL, B |", "|---|---:|---:|---:|---:|---:|",
    (.ferroehr.statement_groups // {} | to_entries[]
      | "| \(.key) | \(.value.statements_per_request) | \(.value.exec_ms_per_request) | \(.value.buffers_per_request) | \(.value.buffers_per_call) | \(.value.wal_bytes_per_request) |")' "$1"
}

# measures <dir> [<baseline-record>]: the measures targets-<version>.json
# bounds, from a compare run's files in <dir> and, for the throughput ratio,
# the record of a baseline run. A patient-view single-EHR statement is one
# with 1,000 calls or more in the run, which leaves out the engine section's
# EHR-scoped queries; the access record's cost is per request, since a read
# writes about one entry.
measures() {
  local dir="$1" baseline="${2:-}" base_json=null
  [[ -z "$baseline" ]] || base_json=$(cat "$baseline")
  jq -n --slurpfile f "$dir/ferroehr.record.json" --slurpfile g "$dir/ferroehr.groups.json" \
    --slurpfile e "$dir/ehrbase.pg-profile.json" --argjson b "$base_json" '
    def sum(f): map(f) | add // 0;
    def per_call: .buffers / .calls;
    $f[0].postgres_per_request as $p | ($p.requests) as $r | $g[0].statements as $s
    | ($s | map(select(.group == "read")) | max_by(.calls)) as $read
    | ($s | map(select(.group == "intake" or .group == "intake_held" or .group == "frontier"))) as $record
    | ($s | map(select(.group == "commit"))) as $commit
    | ($s | map(select(.group == "aql_single_ehr" and .calls >= 1000) | per_call)) as $single
    | {statement_ms: $p.statement_ms, buffers: $p.buffers, wal_commit_records: $p.wal_commit_records,
       wal_bytes: $p.wal_bytes, postgres_bytes: ($p.to_postgres_bytes + $p.from_postgres_bytes),
       throughput_ratio: (if $b == null then null else $f[0].ops_per_s / $b.ops_per_s end),
       read_buffers_per_call: ($read | per_call), read_ms_per_call: ($read.exec_ms / $read.calls),
       record_ms_per_request: ($record | sum(.exec_ms) / $r), record_wal_per_request: ($record | sum(.wal_bytes) / $r),
       held_intake_per_commit: (($s | map(select(.group == "intake_held")) | sum(.calls)) / ($commit | sum(.calls))),
       commit_buffers_per_call: (($commit | sum(.buffers)) / ($commit | sum(.calls))),
       single_ehr_max_buffers: ($single | max), single_ehr_over_150: ($single | map(select(. > 150)) | length),
       population_max_vs_ehrbase: (($s | map(select(.group == "aql_population") | per_call) | max)
         / ($e[0].statements | map(.buffers / .calls) | max))}'
}

# targets <label> [<baseline-label>]: every target of
# docs/benchmarks/cdr-benchmark/targets-6.0.0.json against the compare run
# under <label> (and the baseline arm under <baseline-label>), as a Markdown
# table, with <label>/targets.json; exits 1 when a target is missed or
# unmeasured.
targets() {
  (($# == 1 || $# == 2)) || die "usage: targets <label> [<baseline-label>]"
  local dir="$OUT/$1" baseline="" spec="$ROOT/docs/benchmarks/cdr-benchmark/targets-6.0.0.json"
  [[ -f "$dir/compare.json" ]] || die "no compare run under $dir"
  if (($# == 2)); then
    baseline="$OUT/$2/baseline.record.json"
    [[ -f "$baseline" ]] || die "no baseline run under $OUT/$2"
  fi
  measures "$dir" "$baseline" \
    | jq --slurpfile t "$spec" '. as $m | $t[0].targets | map(. + {measured: $m[.measure]}
        | . + {met: (if .measured == null then false elif .op == "<=" then .measured <= .value else .measured >= .value end)})' \
      >"$dir/targets.json"
  jq -r '"| target | bound | measured | met |", "|---|---:|---:|---|",
    (.[] | "| \(.text) | \(.op) \(.value) | \(.measured | if . == null then "not measured" else (. * 1000 | round / 1000 | tostring) end) | \(if .met then "yes" else "no" end) |")' \
    "$dir/targets.json"
  jq -e 'all(.met)' "$dir/targets.json" >/dev/null
}

# campaign <version> [<baseline-version>]: the v6.0.0 campaign (#7559) in
# one command: on a quiet host, the compare run of the release candidate
# <version> (its tag v<version>, its published images) beside EHRbase, the
# baseline release candidate's FerroEHR arm when given, then the targets.
campaign() {
  (($# == 1 || $# == 2)) || die "usage: campaign <version> [<baseline-version>]"
  local version="$1" baseline="${2:-}" rc=0 label="campaign-$1"
  [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]] || die "a version is X.Y.Z or X.Y.Z-pre, not $version"
  export CDR_BENCH_QUIET="${CDR_BENCH_QUIET:-1}"
  compare "$label" "v$version" "ghcr.io/ferrohealth/ferroehr:$version" "ghcr.io/ferrohealth/ferroehr-postgres:$version" 24 || rc=1
  if [[ -n "$baseline" ]]; then
    arm "$label-baseline" "v$baseline" "ghcr.io/ferrohealth/ferroehr:$baseline" \
      "ghcr.io/ferrohealth/ferroehr-postgres:$baseline" baseline:24 || rc=1
    targets "$label" "$label-baseline" || rc=1
  else
    targets "$label" || rc=1
  fi
  return "$rc"
}

summary() {
  (($# >= 1)) || die "usage: summary <label>..."
  local label
  echo "| arm | run | workers | op/s | validity | failed jobs | server / PG cores | server / PG anon max MiB | PG shmem / file max MiB | PG memory.current max MiB | PG connections max |"
  echo "|---|---|---:|---:|---|---:|---|---|---|---:|---:|"
  for label in "$@"; do
    for f in "$OUT/$label"/*.record.json; do
      [[ -f "$f" ]] || die "no runs under $OUT/$label"
      jq -r 'def mib: if . == null then "-" else (. / 1048576 | floor | tostring) end;
        "| \(.label) | \(.run) | \(.workers) | \(.ops_per_s) | \(.validity) | \(.jobs_failed) | \(.memory.server.cores) / \(.memory.postgres.cores) | \(.memory.server.anon_max_bytes | mib) / \(.memory.postgres.anon_max_bytes | mib) | \(.memory.postgres.shmem_max_bytes | mib) / \(.memory.postgres.file_max_bytes | mib) | \(.memory.postgres.current_max_bytes | mib) | \(.postgres_backends.connections_max) |"' "$f"
    done
  done
}

# capacity <label> <image> <pg-image> [<rate>...]: the capacity harness of
# this revision, every rate run CAPACITY_REPEAT times from the seeded
# snapshot, every step recorded even past a failed one.
capacity() {
  (($# >= 3)) || die "usage: capacity <label> <image> <pg-image> [<rate>...]"
  local label="$1" image="$2" pg_image="$3" rate rc=0 harness="$ROOT/scripts/perf/capacity.sh"
  shift 3
  (($# > 0)) || set -- 1000 2000 3000 4000 5000
  export FERROEHR__USAGE_REPORT__ENABLED=false CAPACITY_TOPOLOGY=docker CAPACITY_IMAGE="$image" CAPACITY_PG_IMAGE="$pg_image"
  export CAPACITY_OUT="$OUT/capacity-$label" CAPACITY_REPEAT="${CAPACITY_REPEAT:-2}" CAPACITY_FRESH=1 CAPACITY_CONTINUE=1
  export CAPACITY_GENERATOR="${CAPACITY_GENERATOR:-network}" CAPACITY_ARM="${CAPACITY_ARM:-$label}"
  bash "$harness" down || true
  bash "$harness" up 1
  bash "$harness" seed
  bash "$harness" snapshot
  for rate in "$@"; do
    if [[ "${CDR_BENCH_QUIET:-0}" == 1 ]]; then wait_quiet || { rc=1; break; }; fi
    bash "$harness" step mix "$rate" || rc=1
  done
  bash "$harness" summary >"$CAPACITY_OUT/summary.md"
  bash "$harness" down
  return "$rc"
}

case "${1:-}" in
install) install ;;
arm) arm "${@:2}" ;;
summary) summary "${@:2}" ;;
capacity) capacity "${@:2}" ;;
compare) compare "${@:2}" ;;
targets) targets "${@:2}" ;;
campaign) campaign "${@:2}" ;;
*) die "usage: $0 install | arm <label> <git-ref> <image> <pg-image> <name>:<workers>... | summary <label>... | capacity <label> <image> <pg-image> [<rate>...] | compare <label> <git-ref> <image> <pg-image> [<workers>] | targets <label> [<baseline-label>] | campaign <version> [<baseline-version>]" ;;
esac

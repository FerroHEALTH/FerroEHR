#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# What PostgreSQL does per request in a cdr-benchmark run (#7551), sourced by
# scripts/perf/cdr-benchmark.sh and never run directly. One set of readers
# serves both arms, FerroEHR's and EHRbase's, so their figures compare:
#   - `pg_stat_statements` (full statement text) and `pg_stat_database` over
#     the measured window;
#   - the window's WAL by record type and by relation, read with
#     `pg_walinspect` over its LSN range (PostgreSQL docs, pg_walinspect);
#   - the bytes between the server and PostgreSQL, from PostgreSQL's own
#     network interface;
#   - relation and index sizes;
#   - whole plans, `EXPLAIN (ANALYZE, BUFFERS, WAL)` as `auto_explain` writes
#     them (PostgreSQL docs, auto_explain), from a short sampled run after the
#     measured one, into PostgreSQL's own `jsonlog` files: the container log
#     interleaves and drops the multi-line plans of concurrent backends.
# No openEHR spec governs this: our own measurement procedure.

# prof_sql <container> <db> <sql>: one statement as the superuser, unaligned.
prof_sql() {
  local container="$1" db="$2" sql="$3"
  docker exec "$container" psql -U postgres -d "$db" -qAtX -c "$sql"
}

# prof_prepare <container> <db>: the extensions, auto_explain in every
# session (idle until prof_plans), and the log collector writing jsonlog,
# then a restart of PostgreSQL so every backend loads the library. Run
# before the CDR's server starts, so it never sees the restart. The session
# loads auto_explain first, since PostgreSQL 16 refuses to set a parameter of
# a library no session has loaded.
prof_prepare() {
  local c="$1" db="$2" kv i
  prof_sql "$c" "$db" "CREATE EXTENSION IF NOT EXISTS pg_stat_statements" >/dev/null
  prof_sql "$c" "$db" "CREATE EXTENSION IF NOT EXISTS pg_walinspect" >/dev/null
  for kv in "logging_collector = on" "log_destination = 'jsonlog'" "log_directory = 'log'" \
    "log_filename = 'cdrbench-%H%M%S.log'" "session_preload_libraries = 'auto_explain'" \
    "auto_explain.log_min_duration = -1" "auto_explain.log_format = 'json'" \
    "auto_explain.log_analyze = on" "auto_explain.log_buffers = on" "auto_explain.log_wal = on" \
    "auto_explain.log_timing = off" "auto_explain.log_parameter_max_length = 0"; do
    docker exec "$c" psql -U postgres -d "$db" -qAtX -c "LOAD 'auto_explain'" -c "ALTER SYSTEM SET $kv" >/dev/null
  done
  docker restart "$c" >/dev/null
  for ((i = 0; i < 60; i++)); do
    docker exec "$c" pg_isready -h 127.0.0.1 -U postgres >/dev/null 2>&1 && return 0
    sleep 1
  done
  return 1
}

# prof_net <container>: PostgreSQL's received and sent bytes on eth0, which
# carries only its clients' traffic.
prof_net() {
  local container="$1"
  docker exec "$container" cat /proc/net/dev | awk '$1 == "eth0:" { print $2, $10 }'
}

# prof_start <container> <db> <out-prefix>: the counters reset and the
# window's start (LSN and bytes) written to <out-prefix>.start.
prof_start() {
  local c="$1" db="$2" out="$3"
  prof_sql "$c" "$db" "SELECT pg_stat_statements_reset(), pg_stat_reset()" >/dev/null
  echo "$(prof_sql "$c" "$db" "SELECT pg_current_wal_lsn()") $(prof_net "$c")" >"$out.start"
}

# prof_finish <container> <db> <out-prefix>: the window's figures, as
# <out-prefix>.pg-profile.json.
prof_finish() {
  local c="$1" db="$2" out="$3" lsn0 rx0 tx0 lsn1 rx1 tx1 statements totals xact walstats walrel sizes
  read -r lsn0 rx0 tx0 <"$out.start"
  lsn1=$(prof_sql "$c" "$db" "SELECT pg_current_wal_lsn()")
  read -r rx1 tx1 < <(prof_net "$c")
  statements=$(prof_sql "$c" "$db" "SELECT coalesce(json_agg(t), '[]') FROM (SELECT queryid::text AS queryid, query, calls,
      total_exec_time AS exec_ms, rows, shared_blks_hit + shared_blks_read AS buffers, wal_bytes, wal_records
      FROM pg_stat_statements WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database())
      ORDER BY total_exec_time DESC LIMIT 200) t")
  totals=$(prof_sql "$c" "$db" "SELECT json_build_object('statements', sum(calls), 'exec_ms', sum(total_exec_time),
      'buffers', sum(shared_blks_hit + shared_blks_read), 'wal_bytes', sum(wal_bytes)) FROM pg_stat_statements")
  xact=$(prof_sql "$c" "$db" "SELECT json_build_object('xact_commit', sum(xact_commit), 'xact_rollback', sum(xact_rollback))
      FROM pg_stat_database WHERE datname IS NOT NULL")
  walstats=$(prof_sql "$c" "$db" "SELECT coalesce(json_agg(t), '[]') FROM (SELECT \"resource_manager/record_type\" AS record_type,
      count, record_size, fpi_size, combined_size FROM pg_get_wal_stats('$lsn0', '$lsn1', true) WHERE count > 0
      ORDER BY combined_size DESC) t")
  walrel=$(prof_sql "$c" "$db" "SELECT coalesce(json_agg(t), '[]') FROM (SELECT coalesce(pg_filenode_relation(
        CASE WHEN b.reltablespace = (SELECT oid FROM pg_tablespace WHERE spcname = 'pg_default') THEN 0 ELSE b.reltablespace END,
        b.relfilenode)::text, b.relfilenode::text) AS relation,
      sum(coalesce(b.block_data_length, 0)) AS data_bytes, sum(coalesce(b.block_fpi_length, 0)) AS fpi_bytes
      FROM pg_get_wal_block_info('$lsn0', '$lsn1', false) b WHERE b.relforknumber = 0 GROUP BY 1
      ORDER BY sum(coalesce(b.block_data_length, 0)) + sum(coalesce(b.block_fpi_length, 0)) DESC LIMIT 60) t")
  sizes=$(prof_sql "$c" "$db" "SELECT json_build_object('database_bytes', pg_database_size(current_database()), 'relations',
      (SELECT coalesce(json_agg(t), '[]') FROM (SELECT n.nspname || '.' || c.relname AS relation, c.reltuples::bigint AS rows,
        pg_relation_size(c.oid) AS heap_bytes, pg_indexes_size(c.oid) AS index_bytes,
        coalesce(pg_relation_size(c.reltoastrelid), 0) AS toast_bytes, pg_total_relation_size(c.oid) AS total_bytes
        FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
        WHERE c.relkind = 'r' AND n.nspname NOT IN ('pg_catalog', 'information_schema', 'pg_toast')
        ORDER BY pg_total_relation_size(c.oid) DESC LIMIT 40) t))")
  jq -n --argjson statements "$statements" --argjson totals "$totals" --argjson xact "$xact" \
    --argjson walstats "$walstats" --argjson walrel "$walrel" --argjson sizes "$sizes" \
    --arg lsn0 "$lsn0" --arg lsn1 "$lsn1" --argjson rx "$((rx1 - rx0))" --argjson tx "$((tx1 - tx0))" '
    {wal_window: {from: $lsn0, to: $lsn1}, network: {to_postgres_bytes: $rx, from_postgres_bytes: $tx},
     totals: $totals, transactions: $xact, statements: $statements,
     wal_by_record_type: $walstats, wal_by_relation: $walrel, sizes: $sizes}' >"$out.pg-profile.json"
}

# prof_plans <container> <db> <out-prefix> <command...>: every statement's
# plan while <command> runs (a short benchmark run), then auto_explain idle
# again; the slowest plan of each statement as one JSON array,
# <out-prefix>.plans.json, each with its `query_id`, duration and plan.
prof_plans() {
  local c="$1" db="$2" out="$3" rc=0
  # The slowest plan of each query id is kept, so the file grows with the statement shapes, not the run.
  shift 3
  docker exec "$c" sh -c 'rm -f "$PGDATA"/log/cdrbench-*.json'
  prof_sql "$c" "$db" "ALTER SYSTEM SET auto_explain.log_min_duration = 0" >/dev/null
  prof_sql "$c" "$db" "SELECT pg_reload_conf()" >/dev/null
  "$@" || rc=$?
  prof_sql "$c" "$db" "ALTER SYSTEM SET auto_explain.log_min_duration = -1" >/dev/null
  prof_sql "$c" "$db" "SELECT pg_reload_conf()" >/dev/null
  # shellcheck disable=SC2016 # the script runs in the container, which expands it
  docker exec "$c" sh -c 'cat "$PGDATA"/log/cdrbench-*.json' \
    | sed -E 's/"query_id":(-?[0-9]+)/"query_id":"\1"/' \
    | jq -c 'select((.message // "") | startswith("duration: ")) | (.message | split(" ms  plan:\n")) as $m
        | {query_id: (.query_id // "0"), ms: ($m[0] | ltrimstr("duration: ") | tonumber), plan: (try ($m[1] | fromjson) catch null)}
        | select(.plan != null)' \
    | jq -n 'reduce inputs as $p ({}; if (.[$p.query_id].ms // -1) < $p.ms then .[$p.query_id] = $p else . end) | [.[]]' \
      >"$out.plans.json"
  return "$rc"
}

# prof_ferroehr_groups <pg-profile.json> <plans.json> <requests>: FerroEHR's
# statements in the groups the v6.0.0 targets name (#7551), per request,
# and the whole plan of the composition read, of the guarded commit and of
# each single-EHR AQL statement. A statement is grouped by its text: the
# guarded commit opens with the `ehr` row's modifiable check; the gathered
# and held intakes take their transaction's xid first; the frontier reads,
# tokenises and copies entries; an AQL statement scoped to one EHR binds
# that EHR once as `ehr_pin` (#7707), or `"e0"."id"` and an `ehr_id` as
# parameters; the read selects the party revisions beside a version. Each
# statement is kept with its group and counts, without its text, for the
# targets (#7559).
prof_ferroehr_groups() {
  local profile="$1" plans="$2" requests="$3"
  jq -n --slurpfile p "$profile" --slurpfile pl "$plans" --argjson r "$requests" '
    def group: .query as $q
      | if ($q | test("COALESCE\\(x\\.is_modifiable")) then "commit"
        elif ($q | test("own_xid")) and ($q | test("search_token")) then "intake_held"
        elif ($q | test("own_xid")) then "intake"
        elif ($q | test("access_log_index|search_tokens_of|AS row_part|audit\\.")) then "frontier"
        elif ($q | test("\"q\" AS MATERIALIZED|access_set_0")) then
          (if ($q | test("\"ehr_pin\" AS \\(SELECT CAST\\(\\$[0-9]+ AS uuid\\)"))
              or (($q | test("\"e0\"\\.\"id\" = \\$[0-9]+")) and ($q | test("ehr_id\" = \\$[0-9]+")))
           then "aql_single_ehr" else "aql_population" end)
        elif ($q | test("party_door\\.party_revisions")) and ($q | test("v\\.vo_id, v\\.kind")) then "read"
        else "other" end;
    def per(f): (f / $r * 1000 | round) / 1000;
    ($p[0].statements | map(. + {group: group})) as $s
    | ($s | group_by(.group) | map({key: .[0].group, value: {
        statements_per_request: per(map(.calls) | add), exec_ms_per_request: per(map(.exec_ms) | add),
        buffers_per_request: per(map(.buffers) | add), wal_bytes_per_request: per(map(.wal_bytes) | add),
        buffers_per_call: ((map(.buffers) | add) / (map(.calls) | add) | round)}}) | from_entries) as $groups
    | {groups: $groups,
       statements: ($s | map({group, queryid, calls, buffers, exec_ms, wal_bytes})),
       plans: ($s | map(select(.group == "read" or .group == "commit" or .group == "aql_single_ehr")) | map(. as $st
         | ($pl[0] | map(select(.query_id == $st.queryid)) | max_by(.ms)) as $plan
         | select($plan != null)
         | {group: $st.group, queryid: $st.queryid, calls: $st.calls, buffers_per_call: ($st.buffers / $st.calls | round),
            plan_ms: $plan.ms, plan: $plan.plan}))}'
}

# prof_per_request <pg-profile.json> <requests>: the comparison measures per
# request (the v6.0.0 targets, #7551).
prof_per_request() {
  local profile="$1" requests="$2"
  jq --argjson r "$requests" '
    def per(f): (f / $r * 1000 | round) / 1000;
    {requests: $r,
     statement_ms: per(.totals.exec_ms), statements: per(.totals.statements), buffers: per(.totals.buffers),
     wal_bytes: per(.wal_by_record_type | map(.combined_size) | add),
     wal_commit_records: per(.wal_by_record_type | map(select(.record_type == "Transaction/COMMIT") | .count) | add // 0),
     transactions_committed: per(.transactions.xact_commit),
     to_postgres_bytes: per(.network.to_postgres_bytes), from_postgres_bytes: per(.network.from_postgres_bytes),
     database_bytes: .sizes.database_bytes}' "$profile"
}

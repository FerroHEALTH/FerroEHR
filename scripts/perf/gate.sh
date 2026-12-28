#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The performance gate (#5081, #5326): FerroEHR and its PostgreSQL, idle and
# then under the committed request set, measured by ferrohealth-perf. `ab`
# judges the head of a change against its base, both measured side by side on
# one runner in one job (ferrohealth-perf's A/B mode), each arm the image of
# its own tree under its own tree's gate configuration, templates, SCIM
# client and seed data (the family rule). It fails when the head works while
# idle (CPU, or transactions in its database), or when the head is slower,
# heavier or busier under load than its base by more than the plan's
# tolerance. The pull-request gate runs it against main and the release lane
# against the previous published release, so no baseline is stored (#5095).
# Each arm runs PERF_INSTANCES servers (default 2), each with its own
# PostgreSQL and seed, which the pairs take in turn, so the spread between two
# instances of one build is in the noise floor (#6876).
# No openEHR spec governs this: our own design.
#
# The server runs in a container of the image under test with
# perf/ferroehr.toml as its configuration, its database in a container of the
# FerroEHR PostgreSQL image, both on a network of their own; ferrohealth-perf
# reads the server's cgroup and counts the transactions of its database.
# The server stores its default demographic definitions at boot (a base tree
# that predates that has them loaded before serve), and once it is ready the
# Basic user is bound to a PERSON through SCIM (scripts/scim-provision.sh, which grants
# the client scim_provision through the server first, and the PERSON its
# scopes and role after). The seed writes one EHR the reads use and
# never changes, one EHR the commits write into, the lab-results template with
# a result, and a PERSON, and the plan is rendered with their ids
# (perf/plan.toml, `@NAME@`). It then writes the population the population
# query reads, PERF_POPULATION more EHRs through the arm's own server, so the
# query serves its whole LIMIT from a populated store and writes one
# access-log entry per EHR it served. After the run the gate counts those
# entries in each arm's store and adds them to the summary, so the report
# shows the per-EHR entry cost beside the base's (#5564).
#
# An arm whose tree configures the clinician Basic user runs with the access
# path in force (#5590, scripts/perf/access-seed.sh): an access policy that
# requires a care relationship, the clinician a member of the care team with
# a coded role an access-policy rule lets read HIV data, every seeded EHR's
# subject under that team's care with five
# directives on the EHR, and the clinical groups sent as the clinician. Its
# access log seals every append in a checkpoint signed with an OpenPGP key the
# gate generates for the run (PERF_SIGNING_KEY), mounted where the tree's
# configuration names it.
# A base that accepts this tree's configuration runs under it as well, so the
# two arms differ in the code alone (base_config_tree).
#
# Usage:
#   scripts/perf/gate.sh install                     the pinned ferrohealth-perf into target/tools/perf
#   scripts/perf/gate.sh ab <image> <pg-image> <base-image> <base-pg-image> [<base-rev>]
#       the head images against the base images; the base's tree is
#       <base-rev>, or the commit the base image names
#       (org.opencontainers.image.revision), taken from this clone's history
#       with `git archive`
#   scripts/perf/gate.sh self-test <image> <pg-image>
#       an idle busy-loop against the database must fail the idle phase,
#       naming idle.transactions_per_second
#   scripts/perf/gate.sh tables-self-test
#       every audit table the access-log summaries read is created by an
#       audit migration (no container needed)
#   scripts/perf/gate.sh autovacuum-self-test
#       the autovacuum summary sums each table's vacuum and analyze CPU from
#       a PostgreSQL log (no container needed)
#   scripts/perf/gate.sh replicas <image> <pg-image> [<instances>...]
#       the reload load of 1, 2 and 3 instances (or the counts given) on one
#       PostgreSQL, one JSON line per count and change in $PERF_OUT/replicas.jsonl
#       (scripts/perf/replicas.sh)
#   scripts/perf/gate.sh pin                         print the pinned version
#
# Environment:
#   PERF_OUT      the report directory (default target/perf)
#   PERF_PAIRS    the A/B load-phase pairs, an even count (default 4, the
#                 tool's own); the nightly judges over 8 (#6458)
#   PERF_INSTANCES  the server instances per arm, each with its own
#                 PostgreSQL (default 2)
#   PERF_POPULATION  the EHRs the seed adds for the population query
#                 (default 2000; the release lane seeds 20000)
#   PERF_SIGNING_KEY the algorithm of the classical key a base arm signs with
#                 when its binary predates ML-DSA-65+Ed25519 keys, ed25519
#                 (default) or rsa3072
#   PERF_BIN      a ferrohealth-perf binary (default target/tools/perf/bin/ferrohealth-perf)
#   PERF_SERVER   with PERF_DATABASE and PERF_TARGET, measure a server already
#                 running (its base URL), whose database URL and ferrohealth-perf
#                 target (`--pid N` or `--cgroup DIR`) they name, and start no
#                 container: a developer machine without docker; PERF_FERROEHR
#                 is then the command that runs its binary against its
#                 database, for the access seed's grants
#
# Exit codes: 0 the run passed, 1 a breach, 2 the run could not be judged or a
# usage or harness error, as ferrohealth-perf answers.
set -euo pipefail
# A failure inside a command substitution, such as a seed call, stops the gate.
shopt -s inherit_errexit

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
readonly ROOT
readonly PREFIX=ferroehr-perf
readonly NETWORK="${PREFIX}-net"
# The volume of the certificate every PostgreSQL of the run serves TLS under,
# and the file of the CA that signed it (db_tls).
readonly DB_TLS="${PREFIX}-db-tls"
# The head's first instance's containers; the base's carry the suffix -base,
# and instance n after the first adds -n (instance_suffix).
readonly PG="${PREFIX}-postgres"
readonly SERVER="${PREFIX}-server"
# The throwaway database's roles, which the image's init script creates.
readonly PG_SECRET=ferroehr
readonly PG_SUPER_SECRET=postgres
# The server instances of each arm, each with its own PostgreSQL. Two
# instances of one build on one runner differ by up to 30 % on some groups for
# a whole run, and ferrohealth-perf counts that spread in its noise floor only
# across instances (#6876).
INSTANCES="${PERF_INSTANCES:-2}"
readonly BASE="/ferroehr/rest/openehr/v1"
readonly AUTH="Basic ZmVycm9laHI6ZmVycm9laHI="
# Paths in an arm's tree: the head's is this checkout, the base's the
# archive of its commit under target/perf-base.
readonly TEMPLATE_PATH=corpus/templates/ckm/generic-lab-test-result.opt
readonly COMPOSITION_PATH=corpus/templates/ckm/generic-lab-test-result.example.json
readonly PERSON_PATH=corpus/fixtures/demographic/person.v1.json
readonly TEMPLATE="$ROOT/$TEMPLATE_PATH"
readonly COMPOSITION="$ROOT/$COMPOSITION_PATH"
readonly BASE_TREE="$ROOT/target/perf-base"
# The population query of the plan (`@AQL_POPULATION@`): it names no EHR, so
# the access log writes one entry for each EHR it serves.
readonly POPULATION_AQL="SELECT e/ehr_id/value FROM EHR e LIMIT 20"
# absolute PATH: PATH as an absolute one. Docker takes a relative host path of `-v` for
# the name of a volume (#8548).
absolute() { if [[ "$1" == /* ]]; then printf "%s" "$1"; else printf "%s/%s" "$PWD" "$1"; fi; }
OUT="$(absolute "${PERF_OUT:-$ROOT/target/perf}")"
readonly OUT
readonly DB_CA="$OUT/db-tls/ca.crt"
# shellcheck source=scripts/perf/access-seed.sh
source "$ROOT/scripts/perf/access-seed.sh"
# shellcheck source=scripts/perf/replicas.sh
source "$ROOT/scripts/perf/replicas.sh"

usage() {
  sed -n '/^# Usage:$/,/^#$/p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//' >&2
  exit 2
}

die() {
  echo "perf gate: $*" >&2
  exit 2
}

# The ferrohealth-perf version docs/VERSIONS.md pins.
pin() {
  local version
  version=$(awk -F'|' '$2 ~ /`ferrohealth-perf`/ { split($3, cell, "`"); print cell[2] }' "$ROOT/docs/VERSIONS.md")
  [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "docs/VERSIONS.md pins no ferrohealth-perf version"
  echo "$version"
}

binary() {
  local bin="${PERF_BIN:-$ROOT/target/tools/perf/bin/ferrohealth-perf}" want have
  [[ -x "$bin" ]] || die "no ferrohealth-perf at $bin: run scripts/perf/gate.sh install"
  want=$(pin)
  have=$("$bin" --version | awk '{ print $2 }')
  [[ "$have" == "$want" ]] || die "$bin is ferrohealth-perf $have; docs/VERSIONS.md pins $want"
  echo "$bin"
}

install() {
  cargo install ferrohealth-perf --version "=$(pin)" --locked --root "$ROOT/target/tools/perf"
  bash "$ROOT/scripts/sop.sh" install
}

# Stops the self-test's busy loop and waits for it.
stop_busy() {
  [[ -n "${BUSY_PID:-}" ]] || return 0
  touch "$BUSY_STOP"
  wait "$BUSY_PID" 2>/dev/null || true
  BUSY_PID=""
}

# instance_suffix <arm> <n>: the container suffix of instance <n> of <arm>,
# from 1: none for the head's first, -base for the base's, -n added after.
instance_suffix() {
  local arm="$1" n="$2"
  local suffix=""
  [[ "$arm" == base ]] && suffix=-base
  ((n > 1)) && suffix+="-$n"
  echo "$suffix"
}

# instance_count: INSTANCES, a whole number of at least one.
instance_count() {
  [[ "$INSTANCES" =~ ^[1-9][0-9]*$ ]] || die "PERF_INSTANCES must be a whole number of at least 1, got '$INSTANCES'"
  echo "$INSTANCES"
}

teardown() {
  local arm n suffix count
  stop_busy
  [[ -n "${PERF_SERVER:-}" ]] && return 0
  count=$(instance_count)
  for arm in head base; do
    for ((n = 1; n <= count; n++)); do
      suffix=$(instance_suffix "$arm" "$n")
      if [[ "${STARTED:-0}" == 1 ]]; then
        docker logs --tail 40 "$SERVER$suffix" >"$OUT/server$suffix.log" 2>&1 || true
        docker logs "$PG$suffix" >"$OUT/postgres$suffix.log" 2>&1 || true
      fi
      docker rm -f "$SERVER$suffix" "$PG$suffix" >/dev/null 2>&1 || true
    done
  done
  docker network rm "$NETWORK" >/dev/null 2>&1 || true
  docker volume rm "$DB_TLS" >/dev/null 2>&1 || true
  rm -f "$DB_CA"
}

# signing_key: the OpenPGP keys the access log seals each append with,
# generated for this run (a committed key would be a defect of its own), each
# with its passphrase in a file beside it. The head signs with an
# ML-DSA-65+Ed25519 key (RFC 9980 algorithm ID 30) from ferrohealth-sop in
# $OUT/signing; a base whose tree predates that algorithm signs with a
# classical key of PERF_SIGNING_KEY's algorithm from gpg in $OUT/signing-base.
signing_key() {
  local algorithm="${PERF_SIGNING_KEY:-ed25519}" home fpr
  [[ "$algorithm" == ed25519 || "$algorithm" == rsa3072 ]] \
    || die "PERF_SIGNING_KEY must be ed25519 or rsa3072, got '$algorithm'"
  PATH="$(bash "$ROOT/scripts/sop.sh" path):$PATH"
  command -v ferrohealth-sop >/dev/null || die "ferrohealth-sop is needed: run scripts/perf/gate.sh install"
  mkdir -p "$OUT/signing" "$OUT/signing-base"
  printf perf >"$OUT/signing/passphrase"
  ferrohealth-sop generate-key --signing-only --with-key-password="$OUT/signing/passphrase" \
    "FerroEHR perf gate <perf@ferroehr.invalid>" >"$OUT/signing/signing.asc" \
    || die "ferrohealth-sop would not generate the signing key"
  echo ml-dsa-65+ed25519 >"$OUT/signing/algorithm"
  command -v gpg >/dev/null || die "gpg is needed to generate the base arm's classical key"
  # gpg-agent's socket path is bounded, so its home is short-lived and short.
  home=$(mktemp -d)
  GNUPGHOME="$home" gpg --batch --pinentry-mode loopback --passphrase perf \
    --quick-generate-key "FerroEHR perf gate <perf@ferroehr.invalid>" "$algorithm" sign never \
    >/dev/null 2>&1 || die "gpg would not generate an $algorithm key"
  fpr=$(GNUPGHOME="$home" gpg --batch --list-secret-keys --with-colons | awk -F: '/^fpr:/ { print $10; exit }')
  GNUPGHOME="$home" gpg --batch --pinentry-mode loopback --passphrase perf --armor \
    --export-secret-keys "$fpr" >"$OUT/signing-base/signing.asc"
  printf perf >"$OUT/signing-base/passphrase"
  GNUPGHOME="$home" gpgconf --kill gpg-agent 2>/dev/null || true
  rm -rf "$home"
  echo "$algorithm" >"$OUT/signing-base/algorithm"
  # The container runs as the distroless nonroot uid.
  chmod 644 "$OUT"/signing*/signing.asc "$OUT"/signing*/passphrase
}

# signing_dir <suffix>: the directory of the key an arm signs with. The base
# arm keeps the classical key while its tree predates ML-DSA-65+Ed25519 keys.
signing_dir() {
  local suffix="$1"
  if [[ "$suffix" == -base* ]] && ! grep -q '^ferrohealth-openpgp-pq' "$BASE_TREE/Cargo.toml"; then
    echo "$OUT/signing-base"
  else
    echo "$OUT/signing"
  fi
}

wait_for() { # <what> <seconds> <command...>
  local what="$1" seconds="$2" i
  shift 2
  for ((i = 0; i < seconds; i++)); do
    if "$@" >/dev/null 2>&1; then return 0; fi
    sleep 1
  done
  die "$what was not ready after ${seconds}s"
}

# published_port <container> <port>: the loopback host port docker published
# the container's <port> on.
published_port() {
  local container="$1" port="$2"
  local mapped
  mapped=$(docker port "$container" "$port/tcp" | awk -F: '/^127\.0\.0\.1:/ { print $NF; exit }')
  [[ "$mapped" =~ ^[0-9]+$ ]] || die "$container publishes no loopback port for $port"
  echo "$mapped"
}

# db_tls <pg-image>: the CA and the one certificate every PostgreSQL of the
# run serves TLS 1.3 under, made once a run by <pg-image>'s openssl into the
# volume DB_TLS, with the CA's key discarded. The certificate names every
# instance's container and the loopback the tools reach the published port
# at, and the CA is copied to DB_CA, which each client verifies the server
# with (sslmode=verify-full). No specification governs this: our own design.
db_tls() {
  local pg_image="$1" arm n count names="DNS:localhost,IP:127.0.0.1"
  [[ -s "$DB_CA" ]] && docker volume inspect "$DB_TLS" >/dev/null 2>&1 && return 0
  count=$(instance_count)
  for arm in head base; do
    for ((n = 1; n <= count; n++)); do
      names+=",DNS:$PG$(instance_suffix "$arm" "$n")"
    done
  done
  docker volume rm "$DB_TLS" >/dev/null 2>&1 || true
  docker volume create "$DB_TLS" >/dev/null
  mkdir -p "$(dirname "$DB_CA")"
  # shellcheck disable=SC2016 # the script runs in the container, which expands it
  docker run --rm --network none --user root -e "SANS=$names" -v "$DB_TLS:/tls" --entrypoint sh \
    "$pg_image" -c 'set -eu
      work=$(mktemp -d)
      openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 2 \
        -subj "/CN=FerroEHR perf gate database CA" \
        -addext basicConstraints=critical,CA:TRUE -addext keyUsage=critical,keyCertSign,cRLSign \
        -keyout "$work/ca.key" -out "$work/ca.crt" 2>/dev/null
      openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
        -subj "/CN=ferroehr-perf-postgres" -keyout /tls/server.key -out "$work/server.csr" 2>/dev/null
      printf "%s\n" "subjectAltName = $SANS" "basicConstraints = critical, CA:FALSE" \
        "keyUsage = critical, digitalSignature" "extendedKeyUsage = serverAuth" >"$work/server.ext"
      openssl x509 -req -in "$work/server.csr" -CA "$work/ca.crt" -CAkey "$work/ca.key" \
        -set_serial "0x$(openssl rand -hex 8)" -days 2 -extfile "$work/server.ext" \
        -out /tls/server.crt 2>/dev/null
      chmod 0600 /tls/server.key
      chmod 0644 /tls/server.crt
      chown postgres:postgres /tls/server.key /tls/server.crt
      cat "$work/ca.crt"
      rm -rf "$work"' >"$DB_CA" || die "the database certificate was not made"
  chmod 0644 "$DB_CA"
}

# postgres_start <pg-image> <suffix> <flag>...: the PostgreSQL of one instance,
# started in the background with the given settings on the gate's network.
# The cluster lives in memory (#5866): every request commits before it
# answers (#5789), and a hosted runner's WAL fsync ranges from 0.08 to 1.4 ms
# a call between runs, which tails every route on both arms. A commit still
# flushes; wal_summary reports each arm's WAL and flushes per request.
postgres_start() {
  local pg_image="$1" suffix="$2"
  shift 2
  docker network inspect "$NETWORK" >/dev/null 2>&1 || docker network create "$NETWORK" >/dev/null
  db_tls "$pg_image"
  docker run -d --name "$PG$suffix" --network "$NETWORK" -p 127.0.0.1::5432 \
    --tmpfs /var/lib/postgresql:rw,mode=0755 -v "$DB_TLS:/etc/postgresql/tls:ro" \
    -e "POSTGRES_PASSWORD=$PG_SUPER_SECRET" -e PG_INIT_USER=ferroehr -e "PG_INIT_PASSWORD=$PG_SECRET" \
    -e PG_INIT_DB=ferroehr "$pg_image" -c ssl=on -c ssl_min_protocol_version=TLSv1.3 \
    -c ssl_cert_file=/etc/postgresql/tls/server.crt -c ssl_key_file=/etc/postgresql/tls/server.key \
    -c shared_preload_libraries=pg_stat_statements,pg_prewarm \
    -c pg_stat_statements.track=all -c pg_stat_statements.track_planning=on \
    "$@" >/dev/null
  STARTED=1
}

# postgres_start_together <head-pg-image> <base-pg-image>: every PostgreSQL of
# both arms, started in the same second before any server or seed, so the
# autovacuum launcher of each wakes its database on one phase of the naptime
# cycle (#6879). A worker run slows its instance's AQL calls for a few
# seconds; on two phases half a cycle apart the head's and the base's runs
# fall in opposite halves of a measured window and the pair reads as not
# steady. The settings are read first, so the starts follow each other at
# once.
postgres_start_together() {
  local head_pg_image="$1" base_pg_image="$2"
  local arm n count image suffix pid status=0
  local -a head_flags base_flags pids=()
  count=$(instance_count)
  mapfile -t head_flags < <(postgres_log_flags "$head_pg_image")
  mapfile -t base_flags < <(postgres_log_flags "$base_pg_image")
  docker network inspect "$NETWORK" >/dev/null 2>&1 || docker network create "$NETWORK" >/dev/null
  # Made before the starts, which would otherwise each make it at once.
  db_tls "$head_pg_image"
  for arm in head base; do
    for ((n = 1; n <= count; n++)); do
      suffix=$(instance_suffix "$arm" "$n")
      if [[ "$arm" == head ]]; then
        image="$head_pg_image"
        postgres_start "$image" "$suffix" "${head_flags[@]}" &
      else
        image="$base_pg_image"
        postgres_start "$image" "$suffix" "${base_flags[@]}" &
      fi
      pids+=("$!")
    done
  done
  for pid in "${pids[@]}"; do wait "$pid" || status=$?; done
  ((status == 0)) || die "a PostgreSQL of the run did not start (exit $status)"
  STARTED=1
}

# up <image> <pg-image> [<tree> <suffix>]: one instance's PostgreSQL and
# server, configured, provisioned and seeded from <tree> (this checkout by
# default), its containers named with <suffix>. Docker picks each published
# loopback port, so no fixed port can collide with another process (#6876). Sets SERVER_URL,
# DATABASE_URL, TARGET and SEED for that arm, and CODE_TREE, the tree its
# binary is built from, whose vocabulary the access seed writes.
up() {
  local image="$1" pg_image="$2" tree="${3:-$ROOT}" suffix="${4:-}"
  CODE_TREE="$ROOT"
  [[ "$suffix" == -base* ]] && CODE_TREE="$BASE_TREE"
  local http_port pg_port
  local pg="$PG$suffix" server="$SERVER$suffix" keys
  keys=$(signing_dir "$suffix")
  # ab starts every PostgreSQL of both arms at once beforehand
  # (postgres_start_together); a lone instance starts its own here.
  if ! docker inspect "$pg" >/dev/null 2>&1; then
    local -a postgres_log
    mapfile -t postgres_log < <(postgres_log_flags "$pg_image")
    postgres_start "$pg_image" "$suffix" "${postgres_log[@]}"
  fi
  pg_port=$(published_port "$pg" 5432)
  wait_for "PostgreSQL$suffix" 60 docker exec "$pg" pg_isready -h 127.0.0.1 -U ferroehr -d ferroehr
  docker exec "$pg" psql -U postgres -d ferroehr -Atq \
    -c "CREATE EXTENSION IF NOT EXISTS pg_stat_statements" >/dev/null
  local -a process=(--network "$NETWORK" --read-only --tmpfs /tmp --cap-drop ALL
    --security-opt no-new-privileges:true
    -e FERROEHR_CONFIG=/etc/ferroehr/ferroehr.toml
    -e "FERROEHR__DATABASE__URL=postgres://ferroehr:${PG_SECRET}@${pg}:5432/ferroehr?sslmode=verify-full&sslrootcert=/etc/ferroehr/db-ca.crt"
    -v "$DB_CA:/etc/ferroehr/db-ca.crt:ro"
    -e FERROEHR__USAGE_REPORT__ENABLED=false
    -e FERROEHR__TELEMETRY__FILTER=warn
    -v "$tree/perf/ferroehr.toml:/etc/ferroehr/ferroehr.toml:ro"
    -v "$tree/docs/conformance/party/scim/jwks.json:/etc/ferroehr/scim-jwks.json:ro"
    -v "$tree/deploy/definitions/professional:/etc/ferroehr/definitions:ro"
    -v "$keys/signing.asc:/etc/ferroehr/signing.asc:ro"
    -v "$keys/passphrase:/etc/ferroehr/signing-passphrase:ro")
  # A base tree whose configuration still names the professional templates
  # predates the default party mapping, and its server stores no default
  # definitions, so they are stored before serve; a newer server stores them
  # at boot.
  if grep -q '^template_id' "$tree/perf/ferroehr.toml"; then
    docker run --rm "${process[@]}" "$image" definitions load \
      /etc/ferroehr/definitions/openEHR-DEMOGRAPHIC-PERSON.healthcare_professional.v1.0.0.adls \
      /etc/ferroehr/definitions/openEHR-DEMOGRAPHIC-ROLE.healthcare_professional.v1.0.0.adls >/dev/null
  fi
  docker run -d --name "$server" -p 127.0.0.1::8080 "${process[@]}" \
    "$image" >/dev/null
  http_port=$(published_port "$server" 8080)
  SERVER_URL="http://127.0.0.1:${http_port}"
  DATABASE_URL="postgres://postgres:${PG_SUPER_SECRET}@127.0.0.1:${pg_port}/ferroehr?sslmode=verify-full&sslrootcert=${DB_CA}"
  TARGET=(--container "$(docker inspect -f '{{.Id}}' "$server")")
  wait_for "FerroEHR$suffix" 120 curl -fsS "$SERVER_URL/health/readiness"
  # A tree whose SCIM clients are grants in the CDR grants its client through
  # the server first; an older tree declares it in its configuration.
  if grep -q 'binding-issuer' "$tree/scripts/scim-provision.sh"; then
    SCIM_GRANT="docker exec $server /usr/local/bin/ferroehr" \
      bash "$tree/scripts/scim-provision.sh" "$SERVER_URL" basic-users urn:example:basic-user \
      ferroehr >/dev/null
  else
    bash "$tree/scripts/scim-provision.sh" "$SERVER_URL" basic-users ferroehr >/dev/null
  fi
  if access_arm "$tree"; then
    ACCESS_IDS="$OUT/scim-ids$suffix"
    : >"$ACCESS_IDS"
    SCIM_IDS="$ACCESS_IDS" SCIM_GRANT="docker exec $server /usr/local/bin/ferroehr" \
      bash "$tree/scripts/scim-provision.sh" "$SERVER_URL" basic-users urn:example:basic-user \
      --roles USER clinician >/dev/null
    ACCESS_FERROEHR=(docker exec "$server" /usr/local/bin/ferroehr)
  fi
  seed "$tree"
}

# call <method> <path> <content-type> <body-file|-> <want-status>: the
# response body on stdout. A <path> under the openEHR base is given below it;
# one under /ferroehr/ is given whole. Each process answers into a file of its
# own, so the access seed's calls run side by side.
call() {
  local method="$1" path="$2" type="$3" body="$4" want="$5" status
  local answer="$OUT/seed.$BASHPID.body"
  local -a data=()
  [[ "$body" != - ]] && data=(--data-binary "@$body" -H "content-type: $type")
  [[ "$path" == /ferroehr/* ]] || path="$BASE$path"
  status=$(curl -sS -o "$answer" -w '%{http_code}' -X "$method" \
    -H "authorization: $AUTH" -H "accept: application/json" -H "prefer: return=representation" \
    ${data[@]+"${data[@]}"} "$SERVER_URL$path")
  [[ "$status" == "$want" ]] || die "seed: $method $path answered $status, want $want: $(head -c 400 "$answer")"
  cat "$answer"
  rm -f "$answer"
}

# seed <tree>: the arm's records, from its tree's corpus; with the access
# path in force when the tree runs the clinician.
seed() {
  local tree="$1" read_ehr write_ehr uid party clinical="$AUTH"
  call POST /definition/template/adl1.4 application/xml "$tree/$TEMPLATE_PATH" 201 >/dev/null
  if access_arm "$tree"; then
    access_seed "$CODE_TREE"
    read_ehr=$(access_patient_ehr "$ACCESS_TEAM")
    write_ehr=$(access_patient_ehr "$ACCESS_TEAM")
    clinical="$CLINICIAN_AUTH"
  else
    read_ehr=$(call POST /ehr "" - 201 | jq -er '.ehr_id.value')
    write_ehr=$(call POST /ehr "" - 201 | jq -er '.ehr_id.value')
  fi
  uid=$(call POST "/ehr/$read_ehr/composition" application/json "$tree/$COMPOSITION_PATH" 201 | jq -er '.uid.value')
  party=$(call POST /demographic/person application/json "$tree/$PERSON_PATH" 201 | jq -er '.uid.value')
  if access_arm "$tree"; then
    access_population "$(population_count)"
  else
    populate
  fi
  SEED=(
    "CLINICAL_AUTH=$clinical"
    "READ_EHR=$read_ehr"
    "WRITE_EHR=$write_ehr"
    "READ_COMPOSITION=$uid"
    "READ_PARTY=$party"
    "READ_PARTY_VO=${party%%::*}"
  )
}

# populate: PERF_POPULATION more EHRs, created eight at a time through the
# arm's own server.
population_count() {
  local count="${PERF_POPULATION:-2000}"
  [[ "$count" =~ ^[0-9]+$ ]] || die "PERF_POPULATION must be a whole number, got '$count'"
  echo "$count"
}

populate() {
  local count created
  count=$(population_count)
  ((count > 0)) || return 0
  seq "$count" | xargs -P 8 -I{} curl -sS -o /dev/null -w '%{http_code}\n' -X POST \
    -H "authorization: $AUTH" -H "prefer: return=minimal" "$SERVER_URL$BASE/ehr" \
    >"$OUT/populate.status"
  created=$(grep -c '^201$' "$OUT/populate.status" || true)
  [[ "$created" == "$count" ]] || die "seed: $created of $count population EHRs were created"
}

# population_entries <pg-container>: the access-log entries the population
# query wrote in that arm's store, as "<statements> <per-EHR entries>".
# Entries name a query by the SHA-256 of its text, never the text, in their own
# part or in the shared part access_log_shared holds.
population_entries() {
  local pg_container="$1"
  local -a psql=(docker exec "$pg_container" psql -U postgres -d ferroehr -Atq -c)
  local digest
  digest=$(printf '%s' "$POPULATION_AQL" | { sha256sum 2>/dev/null || shasum -a 256; } | awk '{ print $1 }')
  access_log_tables "$pg_container" || return 1
  "${psql[@]}" "SELECT count(*) FILTER (WHERE e.ehr_id IS NULL) || ' ' || \
    count(*) FILTER (WHERE e.ehr_id IS NOT NULL) FROM audit.access_log_entry e \
    LEFT JOIN audit.access_log_shared s ON s.digest = e.shared \
    WHERE e.content LIKE '%${digest}%' OR s.content LIKE '%${digest}%'"
}

# population_summary <summary>: each arm's population entries appended to the
# summary, with the per-EHR entries one statement wrote.
population_summary() {
  local summary="$1"
  local arm container counts statements per_ehr
  {
    echo
    echo "### The population query's access-log entries"
    echo
    echo "\`$POPULATION_AQL\` over $((${PERF_POPULATION:-2000} + 2)) EHRs and those the load creates."
    echo
    echo "| instance | statements | per-EHR entries | per statement |"
    echo "|---|---:|---:|---:|"
    while read -r arm container; do
      counts=$(population_entries "$container") \
        || die "$arm's population entries cannot be read"
      if [[ "$counts" =~ ^([0-9]+)\ ([0-9]+)$ ]]; then
        statements="${BASH_REMATCH[1]}"
        per_ehr="${BASH_REMATCH[2]}"
        echo "| $arm | $statements | $per_ehr | $(awk -v e="$per_ehr" -v s="$statements" 'BEGIN { if (s > 0) printf "%.1f", e / s; else print "-" }') |"
      else
        die "$arm's population entries read as '$counts'"
      fi
    done < <(instance_databases)
  } >>"$summary"
}

# instance_databases: a line per instance, "<instance> <pg-container>", its
# name (head-1) and its PostgreSQL container, the head's instances first.
instance_databases() {
  local arm n count
  count=$(instance_count)
  for arm in head base; do
    for ((n = 1; n <= count; n++)); do
      echo "$arm-$n $PG$(instance_suffix "$arm" "$n")"
    done
  done
}

# statements_summary <summary>: each instance's statements by PostgreSQL time over
# the measured run, its planning counted beside its execution
# (pg_stat_statements.track_planning): the AQL is custom-planned per call, so
# its execution alone leaves out about half of its cost at a small answer
# (#5746).
statements_summary() {
  local summary="$1"
  local arm container
  {
    echo
    echo "### Statements by PostgreSQL time, planning included"
    while read -r arm container; do
      echo
      echo "#### $arm"
      echo
      echo "| calls | plan ms (mean) | execution ms (mean) | rows per call | buffer hits per call | statement |"
      echo "|---:|---:|---:|---:|---:|---|"
      docker exec "$container" psql -U postgres -d ferroehr -Atq -F '|' -c "SELECT calls, \
        round(mean_plan_time::numeric, 3), round(mean_exec_time::numeric, 3), \
        round(rows::numeric / calls, 1), round(shared_blks_hit::numeric / calls, 1), \
        replace(left(regexp_replace(query, '\s+', ' ', 'g'), 120), '|', '/') \
        FROM pg_stat_statements WHERE calls > 0 AND query NOT ILIKE '%pg_stat%' \
        ORDER BY total_plan_time + total_exec_time DESC LIMIT 10" 2>/dev/null \
        | awk -F'|' '{ printf "| %s | %s | %s | %s | %s | `%s` |\n", $1, $2, $3, $4, $5, $6 }' \
        || echo "| unreadable | | | | | |"
    done < <(instance_databases)
  } >>"$summary"
}

# statements_reset: every instance's statement counters zeroed, so the
# summary covers the measured run and not the seed.
statements_reset() {
  local container
  while read -r _ container; do
    docker exec "$container" psql -U postgres -d ferroehr -Atq \
      -c "SELECT pg_stat_statements_reset(), pg_stat_reset_shared('wal'), pg_stat_reset_shared('io')" \
      >/dev/null
  done < <(instance_databases)
}

# The WAL the head may write beyond the base's per request (#5866). The
# cluster lives in memory, so the durable cost is gated by count: WAL_FLUSHES
# more flushes per request (a tenth of a commit; a commit added to every
# request is a whole one) and WAL_BYTES_PERCENT more bytes per request. The
# two arms of one build differ by up to 4 % in bytes and 0.04 in flushes over
# a run. No openEHR spec governs this: our own design.
readonly WAL_FLUSHES=0.10
readonly WAL_BYTES_PERCENT=10

# wal_judge <head-sent> <head-bytes> <head-flushes> <base-sent> <base-bytes>
# <base-flushes>: a line per breach of the head's WAL per request against the
# base's; exit 0 within both limits, 1 on a breach, 2 when an arm sent nothing.
wal_judge() {
  local head_sent="$1" head_bytes="$2" head_flushes="$3" base_sent="$4" base_bytes="$5" base_flushes="$6"
  awk -v hs="$head_sent" -v hb="$head_bytes" -v hf="$head_flushes" -v bs="$base_sent" -v bb="$base_bytes" -v bf="$base_flushes" \
    -v flushes="$WAL_FLUSHES" -v percent="$WAL_BYTES_PERCENT" 'BEGIN {
    if (hs <= 0 || bs <= 0) { print "- the WAL per request cannot be judged: an arm sent no request"; exit 2 }
    breach = 0
    hfr = hf / hs; bfr = bf / bs; hbr = hb / hs; bbr = bb / bs
    if (hfr > bfr + flushes) {
      printf "- WAL flushes per request: the head %.2f against the base %.2f, over the %.2f more the gate allows\n", hfr, bfr, flushes
      breach = 1
    }
    if (hbr > bbr * (1 + percent / 100)) {
      printf "- WAL bytes per request: the head %.0f against the base %.0f, over the %d %% more the gate allows\n", hbr, bbr, percent
      breach = 1
    }
    exit breach
  }'
}

# wal_counts <pg-container>: the cluster's WAL bytes and WAL flushes since the
# reset, as "<bytes> <flushes>".
wal_counts() {
  local pg_container="$1"
  docker exec "$pg_container" psql -U postgres -d ferroehr -Atq -F ' ' -c \
    "SELECT (SELECT wal_bytes FROM pg_stat_wal), (SELECT coalesce(sum(fsyncs), 0) FROM pg_stat_io WHERE object = 'wal')"
}

# wal_summary <summary> <report>: each arm's WAL bytes and WAL flushes over
# the run, summed over its instances, and per request the arm was sent, then
# the head judged against the base (wal_judge). Sets WAL_STATUS: 0 within the limits, 1 a breach, 2 not
# judged, and WAL_VERDICT to the lines that say why.
wal_summary() {
  local summary="$1" report="$2"
  local arm instance container counts sent judged arm_bytes arm_flushes
  local -A sents=() bytes=() flushes=()
  WAL_STATUS=0
  WAL_VERDICT=""
  {
    echo
    echo "### Write-ahead log"
    echo
    echo "| arm | requests | WAL bytes | per request | WAL flushes | per request |"
    echo "|---|---:|---:|---:|---:|---:|"
    for arm in head base; do
      sent=$(jq --arg arm "$arm" '[.pairs[][$arm].sent] | add // 0' "$report" 2>/dev/null) || sent=0
      arm_bytes=0
      arm_flushes=0
      counts=""
      while read -r instance container; do
        [[ "$instance" == "$arm"-* ]] || continue
        counts=$(wal_counts "$container" 2>/dev/null) || counts="unreadable"
        [[ "$counts" =~ ^([0-9]+)\ ([0-9]+)$ ]] || break
        arm_bytes=$((arm_bytes + BASH_REMATCH[1]))
        arm_flushes=$((arm_flushes + BASH_REMATCH[2]))
      done < <(instance_databases)
      if [[ "$sent" =~ ^[1-9][0-9]*$ && "$counts" =~ ^[0-9]+\ [0-9]+$ ]]; then
        sents[$arm]="$sent"
        bytes[$arm]="$arm_bytes"
        flushes[$arm]="$arm_flushes"
        echo "| $arm | $sent | ${bytes[$arm]} | $((bytes[$arm] / sent)) | ${flushes[$arm]} | $(awk -v f="${flushes[$arm]}" -v s="$sent" 'BEGIN { printf "%.2f", f / s }') |"
      else
        echo "| $arm | $sent | $counts | | | |"
      fi
    done
    echo
    if [[ -z "${sents[head]:-}" || -z "${sents[base]:-}" ]]; then
      WAL_VERDICT="- the WAL per request cannot be judged: an arm's counts or requests are unreadable"
      WAL_STATUS=2
    elif judged=$(wal_judge "${sents[head]}" "${bytes[head]}" "${flushes[head]}" \
      "${sents[base]}" "${bytes[base]}" "${flushes[base]}"); then
      WAL_VERDICT="The head's WAL per request is within ${WAL_FLUSHES} flushes and ${WAL_BYTES_PERCENT} % bytes of the base's: pass."
    else
      WAL_STATUS=$?
      WAL_VERDICT="$judged"
    fi
    echo "$WAL_VERDICT"
  } >"$OUT/wal.md"
  cat "$OUT/wal.md" >>"$summary"
}

# postgres_log_flags <pg-image>: the settings, one word a line, that log
# every autovacuum vacuum and analyze with its CPU (#6941) and every statement
# that ran 10 ms or longer (#6879), the same on both arms. A bound value never
# reaches the log, on success or on error. PostgreSQL 19 logs analyze under
# log_autoanalyze_min_duration of its own, which an older image refuses, so
# that one is set only where the image knows it.
postgres_log_flags() {
  local config
  config=$(docker run --rm --user postgres "$1" postgres --describe-config 2>/dev/null) || config=""
  printf '%s\n' -c log_autovacuum_min_duration=0 -c log_min_duration_statement=10 \
    -c log_parameter_max_length=0 -c log_parameter_max_length_on_error=0
  if grep -q '^log_autoanalyze_min_duration' <<<"$config"; then
    echo -c
    echo log_autoanalyze_min_duration=0
  fi
}

# autovacuum_tables: from a PostgreSQL log on stdin, one line a table with
# "<table>\t<vacuums>\t<analyzes>\t<vacuum CPU s>\t<analyze CPU s>\t<tuples
# removed>", the CPU being the user and system time each entry's "system
# usage" line reports, sorted by CPU, most first.
autovacuum_tables() {
  awk '
    /automatic [a-z ]*(vacuum|analyze) of table "/ {
      kind = ($0 ~ /analyze of table "/) ? "analyze" : "vacuum"
      table = $0
      sub(/.* of table "/, "", table)
      sub(/".*/, "", table)
      seen[table] = 1
      if (kind == "vacuum") vacuums[table]++; else analyzes[table]++
      next
    }
    table != "" && /^\t/ {
      if ($0 ~ /tuples: [0-9]+ removed/) {
        n = $0
        sub(/.*tuples: /, "", n)
        sub(/ removed.*/, "", n)
        removed[table] += n
      }
      if ($0 ~ /system usage: CPU: user: /) {
        user = $0
        sub(/.*user: /, "", user)
        sub(/ s,.*/, "", user)
        sys = $0
        sub(/.*system: /, "", sys)
        sub(/ s,.*/, "", sys)
        if (kind == "vacuum") vcpu[table] += user + sys; else acpu[table] += user + sys
      }
      next
    }
    { table = "" }
    END {
      for (t in seen)
        printf "%s\t%d\t%d\t%.2f\t%.2f\t%d\n", t, vacuums[t], analyzes[t], vcpu[t], acpu[t], removed[t]
    }' | awk -F'\t' '{ print $4 + $5 "\t" $0 }' | sort -t $'\t' -k1,1gr -k2,2 | cut -f2-
}

# autovacuum_summary <summary>: each instance's autovacuum over the measured
# run, from its PostgreSQL log since the statement counters were reset: the
# vacuum and analyze runs and CPU of the ten tables that cost the most, and
# the instance's totals (#6941). The whole log of each instance is in the
# report as postgres<suffix>.log. Measurement only: nothing here is judged.
autovacuum_summary() {
  local summary="$1"
  local instance container rows
  {
    echo
    echo "### Autovacuum over the measured run"
    while read -r instance container; do
      rows=$(docker logs --since "${MEASURED_SINCE:-0}" "$container" 2>&1 | autovacuum_tables) \
        || rows=""
      echo
      echo "#### $instance"
      echo
      if [[ -z "$rows" ]]; then
        echo "No autovacuum or analyze was logged."
        continue
      fi
      echo "| table | vacuums | analyzes | vacuum CPU s | analyze CPU s | tuples removed |"
      echo "|---|---:|---:|---:|---:|---:|"
      head -n 10 <<<"$rows" | awk -F'\t' '{ printf "| `%s` | %s | %s | %s | %s | %s |\n", $1, $2, $3, $4, $5, $6 }'
      awk -F'\t' '{ v += $2; a += $3; vc += $4; ac += $5; r += $6 }
        END { printf "| all %d tables | %d | %d | %.2f | %.2f | %d |\n", NR, v, a, vc, ac, r }' <<<"$rows"
    done < <(instance_databases)
    while read -r instance container; do
      docker logs "$container" >"$OUT/postgres$(instance_suffix "${instance%-*}" "${instance##*-}").log" 2>&1 || true
    done < <(instance_databases)
    autovacuum_phases
    worker_costs
    refused_halves "$summary" "$OUT/latest.json" "$OUT"
  } >"$OUT/autovacuum.md"
  cat "$OUT/autovacuum.md" >>"$summary"
}

# autovacuum_analyzes: from a PostgreSQL log on stdin, one line an ANALYZE
# autovacuum ran, "<time>\t<table>\t<CPU s>", the time as the log writes it
# (UTC).
autovacuum_analyzes() {
  awk '
    /automatic analyze of table "/ {
      at = $1 " " $2
      table = $0
      sub(/.* of table "/, "", table)
      sub(/".*/, "", table)
      next
    }
    table != "" && /^\t/ {
      if ($0 ~ /system usage: CPU: user: /) {
        user = $0
        sub(/.*user: /, "", user)
        sub(/ s,.*/, "", user)
        sys = $0
        sub(/.*system: /, "", sys)
        sub(/ s,.*/, "", sys)
        printf "%s\t%s\t%.2f\n", at, table, user + sys
        table = ""
      }
      next
    }
    { table = "" }'
}

# autovacuum_phase <naptime-s>: from a PostgreSQL log on stdin, where its
# autovacuum worker runs fall in the naptime cycle, as "<phase s> <runs>": the
# median over the runs of each run's first entry, in seconds of the day modulo
# the naptime, and the runs counted; "none 0" for a log with none. A run is the
# entries less than 10 s after the one before.
autovacuum_phase() {
  local naptime_s="$1"
  awk -v nap="$naptime_s" '
    /automatic [a-z ]*(vacuum|analyze) of table "/ {
      split($2, t, ":")
      s = t[1] * 3600 + t[2] * 60 + t[3]
      if (last == "" || s - last >= 10) starts[n++] = s
      last = s
    }
    END {
      if (n == 0) { print "none 0"; exit }
      for (i = 0; i < n; i++) p[i] = starts[i] - nap * int(starts[i] / nap)
      for (i = 0; i < n; i++) for (j = i + 1; j < n; j++) if (p[j] < p[i]) { x = p[i]; p[i] = p[j]; p[j] = x }
      printf "%.1f %d\n", p[int(n / 2)], n
    }'
}

# autovacuum_phases: for each instance number, the phase of the head's and the
# base's autovacuum worker runs in the naptime cycle and the offset between
# them, folded to at most half a cycle, from the logs autovacuum_summary saved
# (#6879). An offset near half the cycle puts the arms' runs in opposite
# halves of a measured window.
autovacuum_phases() {
  local n count nap head base offset
  count=$(instance_count)
  nap=$(docker exec "$PG" psql -U postgres -d ferroehr -Atq \
    -c "SELECT setting FROM pg_settings WHERE name = 'autovacuum_naptime'" 2>/dev/null) || nap=""
  [[ "$nap" =~ ^[0-9]+$ ]] || nap=60
  echo
  echo "#### The autovacuum worker's phase in its ${nap} s cycle, per instance"
  echo
  echo "| instance | the head's phase s (runs) | the base's phase s (runs) | offset s |"
  echo "|---:|---:|---:|---:|"
  for ((n = 1; n <= count; n++)); do
    read -r -a head < <(autovacuum_phase "$nap" <"$OUT/postgres$(instance_suffix head "$n").log" 2>/dev/null || echo none 0)
    read -r -a base < <(autovacuum_phase "$nap" <"$OUT/postgres$(instance_suffix base "$n").log" 2>/dev/null || echo none 0)
    offset=$(awk -v a="${head[0]}" -v b="${base[0]}" -v nap="$nap" 'BEGIN {
      if (a == "none" || b == "none") { print "unknown"; exit }
      d = a - b; if (d < 0) d = -d; if (d > nap / 2) d = nap - d; printf "%.1f", d }')
    echo "| $n | ${head[0]} (${head[1]}) | ${base[0]} (${base[1]}) | $offset |"
  done
}

# statement_sampler_start: one psql session per instance, printing once a
# second, until statement_sampler_stop, the cumulative pg_stat_statements
# counters of the gate database's statements in two groups (#6960). `aql`
# is the statements the AQL builder writes, which it recognises by their
# numbered, quoted table aliases (`"b1".`); `other` is every other statement.
# Each line is "<second of the day, UTC>\t<group>\t<calls>\t<planning
# ms>\t<execution ms>", so a reader takes differences between samples; the
# counters are reset once, before the run (statements_reset), never inside
# it. No query text and no literal leaves the database: pg_stat_statements
# replaces constants with `$n` in its text anyway, and the sampler writes the
# group alone. `total_plan_time` counts because both arms preload the module
# with `pg_stat_statements.track_planning = on` (postgres_start), which is
# off by default (PostgreSQL 19, pg_stat_statements, F.32.1 and F.32.3). The
# session connects to the `postgres` database, where it creates the module's
# view, so its own queries count in no transaction of the gate database,
# whose rate the idle phase judges.
statement_sampler_start() {
  local instance container
  SAMPLERS=()
  while read -r instance container; do
    docker exec -i "$container" psql -U postgres -d postgres -Atq -F $'\t' \
      >"$OUT/statements-$instance.tsv" 2>/dev/null <<'SQL' &
CREATE EXTENSION IF NOT EXISTS pg_stat_statements;
SELECT round((extract(epoch FROM clock_timestamp()) % 86400)::numeric, 3),
       CASE WHEN query ~ '"[a-z]+[0-9]+"\.' THEN 'aql' ELSE 'other' END,
       sum(calls), round(sum(total_plan_time)::numeric, 3), round(sum(total_exec_time)::numeric, 3)
  FROM pg_stat_statements
 WHERE dbid = (SELECT oid FROM pg_database WHERE datname = 'ferroehr')
 GROUP BY 2 ORDER BY 2 \watch i=1 c=3600
SQL
    SAMPLERS+=("$!")
  done < <(instance_databases)
}

# statement_sampler_stop: ends the samplers statement_sampler_start began.
statement_sampler_stop() {
  local pid
  for pid in "${SAMPLERS[@]}"; do kill "$pid" 2>/dev/null || true; done
  for pid in "${SAMPLERS[@]}"; do wait "$pid" 2>/dev/null || true; done
  SAMPLERS=()
}

# worker_cost <samples.tsv> <postgres.log>: around each autovacuum worker run
# the samples cover from 10 s before to 10 s after, the AQL statements'
# planning and execution time per call in the 10 s before and the 10 s after,
# and their planning plus execution per call in each second after, summed
# over the runs, as "<runs>\t<plan before>\t<plan after>\t<exec
# before>\t<exec after>\t<second 0> .. <second 9>" in ms, "-" where no call
# fell (#6960). Every figure is a difference of two samples' cumulative
# counters, each read as the last sample at or before its instant.
worker_cost() {
  local samples="$1" server_log="$2"
  awk -F'\t' '
    FNR == NR {
      if ($0 ~ /automatic [a-z ]*(vacuum|analyze) of table "/) {
        split($0, f, " ")
        split(f[2], t, ":")
        s = t[1] * 3600 + t[2] * 60 + t[3]
        if (last == "" || s - last >= 10) runs[nr++] = s
        last = s
      }
      next
    }
    $2 == "aql" && $1 ~ /^[0-9.]+$/ {
      at[n] = $1 + 0; calls[n] = $3 + 0; plan[n] = $4 + 0; exec[n] = $5 + 0; n++
    }
    function idx(x,   i) {
      for (i = n - 1; i >= 0; i--) if (at[i] <= x) return i
      return -1
    }
    function per(d_ms, d_calls) { return d_calls > 0 ? sprintf("%.3f", d_ms / d_calls) : "-" }
    END {
      used = 0
      for (r = 0; r < nr; r++) {
        x = runs[r]
        b0 = idx(x - 10); b1 = idx(x); a1 = idx(x + 10)
        if (b0 < 0 || a1 < 0 || at[n - 1] < x + 10) continue
        used++
        bc += calls[b1] - calls[b0]; bp += plan[b1] - plan[b0]; be += exec[b1] - exec[b0]
        ac += calls[a1] - calls[b1]; ap += plan[a1] - plan[b1]; ae += exec[a1] - exec[b1]
        for (k = 0; k < 10; k++) {
          i0 = idx(x + k); i1 = idx(x + k + 1)
          kc[k] += calls[i1] - calls[i0]
          kt[k] += plan[i1] - plan[i0] + exec[i1] - exec[i0]
        }
      }
      line = used "\t" per(bp, bc) "\t" per(ap, ac) "\t" per(be, bc) "\t" per(ae, ac) "\t"
      for (k = 0; k < 10; k++) line = line (k ? " " : "") per(kt[k], kc[k])
      print line
    }' "$server_log" "$samples"
}

# worker_costs: per instance, what worker_cost reads from that instance's
# samples and the log autovacuum_summary saved (#6960).
worker_costs() {
  local instance container suffix row
  echo
  echo "#### The AQL statements' time per call around each autovacuum worker run, per instance"
  echo
  echo "| instance | runs | planning ms before | planning ms after | execution ms before | execution ms after | planning plus execution ms in each second after the run, 0 to 9 |"
  echo "|---|---:|---:|---:|---:|---:|---|"
  while read -r instance container; do
    suffix=$(instance_suffix "${instance%-*}" "${instance##*-}")
    row=$(worker_cost "$OUT/statements-$instance.tsv" "$OUT/postgres$suffix.log" 2>/dev/null) || row=""
    [[ -n "$row" ]] || row=$'0\t-\t-\t-\t-\t-'
    awk -F'\t' -v i="$instance" '{ printf "| %s | %s | %s | %s | %s | %s | %s |\n", i, $1, $2, $3, $4, $5, $6 }' <<<"$row"
  done < <(instance_databases)
}

# slow_statements: from a PostgreSQL log on stdin, one line a statement it
# logged past log_min_duration_statement, "<time>\t<ms>\t<phase>\t<text>",
# the phase being `statement`, `parse`, `bind` or `execute` and the text its
# first line, with `|` and backquotes taken out so it sits in a table cell.
slow_statements() {
  awk '
    / LOG:  duration: [0-9.]+ ms  [a-z]+[^:]*: / {
      at = $1 " " $2
      ms = $0
      sub(/.* LOG:  duration: /, "", ms)
      sub(/ ms .*/, "", ms)
      phase = $0
      sub(/.* ms  /, "", phase)
      text = phase
      sub(/ .*/, "", phase)
      sub(/:.*/, "", phase)
      sub(/^[^:]*: /, "", text)
      gsub(/[|`]/, "/", text)
      gsub(/\t/, " ", text)
      printf "%s\t%s\t%s\t%s\n", at, ms, phase, text
    }'
}

# in_window <from> <to>: the lines of stdin whose first tab-separated field, a
# UTC time as PostgreSQL logs it, falls in [<from>, <to>), both RFC 3339.
in_window() {
  local from="$1" to="$2"
  awk -F'\t' -v from="$from" -v to="$to" '
    function norm(t,   n, day, frac) {
      sub(/Z$/, "", t)
      sub(/ /, "T", t)
      n = index(t, ".")
      if (n == 0) { day = t; frac = "" } else { day = substr(t, 1, n - 1); frac = substr(t, n + 1) }
      while (length(frac) < 9) frac = frac "0"
      return day "." frac
    }
    BEGIN { lo = norm(from); hi = norm(to) }
    { at = norm($1) }
    at >= lo && at < hi'
}

# refused_halves <summary> <report.json> <log-dir>: each half of each pair the
# summary names as not steady, its window by the wall clock from the report's
# `halves` (ferrohealth-perf 0.24.1), and the ANALYZE runs of that arm's
# instance whose time falls inside it, from <log-dir>/postgres<suffix>.log
# (#6943), beside the statements that instance logged as slow in it: their
# count and the three slowest (#6879). A report without `halves` shows the
# window as unknown.
refused_halves() {
  local summary="$1" report="$2" dir="$3" pair arm instance half from to inside slow log
  local -a refused
  mapfile -t refused < <(sed -nE 's/^- pair ([0-9]+): the comparison is not steady.*/\1/p' "$summary" | sort -un)
  echo
  echo "#### The refused pairs' halves, with the ANALYZE runs and slow statements inside them"
  echo
  if ((${#refused[@]} == 0)); then
    echo "No pair was refused as unsteady."
    return 0
  fi
  echo "| pair | arm | instance | half | from (UTC) | to (UTC) | ANALYZE inside: table, start, CPU | statements of 10 ms or more: count; the three slowest, ms, phase, text |"
  echo "|---:|---|---:|---|---|---|---|---|"
  for pair in "${refused[@]}"; do
    for arm in head base; do
      instance=$(jq -r --argjson i "$((pair - 1))" --arg key "${arm}_instance" \
        '.pairs[$i][$key] // empty' "$report" 2>/dev/null) || instance=""
      [[ "$instance" =~ ^[0-9]+$ ]] || continue
      for half in first second; do
        read -r from to < <(jq -r --argjson i "$((pair - 1))" --arg arm "$arm" --arg half "$half" \
          '.pairs[$i][$arm].halves[$half] // {} | "\(.from // "unknown") \(.to // "unknown")"' \
          "$report" 2>/dev/null || echo "unknown unknown")
        inside="window unknown"
        slow="window unknown"
        log="$dir/postgres$(instance_suffix "$arm" "$((instance + 1))").log"
        if [[ "$from" != unknown && "$to" != unknown ]]; then
          inside=$(autovacuum_analyzes <"$log" 2>/dev/null | in_window "$from" "$to" \
            | awk -F'\t' '{ printf "%s`%s` %s, %s s", (n++ ? "; " : ""), $2, substr($1, 12), $3 }')
          [[ -n "$inside" ]] || inside="none"
          slow=$(slow_statements <"$log" 2>/dev/null | in_window "$from" "$to" | sort -t $'\t' -k2,2gr \
            | awk -F'\t' '
              { n++ }
              n <= 3 { top = top sprintf("; %s ms %s `%s`", $2, $3, substr($4, 1, 70)) }
              END { if (n) printf "%d%s", n, top }')
          [[ -n "$slow" ]] || slow="none"
        fi
        echo "| $pair | $arm | $((instance + 1)) | $half | $from | $to | $inside | $slow |"
      done
    done
  done
}

# autovacuum_self_test: autovacuum_tables sums each table's runs, CPU and
# removed tuples from the entries PostgreSQL 19 writes, an aggressive vacuum
# among them, and leaves out the lines between entries.
autovacuum_self_test() {
  local log got want
  log=$(printf '%s\n' \
    '2026-11-30 22:23:07.534 UTC [208]  LOG:  automatic vacuum of table "ferroehr.audit.access_log_hold": index scans: 1' \
    $'\ttuples: 54 removed, 1 remain, 0 are dead but not yet removable' \
    $'\tsystem usage: CPU: user: 0.01 s, system: 0.00 s, elapsed: 0.02 s' \
    '2026-11-30 22:23:07.600 UTC [208]  LOG:  automatic analyze of table "ferroehr.audit.access_log_entry"' \
    $'\tbuffer usage: 2180 hits, 0 reads, 4 dirtied' \
    $'\tsystem usage: CPU: user: 0.15 s, system: 0.04 s, elapsed: 0.22 s' \
    '2026-11-30 22:23:08.000 UTC [83]  LOG:  checkpoint starting: time' \
    $'\tsystem usage: CPU: user: 9.00 s, system: 9.00 s, elapsed: 9.00 s' \
    '2026-11-30 22:24:07.600 UTC [209]  LOG:  automatic aggressive vacuum of table "ferroehr.audit.access_log_hold": index scans: 0' \
    $'\ttuples: 6 removed, 0 remain, 0 are dead but not yet removable' \
    $'\tsystem usage: CPU: user: 0.02 s, system: 0.01 s, elapsed: 0.03 s' \
    '2026-11-30 22:24:07.700 UTC [209]  LOG:  automatic analyze of table "ferroehr.audit.access_log_entry"' \
    $'\tsystem usage: CPU: user: 0.10 s, system: 0.01 s, elapsed: 0.12 s')
  got=$(autovacuum_tables <<<"$log")
  want=$(printf '%s\t%s\t%s\t%s\t%s\t%s\n' \
    ferroehr.audit.access_log_entry 0 2 0.00 0.30 0 \
    ferroehr.audit.access_log_hold 2 0 0.04 0.00 60)
  [[ "$got" == "$want" ]] \
    || die "self-test: autovacuum_tables read the log as"$'\n'"$got"$'\n'"want"$'\n'"$want"
  got=$(printf '%s\n' \
    '2026-12-01 19:28:03.338 UTC [1]  LOG:  automatic vacuum of table "ferroehr.audit.access_log_hold": index scans: 1' \
    '2026-12-01 19:28:03.534 UTC [1]  LOG:  automatic analyze of table "ferroehr.clinical.node_hot"' \
    '2026-12-01 19:29:03.900 UTC [2]  LOG:  automatic vacuum of table "ferroehr.audit.access_log_hold": index scans: 1' \
    '2026-12-01 19:30:02.100 UTC [3]  LOG:  automatic vacuum of table "ferroehr.audit.access_log_hold": index scans: 1' \
    | autovacuum_phase 60)
  [[ "$got" == "3.3 3" ]] || die "self-test: autovacuum_phase read three runs as '$got', want '3.3 3'"
  got=$(printf '%s\n' '2026-12-01 19:28:03.338 UTC [1]  LOG:  checkpoint starting: time' | autovacuum_phase 60)
  [[ "$got" == "none 0" ]] || die "self-test: autovacuum_phase read a log without runs as '$got'"
  worker_cost_self_test
  halves_self_test
  echo "perf gate: self-test OK (the autovacuum summary sums each table's vacuum and analyze CPU from a PostgreSQL log, sets each refused half beside the ANALYZE runs and slow statements inside it, and reads the AQL time per call around each worker run)"
}

# worker_cost_self_test: around a worker run at 00:02:00, with 10 AQL calls a
# second at 1 ms planning and 2 ms execution, 3 ms planning for the 3 s after
# the run, worker_cost reads 1.000 ms planning before and 1.600 after, the
# execution unchanged, and 5.000 ms a call in each of those 3 s.
worker_cost_self_test() {
  local dir got s calls=0 plan=0 exec=0 ms
  dir=$(mktemp -d)
  for ((s = 100; s <= 140; s++)); do
    printf '%s.000	aql	%s	%s.000	%s.000
%s.000	other	1	1	1
' "$s" "$calls" "$plan" "$exec" "$s"
    ms=1
    ((s >= 120 && s < 123)) && ms=3
    calls=$((calls + 10)) plan=$((plan + 10 * ms)) exec=$((exec + 20))
  done >"$dir/samples.tsv"
  printf '%s
' '2026-12-01 00:02:00.000 UTC [1]  LOG:  automatic vacuum of table "ferroehr.audit.access_log_hold": index scans: 1'     >"$dir/postgres.log"
  got=$(worker_cost "$dir/samples.tsv" "$dir/postgres.log")
  rm -rf "$dir"
  [[ "$got" == $'1	1.000	1.600	2.000	2.000	5.000 5.000 5.000 3.000 3.000 3.000 3.000 3.000 3.000 3.000' ]]     || die "self-test: worker_cost read the samples as '$got'"
}

# halves_self_test: refused_halves names only the pairs the summary refused,
# reads each arm's instance and windows from the report, and lists the ANALYZE
# runs and slow statements of that instance inside a half and none outside it,
# the slow ones counted and the three slowest named.
halves_self_test() {
  local dir got
  dir=$(mktemp -d)
  printf '%s\n' '- pair 2: the comparison is not steady: the head''s second half ...' \
    '- pair 9: something else' >"$dir/summary.md"
  cat >"$dir/latest.json" <<'JSON'
{"pairs": [
 {"first": "base", "base_instance": 0, "head_instance": 0, "base": {}, "head": {}},
 {"first": "head", "base_instance": 1, "head_instance": 1,
  "base": {"halves": {"first": {"from": "2026-12-01T00:55:14Z", "to": "2026-12-01T00:55:44.3Z"},
                      "second": {"from": "2026-12-01T00:55:44.3Z", "to": "2026-12-01T00:56:14.3Z"}}},
  "head": {"halves": {"first": {"from": "2026-12-01T00:55:14Z", "to": "2026-12-01T00:55:44.3Z"},
                      "second": {"from": "2026-12-01T00:55:44.3Z", "to": "2026-12-01T00:56:14.3Z"}}}}
]}
JSON
  printf '%s\n' \
    '2026-12-01 00:56:04.584 UTC [301]  LOG:  automatic analyze of table "ferroehr.clinical.node_hot"' \
    $'\tsystem usage: CPU: user: 0.25 s, system: 0.03 s, elapsed: 0.31 s' \
    '2026-12-01 00:57:04.625 UTC [302]  LOG:  automatic analyze of table "ferroehr.clinical.version_hot"' \
    $'\tsystem usage: CPU: user: 0.10 s, system: 0.01 s, elapsed: 0.12 s' \
    '2026-12-01 00:55:50.100 UTC [303]  LOG:  duration: 12.500 ms  execute s7/p9: SELECT a | b FROM t' \
    '2026-12-01 00:55:51.200 UTC [303]  LOG:  duration: 31.250 ms  statement: SELECT 1' \
    '2026-12-01 00:55:30.000 UTC [303]  LOG:  duration: 99.000 ms  execute s1/p1: SELECT outside' \
    '2026-12-01 00:55:52.000 UTC [304]  LOG:  duration: 10.100 ms  parse s8: SELECT third' \
    '2026-12-01 00:55:53.000 UTC [304]  LOG:  duration: 10.050 ms  bind s8/p8: SELECT fourth' >"$dir/postgres-2.log"
  : >"$dir/postgres-base-2.log"
  got=$(refused_halves "$dir/summary.md" "$dir/latest.json" "$dir")
  rm -rf "$dir"
  row() { printf '| %s | %s | %s | %s | %s | %s | %s | %s |' "$@"; }
  [[ "$got" == *"$(row 2 head 2 second 2026-12-01T00:55:44.3Z 2026-12-01T00:56:14.3Z \
    "\`ferroehr.clinical.node_hot\` 00:56:04.584, 0.28 s" \
    "4; 31.250 ms statement \`SELECT 1\`; 12.500 ms execute \`SELECT a / b FROM t\`; 10.100 ms parse \`SELECT third\`")"* ]] \
    || die "self-test: refused_halves did not set the head's second half beside its ANALYZE and slow statements:"$'\n'"$got"
  [[ "$got" == *"$(row 2 head 2 first 2026-12-01T00:55:14Z 2026-12-01T00:55:44.3Z none \
    "1; 99.000 ms execute \`SELECT outside\`")"* ]] \
    || die "self-test: refused_halves listed an ANALYZE outside the head's first half, or missed its slow statement:"$'\n'"$got"
  [[ "$got" == *"$(row 2 base 2 second 2026-12-01T00:55:44.3Z 2026-12-01T00:56:14.3Z none none)"* ]] \
    || die "self-test: refused_halves left out the base's halves:"$'\n'"$got"
  [[ "$got" != *$'\n'"$(printf '| %s ' 9)"* ]] \
    || die "self-test: refused_halves listed a pair the summary did not refuse:"$'\n'"$got"
}

# gate_verdict <tool-status> <wal-status> <wal-verdict> <wal-section>: the
# gate's exit status from the ferrohealth-perf run's and the WAL judge's, with
# the WAL section added to the job summary and every failing judgement named
# in the log, since ferrohealth-perf's own report says nothing of the WAL.
gate_verdict() {
  local wal_status="$2" wal_verdict="$3" wal_section="$4"
  local status="$1" line
  if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
    cat "$wal_section" >>"$GITHUB_STEP_SUMMARY"
  fi
  case "$wal_status" in
    0) echo "perf gate: WAL: $wal_verdict" ;;
    1)
      status=1
      while IFS= read -r line; do
        echo "::error::perf gate: WAL breach: ${line#- }" >&2
      done <<<"$wal_verdict"
      ;;
    *)
      [[ "$status" == 0 ]] && status=2
      echo "::error::perf gate: ${wal_verdict#- }" >&2
      ;;
  esac
  case "$status" in
    0) echo "perf gate: the head passed against the base" ;;
    1) echo "perf gate: the head breached a limit against the base; the breaches are above and in $OUT/summary.md" >&2 ;;
    *) echo "perf gate: the run could not be judged (exit $status); the reason is above and in $OUT/summary.md" >&2 ;;
  esac
  return "$status"
}

# wal_self_test: wal_judge passes the head within both limits and fails a
# flush or byte rise past them.
wal_self_test() {
  local fail=0
  wal_case() { # <label> <want-exit> <args...>
    local label="$1" want="$2" got=0
    shift 2
    wal_judge "$@" >/dev/null || got=$?
    if [[ "$got" != "$want" ]]; then
      echo "::error::self-test: WAL: ${label}: exit ${got}, want ${want}" >&2
      fail=1
    fi
  }
  wal_case "the same WAL passes" 0 5600 96000000 9400 5600 96000000 9400
  wal_case "noise within the limits passes" 0 5600 100000000 9600 5600 96000000 9400
  wal_case "a commit added to every request fails" 1 5600 96000000 15000 5600 96000000 9400
  wal_case "a tenth of a commit more per request fails" 1 5600 96000000 9970 5600 96000000 9400
  wal_case "eleven percent more bytes per request fails" 1 5600 106600000 9400 5600 96000000 9400
  wal_case "fewer flushes and bytes pass" 0 5600 80000000 8000 5600 96000000 9400
  wal_case "an arm that sent nothing is not judged" 2 0 0 0 5600 96000000 9400
  verdict_case() { # <label> <want-exit> <want-in-log> <tool-status> <wal-status> <wal-verdict>
    local label="$1" want="$2" needle="$3" got=0 log section
    shift 3
    section=$(mktemp)
    log=$(GITHUB_STEP_SUMMARY='' gate_verdict "$@" "$section" 2>&1) || got=$?
    rm -f "$section"
    if [[ "$got" != "$want" || "$log" != *"$needle"* ]]; then
      echo "::error::self-test: verdict: ${label}: exit ${got}, want ${want}, log: ${log}" >&2
      fail=1
    fi
  }
  verdict_case "a pass on both passes" 0 "the head passed" 0 0 "within: pass."
  verdict_case "a WAL breach fails and says why" 1 "WAL breach: WAL flushes per request" 0 1 "- WAL flushes per request: over"
  verdict_case "a tool breach fails beside a WAL pass" 1 "breached a limit" 1 0 "within: pass."
  verdict_case "an unjudged WAL is not judged" 2 "cannot be judged" 0 2 "- the WAL per request cannot be judged"
  verdict_case "a tool breach outranks an unjudged WAL" 1 "cannot be judged" 1 2 "- the WAL per request cannot be judged"
  [[ "$fail" == 0 ]] || die "self-test: the WAL judge failed its cases"
  echo "perf gate: self-test OK (the WAL judge passes noise and fails a flush or byte rise, and the gate names a breach in the log)"
}

# The audit tables the access-log summaries read, each of which every arm's
# store must hold.
ACCESS_LOG_TABLES=(access_log_entry access_log_shared access_log_seal)

# access_log_tables <pg-container>: success when the arm's store holds every
# table of ACCESS_LOG_TABLES; otherwise each missing one named on stderr.
access_log_tables() {
  local pg_container="$1"
  local table missing=0
  for table in "${ACCESS_LOG_TABLES[@]}"; do
    if [[ "$(docker exec "$pg_container" psql -U postgres -d ferroehr -Atq \
      -c "SELECT to_regclass('audit.$table') IS NOT NULL")" != t ]]; then
      echo "perf gate: $pg_container holds no audit.$table, which the summary reads" >&2
      missing=1
    fi
  done
  return "$missing"
}

# tables_self_test: every table of ACCESS_LOG_TABLES is created by an audit
# migration, so a renamed table fails here before a run reads it.
tables_self_test() {
  local table
  for table in "${ACCESS_LOG_TABLES[@]}"; do
    grep -qE "^CREATE TABLE $table \(" "$ROOT"/app/ferroehr/migrations/audit/*.sql \
      || die "self-test: no audit migration creates $table, which the summaries read"
  done
  [[ "$(absolute perf-gate)" == "$PWD/perf-gate" && "$(absolute /x)" == /x ]] ||
    die "self-test: a relative PERF_OUT stays relative, which docker takes for a volume"
  echo "perf gate: self-test OK (every audit table the summaries read is created by a migration)"
}

# access_log_storage <pg-container>: the access log's entries, its seals and
# the bytes its entry, shared-part and seal tables hold with their indexes
# and TOAST, as "<entries> <seals> <bytes>".
access_log_storage() {
  local pg_container="$1"
  local -a psql=(docker exec "$pg_container" psql -U postgres -d ferroehr -Atq -c)
  access_log_tables "$pg_container" || return 1
  "${psql[@]}" "SELECT (SELECT count(*) FROM audit.access_log_entry) || ' ' || \
    (SELECT count(*) FROM audit.access_log_seal) || ' ' || \
    (pg_total_relation_size('audit.access_log_entry') \
     + pg_total_relation_size('audit.access_log_shared') \
     + pg_total_relation_size('audit.access_log_seal'))"
}

# storage_summary <summary>: each arm's access-log storage appended to the
# summary, with the bytes one entry takes (#5590).
storage_summary() {
  local summary="$1"
  local arm container counts
  {
    echo
    echo "### The access log's storage"
    echo
    echo "| instance | entries | seals | stored bytes | per entry |"
    echo "|---|---:|---:|---:|---:|"
    while read -r arm container; do
      counts=$(access_log_storage "$container") \
        || die "$arm's access-log storage cannot be read"
      if [[ "$counts" =~ ^([0-9]+)\ ([0-9]+)\ ([0-9]+)$ ]]; then
        echo "| $arm | ${BASH_REMATCH[1]} | ${BASH_REMATCH[2]} | ${BASH_REMATCH[3]} | $(awk -v b="${BASH_REMATCH[3]}" -v e="${BASH_REMATCH[1]}" 'BEGIN { if (e > 0) printf "%.0f", b / e; else print "-" }') |"
      else
        die "$arm's access-log storage reads as '$counts'"
      fi
    done < <(instance_databases)
  } >>"$summary"
}

# The AQL body of the lab-results query (Cadasto/FerroHEALTH-backlog#25),
# pinned to the read EHR, with or without its ORDER BY.
aql() { # <read-ehr> <ordered: true|false>
  local read_ehr="$1" ordered="$2"
  local q="SELECT o/data[at0001]/events[at0002]/time/value, a/items[at0001]/value FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.laboratory_test_result.v1] CONTAINS CLUSTER a[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1] WHERE e/ehr_id/value = \$ehr"
  [[ "$ordered" == true ]] && q+=" ORDER BY o/data[at0001]/events[at0002]/time/value DESC"
  jq -cn --arg q "$q" --arg ehr "$read_ehr" '{q: $q, query_parameters: {ehr: $ehr}}'
}

# render <plan-in> <plan-out> [per-arm]: every @NAME@ replaced. With
# per-arm, the names an arm's seed fills (READ_EHR and the others) are left
# for ferrohealth-perf, which fills each arm's copy with that arm's values;
# the request bodies are this checkout's. A placeholder left over that the
# seed does not name is refused.
render() {
  local plan_in="$1" plan_out="$2" mode="${3-}"
  local plan entry name read_ehr="@READ_EHR@" leftover
  plan=$(<"$plan_in")
  shopt -u patsub_replacement 2>/dev/null || true
  if [[ "${mode:-}" != per-arm ]]; then
    for entry in "${SEED[@]}"; do
      name="${entry%%=*}"
      [[ "$name" == READ_EHR ]] && read_ehr="${entry#*=}"
      plan="${plan//@${name}@/${entry#*=}}"
    done
  fi
  plan="${plan//@AUTH@/$AUTH}"
  plan="${plan//@COMPOSITION@/$(<"$COMPOSITION")}"
  plan="${plan//@TEMPLATE@/$(<"$TEMPLATE")}"
  plan="${plan//@AQL_ORDER_BY@/$(aql "$read_ehr" true)}"
  plan="${plan//@AQL_UNORDERED@/$(aql "$read_ehr" false)}"
  plan="${plan//@AQL_POPULATION@/$(jq -cn --arg q "$POPULATION_AQL" '{q: $q}')}"
  local -a left=()
  # A fully rendered plan holds no placeholder, so grep finding none is no error.
  while IFS= read -r name; do
    [[ -n "$name" ]] || continue
    [[ "${mode:-}" == per-arm ]] && grep -q "^${name//@/}=" <<<"$(printf '%s\n' "${SEED[@]}")" && continue
    left+=("$name")
  done < <({ grep -oE '@[A-Z_]+@' <<<"$plan" || true; } | sort -u)
  leftover=$(IFS=,; echo "${left[*]+"${left[*]}"}")
  [[ -z "$leftover" ]] || die "the plan names a placeholder the seed does not fill: $leftover"
  printf '%s\n' "$plan" >"$plan_out"
}

prepare() { # <image> <pg-image>
  local image="${1-}" pg_image="${2-}"
  mkdir -p "$OUT"
  if [[ -n "${PERF_SERVER:-}" ]]; then
    [[ -n "${PERF_DATABASE:-}" && -n "${PERF_TARGET:-}" ]] || die "PERF_SERVER needs PERF_DATABASE and PERF_TARGET"
    SERVER_URL="$PERF_SERVER"
    DATABASE_URL="$PERF_DATABASE"
    read -r -a TARGET <<<"$PERF_TARGET"
    if access_arm "$ROOT"; then
      [[ -n "${PERF_FERROEHR:-}" ]] || die "PERF_SERVER needs PERF_FERROEHR for the access seed"
      read -r -a ACCESS_FERROEHR <<<"$PERF_FERROEHR"
      ACCESS_IDS="$OUT/scim-ids"
      : >"$ACCESS_IDS"
      SCIM_IDS="$ACCESS_IDS" SCIM_GRANT="$PERF_FERROEHR" bash "$ROOT/scripts/scim-provision.sh" \
        "$SERVER_URL" basic-users urn:example:basic-user --roles USER clinician >/dev/null
    fi
    seed "$ROOT"
  else
    [[ "$#" -eq 2 ]] || usage
    teardown
    signing_key
    up "$image" "$pg_image"
  fi
}

# base_tree <base-image> [<rev>]: the source tree of <rev>, or of the commit
# the base image names (org.opencontainers.image.revision), archived from
# this clone into BASE_TREE, so the base arm runs under its own tree's
# configuration.
base_tree() {
  local base_image="$1"
  local rev="${2:-}"
  if [[ -z "$rev" ]]; then
    rev=$(docker inspect -f '{{ index .Config.Labels "org.opencontainers.image.revision" }}' "$base_image") \
      || die "the base image $base_image cannot be inspected"
  fi
  [[ "$rev" =~ ^[0-9a-f]{40}$ ]] || die "the base image $base_image names no revision"
  git -C "$ROOT" cat-file -e "${rev}^{commit}" 2>/dev/null \
    || die "this clone does not hold $rev, the base image's commit: fetch the full history"
  rm -rf "$BASE_TREE"
  mkdir -p "$BASE_TREE"
  git -C "$ROOT" archive "$rev" | tar -x -C "$BASE_TREE"
  [[ -f "$BASE_TREE/perf/ferroehr.toml" ]] \
    || die "the base commit $rev predates the gate's configuration (perf/ferroehr.toml)"
  printf '%s\n' "$rev" >"$OUT/base-rev"
  echo "perf gate: the base is $rev"
}

# base_config_tree <base-image>: the tree the base arm runs under. When the
# base binary accepts this tree's gate configuration (`ferroehr config check`),
# both arms run one configuration, signing key, access seed and request
# credentials, so the gate measures the code alone (#5590); an older base
# that refuses it runs under its own tree's, as BASE_TREE holds it.
base_config_tree() {
  local base_image="$1"
  local keys
  keys=$(signing_dir -base)
  if docker run --rm -e FERROEHR_CONFIG=/etc/ferroehr/ferroehr.toml \
    -e FERROEHR__DATABASE__URL=postgres://check:check@localhost/check \
    -v "$ROOT/perf/ferroehr.toml:/etc/ferroehr/ferroehr.toml:ro" \
    -v "$ROOT/docs/conformance/party/scim/jwks.json:/etc/ferroehr/scim-jwks.json:ro" \
    -v "$keys/signing.asc:/etc/ferroehr/signing.asc:ro" \
    -v "$keys/passphrase:/etc/ferroehr/signing-passphrase:ro" \
    "$base_image" config check >/dev/null 2>&1; then
    echo "perf gate: the base runs under this tree's configuration" >&2
    echo "$ROOT"
  else
    echo "perf gate: the base refuses this tree's configuration and runs under its own" >&2
    echo "$BASE_TREE"
  fi
}

# ab <image> <pg-image> <base-image> <base-pg-image>: the head and the base
# side by side, INSTANCES of each, every instance with its own PostgreSQL and
# seeded and provisioned from its arm's tree, judged by `ferrohealth-perf ab`
# over this checkout's plan with each instance's ids.
ab() {
  local image="${1-}" pg_image="${2-}" base_image="${3-}" base_pg_image="${4-}" base_rev="${5-}"
  [[ "$#" -eq 4 || "$#" -eq 5 ]] || usage
  local bin status=0 entry count n base_config
  bin=$(binary)
  count=$(instance_count)
  mkdir -p "$OUT"
  teardown
  base_tree "$base_image" "${base_rev:-}"
  signing_key
  postgres_start_together "$pg_image" "$base_pg_image"
  local -a args=()
  for ((n = 1; n <= count; n++)); do
    up "$image" "$pg_image" "$ROOT" "$(instance_suffix head "$n")"
    args+=(--head-url "$SERVER_URL" --head-container "${TARGET[1]}" --head-database-url "$DATABASE_URL")
    for entry in "${SEED[@]}"; do args+=(--head-var "$n:$entry"); done
  done
  base_config=$(base_config_tree "$base_image")
  for ((n = 1; n <= count; n++)); do
    up "$base_image" "$base_pg_image" "$base_config" "$(instance_suffix base "$n")"
    args+=(--base-url "$SERVER_URL" --base-container "${TARGET[1]}" --base-database-url "$DATABASE_URL")
    for entry in "${SEED[@]}"; do args+=(--base-var "$n:$entry"); done
  done
  render "$ROOT/perf/plan.toml" "$OUT/plan.toml" per-arm
  MEASURED_SINCE=$(date -u +%Y-%m-%dT%H:%M:%SZ)
  statements_reset
  statement_sampler_start
  "$bin" ab --plan "$OUT/plan.toml" "${args[@]}" \
    --pairs "${PERF_PAIRS:-4}" --out-dir "$OUT" --summary "$OUT/summary.md" || status=$?
  statement_sampler_stop
  population_summary "$OUT/summary.md"
  storage_summary "$OUT/summary.md"
  statements_summary "$OUT/summary.md"
  wal_summary "$OUT/summary.md" "$OUT/latest.json"
  autovacuum_summary "$OUT/summary.md"
  gate_verdict "$status" "$WAL_STATUS" "$WAL_VERDICT" "$OUT/wal.md"
}

# The plan with a short idle window and a short load, so the self-test spends
# about half a minute; the idle limits are the committed plan's own.
short_plan() { # <out>
  local out="$1"
  sed -E -e '/^\[idle\]/,/^\[/ s/^duration_secs = .*/duration_secs = 15/' \
    -e '/^\[load\]/,/^\[/ s/^(warmup_secs|duration_secs) = .*/\1 = 4/' \
    -e '/^\[load\]/,/^\[/ s/^rate = .*/rate = 5.0/' "$ROOT/perf/plan.toml" >"$out"
}

self_test() { # <image> <pg-image>
  local bin status=0 plan="$OUT/self-test-plan.toml"
  wal_self_test
  autovacuum_self_test
  tables_self_test
  bin=$(binary)
  prepare "$@"
  short_plan "$OUT/self-test-plan.in"
  render "$OUT/self-test-plan.in" "$plan"
  # The busy loop FerroPIX #490 shipped: a reader polling a table with no
  # wait, each poll its own transaction. It ends at the next batch once the
  # stop file exists, and psql at the end of its input.
  local -a psql=(psql "$DATABASE_URL")
  [[ -z "${PERF_SERVER:-}" ]] && psql=(docker exec -i "$PG" psql -U postgres -d ferroehr)
  BUSY_STOP="$OUT/self-test.stop"
  rm -f "$BUSY_STOP"
  (
    while [[ ! -e "$BUSY_STOP" ]]; do
      printf 'SELECT count(*) FROM clinical.ehr;\n%.0s' {1..500}
    done | "${psql[@]}" -q -o /dev/null
  ) &
  BUSY_PID=$!
  "$bin" run --plan "$plan" --baseline "$OUT/self-test-baseline.toml" "${TARGET[@]}" \
    --base-url "$SERVER_URL" --database-url "$DATABASE_URL" --out-dir "$OUT/self-test" \
    --summary "$OUT/self-test.md" || status=$?
  stop_busy
  [[ "$status" == 1 ]] || die "self-test: an idle busy-loop exited $status, want 1 (a breach)"
  grep -qE '^\| idle\.transactions_per_second \|.*\| FAIL \|$' "$OUT/self-test.md" \
    || die "self-test: the breach does not name idle.transactions_per_second"
  echo "perf gate: self-test OK (an idle busy-loop fails idle.transactions_per_second)"
}

# Sourced by scripts/perf/capacity.sh for the seed and its helpers, the gate
# dispatches nothing.
[[ "${BASH_SOURCE[0]}" == "$0" ]] || return 0
[[ "$#" -ge 1 ]] || usage
command="$1"
shift
case "$command" in
pin) pin ;;
install) install ;;
tables-self-test) tables_self_test ;;
autovacuum-self-test) autovacuum_self_test ;;
ab | self-test)
  trap teardown EXIT
  case "$command" in
  ab) ab "$@" ;;
  self-test) self_test "$@" ;;
  *) usage ;;
  esac
  ;;
replicas)
  trap replicas_teardown EXIT
  replicas "$@"
  ;;
*) usage ;;
esac

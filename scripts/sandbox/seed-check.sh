#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
#
# Runs the sandbox seed (scripts/sandbox/reseed.sh), whole, against a server
# image before that image is released (#8553). The stack is the hosted one: the
# compose file, the CDR and FerroPIX configuration, the SCIM provisioning and
# the grants of deploy/hosted/, copied to a scratch directory as the box holds
# them. What the box keeps to itself is made here for the run: the two
# databases with their certificate, the signing key, the published port. Two
# things differ from the box: FerroTERM serves the shaped seed and no LOINC
# (SANDBOX_TERMINOLOGY=without-loinc), and Caddy and the viewer do not run.
#
# The seed names a failing step and the answer it got; this script adds the end
# of the server's log. The stack and its volumes are removed at the end.
#
# Environment: FERROEHR_IMAGE and FERROEHR_POSTGRES_IMAGE (required, the images
# under test), SEED_CHECK_PORT (the CDR's port on the loopback, default 18085).
# Needs docker compose, jq, openssl and the pinned ferrohealth-sop
# (scripts/sop.sh install).
set -Eeuo pipefail

: "${FERROEHR_IMAGE:?names the server image under test}"
: "${FERROEHR_POSTGRES_IMAGE:?names the database image under test}"
export FERROEHR_IMAGE FERROEHR_POSTGRES_IMAGE
PORT="${SEED_CHECK_PORT:-18085}"
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PATH="$(bash "$ROOT_DIR/scripts/sop.sh" path):$PATH"
BOX="$(mktemp -d)"

dc() {
  docker compose -p ferroehr-seed-check --project-directory "$BOX" --env-file "$BOX/.env" \
    -f "$BOX/docker-compose.yml" -f "$BOX/seed-check.yml" "$@"
}

cleanup() {
  dc --profile seed down -v --remove-orphans > /dev/null 2>&1 || true
  rm -rf "$BOX"
}
trap cleanup EXIT

# Ends the run with `$1` and the end of the log of each service named after it.
fail() {
  local message="$1" service
  shift
  echo "::error::$message" >&2
  for service in "$@"; do
    echo "── the end of the log of $service" >&2
    dc logs --no-color --tail 40 "$service" >&2 || true
  done
  exit 1
}

# ── what the box holds ───────────────────────────────────────────────────────

cp "$ROOT_DIR"/deploy/hosted/{docker-compose.yml,ferroehr.sandbox.toml,ferropix.sandbox.toml} "$BOX/"
mkdir -p "$BOX/ferroterm-index" "$BOX/secrets" "$BOX/tls"

# The databases' certificate, under a CA of this run.
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 2 \
  -subj "/CN=FerroEHR seed check CA" -addext basicConstraints=critical,CA:TRUE \
  -addext keyUsage=critical,keyCertSign,cRLSign \
  -keyout "$BOX/tls/ca.key" -out "$BOX/db-ca.crt" 2> /dev/null
openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
  -subj "/CN=sandbox-postgres" -keyout "$BOX/tls/server.key" -out "$BOX/tls/server.csr" 2> /dev/null
printf '%s\n' 'subjectAltName = DNS:sandbox-postgres' 'basicConstraints = critical, CA:FALSE' \
  'keyUsage = critical, digitalSignature' 'extendedKeyUsage = serverAuth' > "$BOX/tls/server.ext"
openssl x509 -req -in "$BOX/tls/server.csr" -CA "$BOX/db-ca.crt" -CAkey "$BOX/tls/ca.key" \
  -set_serial 1 -days 2 -extfile "$BOX/tls/server.ext" -out "$BOX/tls/server.crt" 2> /dev/null

# FerroPIX's own database and role, as deploy/hosted/sandbox-ferropix-rollout.sh
# makes them on the database box.
cat > "$BOX/ferropix-database.sql" << 'SQL'
CREATE ROLE ferropix LOGIN PASSWORD 'ferropix';
CREATE DATABASE ferropix;
GRANT CONNECT, CREATE, TEMPORARY ON DATABASE ferropix TO ferropix;
SQL

printf '%s' seed-check-passphrase > "$BOX/secrets/signing-passphrase"
ferrohealth-sop generate-key --signing-only --with-key-password="$BOX/secrets/signing-passphrase" \
  "FerroEHR seed check <seed-check@example.test>" > "$BOX/secrets/signing-key.asc"
# The launcher's user has a password of its own on the box; here it takes the
# demo users' public hash.
hash="$(sed -n 's/^password_hash = "\(.*\)"$/\1/p' "$BOX/ferroehr.sandbox.toml" | sort -u)"
[[ "$hash" == \$argon2id\$* && "$hash" != *$'\n'* ]] \
  || fail "deploy/hosted/ferroehr.sandbox.toml names no single public password hash"
printf '%s' "$hash" > "$BOX/secrets/launcher-password-hash"

cat > "$BOX/.env" << ENV
DATABASE_URL=postgres://ferroehr:ferroehr@sandbox-postgres:5432/ferroehr?sslmode=verify-full&sslrootcert=/etc/ferroehr-db-ca/ca.crt
FERROPIX_DATABASE_URL=postgres://ferropix:ferropix@sandbox-postgres:5432/ferropix?sslmode=verify-full&sslrootcert=/etc/ferroehr-db-ca/ca.crt
FERROPIX_DATA_KEY=$(openssl rand -base64 32)
FERROEHR_VIEWER_APP_KEY=not-run
FERROEHR_SIGNING_KEY_FILE=./secrets/signing-key.asc
FERROEHR_SIGNING_PASSPHRASE_FILE=./secrets/signing-passphrase
FERROEHR_LAUNCHER_PASSWORD_HASH_FILE=./secrets/launcher-password-hash
ENV

# The databases and the port, over the hosted compose file. PostgreSQL reads a
# key only its own user holds, so the entrypoint copies the mounted one.
cat > "$BOX/seed-check.yml" << YAML
services:
  sandbox-postgres:
    image: \${FERROEHR_POSTGRES_IMAGE}
    environment:
      POSTGRES_PASSWORD: postgres
      PG_INIT_USER: ferroehr
      PG_INIT_PASSWORD: ferroehr
      PG_INIT_DB: ferroehr
    entrypoint:
      - bash
      - -c
      - >-
        install -D -o postgres -g postgres -m 0600 /tls/server.key /etc/postgresql/seed-check/server.key &&
        install -D -o postgres -g postgres -m 0644 /tls/server.crt /etc/postgresql/seed-check/server.crt &&
        exec docker-entrypoint.sh postgres
        -c shared_preload_libraries=pg_stat_statements,pg_prewarm
        -c ssl=on -c ssl_min_protocol_version=TLSv1.3
        -c ssl_cert_file=/etc/postgresql/seed-check/server.crt -c ssl_key_file=/etc/postgresql/seed-check/server.key
    volumes:
      - ./tls:/tls:ro
      - ./ferropix-database.sql:/docker-entrypoint-initdb.d/20-ferropix.sql:ro
    healthcheck:
      test: ["CMD", "pg_isready", "-h", "127.0.0.1", "-U", "ferroehr", "-d", "ferroehr"]
      interval: 3s
      timeout: 5s
      retries: 40
  identity-issuer:
    ports:
      - "127.0.0.1:$PORT:8080"
  ferroterm:
    environment:
      FERROTERM__USAGE_REPORT__ENABLED: "false"
    healthcheck:
      interval: 5s
  ferropix:
    environment:
      FERROPIX__USAGE_REPORT__ENABLED: "false"
    depends_on:
      sandbox-postgres:
        condition: service_healthy
    healthcheck:
      interval: 5s
  ferroehr:
    environment:
      FERROEHR__USAGE_REPORT__ENABLED: "false"
    depends_on:
      sandbox-postgres:
        condition: service_healthy
    healthcheck:
      interval: 5s
YAML
# The containers run as users of their own, and nothing here outlives the run.
chmod -R a+rX "$BOX"

# ── the stack ────────────────────────────────────────────────────────────────

echo "==> the hosted stack on $FERROEHR_IMAGE"
dc up -d ferroehr-hold ferroehr-hold-clinician \
  || fail "the hosted stack did not start" sandbox-postgres ferropix ferroehr ferroehr-grant ferroehr-provision

# Both grants are one-shots, over once each has exited 0.
for service in ferroehr-hold ferroehr-hold-clinician; do
  state=""
  for _ in $(seq 1 60); do
    state="$(docker inspect --format '{{.State.Status}} {{.State.ExitCode}}' "$(dc ps -aq "$service")")"
    [[ "$state" == "exited 0" ]] && break
    sleep 2
  done
  [[ "$state" == "exited 0" ]] || fail "$service did not grant its scopes: $state" "$service"
done

# ── the seed, as the reseed runs it ──────────────────────────────────────────

jq -r '.ehrs[].subject' "$ROOT_DIR/scripts/sandbox/seed/manifest.json" \
  | dc --profile seed run --rm -T ferropix-seed > "$BOX/identities" \
  || fail "FerroPIX did not register the demo patients" ferropix

SANDBOX_BASE="http://127.0.0.1:$PORT" SANDBOX_IDENTITIES="$BOX/identities" \
  SANDBOX_TERMINOLOGY=without-loinc bash "$ROOT_DIR/scripts/sandbox/reseed.sh" \
  || fail "the sandbox seed stopped at the step named above" ferroehr
echo "==> the sandbox seed ran to its last line"

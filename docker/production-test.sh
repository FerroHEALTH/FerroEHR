#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The installation for real data as an administrator does it by the book (amd64,
# #8373; no specification governs this: our own design), with the files a
# release attaches and the commands website/book/src/installation/compose-production.md
# shows (docker/follow-book.sh):
#
#   1. a store that 6.0.0-rc16 made on one database login moves to the four
#      logins, and still answers its records;
#   2. it is backed up, thrown away and restored;
#   3. a new installation starts with the shipped configuration.
#
# Each time PostgreSQL has to refuse the logins of the server what they may not
# do, and the server has to name no shared login.
#
#   docker/production-test.sh
#
# FERROEHR_IMAGE and FERROEHR_POSTGRES_IMAGE name the images under test, as for
# docker/smoke-test.sh.
set -Eeuo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
readonly OLDER=6.0.0-rc16

# A project of its own, so the teardown never reaches a stack a developer runs.
export COMPOSE_PROJECT_NAME=ferroehr-production
export FERROEHR__USAGE_REPORT__ENABLED=false
# Caddy signs for localhost with a CA of its own. The shell wins over the .env
# file the page writes.
export FERROEHR_HOST=localhost FERROEHR_BIND_HOST=127.0.0.1

WORK="$(mktemp -d)"
readonly WORK
readonly ATTACHED="$WORK/attached" ANSWER="$WORK/answer"
mkdir "$ATTACHED"

# The stacks of the current directory, with their data.
throw_away() {
  local file
  for file in docker-compose.yml docker-compose.production.yml; do
    [[ ! -f "$file" ]] || docker compose -f "$file" down -v --remove-orphans
  done
}

cleanup() {
  local status="$?"
  if declare -F stopped > /dev/null; then stopped "$status"; fi
  echo "::group::container states and logs"
  docker compose ps --all || true
  docker compose logs --tail 80 || true
  echo "::endgroup::"
  throw_away || true
  cd "$ROOT_DIR"
  rm -rf "${WORK:?}"
}
trap cleanup EXIT

# shellcheck source=docker/follow-book.sh
source "$ROOT_DIR/docker/follow-book.sh"

readonly START=website/book/src/getting-started.md
readonly PAGE=website/book/src/installation/compose-production.md

# https PATH [curl arguments]: asks the server through Caddy.
https() {
  local path="$1"
  shift
  docker compose cp caddy:/data/caddy/pki/authorities/local/root.crt "$WORK/root.crt" > /dev/null 2>&1
  command curl --fail-with-body -sS --cacert "$WORK/root.crt" "$@" "https://localhost$path"
}

# The query of the first steps finds the document that was stored before.
is_kept() {
  local when="$1"
  STEP="the record $when"
  https /ferroehr/rest/openehr/v1/query/aql -u ferroehr:ferroehr -H 'Content-Type: application/json' -d '{
    "q": "SELECT o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v2]"
  }' > "$ANSWER"
  expect '.rows == [[142]]' "the stored value is not found $when"
}

# The database refuses the statement `$2` of the login `$1`.
refuses() {
  local login="$1" statement="$2"
  STEP="$login: $statement"
  if docker compose exec -T ferroehr-postgres psql --username="$login" --dbname=ferroehr \
    -v ON_ERROR_STOP=1 -c "$statement" > "$ANSWER" 2>&1 < /dev/null; then
    fail "$login may do this: $statement"
  fi
  grep -qE 'must be owner of|permission denied' "$ANSWER" || fail "$login is stopped by something else: $statement"
}

# What the page says of the logins, asked of the running installation.
logins_are_apart() {
  local when="$1" service
  echo "==> The logins $when"
  refuses ferroehr_clinical "ALTER TABLE clinical.ehr ADD COLUMN probe integer"
  refuses ferroehr_clinical "CREATE TABLE clinical.probe (id integer)"
  refuses ferroehr_clinical "CREATE SCHEMA probe"
  refuses ferroehr_clinical "ALTER TABLE audit.audit_search_set DISABLE TRIGGER ALL"
  refuses ferroehr_clinical "SELECT count(*) FROM party.vo_head"
  refuses ferroehr_clinical "SET ROLE ferroehr_migrator"
  refuses ferroehr_party "ALTER TABLE party.vo_head ADD COLUMN probe integer"
  refuses ferroehr_party "SELECT count(*) FROM clinical.ehr"
  refuses ferroehr_verifier "SELECT count(*) FROM clinical.ehr"
  refuses ferroehr_verifier "DELETE FROM clinical._sqlx_migrations"
  refuses ferroehr_migrator "DROP DATABASE ferroehr"
  follow "$PAGE" production-check
  expect '(.gaps | index("shared_credential") or index("migrate_on_runtime_credential")) | not' \
    "the server names a shared login $when"
  expect '.profile == "production"' "the server does not run as production $when"
  # The configuration Compose resolves names no password.
  STEP="the secrets $when"
  docker compose config > "$WORK/resolved"
  for service in ferroehr_clinical ferroehr_party ferroehr_verifier ferroehr_migrator postgres; do
    docker compose exec -T ferroehr-postgres cat "/etc/ferroehr-db-passwords/$service" > "$WORK/password" < /dev/null
    [[ -s "$WORK/password" ]] || fail "$service has no password"
    if grep -qF -f "$WORK/password" "$WORK/resolved"; then fail "the password of $service stands in the Compose configuration"; fi
  done
}

# The people and the index of the quickstart, under the production profile, so
# that the store it made is read as before.
quickstart_people() {
  cat > ferroehr.production.toml <<'TOML'
[deployment]
profile = "production"
accepts = ["plaintext_listener", "shared_cluster", "open_ehr_access_default", "rbac_off"]

[auth.issuer.basic_users]
issuer = "https://basic-users.ferroehr.invalid"
audience = ["ferroehr-basic-users"]
jwks_file = "/opt/sandbox-posture/basic-users-jwks.json"

[auth.issuer.basic_users.party]
identifier_issuer = "urn:example:basic-user"
identifier_type = "login"
group_claim = "groups"
group_identifier_issuer = "urn:example:groups"

[[auth.basic.users]]
user = "ferroehr"
password_hash = "$argon2id$v=19$m=19456,t=2,p=1$ZmVycm9laHJEZXZTYWx0$be5nPwWjfUl1qvSrvkvqvdMOuCgM0VFcN/VN4MFLjT8"

[authz.party_binding]
provider = { issuer = "urn:oid:2.999.7.9", id = "quickstart" }

[[authz.party_binding.basic_user]]
user = "ferroehr"
key_issuer = "urn:example:basic-user"
key = "ferroehr"

[authz.grants]
allowed = ["commit_composition", "scim_provision", "hold_scopes"]

[authz.rbac]
enabled = false
first_admin = "ferroehr"

[privacy]
subject_namespaces = ["urn:oid:2.999.7.1"]

[record]
subject_index = "local"
TOML
}

cd "$ROOT_DIR"
bash scripts/release/quickstart-files.sh stage "$ATTACHED"

echo "==> A store that $OLDER made on one login"
BUILT="${FERROEHR_IMAGE:-}" BUILT_POSTGRES="${FERROEHR_POSTGRES_IMAGE:-}"
readonly BUILT BUILT_POSTGRES
unset FERROEHR_IMAGE FERROEHR_POSTGRES_IMAGE
mkdir "$WORK/site"
cd "$WORK/site"
command curl -fsSL --retry 5 --retry-all-errors -o docker-compose.yml \
  "https://github.com/FerroHEALTH/FerroEHR/releases/download/v$OLDER/docker-compose.yml"
tar -xzf "$ATTACHED/quickstart-examples.tar.gz"
STEP="the start of $OLDER"
FERROEHR_EHR_INDEX=local docker compose up --wait
follow "$START" ehr
follow "$START" template
follow "$START" composition
follow "$START" aql-value
expect '.rows == [[142]]' "the store of $OLDER does not hold the document"

echo "==> It moves to the four logins"
follow "$PAGE" production-stop
[[ -z "$BUILT" ]] || export FERROEHR_IMAGE="$BUILT"
[[ -z "$BUILT_POSTGRES" ]] || export FERROEHR_POSTGRES_IMAGE="$BUILT_POSTGRES"
follow "$PAGE" production-files
quickstart_people
follow "$PAGE" production-move
is_kept "after the move"
logins_are_apart "after the move"
STEP="the old login"
[[ -z "$(docker compose exec -T ferroehr-postgres psql -U postgres -d ferroehr -tAc \
  "SELECT rolname FROM pg_roles WHERE rolname = 'ferroehr'")" ]] || fail "the old login is still there"

echo "==> It is backed up, thrown away and restored"
follow "$PAGE" production-backup
throw_away
follow "$PAGE" production-restore
is_kept "after the restore"
logins_are_apart "after the restore"
throw_away

echo "==> A new installation"
mkdir "$WORK/new"
cd "$WORK/new"
follow "$PAGE" production-files
# The names of the shipped configuration are examples, so the identity provider
# gets its keys as a file and no patient index is asked.
sed -e '/^\[pixm\]/,$d' -e 's/^subject_index = .*/subject_index = "local"/' \
  -e 's|^issuer = "https://idp.example.org/realms/ferroehr"|&\njwks_file = "/opt/sandbox-posture/basic-users-jwks.json"|' \
  "$ATTACHED/ferroehr.production.toml" > ferroehr.production.toml
grep -q '^jwks_file' ferroehr.production.toml || fail "the shipped configuration names its issuer in another way"
follow "$PAGE" production-start
logins_are_apart "of a new installation"
expect '.gaps == ["shared_cluster", "plaintext_listener"]' "a new installation lacks another separation than the two it says"
https /ferroehr/rest/status > "$ANSWER"
expect '.status' "the server does not answer over HTTPS"
[[ "$(command curl -s -o /dev/null -w '%{http_code}' --cacert "$WORK/root.crt" https://localhost/management/info)" == 404 ]] \
  || fail "the management surface has a route from outside"

echo "==> A second start changes nothing"
STEP="the second start"
docker compose exec -T ferroehr-postgres sha256sum /etc/ferroehr-db-passwords/ferroehr_clinical > "$WORK/before"
docker compose down
docker compose up --wait
docker compose exec -T ferroehr-postgres sha256sum /etc/ferroehr-db-passwords/ferroehr_clinical > "$WORK/after"
cmp -s "$WORK/before" "$WORK/after" || fail "a second start made other passwords"

echo "==> Production test passed"

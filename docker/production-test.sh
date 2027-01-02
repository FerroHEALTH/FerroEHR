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
#   3. a volume with its secrets is lost, which the start says, and it gets new ones;
#   4. a new installation starts with the shipped configuration;
#   5. the databases of 6.0.0-rc17 to rc23 move, and a store made without
#      the roles is refused, unchanged, until it has its rights.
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
# A PostgreSQL by itself, for the stores that need no server around them.
readonly STORE="$COMPOSE_PROJECT_NAME-store"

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
  docker logs --tail 80 "$STORE" 2> /dev/null || true
  echo "::endgroup::"
  throw_away || true
  docker rm -fv "$STORE" > /dev/null 2>&1 || true
  cd "$ROOT_DIR"
  rm -rf "${WORK:?}"
}
trap cleanup EXIT

# shellcheck source=docker/follow-book.sh
source "$ROOT_DIR/docker/follow-book.sh"

readonly START=website/book/src/getting-started.md
readonly PAGE=website/book/src/installation/compose-production.md
readonly ROLES=website/book/src/database-operations.md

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
accepts = ["plaintext_listener", "shared_cluster", "open_ehr_access_default", "rbac_off", "withdrawals_not_kept"]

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

# store IMAGE [docker run arguments]: starts the PostgreSQL by itself, with the
# current directory at its own path.
store() {
  local image="$1"
  shift
  STEP="the start of $image"
  docker rm -fv "$STORE" > /dev/null 2>&1 || true
  docker run -d --name "$STORE" -e POSTGRES_PASSWORD=probe -v "$PWD:$PWD" "$@" "$image" > /dev/null
  # shellcheck disable=SC2016 # the inner shell expands $0
  timeout 180 bash -c 'until docker exec "$0" pg_isready -q -h 127.0.0.1 -U postgres; do sleep 1; done' "$STORE"
}

# in_store COMMAND...: a client program of the PostgreSQL by itself, as its superuser.
in_store() { docker exec -w "$PWD" -e PGUSER=postgres "$STORE" "$@"; }

# server_in_store IMAGE COMMAND [NAME=VALUE...]: the server's own command
# against that PostgreSQL, which asks no password on its loopback.
server_in_store() {
  local image="$1" command="$2" setting
  shift 2
  local -a settings=(-e FERROEHR__USAGE_REPORT__ENABLED=false)
  for setting in "$@"; do settings+=(-e "$setting"); done
  STEP="ferroehr db $command of $image"
  docker run --rm --network "container:$STORE" "${settings[@]}" "$image" db "$command"
}

at() { printf 'postgres://%s:probe@127.0.0.1:5432/%s' "$1" "${2:-ferroehr}"; }

# The build under test prepares and verifies the moved store on its logins.
store_works_on_four() {
  local when="$1"
  server_in_store "$APP" migrate "FERROEHR__DATABASE__URL=$(at ferroehr_migrator)"
  server_in_store "$APP" verify "FERROEHR__DATABASE__URL=$(at ferroehr_clinical)" \
    "FERROEHR__DATABASE__PARTY__URL=$(at ferroehr_party)" "FERROEHR__DATABASE__MIGRATE_URL=$(at ferroehr_verifier)"
  STEP="the logins $when"
  in_store psql -U ferroehr_clinical -d ferroehr -v ON_ERROR_STOP=1 -c 'SELECT count(*) FROM clinical.ehr' > /dev/null
  in_store psql -U ferroehr_party -d ferroehr -v ON_ERROR_STOP=1 -c 'SELECT count(*) FROM party.vo_head' > /dev/null
  [[ "$(owners)" == ferroehr_migrator ]] || fail "the schemas have another owner than the migrator $when: $(owners)"
}

# Who owns the schemas of the PostgreSQL by itself.
owners() {
  in_store psql -d ferroehr -tAc "SELECT string_agg(DISTINCT pg_get_userbyid(nspowner)::text, ',') FROM pg_namespace
    WHERE nspname IN ('ext', 'clinical', 'party', 'audit', 'clinical_door', 'party_door')"
}

cd "$ROOT_DIR"
bash scripts/release/quickstart-files.sh stage "$ATTACHED"

echo "==> A store that $OLDER made on one login"
BUILT="${FERROEHR_IMAGE:-}" BUILT_POSTGRES="${FERROEHR_POSTGRES_IMAGE:-}"
readonly BUILT BUILT_POSTGRES
readonly APP="${BUILT:-ghcr.io/ferrohealth/ferroehr:main}" POSTGRES="${BUILT_POSTGRES:-ghcr.io/ferrohealth/ferroehr-postgres:main}"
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
# The site has a .env of its own, which the page leaves alone.
echo 'FERROEHR_DB_MEM=3G' > .env
follow "$PAGE" production-files
[[ "$(cat .env)" == 'FERROEHR_DB_MEM=3G' ]] || fail "the page overwrites the .env of the site"
printf '%s\n' COMPOSE_FILE=docker-compose.production.yml FERROEHR_HOST=ehr.example.org FERROEHR_BIND_HOST=0.0.0.0 >> .env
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

echo "==> A volume with secrets is lost"
for lost in db-server-urls db-passwords; do
  STEP="the loss of $lost"
  docker compose down
  docker volume rm "${COMPOSE_PROJECT_NAME}_$lost"
  if docker compose up --wait > "$ANSWER" 2>&1; then fail "the installation starts without $lost"; fi
  docker compose logs ferroehr-db-secrets > "$ANSWER" 2>&1
  says "a volume with secrets is lost" "the start does not say that $lost is lost"
  if [[ "$lost" == db-passwords ]]; then
    [[ -z "$(docker compose run --rm -T --entrypoint ls ferroehr-db-secrets /secrets/passwords)" ]] \
      || fail "the start made passwords for a store that has others"
  fi
  follow "$PAGE" production-secrets
  docker compose logs --no-log-prefix ferroehr-db-secrets > "$ANSWER" 2>&1
  says "cannot sign in until this has run" "a start before ferroehr-db-logins does not say that it has to run"
  [[ "$(tail -n 1 "$ANSWER")" == "ferroehr-db-secrets: the secrets are there" ]] || fail "the start asks for ferroehr-db-logins after it ran"
  is_kept "with new secrets after the loss of $lost"
done
logins_are_apart "after new secrets"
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
cp ferroehr.production.toml "$WORK/filled-in"
follow "$PAGE" production-files
cmp -s ferroehr.production.toml "$WORK/filled-in" || fail "fetching the files again overwrites a filled-in configuration"
follow "$PAGE" production-start
logins_are_apart "of a new installation"
expect '.gaps == ["shared_cluster", "plaintext_listener", "withdrawals_not_kept"]' "a new installation lacks another separation than the three it says"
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
throw_away

mkdir "$WORK/stores"
cd "$WORK/stores"
cp "$ATTACHED/separate-logins.sql" .
for older in 6.0.0-rc17 6.0.0-rc18 6.0.0-rc19 6.0.0-rc20 6.0.0-rc21 6.0.0-rc22 6.0.0-rc23; do
  echo "==> The database of $older moves"
  store "ghcr.io/ferrohealth/ferroehr-postgres:$older"
  server_in_store "ghcr.io/ferrohealth/ferroehr:$older" migrate "FERROEHR__DATABASE__URL=postgres://ferroehr:ferroehr@127.0.0.1:5432/ferroehr"
  STEP="the move of $older"
  in_store psql --dbname=ferroehr --file=separate-logins.sql
  # A second run changes nothing.
  in_store psql --dbname=ferroehr --file=separate-logins.sql
  store_works_on_four "after the move of $older"
done

echo "==> A store made without the roles"
store "$POSTGRES" --tmpfs /docker-entrypoint-initdb.d
in_store psql -v ON_ERROR_STOP=1 -c 'CREATE ROLE site LOGIN' -c 'CREATE DATABASE ferroehr OWNER site'
server_in_store "$APP" migrate "FERROEHR__DATABASE__URL=$(at site)"
STEP="the refusal of a store without the roles"
if in_store psql --dbname=ferroehr --file=separate-logins.sql > "$ANSWER" 2>&1; then
  fail "a store without the roles moves, and the server has no rights in it"
fi
says "nothing is changed: the server could not work on the new logins" "the refusal does not name its reason"
if in_store psql -U site --dbname=ferroehr --file=separate-logins.sql > "$ANSWER" 2>&1; then
  fail "a login that is no superuser moves a store"
fi
says "nothing is changed: site is no superuser" "the refusal does not say that a superuser is needed"
[[ "$(owners)" == site ]] || fail "a refused move changed the owner of the schemas"
[[ "$(in_store psql -tAc "SELECT count(*) FROM pg_roles WHERE rolname LIKE 'ferroehr%'")" == 0 ]] || fail "a refused move left roles behind"
# The commands of the page run the client programs of that PostgreSQL.
# shellcheck disable=SC2329 # the page's commands call them
{
psql() { in_store psql "$@"; }
createdb() { in_store createdb "$@"; }
dropdb() { in_store dropdb "$@"; }
pg_dump() { in_store pg_dump "$@"; }
pg_restore() { in_store pg_restore "$@"; }
}
follow "$ROLES" rights-database
server_in_store "$APP" migrate "FERROEHR__DATABASE__URL=$(at ferroehr_migrator ferroehr_rights)"
follow "$ROLES" rights-copy
unset -f psql createdb dropdb pg_dump pg_restore
store_works_on_four "after the rights were copied"
[[ "$(in_store psql -tAc "SELECT count(*) FROM pg_roles WHERE rolname = 'site'")" == 0 ]] || fail "the old login is still there"

echo "==> Production test passed"

#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The restore as an operator does it by the book (amd64, #8340; no
# specification governs this: our own design). It gives two patients of a
# hospital a record, backs everything up, throws the machine away and restores
# in another empty directory with the commands website/book/src/database-operations.md
# shows (docker/follow-book.sh), three times:
#
#   1. with an index saved before the second patient was registered: the page's
#      comparison has to name that patient's record, and only that one;
#   2. with another sealing key: FerroPIX has to refuse to start;
#   3. with what the page saves: each patient is found by the hospital's own
#      number, with the measured value and the access log, and the record that
#      was erased after the backup is erased again.
#
# Then the same with a journal of withdrawals (#8361): after the backup a record is
# erased, one opt-out is set and another taken back. The restored server has to
# refuse to start, and the page's replay to put all three in force again.
#
# Then a dump that 6.0.0-rc16 made with its own file, images and commands is
# restored on that release and on the tree (#8366).
#
# The last part does the same for FerroSMART's store and keys.
#
#   docker/restore-test.sh
#
# FERROEHR_IMAGE and FERROEHR_POSTGRES_IMAGE name the images under test, as for
# docker/smoke-test.sh.
set -Eeuo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
readonly REST="http://localhost:8080/ferroehr/rest"
readonly EXT="$REST/extensions/v1"
readonly PIX="http://localhost:8090/fhir"
readonly TOKENS="http://localhost:8180/quickstart/token"
# The hospital's own numbers, and the domain FerroPIX mints pseudonyms in.
readonly HOSPITAL="urn:oid:2.999.1.1" CLINICAL="urn:oid:2.999.7.1"
readonly FIRST=restore-1001 SECOND=restore-1002 ERASED=restore-1003

# A project of its own, so the teardown never reaches a stack a developer runs.
export COMPOSE_PROJECT_NAME=ferroehr-restore
export FERROEHR__USAGE_REPORT__ENABLED=false

WORK="$(mktemp -d)"
readonly WORK
readonly ATTACHED="$WORK/attached" SITE="$WORK/hospital" ANSWER="$WORK/answer"
mkdir "$ATTACHED" "$SITE"

# The stack of the current directory, with its data.
throw_away() {
  docker compose --profile backup down -v
}

cleanup() {
  local status="$?"
  if declare -F stopped > /dev/null; then stopped "$status"; fi
  if [[ -f docker-compose.yml ]]; then
    echo "::group::container states and logs"
    docker compose ps --all || true
    docker compose logs ferroehr ferropix || true
    echo "::endgroup::"
    throw_away || true
  fi
  cd "$ROOT_DIR"
  rm -rf "${WORK:?}"
}
trap cleanup EXIT

# shellcheck source=docker/follow-book.sh
source "$ROOT_DIR/docker/follow-book.sh"

# A client credentials token of the quickstart's development issuer.
token() {
  local client="$1" scope="$2"
  curl -fsS -d grant_type=client_credentials -d "client_id=$client" -d client_secret=quickstart \
    -d "scope=$scope" "$TOKENS" | jq -er .access_token
}

# The pseudonym FerroPIX answers for the hospital number `$1` (ITI-83).
pseudonym_of() {
  local number="$1" consumer
  consumer="$(token ferroehr system/Patient.rs)"
  curl -fsS -H "Authorization: Bearer $consumer" -H 'Accept: application/fhir+json' \
    "$PIX/Patient/\$ihe-pix?sourceIdentifier=$HOSPITAL%7C$number&targetSystem=$CLINICAL" \
    | jq -er --arg system "$CLINICAL" \
      '[.parameter[].valueIdentifier | select(.system? == $system) | .value] | if length == 1 then .[0] else error("no single pseudonym") end'
}

# What a new patient of the hospital brings about: the hospital's system
# registers the number (ITI-104), the party store takes the PERSON that
# declares the pseudonym, and the EHR names it. Prints the EHR's id.
admit() {
  local number="$1" source pseudonym
  source="$(token quickstart-source system/Patient.cud)"
  curl -fsS -o /dev/null -X PUT -H "Authorization: Bearer $source" -H 'Content-Type: application/fhir+json' \
    --data-binary "$(jq -nc --arg s "$HOSPITAL" --arg n "$number" \
      '{resourceType: "Patient", identifier: [{system: $s, value: $n}], name: [{family: "Example", given: [$n]}]}')" \
    "$PIX/Patient?identifier=$HOSPITAL%7C$number"
  pseudonym="$(pseudonym_of "$number")"
  # The seed's patient: its record subject names the pseudonym and its patient
  # identifier the hospital's number.
  jq --arg ns "$CLINICAL" --arg id "$pseudonym" --arg s "$HOSPITAL" --arg n "$number" \
    'walk(if . == "__SUBJECT_NS__" then $ns elif . == "__SUBJECT_ID:0__" then $id
          elif . == "urn:oid:2.999.7.3" then $s elif . == "DEMO-000001" then $n else . end)' \
    "$ROOT_DIR/scripts/sandbox/seed/world/patient-01.json" \
    | curl -fsS -o /dev/null -u ferroehr:ferroehr -H 'Content-Type: application/json' --data-binary @- \
      "$REST/openehr/v1/demographic/person"
  jq --arg ns "$CLINICAL" --arg id "$pseudonym" \
    'walk(if . == "__SUBJECT_NS__" then $ns elif . == "__SUBJECT_ID__" then $id else . end)' \
    "$ROOT_DIR/scripts/sandbox/seed/ehr_status/active.json" \
    | curl -fsS -o /dev/null -w '%header{etag}' -u ferroehr:ferroehr -H 'Content-Type: application/json' \
      --data-binary @- "$REST/openehr/v1/ehr" | cut -d '"' -f 2
}

# The EHR and the systolic pressure of the patient with the hospital number
# `$1`, as an application finds them: FerroPIX answers the pseudonym, FerroEHR
# the EHR that names it, and a query the value.
found_by_number() {
  local number="$1" pseudonym ehr
  pseudonym="$(pseudonym_of "$number")"
  ehr="$(curl -fsS -u ferroehr:ferroehr -G "$REST/openehr/v1/ehr" --data-urlencode "subject_id=$pseudonym" \
    --data-urlencode "subject_namespace=$CLINICAL" | jq -er .ehr_id.value)"
  jq -nc --arg ehr "$ehr" '{
      q: "SELECT e/ehr_id/value, o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude FROM EHR e[ehr_id/value=$ehr_id] CONTAINS COMPOSITION c CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v2]",
      query_parameters: {ehr_id: $ehr}}' \
    | curl -fsS -u ferroehr:ferroehr -H 'Content-Type: application/json' --data-binary @- "$REST/openehr/v1/query/aql" \
    | jq -r '.rows[] | "\(.[0]) \(.[1] | floor)"'
}

# The patient with the hospital number `$1` has the EHR `$2` with the stored
# value, or the test ends and says so with `$3`.
is_found() {
  local number="$1" ehr="$2" when="$3" found
  found="$(found_by_number "$number")"
  [[ "$found" == "$ehr 142" ]] || fail "$number is not found $when: expected '$ehr 142', got '$found'"
}

# How many entries the access log of the EHR `$1` lists.
logged() {
  jq -nc --arg ehr "$1" '{
      q: "SELECT l/uid/value FROM ACCESS_LOG_ENTRY l WHERE l/ehr_id/value = $ehr_id",
      query_parameters: {ehr_id: $ehr}}' \
    | curl -fsS -u ferroehr:ferroehr -H "openehr-ehr-id: $1" -H 'Content-Type: application/json' \
      --data-binary @- "$REST/openehr/v1/query/aql" \
    | jq '.rows | length'
}

# Erases the EHR `$1`, as an operator does for a patient (GDPR Art. 17).
erase() {
  curl -fsS -o /dev/null -u ferroehr:ferroehr -X DELETE "$REST/openehr/v1/admin/ehr/$1"
}

# The status FerroEHR answers a read of the EHR `$1` with.
answers() {
  curl -sS -o /dev/null -w '%{http_code}' -u ferroehr:ferroehr "$REST/openehr/v1/ehr/$1"
}

# A clean machine: an empty directory with the file of the release and what
# was saved.
clean_machine() {
  local name="$1"
  mkdir "$WORK/$name"
  cd "$WORK/$name"
  cp "$ATTACHED/docker-compose.yml" .
  cp -R "$WORK/saved" backups
}

readonly START=website/book/src/getting-started.md
readonly BACKUP=website/book/src/database-operations.md

cd "$ROOT_DIR"
bash scripts/release/quickstart-files.sh stage "$ATTACHED"

echo "==> A hospital with two patients"
# The list is asked for from a moment before the backup.
# shellcheck disable=SC2034 # the blocks of the page read it
SINCE="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
cd "$SITE"
follow "$START" start
follow "$START" template
EHR_ID="$(admit "$FIRST")"
readonly FIRST_EHR="$EHR_ID"
follow "$START" composition
expect '.uid.value' "the first patient's document carries no version identifier"

ERASED_EHR="$(admit "$ERASED")"
readonly ERASED_EHR
follow "$BACKUP" backup
mkdir "$WORK/early"
mv backups/ferropix/ferropix-*.dump "$WORK/early/"

EHR_ID="$(admit "$SECOND")"
readonly SECOND_EHR="$EHR_ID"
follow "$START" composition
expect '.uid.value' "the second patient's document carries no version identifier"
is_found "$FIRST" "$FIRST_EHR" "before the backup"
is_found "$SECOND" "$SECOND_EHR" "before the backup"
SECOND_PSEUDONYM="$(pseudonym_of "$SECOND")"
readonly SECOND_PSEUDONYM
LOGGED="$(logged "$FIRST_EHR")"
readonly LOGGED
[[ "$LOGGED" -gt 0 ]] || fail "the access log lists nothing before the backup"

follow "$BACKUP" backup
cp -R backups "$WORK/saved"

echo "==> A record is erased after the backup, and the audit repository knows"
erase "$ERASED_EHR"
# The first patient objects to the use of the record for research (GDPR Art. 21).
jq -nc --arg ehr "$FIRST_EHR" '{ehr_id: $ehr, objected: true}' | curl -fsS -o /dev/null -u ferroehr:ferroehr \
  -H 'Content-Type: application/json' --data-binary @- "$EXT/admin/research-objection"
# FerroEHR answers a query of its own trail as the external repository does
# that receives the same documents.
# shellcheck disable=SC2034 # the block of the page reads them
REPOSITORY="$REST/fhir/r4"
printf "Authorization: Basic %s\n" "$(printf ferroehr:ferroehr | base64)" > repository.header
# shellcheck disable=SC2034 # as above
SOURCE="$(curl -fsS -u ferroehr:ferroehr -G "$REST/fhir/r4/AuditEvent" -d "date=ge$SINCE" -d _count=1 \
  | jq -er '.entry[0].resource.source.observer.identifier.value')"
# FerroEHR releases the record of a write into the trail once the write's
# commit is confirmed, a moment after the answer.
for _ in {1..30}; do
  follow "$BACKUP" restore-withdrawn
  if grep -qF "$ERASED_EHR" withdrawn.json && grep -qF research-objection withdrawn.json; then break; fi
  sleep 1
done
grep -qF "$ERASED_EHR" withdrawn.json || fail "the list of withdrawals does not name the erased record"
grep -qF research-objection withdrawn.json || fail "the list of withdrawals does not name the objection"
cp withdrawn.json "$WORK/withdrawn.json"
# The restored server starts later than this.
# shellcheck disable=SC2034 # the blocks of the page read it
LOST_AT="$(date -u +%Y-%m-%dT%H:%M:%S.999Z)"
echo "==> The machine is gone"
throw_away
rm -r "${SITE:?}"

echo "==> A restore with an index older than the record is stopped"
clean_machine older-index
rm backups/ferropix/ferropix-*.dump
cp "$WORK"/early/ferropix-*.dump backups/ferropix/
follow "$BACKUP" restore-key
follow "$BACKUP" restore-databases
follow "$BACKUP" restore-compare
[[ "$(cat "$ANSWER")" == "$SECOND_PSEUDONYM" ]] || fail "the comparison does not name the record of the second patient alone"
follow "$BACKUP" restore-lost
says "$SECOND" "the page does not say who the lost patient is"
if grep -qF "$FIRST" "$ANSWER"; then fail "the page names a patient the index knows"; fi
throw_away

echo "==> A restore with another key is refused"
clean_machine other-key
head -c 32 /dev/urandom | base64 > backups/ferropix-key/data-key
follow "$BACKUP" restore-key
follow "$BACKUP" restore-databases
if docker compose up --wait --wait-timeout 180 ferropix; then
  fail "FerroPIX serves a store that was sealed under another key"
fi
docker compose logs ferropix > "$ANSWER"
says "db.data_key_file holds key" "FerroPIX does not say that the sealing key is another one"
throw_away

echo "==> The restore of the page"
clean_machine restored
follow "$BACKUP" restore-key
follow "$BACKUP" restore-databases
follow "$BACKUP" restore-compare
[[ ! -s "$ANSWER" ]] || fail "the comparison names a record although the index is the newer one"
follow "$BACKUP" restore-verify
[[ -z "$(docker compose ps --all --quiet ferropix identity-issuer-ready)" ]] || fail "the check of the database started the patient index"
follow "$BACKUP" restore-start
is_found "$FIRST" "$FIRST_EHR" "after the restore"
is_found "$SECOND" "$SECOND_EHR" "after the restore"
[[ "$(logged "$FIRST_EHR")" -ge "$LOGGED" ]] || fail "the access log lost entries"
[[ "$(pseudonym_of "$SECOND")" == "$SECOND_PSEUDONYM" ]] || fail "the second patient has another pseudonym"

echo "==> The erased record is back, and is erased again"
[[ "$(answers "$ERASED_EHR")" == 200 ]] || fail "the backup held no record to erase again"
cp "$WORK/withdrawn.json" .
follow "$BACKUP" restore-plan
says "$ERASED_EHR" "the plan does not name the erased record"
[[ "$(answers "$ERASED_EHR")" == 200 ]] || fail "the plan alone erased the record"
# shellcheck disable=SC2034 # the block of the page reads it
DIGEST="$(sed -n 's/^  "digest": "\(.*\)",$/\1/p' "$ANSWER")"
follow "$BACKUP" restore-apply
[[ "$(answers "$ERASED_EHR")" == 404 ]] || fail "the erased record is still there"
curl -fsS -u ferroehr:ferroehr -G "$EXT/admin/research-objection" -d "ehr_id=$FIRST_EHR" > "$ANSWER"
expect ".objected" "the objection of the first patient is not back"

echo "==> A record goes on after the restore"
tar -xzf "$ATTACHED/quickstart-examples.tar.gz"
EHR_ID="$FIRST_EHR"
follow "$START" composition
expect '.uid.value' "a restored record takes no new document"

echo "==> A hospital that keeps a journal of withdrawals"
# Another disk than the machine's.
readonly JOURNAL="$WORK/other-disk/journal"
# The access settings of the EHR `$1`: the version, or with `.settings` what they say.
settings_of() {
  curl -fsS -u ferroehr:ferroehr "$EXT/ehr/$1/ehr_access" | jq -c "${2:-.uid.value}"
}
# Writes the settings `$2` of the EHR `$1`; `null` takes an opt-out back.
choose() {
  local current
  current="$(settings_of "$1")"
  jq -nc --arg ehr "$1" --argjson current "$current" --argjson settings "$2" \
    '{ehr_id: $ehr, preceding_version_uid: $current, settings: $settings}' \
    | curl -sS --fail-with-body -o "$ANSWER" -u ferroehr:ferroehr -H 'Content-Type: application/json' --data-binary @- "$EXT/admin/ehr-access"
}
# The lines of the journal of the clinical store.
journal_lines() {
  find "$JOURNAL/clinical" -name '[0-9]*.json' | wc -l
}
# Waits until the journal of the clinical store has `$1` lines.
journal_has() {
  for _ in {1..30}; do
    if [[ "$(journal_lines)" -ge "$1" ]]; then return 0; fi
    sleep 1
  done
  fail "the journal has $(journal_lines) lines and not $1"
}
OPT_OUT="$(jq -c . "$ROOT_DIR/scripts/sandbox/seed/access/ehr-access-opt-out.json")"
readonly OPT_OUT
throw_away
mkdir "$WORK/journalled"
cd "$WORK/journalled"
follow "$START" start
# shellcheck disable=SC2034 # the block of the page reads it
FERROEHR_JOURNAL_DIR="$JOURNAL"
follow "$BACKUP" journal
unset FERROEHR_JOURNAL_DIR
# An opt-out is from the access services (EHDS Art. 10), so this hospital has them.
sed -i.page 's/^\( *\)FERROEHR__RECOVERY__KEEP_DAYS: .*/&\
\1FERROEHR__AUTHZ__GRANTS__ALLOWED: "commit_composition,scim_provision,hold_scopes,access_service"/' docker-compose.override.yml
follow "$BACKUP" journal-owner
follow "$BACKUP" journal-begin
docker compose up --wait
follow "$START" template
GONE_EHR="$(admit restore-2001)"
OPTED_OUT_EHR="$(admit restore-2002)"
BACK_IN_EHR="$(admit restore-2003)"
readonly GONE_EHR OPTED_OUT_EHR BACK_IN_EHR
choose "$BACK_IN_EHR" "$OPT_OUT"
journal_has 2
follow "$BACKUP" backup

LINES_BEFORE="$(journal_lines)"
readonly LINES_BEFORE
erase "$GONE_EHR"
choose "$OPTED_OUT_EHR" "$OPT_OUT"
choose "$BACK_IN_EHR" null
# A record that is made and erased after the backup, whose dump somebody kept.
MADE_EHR="$(admit restore-2004)"
readonly MADE_EHR
mkdir -m 777 "$WORK/other-disk/dump"
docker compose run --rm --no-deps -T -v "$WORK/other-disk/dump:/dump" ferroehr dump /dump --operator restore-test
erase "$MADE_EHR"
journal_has "$((LINES_BEFORE + 4))"
cp -R docker-compose.yml docker-compose.override.yml .env journal-key backups "$WORK/other-disk/"
throw_away

mkdir "$WORK/journal-restored"
cd "$WORK/journal-restored"
cp -R "$WORK"/other-disk/{docker-compose.yml,docker-compose.override.yml,.env,journal-key,backups} .
follow "$BACKUP" journal-owner
follow "$BACKUP" restore-key
follow "$BACKUP" restore-databases
follow "$BACKUP" restore-compare
follow "$BACKUP" restore-verify
# The likeliest mistake on a new machine: the file that names the journal is not there.
mv docker-compose.override.yml "$WORK/override.away"
if docker compose up --wait --wait-timeout 180 ferroehr; then
  fail "FerroEHR serves a database that keeps a journal nobody named"
fi
docker compose logs ferroehr > "$ANSWER"
says "this database keeps a journal of withdrawals" "FerroEHR does not say that its database keeps a journal"
mv "$WORK/override.away" docker-compose.override.yml
if docker compose up --wait --wait-timeout 180 ferroehr; then
  fail "FerroEHR serves a restored database before what was withdrawn is in force again"
fi
docker compose logs ferroehr > "$ANSWER"
says "this database was restored" "FerroEHR does not say that its database was restored"
says "ferroehr recovery replay --journal --operator NAME" "FerroEHR does not say the next command"

follow "$BACKUP" restore-journal-plan
for ehr in "$GONE_EHR" "$OPTED_OUT_EHR" "$BACK_IN_EHR" "$MADE_EHR"; do
  if grep -qF "$ehr" "$ANSWER"; then fail "the plan names a record of which something was withdrawn"; fi
done
expect '[.stores[].acts] | add == {erased: {to_do: 1, not_in_store: 1}, ehr: {to_do: 2}}' "the plan does not count the four acts"
# shellcheck disable=SC2034 # the block of the page reads it
DIGEST="$(jq -er .digest "$ANSWER")"
follow "$BACKUP" restore-journal-apply
expect '[.stores[].acts] | add == {erased: {done: 1, not_in_store: 1}, ehr: {done: 2}}' "an act of the journal is not in force again"
follow "$BACKUP" restore-start
[[ "$(answers "$GONE_EHR")" == 404 ]] || fail "the erased record is back after the replay"
# The load exits with an error for the records that are here already.
docker compose run --rm --no-deps -T -v "$WORK/other-disk/dump:/dump" ferroehr load /dump --operator restore-test > "$ANSWER" || true
expect ".[] | select(.entity_id == \"$MADE_EHR\") | .error | contains(\"erased from this repository\")" "a record that was made and erased after the backup is loaded again"
[[ "$(answers "$MADE_EHR")" == 404 ]] || fail "the load that left the record out stored it"
[[ "$(settings_of "$OPTED_OUT_EHR" .settings)" == *opt_out* ]] || fail "the opt-out is not in force after the replay"
[[ "$(settings_of "$BACK_IN_EHR" .settings)" == null ]] || fail "the opt-out that was taken back is in force after the replay"
follow "$BACKUP" restore-journal-plan
expect '[.stores[].acts] | add == {}' "a second replay finds something to do"
# The files of the journal are the server's, so the server's user gives them back.
docker compose run --rm --no-deps -T -v "$WORK/other-disk:/disk" --entrypoint chown ferroehr-postgres -R "$(id -u)" /disk

echo "==> A dump made by 6.0.0-rc16"
# Its commands left the schemas clinical_door and party_door out (#8366). The
# release's own file, images and commands make the dump here, and the page's
# commands restore it on the tree and on that release.
readonly OLDER=6.0.0-rc16
BUILT="${FERROEHR_IMAGE:-}" BUILT_POSTGRES="${FERROEHR_POSTGRES_IMAGE:-}"
readonly BUILT BUILT_POSTGRES
# The stack of the older release in the directory `$1`.
older_machine() {
  mkdir "$WORK/$1"
  cd "$WORK/$1"
  unset FERROEHR_IMAGE FERROEHR_POSTGRES_IMAGE
  cp "$WORK/older.yml" docker-compose.yml
}
throw_away
unset FERROEHR_JOURNAL_DIR
command curl -fsSL --retry 5 --retry-all-errors -o "$WORK/older.yml" \
  "https://github.com/FerroHEALTH/FerroEHR/releases/download/v$OLDER/docker-compose.yml"
older_machine older
tar -xzf "$ATTACHED/quickstart-examples.tar.gz"
docker compose up --wait
follow "$START" template
OLDER_EHR="$(admit "$FIRST")"
readonly OLDER_EHR
EHR_ID="$OLDER_EHR"
follow "$START" composition
is_found "$FIRST" "$OLDER_EHR" "before the backup"
FERROEHR_BACKUP_USER="$(id -u):$(id -g)"
export FERROEHR_BACKUP_USER
mkdir -p backups/clinical backups/party
docker compose --profile backup run --rm ferroehr-backup-clinical
docker compose --profile backup run --rm ferroehr-backup-party
docker compose --profile backup run --rm --entrypoint sh ferroehr-backup-clinical \
  -c 'pg_restore --list /backup/*.dump' > "$ANSWER"
if grep -qF clinical_door "$ANSWER"; then fail "the dump of $OLDER holds the door schema, so this proves nothing"; fi
# That release's page saves no patient index and no key, so the test does.
mkdir backups/ferropix backups/ferropix-key
docker compose exec -T ferropix-postgres pg_dump --username=postgres --dbname=ferropix --format=custom \
  > backups/ferropix/ferropix-older.dump
docker compose run --rm -T --user 65532:65532 --entrypoint cat ferropix-key /key/data-key > backups/ferropix-key/data-key
cp -R backups "$WORK/saved-older"
throw_away

echo "==> The dump of $OLDER on that release"
older_machine older-on-older
cp -R "$WORK/saved-older" backups
follow "$BACKUP" restore-key
follow "$BACKUP" restore-doors-same-release
follow "$BACKUP" restore-databases
follow "$BACKUP" restore-verify
docker compose up --wait ferroehr
is_found "$FIRST" "$OLDER_EHR" "after the restore on $OLDER"
throw_away

echo "==> The dump of $OLDER on this release"
export FERROEHR_IMAGE="$BUILT" FERROEHR_POSTGRES_IMAGE="$BUILT_POSTGRES"
mkdir "$WORK/older-on-this"
cd "$WORK/older-on-this"
cp "$ATTACHED/docker-compose.yml" .
cp -R "$WORK/saved-older" backups
follow "$BACKUP" restore-key
follow "$BACKUP" restore-databases
if docker compose run --rm --no-deps ferroehr db verify > "$ANSWER" 2>&1; then fail "db verify passes the dump of an older release as it is"; fi
says "the database is older than this build" "db verify refuses the older dump for another reason than its release"
follow "$BACKUP" restore-doors
follow "$BACKUP" restore-verify
docker compose up --wait ferroehr
is_found "$FIRST" "$OLDER_EHR" "after the restore on this release"

echo "==> FerroSMART's store and keys"
# The overlay runs from a checkout, so this machine gets its files as well.
overlay_machine() {
  local name="$1"
  mkdir -p "$WORK/$name/docker"
  cd "$WORK/$name"
  cp "$ATTACHED/docker-compose.yml" "$ROOT_DIR"/docker-compose.ferrosmart.yml \
    "$ROOT_DIR"/docker-compose.ferrosmart-keycloak.yml .
  cp -R "$ROOT_DIR/docker/ferrosmart" docker/
}
# The apps FerroSMART has registered, by their client id.
registered_apps() {
  docker compose exec -T ferrosmart-postgres psql --username=ferrosmart --dbname=ferrosmart -tA \
    -c 'SELECT client_id FROM client ORDER BY client_id'
}
# The key ids FerroSMART publishes.
published_keys() {
  curl -fsS http://localhost:8280/jwks | jq -c '[.keys[].kid] | sort'
}
throw_away
overlay_machine logins
export COMPOSE_FILE=docker-compose.yml:docker-compose.ferrosmart.yml:docker-compose.ferrosmart-keycloak.yml
bash docker/ferrosmart/secrets.sh
docker compose up --wait ferrosmart-keycloak ferrosmart
jq '.client_id = "restore-app"' docker/ferrosmart/clients/example-app.json > restore-app.json
docker compose run --rm -T -v "$PWD/restore-app.json:/restore-app.json:ro" ferrosmart client apply /restore-app.json
[[ "$(registered_apps)" == restore-app ]] || fail "the app is not registered before the backup"
KEYS="$(published_keys)"
follow "$BACKUP" backup-logins
cp -R backups "$WORK/saved-logins"
throw_away
overlay_machine restored-logins
cp -R "$WORK/saved-logins" backups
follow "$BACKUP" restore-logins
[[ "$(registered_apps)" == restore-app ]] || fail "the registered app is gone after the restore"
[[ "$(published_keys)" == "$KEYS" ]] || fail "FerroSMART signs with other keys after the restore"

echo "==> Restore test passed"

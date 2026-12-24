#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The quickstart as its reader does it (amd64; no specification governs this:
# our own design). In an empty directory, on the default ports, this runs the
# commands README.md and the book show, read from those pages: each fenced
# block under a `<!-- smoke:<name> -->` line, in the order of the `follow`
# lines below, in one shell, and checks what each answered. A builder's own
# program sends the same requests: it creates a record, stores a document,
# finds a value of it, and has a code checked.
#
# The one thing that differs from a reader's machine is where a download comes
# from: `curl` serves the addresses of a FerroEHR release from the files
# scripts/release/quickstart-files.sh stages, which are the files the release
# attaches, and fails for a file that is not among them.
#
# scripts/checks/readme-quickstart.sh holds the pages and the `follow` lines to
# each other, so no marked command is left out of the run.
#
#   docker/smoke-test.sh [<version>]
#       With a version, the files are pinned to it as a release pins them.
#
# FERROEHR_IMAGE and FERROEHR_POSTGRES_IMAGE name the images under test, which
# have no published tag yet. Never set a port or a server key here: a reader
# sets none.
set -Eeuo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VERSION="${1:-}"
readonly RELEASE_URL="https://github.com/FerroHEALTH/FerroEHR/releases/latest/download/"
readonly REST="http://localhost:8080/ferroehr/rest"

# A project of its own, so the teardown never reaches a stack a developer runs.
export COMPOSE_PROJECT_NAME=ferroehr-smoke
# A test instance sends no usage report (the quickstart reads this switch).
export FERROEHR__USAGE_REPORT__ENABLED=false

WORK="$(mktemp -d)"
readonly WORK
readonly ATTACHED="$WORK/attached" HERE="$WORK/empty-directory" ANSWER="$WORK/answer"
mkdir "$ATTACHED" "$HERE"

compose() {
  local -a files=(-f docker-compose.yml)
  [[ ! -f docker-compose.terminology.yml ]] || files+=(-f docker-compose.terminology.yml)
  docker compose "${files[@]}" "$@"
}

cleanup() {
  cd "$HERE"
  if [[ -f docker-compose.yml ]]; then
    echo "::group::container states and server logs"
    compose ps --all || true
    compose logs ferroehr || true
    echo "::endgroup::"
    compose down -v || true
  fi
  cd "$ROOT_DIR"
  rm -rf "${WORK:?}"
}
trap cleanup EXIT

fail() {
  echo "::error::$1"
  exit 1
}

# The commands of the pages call this in place of curl.
curl() {
  local arg
  local -a args=()
  for arg in "$@"; do
    args+=("${arg/#"$RELEASE_URL"/"file://$ATTACHED/"}")
  done
  command curl "${args[@]}"
}

# follow PAGE NAME: runs the block NAME of PAGE as it stands, in this shell, so
# a variable one block sets is there for the next.
follow() {
  local page="$1" name="$2" commands
  commands="$(bash "$ROOT_DIR/scripts/checks/readme-quickstart.sh" --block "$ROOT_DIR/$page" "$name")"
  echo "==> $page: $name"
  printf '%s\n' "$commands"
  eval "$commands" > "$ANSWER"
  head -c 2000 "$ANSWER"
  echo
}

# expect FILTER WHAT: the last answer is JSON for which FILTER holds.
expect() {
  jq -e "$1" "$ANSWER" > /dev/null || fail "$2"
}

# Rows across the four migration ledgers, read as the bootstrap superuser over
# the container's socket. A second boot that applies nothing leaves the sum.
migration_count() {
  compose exec -T ferroehr-postgres psql -U postgres -d ferroehr -tAc \
    "SELECT (SELECT count(*) FROM ext._sqlx_migrations)
          + (SELECT count(*) FROM clinical._sqlx_migrations)
          + (SELECT count(*) FROM party._sqlx_migrations)
          + (SELECT count(*) FROM audit._sqlx_migrations)" | tr -d '[:space:]'
}

cd "$ROOT_DIR"
bash scripts/release/quickstart-files.sh stage "$ATTACHED" ${VERSION:+"$VERSION"}
cd "$HERE"

readonly README=README.md
readonly START=website/book/src/getting-started.md
readonly OVERLAYS=website/book/src/installation/compose-overlays.md

follow "$README" start
follow "$README" ehr
grep -q '^HTTP/[0-9.]* 201' "$ANSWER" || fail "the README's request created no EHR"
follow "$README" aql
expect '.rows | length == 1' "the README's query does not find the EHR"

follow "$START" start
follow "$START" status
expect '.status and .server_version' "the status names no version"
follow "$START" ehr
[[ "${EHR_ID:-}" =~ ^[0-9a-f-]{36}$ ]] || fail "the command left no EHR identifier in EHR_ID"
follow "$START" template
follow "$START" template-read
grep -q '"webTemplate"\|"templateId"' "$ANSWER" || fail "the server gives no WebTemplate for the shipped template"
follow "$START" composition
expect '.uid.value' "the stored document carries no version identifier"
follow "$START" aql
expect '.rows | length == 2' "the query does not list both EHRs"
follow "$START" aql-value
expect '.rows == [[142]]' "the query does not find the systolic pressure of the stored document"

follow "$OVERLAYS" terminology
follow "$OVERLAYS" terminology-code
expect '.parameter[] | select(.name == "result") | .valueBoolean' "FerroTERM does not know the code of the value set"
follow "$OVERLAYS" terminology-member
follow "$OVERLAYS" terminology-refused
[[ "$(tail -n 1 "$ANSWER")" == 422 ]] || fail "a code outside the value set was not refused with 422"

# What no page shows: the image's build date, and a second boot.
echo "==> The binary names the date it was built (#8096)"
build_date="$(curl -fsS -u ferroehr:ferroehr http://localhost:8080/management/info | jq -r '.build_date // empty')"
[[ "$build_date" =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}T ]] \
  || fail "/management/info names no build date ('$build_date'): the build set no SOURCE_DATE_EPOCH"

echo "==> A second boot applies no migration and keeps the document"
before="$(migration_count)"
[[ "$before" -ge 1 ]] || fail "the first boot applied no migration"
compose restart ferroehr
compose up --wait
after="$(migration_count)"
[[ "$before" == "$after" ]] || fail "the restart changed the migration count from $before to $after"
curl -fsS -o /dev/null "$REST/status"
follow "$START" aql-value
expect '.rows == [[142]]' "the document is gone after a restart"

echo "==> Smoke test passed"

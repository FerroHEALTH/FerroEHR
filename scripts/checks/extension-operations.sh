#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Extension-operation ratchet (#8418).
#
# An application reaches the record through AQL and ITS-REST, which every
# openEHR CDR serves, so an operation of our own under /extensions/v1/ is the
# exception. This guard counts them in the served OpenAPI snapshot, which the
# served_openapi test holds equal to the router, and compares the count with
# scripts/checks/extension-operations.count. A rise fails; a fall passes with a
# note, and ratchet-tighten.yml lowers the count on main. No specification
# governs this: our own design.
#
# Usage: scripts/checks/extension-operations.sh [--update | --self-test]
#   no args      compare the snapshot with the committed count
#   --update     record a count that fell; it never raises one
#   --self-test  prove the guard on fixtures of its own
set -euo pipefail

# shellcheck source=scripts/lib/guard-args.sh
. "$(dirname "$0")/../lib/guard-args.sh"
readonly GRAMMAR="[--update | --self-test]"
cd "$(dirname "$0")/../.."

readonly SNAPSHOT="app/ferroehr-rest/tests/it/snapshots/served-openapi.json"
readonly COUNT_FILE="scripts/checks/extension-operations.count"

# operations <snapshot>: the number of operations under /extensions/v1/.
operations() {
  jq -e '[.paths | to_entries[] | select(.key | contains("/extensions/v1/")) | .value
    | keys[] | select(IN("get", "put", "post", "delete", "options", "head", "patch", "trace"))]
    | length' "$1"
}

# committed_count <count file>
committed_count() {
  awk '/^[[:space:]]*(#|$)/ { next } { print; exit }' "$1" | tr -d '[:space:]'
}

# ratchet <snapshot> <count file> <check|update>
ratchet() {
  local snapshot="$1" count_file="$2" mode="$3" now held
  now="$(operations "$snapshot")" || { echo "extension-operations: cannot read $snapshot."; return 1; }
  held="$(committed_count "$count_file")"
  if [[ ! "$held" =~ ^[0-9]+$ ]]; then
    echo "extension-operations: $count_file holds no count."
    return 1
  fi
  if ((now > held)); then
    echo "extension-operations: the extension operations rose from $held to $now."
    echo "Serve the need with AQL or an ITS-REST operation. An operation neither can"
    echo "carry raises $count_file by hand, in a change that says why."
    return 1
  fi
  if ((now == held)); then
    echo "extension-operations: OK ($now)."
    return 0
  fi
  echo "extension-operations: OK, fell from $held to $now."
  if [[ "$mode" == update ]]; then
    { grep '^#' "$count_file" || true; echo "$now"; } >"$count_file.new"
    mv "$count_file.new" "$count_file"
  fi
}

fail() {
  echo "extension-operations self-test: $*" >&2
  exit 1
}

self_test() {
  local work
  work="$(mktemp -d)"
  # shellcheck disable=SC2064  # the path is expanded now, on purpose
  trap "rm -rf '$work'" EXIT
  # Two extension operations on one path, beside a parameter list and an
  # ITS-REST operation that do not count.
  jq -n '{paths: {"/r/extensions/v1/a": {get: {}, post: {}, parameters: []}, "/r/openehr/v1/b": {get: {}}}}' \
    >"$work/api.json"
  printf '# a note\n2\n' >"$work/count"
  ratchet "$work/api.json" "$work/count" check >"$work/out" || fail "an equal count was refused"

  printf '# a note\n1\n' >"$work/count"
  if ratchet "$work/api.json" "$work/count" check >"$work/out"; then fail "a rise passed"; fi
  grep -q 'rose from 1 to 2' "$work/out" || fail "a rise was not reported"
  if ratchet "$work/api.json" "$work/count" update >"$work/out"; then fail "--update took a rise"; fi
  [[ "$(committed_count "$work/count")" == 1 ]] || fail "--update raised the count"

  printf '# a note\n3\n' >"$work/count"
  ratchet "$work/api.json" "$work/count" check >"$work/out" || fail "a fall was refused"
  grep -q 'fell from 3 to 2' "$work/out" || fail "a fall was not reported"
  [[ "$(committed_count "$work/count")" == 3 ]] || fail "a check wrote the count"
  ratchet "$work/api.json" "$work/count" update >"$work/out" || fail "--update refused a fall"
  [[ "$(cat "$work/count")" == $'# a note\n2' ]] || fail "--update did not record the fall"

  echo '{}' >"$work/api.json"
  if ratchet "$work/api.json" "$work/count" check >"$work/out" 2>&1; then
    fail "a document without paths passed"
  fi
  echo "extension-operations: self-test OK (equal, a rise, a fall, an unreadable document)."
}

case "${1:-}" in
  "") ratchet "$SNAPSHOT" "$COUNT_FILE" check ;;
  --update)
    guard_no_args "${@:2}"
    ratchet "$SNAPSHOT" "$COUNT_FILE" update
    ;;
  --self-test)
    guard_no_args "${@:2}"
    self_test
    ;;
  *) guard_usage "$GRAMMAR" ;;
esac

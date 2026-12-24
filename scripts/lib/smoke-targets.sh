#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The cargo target arguments of the merge group's smoke set, for the packages
# ci.yml's change detection selected: every library's and every binary's unit
# tests, and the wiring tests of ferroehr-server, whose test target has a name
# of its own (`server`) so it is selected without every other package's `it`.
#
# The packages are built in one cargo call with one feature set, so nothing is
# compiled twice; `--lib` and `--test server` are named only when a selected
# package has such a target, since cargo refuses a filter that matches none.
# No specification governs this: our own design (docs/ci-cd.md, #7827).
#
# Usage: scripts/lib/smoke-targets.sh <package arguments...>
#          (`--workspace --exclude ferroehr-viewer` or `-p a@1.0 -p b@1.0 ...`)
#        scripts/lib/smoke-targets.sh --self-test
set -euo pipefail
cd "$(dirname "$0")/../.."

readonly SERVER_TEST=server

# targets <metadata.json> <package arguments...>
targets() {
  local metadata="$1" names=() excluded=() all=0
  shift
  while [[ "$#" -gt 0 ]]; do
    case "$1" in
    --workspace) all=1; shift ;;
    --exclude) excluded+=("${2:?--exclude needs a package}"); shift 2 ;;
    -p) names+=("${2:?-p needs a package}"); shift 2 ;;
    *) echo "smoke-targets: '$1' is no package argument" >&2; return 2 ;;
    esac
  done
  jq -r --argjson all "$all" --arg test "$SERVER_TEST" \
    --argjson names "$(printf '%s\n' "${names[@]}" | jq -Rnc '[inputs | select(. != "")]')" \
    --argjson excluded "$(printf '%s\n' "${excluded[@]}" | jq -Rnc '[inputs | select(. != "")]')" '
    [.packages[]
     | select(if $all == 1 then (.name | IN($excluded[])) | not
              else "\(.name)@\(.version)" | IN($names[]) end)] as $selected
    | if ($selected | length) == 0 then error("no selected package is in the workspace") else . end
    | [$selected[].targets[]] as $targets
    | (if any($targets[]; .kind | any(. == "lib" or . == "rlib" or . == "proc-macro")) then "--lib" else empty end),
      "--bins",
      (if any($targets[]; .name == $test and (.kind | index("test"))) then "--test", $test else empty end)
  ' "$metadata"
}

self_test() {
  local dir failures=0
  dir="$(mktemp -d)"
  # shellcheck disable=SC2064 # expand now: $dir is local and gone at EXIT time
  trap "rm -rf '$dir'" EXIT
  cargo metadata --no-deps --format-version 1 --locked >"$dir/metadata"
  spec() { jq -r --arg n "$1" '.packages[] | select(.name == $n) | "\(.name)@\(.version)"' "$dir/metadata"; }
  # expect LABEL WANT -- package arguments
  expect() {
    local label="$1" want="$2" got
    shift 3
    got="$(targets "$dir/metadata" "$@" 2>/dev/null | tr '\n' ' ' || true)"
    if [[ "${got% }" != "$want" ]]; then
      echo "smoke-targets self-test: $label gave '${got% }', wanted '$want'" >&2
      failures=$((failures + 1))
    fi
  }
  expect "the workspace" "--lib --bins --test server" -- --workspace --exclude ferroehr-viewer
  expect "a library alone" "--lib --bins" -- -p "$(spec openehr-term)"
  expect "the server among others" "--lib --bins --test server" -- -p "$(spec ferroehr)" -p "$(spec ferroehr-server)"
  expect "a tool with no library" "--bins" -- -p "$(spec forwarders)"
  expect "a package of another workspace" "" -- -p nobody@1.0.0
  ((failures == 0)) || return 1
  echo "smoke-targets self-test: OK (the workspace, a library, the server, a tool with no library, an unknown package)"
}

case "${1:-}" in
  --self-test) self_test ;;
  "") echo "usage: $0 <package arguments...> | --self-test" >&2; exit 2 ;;
  *)
    metadata="$(mktemp)"
    trap 'rm -f "$metadata"' EXIT
    cargo metadata --no-deps --format-version 1 --locked >"$metadata"
    targets "$metadata" "$@"
    ;;
esac

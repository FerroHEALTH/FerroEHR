#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# scripts/checks/unnamed-statements.sh: an unnamed statement runs through
# app/ferroehr/src/db/unkept.rs, which holds it in a transaction, and nowhere
# else in the server's or a library's source.
#
# Usage: scripts/checks/unnamed-statements.sh [--self-test]
set -euo pipefail

OWNER='app/ferroehr/src/db/unkept.rs'

# Prints each call of sqlx's `persistent` under the sources of $1 but the owner's.
calls() {
  (cd "$1" && find app crates tools -path '*/src/*' -name '*.rs' ! -path '*/target/*' \
    ! -name '*tests.rs' ! -path '*/tests/*' ! -path "$OWNER" \
    -exec grep -nHE '\.persistent\(' {} + || true)
}

check() {
  local found
  found="$(calls "$1")"
  [ -z "$found" ] && return 0
  echo "an unnamed statement outside $OWNER (run it through db::unkept):" >&2
  echo "$found" >&2
  return 1
}

if [ "${1:-}" = "--self-test" ]; then
  work="$(mktemp -d)"
  trap 'rm -rf "$work"' EXIT
  mkdir -p "$work/app/ferroehr/src/db" "$work/crates/a/src" "$work/tools/b/src"
  echo 'q.persistent(false)' > "$work/$OWNER"
  check "$work" || { echo "self-test: the owner is refused" >&2; exit 1; }
  echo 'q.persistent(false)' > "$work/crates/a/src/lib.rs"
  if check "$work" 2>/dev/null; then echo "self-test: another file passes" >&2; exit 1; fi
  echo "unnamed-statements self-test: ok"
  exit 0
fi

check "$(cd "$(dirname "$0")/../.." && pwd)"
echo "unnamed-statements: ok"

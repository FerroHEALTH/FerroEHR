#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# scripts/checks/stated-values.sh: a value enters the text of an AQL statement
# through app/ferroehr/src/aql/sql/literal.rs and nowhere else in the builder.
#
# Statement texts reach the database's log and its statistics, so that one file
# decides what a text may state and quotes it. Three shapes fail elsewhere under
# app/ferroehr/src/aql/sql:
#   1. a placeholder of format! between quotes: '{name}', '{}' beside format!
#   2. a custom expression built from a value: Expr::cust(format!(…)),
#      Expr::cust(value), Expr::Constant(…)
#   3. sea-query's own literal writer: write_value(…), value_to_string(…)
#      (own_numbers.rs writes the page sizes of its closed list so)
#
# Usage: scripts/checks/stated-values.sh [--self-test]
set -euo pipefail

DIR='app/ferroehr/src/aql/sql'

# The expressions written from a text of our own, each as its file, a needle of its
# line and the reason; none takes a value of a request or a record.
KNOWN=(
  "expr.rs|resolved_data(alias)|our own alias in a fixed text"
  "served.rs|Expr::cust(format!(|our own alias in a fixed text"
  "select.rs|row_number() OVER ({window})|a window the builder rendered, its values bound"
  "range.rs|look.expr(Expr::cust(format!(|a count of rows, a number this crate computes"
)

# Prints each such line under $1, comments and test modules left out.
places() {
  (cd "$1" && find "$DIR" -name '*.rs' ! -name 'tests.rs' ! -path "$DIR/literal.rs" \
    ! -path '*/tests/*' -print | LC_ALL=C sort | while IFS= read -r file; do
    awk -v file="$file" '
      /^#\[cfg\(test\)\]/ { exit }
      /^[[:space:]]*\/\// { next }
      {
        bad = 0
        if ($0 ~ /\x27\{[A-Za-z_][A-Za-z0-9_.]*(:[^}]*)?\}\x27/) bad = 1
        if ($0 ~ /(format|write|format_args)!\(.*\x27\{(:[^}]*)?\}\x27/) bad = 1
        if ($0 ~ /Expr::cust\((format!|&?[a-z_])/) bad = 1
        if ($0 ~ /Expr::Constant|value_to_string\(/) bad = 1
        if ($0 ~ /write_value\(/ && file !~ /\/own_numbers\.rs$/) bad = 1
        if (bad) print file ":" FNR ":" $0
      }' "$file"
  done)
}

check() {
  local found
  found="$(places "$1")"
  local known file needle
  for known in "${KNOWN[@]}"; do
    file="${known%%|*}"
    needle="${known#*|}"
    needle="${needle%|*}"
    found="$(printf '%s\n' "$found" | awk -v f="$DIR/$file:" -v n="$needle" '!(index($0, f) == 1 && index($0, n))')"
  done
  [ -z "$found" ] && return 0
  echo "a value written into a statement outside $DIR/literal.rs (bind it, or state it there):" >&2
  echo "$found" >&2
  return 1
}

if [ "${1:-}" = "--self-test" ]; then
  work="$(mktemp -d)"
  trap 'rm -rf "$work"' EXIT
  mkdir -p "$work/$DIR"
  echo "fn quoted() { Expr::cust(format!(\"'{text}'\")) }" > "$work/$DIR/literal.rs"
  echo "Expr::cust(\"'ELEMENT'\"); call(\"\$1 #>> '{}'::text[]\");" > "$work/$DIR/a.rs"
  check "$work" || { echo "self-test: a fixed text is refused" >&2; exit 1; }
  while IFS= read -r line; do
    printf '%s\n' "$line" > "$work/$DIR/b.rs"
    if check "$work" 2>/dev/null; then echo "self-test: passes: $line" >&2; exit 1; fi
  done <<'LINES'
let a = format!("x = '{name}'");
let a = format!("x = '{}'", name);
let a = Expr::cust(format!("{name}"));
let a = Expr::cust(name);
let a = Expr::Constant(value);
writer.write_value(sql, &value);
LINES
  echo "stated-values self-test: ok"
  exit 0
fi

check "$(cd "$(dirname "$0")/../.." && pwd)"
echo "stated-values: ok"

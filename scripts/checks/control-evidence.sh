#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Control-evidence guard: what the control matrix rests on is in the tree (#8375).
#
# website/book/src/compliance/control-matrix.md is made from the tracker, and a
# closed issue stays closed when a later change takes its control away: rows for
# encryption and for row policies outlived both. conformance/controls.tsv names
# what shows each control. This guard refuses, without a network:
#   1. a line whose path is gone, or whose name the file no longer holds;
#   2. a Rust name that is no test, or one that is ignored;
#   3. a Shipped or Deployment row of the page whose issue has no line.
# It cannot say whether the test proves the control: review does. No
# specification governs the matrix: our own design.
#
# Usage: scripts/checks/control-evidence.sh [--self-test | <root>]
set -euo pipefail
export LC_ALL=C

readonly LIST=conformance/controls.tsv
readonly PAGE=website/book/src/compliance/control-matrix.md

# attributes FILE LINE: the attribute lines straight above LINE.
attributes() {
  head -n "$(($2 - 1))" "$1" | awk '
    /^[[:space:]]*(#\[|\/\/)/ { held = held $0 "\n"; next }
    /^[[:space:]]*(reason = |[)\]]+,?$)/ { held = held $0 "\n"; next }
    { held = "" }
    END { printf "%s", held }'
}

findings() {
  local root="$1" issue by path name line held
  while IFS=$'\t' read -r issue by path name; do
    [[ "$issue" == "#"* || "$issue" == issue || -z "$issue" ]] && continue
    if [[ ! "$issue" =~ ^[0-9]+$ || -z "$name" ]]; then
      echo "$LIST: a line that is not issue, by, path and name: $issue"
      continue
    fi
    [[ "$by" == product || "$by" == deployment ]] || echo "$LIST: #$issue is by '$by', neither product nor deployment"
    if [[ ! -f "$root/$path" ]]; then
      echo "$LIST: #$issue rests on $path, which is gone"
      continue
    fi
    if [[ "$path" != *.rs ]]; then
      grep -qF -- "$name" "$root/$path" || echo "$LIST: #$issue rests on '$name', which $path no longer holds"
      continue
    fi
    line="$(grep -nE "fn $name\(" "$root/$path" | cut -d: -f1 | awk 'NR == 1')"
    if [[ -z "$line" ]]; then
      echo "$LIST: #$issue rests on the test $name, which $path no longer holds"
      continue
    fi
    held="$(attributes "$root/$path" "$line")"
    [[ "$held" == *"test]"* || "$held" == *"test("* ]] || echo "$LIST: #$issue rests on $name in $path, which is no test"
    [[ "$held" != *"#[ignore"* ]] || echo "$LIST: #$issue rests on $name in $path, which is ignored"
  done < "$root/$LIST"
  while IFS= read -r issue; do
    grep -qE "^$issue	" "$root/$LIST" || echo "$PAGE: the row of #$issue reads as if it were shown, and $LIST names nothing for it"
  done < <(sed -nE 's/^\| \[.*\| \[#([0-9]+)\]\([^)]*\) \| (Shipped|Deployment) \|.*/\1/p' "$root/$PAGE" | sort -u)
}

if [[ "${1:-}" == "--self-test" ]]; then
  tree="$(mktemp -d)"
  trap 'rm -rf "$tree"' EXIT
  mkdir -p "$tree/conformance" "$tree/website/book/src/compliance" "$tree/app"
  printf '#[test]\nfn holds() {}\n\nfn helper() {}\n\n#[tokio::test]\n#[ignore = "slow"]\nasync fn sleeps() {}\n' > "$tree/app/a.rs"
  echo 'run: check --all' > "$tree/app/ci.yml"
  failed=0
  # <label>|<issue> <path> <name>|<status on the page>|<findings>
  cases=(
    "a test that is there|1 app/a.rs holds|Shipped|0"
    "a check that is there|1 app/ci.yml check --all|Shipped|0"
    "a path that is gone|1 app/b.rs holds|Shipped|1"
    "a test that is gone|1 app/a.rs held|Shipped|1"
    "a check that is gone|1 app/ci.yml check --none|Shipped|1"
    "a function that is no test|1 app/a.rs helper|Shipped|1"
    "an ignored test|1 app/a.rs sleeps|Shipped|1"
    "a shipped row with nothing named|2 app/a.rs holds|Shipped|1"
    "a deployment row with nothing named|2 app/a.rs holds|Deployment|1"
    "a row that says it is not shown|2 app/a.rs holds|Not shown|0"
  )
  for case in "${cases[@]}"; do
    IFS='|' read -r label entry status want <<< "$case"
    read -r issue path name <<< "$entry"
    printf 'issue\tby\tpath\tname\n%s\tproduct\t%s\t%s\n' "$issue" "$path" "$name" > "$tree/$LIST"
    echo "| [GDPR](x) | EU | Art. 1 | c | [#1](u/issues/1) | $status | — | — |" > "$tree/$PAGE"
    got="$(findings "$tree" | grep -c . || true)"
    if [[ "$got" != "$want" ]]; then
      echo "::error::--self-test: $label: expected $want finding(s), got $got" >&2
      failed=1
    fi
  done
  [[ "$failed" -eq 0 ]] || exit 1
  echo "control-evidence --self-test: OK."
  exit 0
fi

root="${1:-$(cd "$(dirname "$0")/../.." && pwd)}"
found="$(findings "$root")"
if [[ -n "$found" ]]; then
  echo "$found" >&2
  echo "::error::a control the matrix lists is no longer shown; name what shows it, or take the control off its issue (scripts/checks/control-evidence.sh)" >&2
  exit 1
fi
echo "control-evidence: OK ($(grep -cE '^[0-9]' "$root/$LIST") lines)."

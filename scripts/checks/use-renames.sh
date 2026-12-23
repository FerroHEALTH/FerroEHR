#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Import-rename guard (CLAUDE.md § Conventions): a `use` that renames what it
# imports (`use a::B as C;`, `{B as C}`, `{self as c}`) fails; `as _`, which
# brings a trait's methods into scope unnamed, passes. A genuine collision
# gets a qualified path instead. Each `use` is read whole, across lines.
# No specification governs this: our own design.
#
# Usage: scripts/checks/use-renames.sh [--self-test | <file>...]
#   no args     → every tracked .rs file under app/, crates/ and tools/
#   --self-test → a rename in a single-line, a grouped and a multi-line `use`
#                 must each fail, and `as _` must pass
set -euo pipefail

renames() {
  perl -0777 -ne '
    my $src = $_;
    $src =~ s{//[^\n]*}{}g;
    # Each `use` word is found first and its line start judged after, since one
    # pattern anchored at every line start rescans the file for each line.
    my $from = 0;
    while (($from = index($src, "use", $from)) >= 0) {
      my $word = $from;
      $from += 3;
      my $at = rindex($src, "\n", $word) + 1;
      next unless substr($src, $at, $word - $at) =~ /^[ \t]*(?:pub(?:\([^)]*\))?[ \t]+)?$/;
      my $end = index($src, ";", $word);
      last if $end < 0;
      my $stmt = substr($src, $word, $end + 1 - $word);
      next unless $stmt =~ /^use[ \t]+(?:::)?[A-Za-z_{]/;
      $from = $end + 1;
      while ($stmt =~ /\bas\s+([A-Za-z_][A-Za-z0-9_]*)/g) {
        next if $1 eq "_";
        my $line = 1 + (substr($src, 0, $at) =~ tr/\n//);
        print "$ARGV:$line: imports a name as `$1`\n";
      }
    }
  ' "$@"
}

if [[ "${1:-}" == "--self-test" ]]; then
  dir=$(mktemp -d)
  trap 'rm -rf "$dir"' EXIT
  fail=0
  check() {
    local label=$1 want=$2 src=$3 got=0
    printf '%b\n' "$src" >"$dir/case.rs"
    [[ -z "$(renames "$dir/case.rs")" ]] || got=1
    if [[ "$got" != "$want" ]]; then
      echo "::error::--self-test: ${label}: expected ${want}, got ${got}." >&2
      fail=1
    else
      echo "  self-test: ${label} → ${got} as expected"
    fi
  }
  check "a single-line rename" 1 'use a::B as C;'
  check "a grouped rename" 1 'use a::{B, D as E};'
  check "a module renamed in a group" 1 'use a::b::{self as c, D};'
  check "a rename across lines" 1 'use a::{\n    B,\n    D as E,\n};'
  check "a trait brought in unnamed" 0 'use std::fmt::Write as _;'
  check "a comment that says as" 0 '// read it as a whole\nuse a::B;'
  check "a string that says use and as" 0 'const S: &str = "use the page as a guide;";'
  check "a line of text that opens with use" 0 'const S: &str = "names it \\\n    use (no name as such);";'
  [[ "$fail" -eq 0 ]] || exit 1
  echo "use-renames --self-test: OK."
  exit 0
fi

cd "$(dirname "$0")/../.."
if [[ "$#" -gt 0 ]]; then
  files=("$@")
else
  mapfile -t files < <(git ls-files -- 'app/*.rs' 'crates/*.rs' 'tools/*.rs')
fi
found=$(renames "${files[@]}" | grep -v '@generated' || true)
if [[ -n "$found" ]]; then
  printf '%s\n' "$found" >&2
  echo "use-renames: $(printf '%s\n' "$found" | wc -l | tr -d ' ') import rename(s); import the defining module and qualify the name instead (CLAUDE.md § Conventions)." >&2
  exit 1
fi
echo "use-renames: OK."

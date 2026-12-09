#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Every openEHR spec file a comment cites must exist under docs/specs/openehr/.
#
# The vendored spec text is the oracle (.claude/rules/spec-adherence.md), and a
# citation is how a reader checks that a behaviour is grounded. A citation that
# names no real file cannot be checked by anyone, so it is worth exactly as much
# as no citation at all — and it reads as authority while providing none. The
# 2026-08-11 template audit found eighteen of them, including a `master04-` that
# should have been `master06-` and two class paths carrying a sub-package
# segment the filenames do not have.
#
# What this does NOT check: whether a citation's SECTION exists, and whether
# quoted text is real. Both are review-enforced. The audit that motivated this
# also found a quotation ("include, but are not limited to") that appears
# nowhere in the vendored specs while naming a file that does exist — this guard
# would not have caught it, and pretending otherwise would be its own defect.
#
# NOTE: a migration the migration-immutability guard freezes is skipped, read
# from its `--list-shipped`; frozen text cannot follow a later spec removal, the
# same as CHANGELOG history, and every newer migration is still checked.
#
# Usage: spec-citations.sh [--all | --self-test | <file>...]
set -euo pipefail

# shellcheck source=scripts/lib/guard-args.sh
. "$(dirname "$0")/../lib/guard-args.sh"
guard_known_flags "[--all | --self-test | <file>...]" "--all --self-test" "$@"

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
cd "$repo_root"

# Prints one line per citation in the files named after `$1` (the specs
# directory) that names no file under it, skipping every path listed in the
# file `$2` (the frozen migrations, one per line); returns the count as status
# capped at 1.
check_files() {
  local specs="$1" frozen="$2" real file line_no cited bare violations=0
  shift 2
  real=$(mktemp)
  # A class table a FerroTASK spec-text patch creates (`patches/`, applied by
  # scripts/checks/spec-patches.sh) is a file of the patched text too.
  {
    find "$specs" -name '*.adoc' -exec basename {} \;
    find "$specs" -path '*/patches/*.patch' -exec awk '
      prev == "--- /dev/null" && /^\+\+\+ b\/.*\.adoc$/ { n = split($2, p, "/"); print p[n] }
      { prev = $0 }' {} +
  } | sort -u >"$real"
  for file in "$@"; do
    [[ -f $file ]] || continue
    grep -qxF "$file" "$frozen" && continue
    # Only comments cite specs; a citation inside a string literal is data.
    while IFS=: read -r line_no cited; do
      [[ -n $cited ]] || continue
      # An `include::` line is quoting an asciidoc DIRECTIVE, not citing a file.
      grep -qF "include::" <<<"$(sed -n "${line_no}p" "$file")" && continue
      # A wrapped doc line may start the name with `...`; the convention also
      # allows citing a class file by a suffix of its dotted path.
      bare=${cited#...}
      # `x.adoc` / `y.yaml` in prose describing the SHAPE of a citation are
      # placeholders, not citations — no vendored spec file has a one-letter stem.
      [[ ${#bare} -le 6 ]] && continue
      if ! grep -qE "(^|\.)$(printf '%s' "$bare" | sed 's/[.[\*^$]/\\&/g')$" "$real"; then
        printf '%s:%s: cites %s, which is not a file under %s/\n' \
          "$file" "$line_no" "$cited" "$specs"
        violations=$((violations + 1))
      fi
    done < <(grep -nE '^\s*(//|--)' "$file" 2>/dev/null |
      grep -oE '^[0-9]+:|[A-Za-z0-9._-]+\.adoc' |
      awk '/^[0-9]+:$/ { n = $0; next } { print n $0 }' |
      sort -u)
  done
  rm -f "$real"
  [[ $violations -eq 0 ]]
}

if [[ ${1:-} == "--self-test" ]]; then
  scratch=$(mktemp -d)
  trap 'rm -r "$scratch"' EXIT
  mkdir -p "$scratch/specs" "$scratch/migrations"
  : >"$scratch/specs/master01-real.adoc"
  mkdir -p "$scratch/specs/C/patches"
  printf -- '--- /dev/null\n+++ b/docs/UML/classes/added_class.adoc\n@@ -0,0 +1 @@\n+=== ADDED_CLASS Class\n' >"$scratch/specs/C/patches/7-added.patch"
  printf -- '-- patched (added_class.adoc)\nSELECT 4;\n' >"$scratch/migrations/0004_patched.sql"
  printf -- '-- frozen text (gone_class.adoc)\nSELECT 1;\n' >"$scratch/migrations/0001_old.sql"
  printf -- '-- new text (gone_class.adoc)\nSELECT 2;\n' >"$scratch/migrations/0002_new.sql"
  printf -- '-- grounded (master01-real.adoc)\nSELECT 3;\n' >"$scratch/migrations/0003_ok.sql"
  printf '%s\n' "$scratch/migrations/0001_old.sql" >"$scratch/frozen"
  out=$(check_files "$scratch/specs" "$scratch/frozen" "$scratch"/migrations/*.sql || true)
  if ! grep -q '0002_new.sql' <<<"$out"; then
    echo "spec-citations self-test: a citation in a new migration passed" >&2
    exit 1
  fi
  if grep -q '0001_old.sql\|0003_ok.sql\|0004_patched.sql' <<<"$out"; then
    echo "spec-citations self-test: a frozen migration, a grounded citation or a patch-created file failed" >&2
    exit 1
  fi
  echo "spec-citations: self-test OK (a new migration's citation fails, a frozen one is skipped, a grounded one and a patch-created file pass)"
  exit 0
fi

specs_dir="docs/specs/openehr"
if [[ ! -d $specs_dir ]]; then
  echo "spec-citations: $specs_dir not found — nothing to check against" >&2
  exit 0
fi

frozen=$(mktemp)
trap 'rm -f "$frozen"' EXIT
bash scripts/checks/migration-immutability.sh --list-shipped >"$frozen"

files=()
if [[ ${1:-} == "--all" ]]; then
  while IFS= read -r f; do files+=("$f"); done < <(
    git ls-files '*.rs' '*.sql' | grep -v '^docs/specs/'
  )
else
  files=("$@")
fi
[[ ${#files[@]} -eq 0 ]] && exit 0

if ! out=$(check_files "$specs_dir" "$frozen" "${files[@]}"); then
  printf '%s\n' "$out"
  echo
  echo "spec-citations: $(wc -l <<<"$out" | tr -d ' ') citation(s) name no vendored spec file" >&2
  echo "(rules: .claude/rules/spec-adherence.md — cite the vendored specs or official external docs)" >&2
  exit 1
fi

echo "spec-citations: OK (${#files[@]} files)."

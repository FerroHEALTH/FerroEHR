#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Backup-schemas guard: every dump the repository ships or shows takes every
# schema the migrations of its domain make (#8366).
#
# `pg_dump --schema=X` takes X alone, so a schema a migration makes beside its
# domain's own is left out in silence: the restored bookkeeping counts the
# migration as applied, and the server does not start. The schemas are read
# from the migrations, never listed here: a domain is a directory under
# app/ferroehr/migrations/ that holds migrations, and its schemas are its own
# name and each `CREATE SCHEMA` in its files. A domain's own name comes from
# the server's bootstrap. No specification governs a backup: our own design.
#
# The rules, over each file that holds a `pg_dump` command with `--schema=`:
#   1. a command that names one schema of a domain names all of them;
#   2. the commands of one file name every schema together.
# The chart's job is a template, so its rendered form in deploy/helm/golden/ is
# read. A command runs from the line with `pg_dump` to the one with `--file=` or a
# redirection to a file.
#
# Usage: scripts/checks/backup-schemas.sh [--self-test | <root>]
#   no args     → this tree
#   --self-test → a schema left out of a command, one left out of a file and a
#                 migration with a new schema are refused, and a tree that takes
#                 everything is accepted.
set -euo pipefail
export LC_ALL=C

# One line per domain under `root`: its schemas, the domain's own first.
domains() {
  local root="$1" dir name
  for dir in "$root"/app/ferroehr/migrations/*/; do
    compgen -G "${dir}[0-9][0-9][0-9][0-9]_*.sql" > /dev/null || continue
    name="$(basename "$dir")"
    { echo "$name"; sed -nE 's/^CREATE SCHEMA (IF NOT EXISTS )?([a-z_]+).*/\2/p' "$dir"[0-9]*.sql; } \
      | awk '!seen[$0]++' | paste -sd ' ' -
  done
}

# The schemas each dump command of `file` names, one line per command.
commands() {
  awk '
    /pg_dump / { held = ""; open = 1 }
    open {
      line = $0
      while (match(line, /--schema=[a-z_]+/)) {
        held = held " " substr(line, RSTART + 9, RLENGTH - 9)
        line = substr(line, RSTART + RLENGTH)
      }
      if ($0 ~ /--file=| > /) { if (held != "") print held; open = 0 }
    }' "$1"
}

findings() {
  local root="$1" file command domain schema named absent all="" read=0
  local -a made=()
  while IFS= read -r domain; do made+=("$domain"); done < <(domains "$root")
  [[ "${#made[@]}" -gt 0 ]] || { echo "no migrations under $root/app/ferroehr/migrations"; return; }
  while IFS= read -r file; do
    all=""
    while IFS= read -r command; do
      all="$all $command"
      for domain in "${made[@]}"; do
        named="" absent=""
        for schema in $domain; do
          if [[ " $command " == *" $schema "* ]]; then named=1; else absent="$absent $schema"; fi
        done
        [[ -z "$named" || -z "$absent" ]] || echo "${file#"$root"/}: the dump of$command leaves out$absent"
      done
    done < <(commands "$file")
    [[ -n "$all" ]] || continue
    read=$((read + 1))
    for schema in $(printf "%s " "${made[@]}"); do
      [[ " $all " == *" $schema "* ]] || echo "${file#"$root"/}: no dump takes $schema"
    done
  done < <(find "$root"/docker-compose*.yml "$root"/deploy "$root"/docker "$root"/website/book/src \
    -type f \( -name '*.yml' -o -name '*.yaml' -o -name '*.md' -o -name '*.sh' \) 2> /dev/null | sort)
  [[ "$read" -gt 0 ]] || echo "no file with a pg_dump --schema command was found"
}

if [[ "${1:-}" == "--self-test" ]]; then
  tree="$(mktemp -d)"
  trap 'rm -rf "$tree"' EXIT
  mkdir -p "$tree/app/ferroehr/migrations/one" "$tree/app/ferroehr/migrations/two" "$tree/deploy"
  failed=0
  # <label>|<the schema a migration of `one` makes>|<first dump>|<second dump>|<findings>
  cases=(
    "every schema|one_door|--schema=one --schema=one_door|--schema=two|0"
    "a door left out|one_door|--schema=one|--schema=two|2"
    "a domain left out|one_door|--schema=one --schema=one_door|--schema=one --schema=one_door|1"
    "a door in the other dump|one_door|--schema=one|--schema=two --schema=one_door|2"
    "a new schema of a migration|one_more|--schema=one --schema=one_door|--schema=two|2"
  )
  for case in "${cases[@]}"; do
    IFS='|' read -r label schema first second want <<< "$case"
    echo "CREATE SCHEMA IF NOT EXISTS $schema;" > "$tree/app/ferroehr/migrations/one/0001_a.sql"
    echo "SELECT 1;" > "$tree/app/ferroehr/migrations/two/0001_a.sql"
    printf 'pg_dump --dbname=x \\\n  %s \\\n  --file=a\npg_dump %s --file=b\n' "$first" "$second" \
      > "$tree/deploy/a.sh"
    got="$(findings "$tree" | grep -c . || true)"
    if [[ "$got" != "$want" ]]; then
      echo "::error::--self-test: $label: expected $want finding(s), got $got" >&2
      failed=1
    fi
  done
  [[ "$failed" -eq 0 ]] || exit 1
  echo "backup-schemas --self-test: OK."
  exit 0
fi

root="${1:-$(cd "$(dirname "$0")/../.." && pwd)}"
found="$(findings "$root")"
if [[ -n "$found" ]]; then
  echo "$found" >&2
  echo "::error::a dump leaves out a schema the migrations make; a restore from it does not start (scripts/checks/backup-schemas.sh)" >&2
  exit 1
fi
echo "backup-schemas: OK ($(domains "$root" | tr '\n' ' ' | sed 's/ $//'))."

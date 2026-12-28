#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The commands README.md and the book show for the quickstart are the ones CI
# runs (no specification governs this: our own design). A page marks a fenced
# block with a `<!-- smoke:<name> -->` line above it, and docker/smoke-test.sh,
# docker/restore-test.sh, docker/production-test.sh or
# scripts/deploy-probes/kubernetes_backup.sh runs it
# with a `follow "$PAGE" <name>` line. This
# guard refuses a marked block no test runs, a `follow` of a block no page has,
# a name a page uses twice, and a mark with no block under it. It also refuses a host path
# docker-compose.yml would read from the repository beyond the backup
# directories, since the file a release attaches is the whole quickstart.
#
#   scripts/checks/readme-quickstart.sh                      check the tree
#   scripts/checks/readme-quickstart.sh --block PAGE NAME    print one block
#   scripts/checks/readme-quickstart.sh --self-test          prove each refusal
#
# Exit 0 when the pages and the test agree, 1 naming each refusal, 2 on a usage
# error.
set -euo pipefail

# block PAGE NAME: the fenced block under `<!-- smoke:NAME -->`.
block() {
  local page="$1" name="$2" body
  body="$(awk -v name="$name" '
    $0 == "<!-- smoke:" name " -->" { want = 1; next }
    want && $0 ~ /^```/ { want = 0; p = 1; next }
    want { exit }
    p && $0 == "```" { exit }
    p { print }' "$page")"
  if [[ -z "$body" ]]; then
    echo "readme-quickstart: $page has no block '$name'." >&2
    return 1
  fi
  printf '%s\n' "$body"
}

# marked ROOT: "<page> <name>" for each mark of README.md and the book.
marked() {
  (
    cd "$1"
    grep -rHoE '^<!-- smoke:[a-z-]+ -->$' README.md website/book/src --include='*.md' \
      | sed -E 's/^([^:]+):<!-- smoke:([a-z-]+) -->$/\1 \2/' | LC_ALL=C sort
  )
}

# The tests that run the blocks.
readonly TESTS=(docker/smoke-test.sh docker/restore-test.sh docker/production-test.sh scripts/deploy-probes/kubernetes_backup.sh)

# followed ROOT: "<page> <name>" for each block a test runs. A page is a
# `readonly NAME=<path>.md` of the test that follows it.
followed() {
  local -a tests=("${TESTS[@]/#/$1/}")
  awk '
    /^readonly [A-Z]+=[^ "$]+\.md$/ { split($2, pair, "="); page[FILENAME, "\"$" pair[1] "\""] = pair[2] }
    $1 == "follow" { print (((FILENAME, $2) in page) ? page[FILENAME, $2] : $2), $3 }' "${tests[@]}" | LC_ALL=C sort -u
}

check() {
  local root="$1" failed=0 page name shown run
  shown="$(marked "$root")"
  run="$(followed "$root")"
  if [[ -z "$shown" || -z "$run" ]]; then
    echo "readme-quickstart: no page marks a command, or no test follows one." >&2
    return 1
  fi
  while read -r page name; do
    echo "readme-quickstart: $page uses the name '$name' twice." >&2
    failed=1
  done < <(uniq -d <<< "$shown")
  while read -r page name; do
    echo "readme-quickstart: no test runs the block '$name' of $page." >&2
    failed=1
  done < <(LC_ALL=C comm -23 <(uniq <<< "$shown") <(printf '%s\n' "$run"))
  while read -r page name; do
    echo "readme-quickstart: a test follows '$name' of $page, which that page does not mark." >&2
    failed=1
  done < <(LC_ALL=C comm -13 <(uniq <<< "$shown") <(printf '%s\n' "$run"))
  while read -r page name; do
    block "$root/$page" "$name" > /dev/null || failed=1
  done < <(uniq <<< "$shown")
  return "$failed"
}

self_test() {
  local work fails=0 bad
  work="$(mktemp -d)"
  trap 'rm -rf "$work"' RETURN
  for bad in agree unrun gone twice empty; do
    mkdir -p "$work/$bad/docker" "$work/$bad/scripts/deploy-probes" "$work/$bad/website/book/src"
    # shellcheck disable=SC2016 # the script under test holds "$PAGE" itself
    printf '%s\n' 'readonly README=README.md' 'readonly START=website/book/src/a.md' \
      'follow "$README" run' > "$work/$bad/docker/smoke-test.sh"
    # shellcheck disable=SC2016 # as above
    printf '%s\n' 'readonly START=website/book/src/a.md' \
      'follow "$START" run' > "$work/$bad/docker/restore-test.sh"
    : > "$work/$bad/docker/production-test.sh"
    : > "$work/$bad/scripts/deploy-probes/kubernetes_backup.sh"
    printf '%s\n' '<!-- smoke:run -->' '```sh' 'curl -s http://x/' '```' \
      | tee "$work/$bad/README.md" > "$work/$bad/website/book/src/a.md"
  done
  printf '%s\n' '<!-- smoke:more -->' '```sh' 'true' '```' >> "$work/unrun/README.md"
  echo 'no mark' > "$work/gone/README.md"
  cat "$work/agree/README.md" >> "$work/twice/README.md"
  printf '%s\n' '<!-- smoke:run -->' '' 'Words.' '```sh' 'true' '```' > "$work/empty/README.md"
  check "$work/agree" || { echo "readme-quickstart: self-test failed: agreeing pages were refused." >&2; fails=1; }
  [[ "$(block "$work/agree/README.md" run)" == 'curl -s http://x/' ]] \
    || { echo "readme-quickstart: self-test failed: a block is not printed as it stands." >&2; fails=1; }
  for bad in unrun gone twice empty; do
    if check "$work/$bad" 2> /dev/null; then
      echo "readme-quickstart: self-test failed: the case '$bad' passed." >&2
      fails=1
    fi
  done
  [[ "$fails" == 0 ]] || exit 1
  echo "readme-quickstart: self-test OK."
}

case "${1:-}" in
  --self-test) self_test ;;
  --block)
    [[ "$#" -eq 3 ]] || { echo "usage: $0 --block PAGE NAME" >&2; exit 2; }
    block "$2" "$3"
    ;;
  "")
    cd "$(dirname "${BASH_SOURCE[0]}")/../.."
    check .
    # docker-compose.yml is the whole quickstart a release attaches, so the
    # only host paths it reads are the backup directories a reader supplies.
    stray="$(sed -E 's/#.*//' docker-compose.yml | grep -oE '(^|[[:space:]:-])\./[A-Za-z0-9._/-]+|:-\./[A-Za-z0-9._/-]+' \
      | sed -E 's/^[[:space:]:-]*//' | grep -vE '^\./backups(/|$)' || true)"
    if [[ -n "$stray" ]]; then
      echo "readme-quickstart: docker-compose.yml reads $stray from the repository; inline it as a config." >&2
      exit 1
    fi
    echo "readme-quickstart: the tests (${TESTS[*]}) run every command the README and the book mark."
    ;;
  *) echo "usage: $0 [--self-test | --block PAGE NAME]" >&2; exit 2 ;;
esac

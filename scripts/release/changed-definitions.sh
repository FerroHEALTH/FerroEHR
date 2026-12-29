#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The notes of a release name every shipped definition whose text changed since
# the release before it under the same id (#8658).
#
# Until the first production release a definition changes in place
# (.claude/memory/definitions-change-in-place.md), so its id does not tell a
# product that ships a copy that the text is another one. The texts are read
# from deploy/definitions/published.sha256, which holds the digest of every
# definition the binary carries and which a test holds to them. The fragments
# are no measure: a pre-release lists those of the earlier ones too. No
# specification governs release notes: our own design.
#
# Usage:
#   scripts/release/changed-definitions.sh section <since-tag> <tag>
#       prints the notes section, nothing when no text changed
#   scripts/release/changed-definitions.sh check <notes-file> <since-tag>
#       refuses notes whose section does not name each of them
#   scripts/release/changed-definitions.sh --self-test
set -euo pipefail

readonly RECORD=deploy/definitions/published.sha256
readonly HEADING='### Definitions whose text changed'
readonly GRAMMAR='section <since-tag> <tag> | check <notes-file> <since-tag> | --self-test'

# shellcheck source=scripts/lib/guard-args.sh
. "$(dirname "$0")/../lib/guard-args.sh"

# changed SINCE: the file name of each definition the record of SINCE holds with
# another digest than the working tree does, one a line.
changed() {
  local before
  before="$(git show "$1:$RECORD")" || {
    echo "changed-definitions: $1 has no $RECORD to compare with" >&2
    return 1
  }
  awk 'NR == FNR { old[$2] = $1; next } ($2 in old) && old[$2] != $1 { print $2 }' \
    <(printf '%s\n' "$before") "$RECORD" | sort
}

section() {
  local since="$1" tag="$2" names name path
  names="$(changed "$since")" || return 1
  [[ -n "$names" ]] || return 0
  echo "$HEADING"
  echo
  echo "These have another text than in $since under the same id. A product that ships a copy takes the new text."
  echo
  while IFS= read -r name; do
    path="$(git ls-files -- "deploy/definitions/*/$name" "app/ferroehr/assets/definitions/*/$name")"
    echo "- [\`${name%.adls}\`](https://github.com/FerroHEALTH/FerroEHR/blob/$tag/$path)"
  done <<<"$names"
}

# check NOTES SINCE: names each changed definition the section of NOTES leaves out.
check() {
  local notes="$1" since="$2" names name told missing=0
  names="$(changed "$since")" || return 1
  told="$(awk -v heading="$HEADING" '$0 == heading { f = 1; next } /^##/ { f = 0 } f' "$notes")"
  while IFS= read -r name; do
    [[ -z "$name" || "$told" == *"\`${name%.adls}\`"* ]] && continue
    echo "changed-definitions: ${name%.adls} changed since $since and the notes do not name it under '$HEADING'" >&2
    missing=1
  done <<<"$names"
  [[ "$missing" -eq 0 ]] || return 1
  echo "changed-definitions: the notes name every definition whose text changed since $since"
}

self_test() {
  local stub script
  script="$(cd "$(dirname "$0")" && pwd)/$(basename "$0")"
  stub="$(mktemp -d)"
  # shellcheck disable=SC2064  # the folder is this one, whatever happens to the variable
  trap "rm -rf '${stub:?}'" EXIT
  stub_git() {
    git -C "$stub" -c user.name=self-test -c user.email=self-test@example.org \
      -c commit.gpgsign=false -c tag.gpgsign=false -c core.hooksPath=/dev/null "$@"
  }
  # expect RC NAME ARGS...: runs this script in the stub tree.
  expect() {
    local want="$1" name="$2" rc=0
    shift 2
    (cd "$stub" && bash "$script" "$@") >"$stub/out" 2>&1 || rc=$?
    [[ "$rc" -eq "$want" ]] || {
      echo "changed-definitions: self-test: $name: exit $rc, want $want" >&2
      cat "$stub/out" >&2
      exit 1
    }
  }
  mkdir -p "$stub/deploy/definitions/patient"
  printf '%s\n' 'aaa  P.patient.v3.0.0.adls' 'bbb  P.team.v1.0.0.adls' >"$stub/$RECORD"
  echo text >"$stub/deploy/definitions/patient/P.patient.v3.0.0.adls"
  stub_git init -q -b main
  stub_git add -A
  stub_git commit -q -m first
  stub_git tag v1
  # shellcheck disable=SC2016  # the backticks are Markdown
  printf '### Fixed\n\n- `P.patient.v3.0.0` in an entry of an earlier release.\n' >"$stub/entry"

  expect 0 "nothing changed" section v1 v2
  [[ ! -s "$stub/out" ]] || { echo "changed-definitions: self-test: a section for no change" >&2; exit 1; }
  expect 0 "notes with nothing to name" check entry v1

  printf '%s\n' 'ccc  P.patient.v3.0.0.adls' 'bbb  P.team.v1.0.0.adls' 'ddd  P.new.v1.0.0.adls' >"$stub/$RECORD"
  expect 1 "a changed text named in an entry alone" check entry v1
  expect 0 "a changed text" section v1 v2
  cp "$stub/out" "$stub/notes"
  if [[ "$(grep -c '^- ' "$stub/notes")" -ne 1 ]] \
    || ! grep -qF 'blob/v2/deploy/definitions/patient/P.patient.v3.0.0.adls' "$stub/notes"; then
    echo "changed-definitions: self-test: the section names something else than the changed text" >&2
    exit 1
  fi
  expect 0 "notes with their section" check notes v1
  expect 1 "a tag without the record" check notes v0
  echo "changed-definitions: self-test OK (no change, a change left out, a change named, a new id, an unknown tag)."
}

case "${1:-}" in
section)
  [[ "$#" -eq 3 ]] || guard_usage "$GRAMMAR"
  section "$2" "$3"
  ;;
check)
  [[ "$#" -eq 3 ]] || guard_usage "$GRAMMAR"
  check "$2" "$3"
  ;;
--self-test)
  shift
  guard_no_args "$@"
  self_test
  ;;
*) guard_usage "$GRAMMAR" ;;
esac

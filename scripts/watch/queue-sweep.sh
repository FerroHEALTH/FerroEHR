#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Cancels the merge-queue runs whose group is gone.
#
# When an entry leaves the queue (its hour ran out, or a jump rebuilt the
# groups behind it) GitHub deletes or moves the group's branch and starts new
# runs, and leaves the old ones going. They hold runners the live groups wait
# for, and nothing reads their answer (#7827). A workflow expression cannot
# read the pull request number out of the head ref, so no `concurrency` group
# can name the entry; this compares the runs with the branches instead.
#
# A run is live when its branch still points at the commit it checks. The runs
# are listed before the branches, and a group's branch exists before its run,
# so a group made meanwhile is never taken for a dead one. A run whose required
# `conclusion` job passed is left to end: a push to main reads it
# (scripts/lib/queue-runs.sh). No specification governs this: our own design.
#
# Usage: scripts/watch/queue-sweep.sh [--apply] | --self-test
#   without --apply it names the dead runs and cancels none
# Needs GITHUB_REPOSITORY (default FerroHEALTH/FerroEHR), gh and jq.
set -euo pipefail

# shellcheck source=scripts/lib/gh-retry.sh
. "$(dirname "${BASH_SOURCE[0]}")/../lib/gh-retry.sh"

# dead RUNS BRANCHES: prints `<run> <branch>` for every line `<run> <branch>
# <sha>` of RUNS whose branch is not at that commit in BRANCHES, lines
# `<branch> <sha>`.
dead() {
  awk '!NF { next } FILENAME == ARGV[1] { live[$1 " " $2] = 1; next } !(($2 " " $3) in live) { print $1, $2 }' "$2" "$1"
}

self_test() {
  local dir got want
  dir="$(mktemp -d)"
  # shellcheck disable=SC2064 # expand now: $dir is local and gone at EXIT time
  trap "rm -rf '$dir'" EXIT
  # The names of 2026-12-23: 8132 rebuilt on one base keeps its branch name,
  # 8121 rebuilt on another gets a new one, and 8142 is new.
  printf '%s\n' '10 q/pr-8132-aa c1' '11 q/pr-8121-aa c2' '20 q/pr-8132-aa c3' \
    '21 q/pr-8121-bb c4' '22 q/pr-8142-cc c5' >"$dir/runs"
  printf '%s\n' 'q/pr-8132-aa c3' 'q/pr-8142-cc c5' 'q/pr-8142-dd c6' >"$dir/branches"
  want=$'10 q/pr-8132-aa\n11 q/pr-8121-aa\n21 q/pr-8121-bb'
  got="$(dead "$dir/runs" "$dir/branches")"
  [[ "$got" == "$want" ]] || { echo "queue-sweep self-test: got '$got', wanted '$want'" >&2; return 1; }
  : >"$dir/branches"
  got="$(dead "$dir/runs" "$dir/branches" | wc -l | tr -d ' ')"
  [[ "$got" == 5 ]] || { echo "queue-sweep self-test: an empty queue left $((5 - got)) run(s)" >&2; return 1; }
  echo "queue-sweep self-test: OK (a run at its branch's commit lives; a moved, a renamed and an emptied queue's runs are dead)"
}

sweep() {
  local apply="$1" repo="${GITHUB_REPOSITORY:-FerroHEALTH/FerroEHR}" dir status run branch passed
  dir="$(mktemp -d)"
  # shellcheck disable=SC2064 # expand now: $dir is local and gone at EXIT time
  trap "rm -rf '$dir'" EXIT
  for status in queued in_progress waiting pending; do
    gh_retry gh api --paginate "repos/$repo/actions/runs?event=merge_group&status=$status&per_page=100" \
      --jq '.workflow_runs[] | "\(.id) \(.head_branch) \(.head_sha)"' >>"$dir/runs"
  done
  gh_retry gh api --paginate "repos/$repo/git/matching-refs/heads/gh-readonly-queue/" \
    --jq '.[] | "\(.ref | ltrimstr("refs/heads/")) \(.object.sha)"' >"$dir/branches"
  echo "queue-sweep: $(sort -u "$dir/runs" | grep -c . || true) merge-queue run(s) going, $(grep -c . "$dir/branches" || true) live group(s)"
  dead <(sort -u "$dir/runs") "$dir/branches" >"$dir/dead"
  while read -r run branch; do
    passed="$(gh_retry gh api --paginate "repos/$repo/actions/runs/$run/jobs?filter=latest&per_page=100" \
      --jq '.jobs[] | select(.name == "conclusion" and .conclusion == "success") | .id')"
    if [[ -n "$passed" ]]; then
      echo "run $run ($branch) passed its conclusion; left to end"
    elif [[ "$apply" != 1 ]]; then
      echo "run $run ($branch) is dead"
    elif gh api -X POST "repos/$repo/actions/runs/$run/cancel" >/dev/null; then
      echo "run $run ($branch) is dead: cancelled"
    else
      # It ended between the listing and the call, or the next sweep takes it.
      echo "::notice::run $run ($branch) could not be cancelled"
    fi
  done <"$dir/dead"
}

case "${1:-}" in
  --self-test) self_test ;;
  --apply) sweep 1 ;;
  "") sweep 0 ;;
  *) echo "usage: $0 [--apply] | --self-test" >&2; exit 2 ;;
esac

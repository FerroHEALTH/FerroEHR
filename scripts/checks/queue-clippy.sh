#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The merge group type-checks every test target.
#
# The group's smoke set builds the unit tests and the server's wiring tests
# alone (scripts/lib/smoke-targets.sh), so the integration tests of the merged
# tree are compiled there by nothing but the clippy job (#7827). This holds
# what that rests on, in .github/workflows/ci.yml:
#   1. the `clippy` job runs in a merge group: its `if` names no event;
#   2. its cargo clippy covers `--all-targets --all-features`, goes on past a
#      finding and has Cargo deny the warnings (#8274), over the packages
#      change detection selected for the whole workspace (`all_args`), and
#      names no single target beside them;
#   3. `conclusion`, the one required check, needs the job.
# No specification governs CI: our own design (docs/ci-cd.md).
#
# Usage: scripts/checks/queue-clippy.sh [<workflow>] | --self-test
set -euo pipefail

# shellcheck source=scripts/lib/guard-args.sh
. "$(dirname "$0")/../lib/guard-args.sh"
guard_known_flags "[<workflow>] | --self-test" "--self-test" "$@"
cd "$(dirname "$0")/../.."

check() {
  local workflow="$1" job condition command flag bad=0
  job="$(yq -o=json '.jobs.clippy' "$workflow")"
  refuse() { echo "queue-clippy: $workflow: $1" >&2; bad=1; }
  if [[ "$job" == null ]]; then
    refuse "there is no job 'clippy'"
    return 1
  fi
  condition="$(jq -r '.if // ""' <<<"$job")"
  if [[ "$condition" == *event_name* || "$condition" == *github.event* ]]; then
    refuse "the clippy job's 'if' names an event, so it may skip a merge group: $condition"
  fi
  command="$(jq -r '.steps[].run // empty' <<<"$job" | sed 's/#.*//' | grep 'cargo clippy' || true)"
  if [[ "$(grep -c . <<<"$command")" != 1 ]]; then
    refuse "the clippy job runs $(grep -c . <<<"$command" || true) cargo clippy commands, and this reads one"
  fi
  # shellcheck disable=SC2016 # the workflow's own text, not an expansion
  for flag in '--all-targets' '--all-features' '--keep-going' '"${packages[@]}"'; do
    [[ " $command " == *" $flag "* ]] || refuse "its cargo clippy lacks $flag: $command"
  done
  if grep -qE ' --(lib|bins?|tests?|benches|bench|examples?|exclude)( |=|$)' <<<"$command"; then
    refuse "its cargo clippy narrows the targets or packages: $command"
  fi
  jq -e '[.steps[] | select((.run // "") | contains("cargo clippy")) | .env.CARGO_BUILD_WARNINGS] == ["deny"]' <<<"$job" >/dev/null \
    || refuse "its cargo clippy lets warnings pass: CARGO_BUILD_WARNINGS is not deny on its step"
  # shellcheck disable=SC2016 # the workflow's own text, not an expansion
  jq -e '[.steps[].env.PACKAGES // empty] == ["${{ needs.changes.outputs.all_args }}"]' <<<"$job" >/dev/null \
    || refuse "its packages are not needs.changes.outputs.all_args"
  yq -o=json '.jobs.conclusion.needs' "$workflow" | jq -e 'index("clippy") != null' >/dev/null \
    || refuse "'conclusion' does not need the clippy job"
  return "$bad"
}

self_test() {
  local dir failures=0 name edit want got
  dir="$(mktemp -d)"
  # shellcheck disable=SC2064 # expand now: $dir is local and gone at EXIT time
  trap "rm -rf '$dir'" EXIT
  while IFS=$'\t' read -r want name edit; do
    yq "$edit" .github/workflows/ci.yml >"$dir/ci.yml"
    got=0
    check "$dir/ci.yml" >"$dir/answer" 2>&1 || got=1
    if [[ "$got" != "$want" ]]; then
      echo "queue-clippy self-test: '$name' gave $got, wanted $want: $(cat "$dir/answer")" >&2
      failures=$((failures + 1))
    fi
  done <<'CASES'
0	the workflow as it is	.
1	clippy that skips the merge group	.jobs.clippy.if = "github.event_name != 'merge_group'"
1	clippy without the test targets	(.jobs.clippy.steps[].run | select(. == "*cargo clippy*")) |= sub(" --all-targets", "")
1	clippy over the libraries alone	(.jobs.clippy.steps[].run | select(. == "*cargo clippy*")) |= sub("--all-targets", "--all-targets --lib")
1	clippy with the default features	(.jobs.clippy.steps[].run | select(. == "*cargo clippy*")) |= sub(" --all-features", "")
1	clippy that lets warnings pass	del(.jobs.clippy.steps[].env.CARGO_BUILD_WARNINGS)
1	clippy that hides its warnings	(.jobs.clippy.steps[].env.CARGO_BUILD_WARNINGS | select(. != null)) = "allow"
1	clippy that stops at the first crate	(.jobs.clippy.steps[].run | select(. == "*cargo clippy*")) |= sub(" --keep-going", "")
1	clippy over the server's packages alone	(.jobs.clippy.steps[].env.PACKAGES | select(. != null)) = "${{ needs.changes.outputs.cargo_args }}"
1	a conclusion that does not wait for clippy	.jobs.conclusion.needs -= ["clippy"]
1	no clippy job	del(.jobs.clippy)
CASES
  ((failures == 0)) || return 1
  echo "queue-clippy self-test: OK (the workflow passes; a skipped group, narrower targets, features or packages, warnings that pass, an early stop and an unneeded job are refused)"
}

case "${1:-}" in
  --self-test) self_test ;;
  *)
    workflow="${1:-.github/workflows/ci.yml}"
    check "$workflow" || exit 1
    echo "queue-clippy: the merge group's clippy covers every target of every reached package."
    ;;
esac

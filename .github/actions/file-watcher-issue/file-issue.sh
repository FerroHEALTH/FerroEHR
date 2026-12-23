#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
#
# The watcher family's filing engine (#2778) — ONE dedup search and ONE
# file-or-comment loop for all six watchers. Before this file there were three
# dedup idioms and four label conventions across six lanes, and one lane
# (latest-deps) silently skipped an existing issue instead of commenting on it,
# so a recurring finding vanished after its first report.
#
# Callers: the sibling `action.yml` (the workflow-facing interface, used by
# image-scan, base-image-watcher, latest-deps and link-check-external) and the
# two probe shells `scripts/watch/spec-{update,release}.sh` and the
# `pin-freshness.yml` lane, which file N issues per run and therefore call
# this script directly. The engine lives in the
# action directory because the action must be self-contained — a composite
# resolves its own files through `$GITHUB_ACTION_PATH`
# (https://docs.github.com/en/actions/reference/workflows-and-actions/metadata-syntax#runsstepsrun)
# — and the scripts reach into it rather than the reverse.
#
# RUN COLOUR. This engine only runs after a probe has produced an answer, so
# reaching it is never a failure: it exits 0 for every outcome (created,
# commented, updated, skipped, none) and non-zero only when its own `gh` call
# fails, which is a broken filing path rather than a finding. A probe that
# cannot answer — transport error, tool crash, unparseable output — fails in the
# probe step and never gets here. That is the family's uniform rule: the run is
# RED only when the PROBE fails; a finding files or updates an issue and the run
# stays GREEN, because the issue is the alert.
#
# DEDUP MATCH RULE. GitHub's `in:title "phrase"` is a phrase search, not an
# exact-title match, so the search alone can return a title that merely CONTAINS
# the phrase. Both modes therefore post-filter the search result:
#
#   * default (no `--dedup-key`) — the title IS the key: a match is an issue
#     whose title is byte-equal. Keep the title constant across runs (a run
#     number, date or version in it would open a new issue every run) and put
#     the varying detail in the body.
#   * `--dedup-key K` (repeatable) — the key is a token that must appear in the
#     title: a match is an issue whose title contains EVERY key as a whole
#     WORD (no word character on either side, case-insensitive — #2796: RM/AM/SM occur
#     inside "the ARM build" and "transform", so substring containment could
#     dedup a genuine release against an unrelated issue). This is what the
#     spec watchers need, where the Jira key or the component-plus-version
#     pair identifies the work and the rest of the title is free text.
#
# BODY BY FILE ONLY. Watcher bodies carry remote content — upstream release
# notes, scanner output, third-party server messages — which must never be
# parsed as script or as a flag.
#
# Usage:
#   file-issue.sh file --title T --body-file F [--type Bug|Feature|Task]
#                      [--labels a,b] [--dedup-key K]...
#                      [--state open|all] [--on-existing comment|update|skip]
#                      [--repo R] [--dry-run]
#   file-issue.sh find [--title T] [--dedup-key K]... [--state open|all] [--repo R]
#   file-issue.sh milestone [--repo R]
#   file-issue.sh self-test
#
# MILESTONE. A created issue goes into the milestone the tracker is working on
# (.claude/rules/issue-workflow.md: one milestone at a time), so a finding
# never waits where nobody looks: of the open milestones titled vX.Y.Z, the
# lowest that still holds an open issue, or the lowest when none does. An
# issue that exists keeps the milestone somebody gave it. `milestone` prints
# that title, for a lane that creates its issue another way. A milestone that
# cannot be read or set is a warning, never a lost finding.
#
# ISSUE TYPE. `--type` sets GitHub's native issue type on a created issue
# (.claude/rules/issue-workflow.md §Type, priority and labels). It is set
# through the REST issue update after the create, because `gh issue create
# --type` resolves the name through an organisation query the workflow token
# may not read. A refused type is a warning, never a lost finding: the issue
# stands, and whoever picks it up sets the type with the priority and the
# effort, which no lane sets.
#
# `file` prints one `file-issue: <outcome> …` line and, when `$GITHUB_OUTPUT` is
# set, writes `issue=` and `outcome=` to it. `find` prints the matching issue
# number, or nothing.
#
# Env: GH_TOKEN (or GITHUB_TOKEN) for gh · GITHUB_REPOSITORY as the `--repo`
# default · GITHUB_OUTPUT to receive the outputs.
set -euo pipefail

# Drives `file` against a stub `gh` on PATH (#3628): the dedup rule decides
# create or comment, so each case pins which of the two the engine chose.
self_test() {
  local dir fails=0
  dir="$(mktemp -d)"
  trap 'rm -rf "$dir"' RETURN
  cat >"$dir/gh" <<'STUB'
#!/usr/bin/env bash
case "$1 $2" in
  "issue list") printf '%s' "$STUB_LIST" ;;
  "issue create") echo "https://github.com/o/r/issues/9" ;;
  "issue comment" | "issue edit") : ;;
  "api --paginate")
    [ -z "${STUB_DOWN:-}" ] || { echo "gh: HTTP 503" >&2; exit 1; }
    printf '%s' "$STUB_MILESTONES" ;;
  "api --method") printf '%s\n' "$*" >>"$STUB_CALLS" ;;
  *) : ;;
esac
STUB
  chmod +x "$dir/gh"
  printf 'body\n' >"$dir/body"
  # $1 = case name, $2 = stub list JSON, $3 = expected outcome, rest = args
  check() {
    local name="$1" list="$2" want="$3" got
    shift 3
    got="$(PATH="$dir:$PATH" STUB_LIST="$list" GITHUB_OUTPUT="" \
      bash "$0" file --body-file "$dir/body" --repo o/r "$@" 2>/dev/null | awk '/^file-issue: / {print $2}')"
    if [ "$got" = "$want" ]; then
      echo "ok: $name"
    else
      echo "FAIL: $name (wanted $want, got ${got:-nothing})"
      fails=$((fails + 1))
    fi
  }
  # $1 = case name, $2 = the milestones of the repository, $3 = the title wanted
  milestone_is() {
    local name="$1" got
    got="$(PATH="$dir:$PATH" STUB_MILESTONES="$2" bash "$0" milestone --repo o/r 2>&1)" || true
    if [ "$got" = "$3" ]; then echo "ok: $name"; else
      echo "FAIL: $name (wanted $3, got ${got:-nothing})"
      fails=$((fails + 1))
    fi
  }
  milestone_is "the lowest open milestone with open issues is the current one" \
    '[{"number":3,"title":"v6.1.0","open_issues":34}][{"number":2,"title":"v6.0.0","open_issues":9}]' v6.0.0
  milestone_is "versions are compared as numbers" \
    '[{"number":3,"title":"v0.0.10","open_issues":1},{"number":2,"title":"v0.0.9","open_issues":1}]' v0.0.9
  milestone_is "a milestone with nothing left in it is passed over" \
    '[{"number":1,"title":"v5.9.0","open_issues":0},{"number":2,"title":"v6.0.0","open_issues":9}]' v6.0.0
  milestone_is "the lowest stands when every milestone is empty" \
    '[{"number":2,"title":"v6.1.0","open_issues":0},{"number":1,"title":"v6.0.0","open_issues":0}]' v6.0.0
  milestone_is "a milestone that is no release is never chosen" \
    '[{"number":1,"title":"Verification","open_issues":5},{"number":2,"title":"v6.0.0","open_issues":9}]' v6.0.0
  # The milestone a created issue is given, and an issue that exists keeps its own.
  export STUB_MILESTONES='[{"number":2,"title":"v6.0.0","open_issues":9}]' STUB_CALLS="$dir/calls"
  : >"$dir/calls"
  check "a created issue" '[]' created --title "Pin behind"
  if ! grep -q 'issues/9 -F milestone=2' "$dir/calls"; then
    echo "FAIL: a created issue goes into the current milestone ($(cat "$dir/calls"))"
    fails=$((fails + 1))
  fi
  : >"$dir/calls"
  check "an existing issue" '[{"number":4,"title":"Pin behind"}]' updated --title "Pin behind" --on-existing update
  if grep -q milestone "$dir/calls"; then
    echo "FAIL: an existing issue keeps its milestone ($(cat "$dir/calls"))"
    fails=$((fails + 1))
  fi
  STUB_DOWN=1 check "a finding is filed when the milestones do not answer" '[]' created --title "Pin behind"
  check "a new key files an issue" '[]' created \
    --title "EU act 32026R0999 adopted" --dedup-key 32026R0999
  check "an issue carrying the key is commented on" \
    '[{"number":4,"title":"EU act 32026R0999 adopted"}]' commented \
    --title "EU act 32026R0999 adopted" --dedup-key 32026R0999
  check "a key ending in a parenthesis matches" \
    '[{"number":4,"title":"EU act 32024R2847R(01) corrects the CRA"}]' commented \
    --title "x" --dedup-key '32024R2847R(01)'
  check "a key with slash and dot matches" \
    '[{"number":4,"title":"ITS-REST 1.1.0 / AQL released"}]' commented \
    --title "x" --dedup-key 1.1.0 --dedup-key /
  check "a key inside a longer word does not match" \
    '[{"number":4,"title":"the ARM build"}]' created \
    --title "RM 1.2.1 released" --dedup-key RM
  check "a longer CELEX does not match its prefix" \
    '[{"number":4,"title":"EU act 32024R2847R(01) corrects the CRA"}]' created \
    --title "x" --dedup-key 32024R2847
  check "the default key matches an equal title" \
    '[{"number":4,"title":"Base image moved"}]' commented --title "Base image moved"
  check "the default key ignores a title that only contains it" \
    '[{"number":4,"title":"Base image moved twice"}]' created --title "Base image moved"
  [ "$fails" -eq 0 ] || { echo "file-issue: self-test FAILED ($fails)" >&2; return 1; }
  echo "file-issue: self-test OK."
}

verb="${1:-}"
case "$verb" in
  self-test) self_test; exit $? ;;
  file | find | milestone) shift ;;
  *)
    echo "file-issue: expected verb 'file', 'find', 'milestone' or 'self-test', got '${verb:-<none>}'" >&2
    exit 2
    ;;
esac

title=""
body_file=""
labels=""
issue_type=""
state="open"
on_existing="comment"
repo="${GITHUB_REPOSITORY:-}"
dry_run=0
dedup_keys=()

while [ "$#" -gt 0 ]; do
  case "$1" in
    --title) title="${2:?--title needs a value}"; shift 2 ;;
    --body-file) body_file="${2:?--body-file needs a value}"; shift 2 ;;
    --labels) labels="${2-}"; shift 2 ;;
    --type) issue_type="${2:?--type needs a value}"; shift 2 ;;
    --dedup-key) dedup_keys+=("${2:?--dedup-key needs a value}"); shift 2 ;;
    --state) state="${2:?--state needs a value}"; shift 2 ;;
    --on-existing) on_existing="${2:?--on-existing needs a value}"; shift 2 ;;
    --repo) repo="${2:?--repo needs a value}"; shift 2 ;;
    --dry-run) dry_run=1; shift ;;
    *) echo "file-issue: unknown argument '$1'" >&2; exit 2 ;;
  esac
done

case "$state" in
  open | all) ;;
  *) echo "file-issue: --state must be open or all (got '$state')" >&2; exit 2 ;;
esac
case "$issue_type" in
  "" | Bug | Feature | Task) ;;
  *) echo "file-issue: --type must be Bug, Feature or Task (got '$issue_type')" >&2; exit 2 ;;
esac
case "$on_existing" in
  comment | update | skip) ;;
  *) echo "file-issue: --on-existing must be comment, update or skip (got '$on_existing')" >&2; exit 2 ;;
esac

# current_milestone: "<number> <title>" of the milestone the tracker is working
# on, or nothing when no open milestone is a release; fails when GitHub does
# not answer.
current_milestone() {
  local target pages
  target="${repo:-$(gh repo view --json nameWithOwner --jq .nameWithOwner)}" || return 1
  pages="$(gh api --paginate "repos/$target/milestones?state=open&per_page=100")" || return 1
  jq -rs '
    [ add // [] | .[] | select(.title | test("^v[0-9]+\\.[0-9]+\\.[0-9]+$")) ]
    | sort_by(.title | ltrimstr("v") | split(".") | map(tonumber))
    | (map(select(.open_issues > 0)) + .)[0] // empty
    | "\(.number) \(.title)"' <<<"$pages"
}

if [ "$verb" = milestone ]; then
  found="$(current_milestone)" || { echo "file-issue: the milestones could not be read" >&2; exit 1; }
  printf '%s\n' "${found#* }"
  exit 0
fi

# The dedup key defaults to the title, which is then matched exactly.
exact=0
if [ "${#dedup_keys[@]}" -eq 0 ]; then
  [ -n "$title" ] || { echo "file-issue: --title is required when no --dedup-key is given" >&2; exit 2; }
  dedup_keys=("$title")
  exact=1
fi

gh_args=()
if [ -n "$repo" ]; then
  gh_args=(--repo "$repo")
fi

# THE dedup search — the single implementation for the whole family.
find_existing() {
  local query="" key json
  for key in "${dedup_keys[@]}"; do
    query+="in:title \"${key}\" "
  done
  json="$(gh issue list "${gh_args[@]+"${gh_args[@]}"}" --state "$state" --search "$query" \
            --limit 100 --json number,title)"
  if [ "$exact" = 1 ]; then
    printf '%s' "$json" | jq -r --arg t "$title" \
      'map(select(.title == $t)) | .[0].number // empty'
  else
    # Whole-token containment, not substring (#2796): the short component
    # tokens RM/AM/SM occur inside ordinary words ("the ARM build",
    # "transform"), so a plain contains() could dedup a genuine notification
    # against an unrelated issue. Each key is regex-escaped, then must match
    # with no word character on either side, case-insensitively; lookarounds
    # rather than `\b`, so a key ending in punctuation (`32024R2847R(01)`) still
    # matches.
    printf '%s' "$json" | jq -r --args \
      'map(select(.title as $t
                  | all($ARGS.positional[];
                        gsub("(?<c>[.\\\\+*?()|\\[\\]{}^$-])"; "\\" + .c) as $rx
                        | $t | test("(?<!\\w)" + $rx + "(?!\\w)"; "i"))))
       | .[0].number // empty' -- "${dedup_keys[@]}"
  fi
}

# Checked before the search, so a broken caller costs no API call.
if [ "$verb" = file ]; then
  [ -n "$title" ] || { echo "file-issue: --title is required" >&2; exit 2; }
  [ -n "$body_file" ] || { echo "file-issue: --body-file is required" >&2; exit 2; }
  [ -s "$body_file" ] || { echo "::error::body file '$body_file' is missing or empty"; exit 1; }
fi

existing="$(find_existing)"

if [ "$verb" = find ]; then
  printf '%s\n' "$existing"
  exit 0
fi

emit() { # $1 = issue number (may be empty), $2 = outcome
  if [ -n "${GITHUB_OUTPUT:-}" ]; then
    {
      echo "issue=$1"
      echo "outcome=$2"
    } >> "$GITHUB_OUTPUT"
  fi
  echo "file-issue: $2${1:+ #$1} — $title"
}

if [ "$dry_run" = 1 ]; then
  if [ -n "$existing" ]; then
    echo "file-issue: DRY-RUN would $on_existing on #$existing — $title"
  else
    echo "file-issue: DRY-RUN would create — $title <${issue_type:-no type}> [${labels:-no labels}]"
  fi
  emit "$existing" none
  exit 0
fi

if [ -n "$existing" ]; then
  case "$on_existing" in
    comment)
      gh issue comment "$existing" "${gh_args[@]+"${gh_args[@]}"}" --body-file "$body_file" >/dev/null
      emit "$existing" commented
      ;;
    update)
      gh issue edit "$existing" "${gh_args[@]+"${gh_args[@]}"}" --body-file "$body_file" >/dev/null
      emit "$existing" updated
      ;;
    skip)
      emit "$existing" skipped
      ;;
  esac
  exit 0
fi

# One --label per name; an empty list creates an unlabelled issue.
label_args=()
if [ -n "$labels" ]; then
  IFS=',' read -r -a names <<<"$labels"
  for name in "${names[@]}"; do
    name="${name#"${name%%[![:space:]]*}"}"
    name="${name%"${name##*[![:space:]]}"}"
    [ -n "$name" ] && label_args+=(--label "$name")
  done
fi
url="$(gh issue create "${gh_args[@]+"${gh_args[@]}"}" --title "$title" --body-file "$body_file" \
         "${label_args[@]+"${label_args[@]}"}")"
number="${url##*/}"
milestone="$(current_milestone)" || milestone=""
if [ -z "$milestone" ] || ! gh api --method PATCH \
     "repos/${repo:-$(gh repo view --json nameWithOwner --jq .nameWithOwner)}/issues/$number" \
     -F milestone="${milestone%% *}" --silent 2>/dev/null; then
  echo "::warning::#$number was filed without a milestone; give it the current one"
fi
if [ -n "$issue_type" ]; then
  target="${repo:-$(gh repo view --json nameWithOwner --jq .nameWithOwner)}"
  if ! gh api --method PATCH "repos/$target/issues/$number" \
         -f type="$issue_type" --silent 2>/dev/null; then
    echo "::warning::#$number was filed without its issue type ($issue_type); set it at pickup with scripts/gh/fields.sh"
  fi
fi
emit "$number" created

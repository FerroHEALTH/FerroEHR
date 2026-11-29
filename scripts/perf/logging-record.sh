#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The release's logging performance record (EHDS Annex II 1.1, Annex III
# point 2), the asset `finalize-release` requires of every release.
#
# A final release attaches the evaluation scripts/perf/audit.sh wrote, and a
# release without one is refused, as the evaluation fails closed. A release
# candidate's performance job is advisory (docs/release.md), so its record
# always exists: the evaluation when it ran, or a record that it did not and
# why, each followed by the gate's advisory verdict. No specification names
# the record's form: our own design.
#
# Usage:
#   scripts/perf/logging-record.sh <tag> <prerelease: true|false> <summary.md> <advisory.md> <out.md>
#       <summary.md> is audit.sh's summary, absent when it did not complete;
#       <advisory.md> the gate's advisory section, absent on a final tag.
#       AUDIT_OUTCOME names the evaluation step's outcome (success, failure,
#       skipped, cancelled) for a record that the evaluation did not complete.
#   scripts/perf/logging-record.sh --self-test
# Exit 0 with <out.md> written; 1 on a final tag whose evaluation did not
# complete; 2 on a usage error.
set -euo pipefail

usage() {
  sed -n '/^# Usage:$/,/^# Exit/p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//' >&2
  exit 2
}

record() {
  [[ "$#" -eq 5 ]] || usage
  local tag="$1" prerelease="$2" summary="$3" advisory="$4" out="$5"
  if [[ -s "$summary" ]]; then
    cp "$summary" "$out"
  elif [[ "$prerelease" == true ]]; then
    {
      echo "# Logging performance evaluation of FerroEHR $tag"
      echo
      echo "The evaluation of the logging component (scripts/perf/audit.sh, access log off against on) did not complete in this release candidate's run (step outcome: ${AUDIT_OUTCOME:-unknown}), so no claim of website/book/src/compliance/logging-performance.md is judged here. The run artifact \`perf-guard\` holds what it wrote. A release candidate's performance job is advisory; the final release attaches a completed evaluation or is not published."
    } >"$out"
  else
    echo "::error::logging-record: the evaluation of $tag did not complete, and a final release attaches a completed one" >&2
    return 1
  fi
  if [[ "$prerelease" == true ]]; then
    if [[ -s "$advisory" ]]; then
      { echo; cat "$advisory"; } >>"$out"
    else
      printf '\n### Performance (advisory)\n\nThe performance gate gave no verdict in this run.\n' >>"$out"
    fi
  fi
}

self_test() {
  local dir fails=0
  dir="$(mktemp -d)"
  check() { # <label> <want-exit> <want-in-file> <args...>
    local label="$1" want="$2" needle="$3" got=0
    shift 3
    record "$@" >/dev/null 2>&1 || got=$?
    if [[ "$got" != "$want" ]] || { [[ -n "$needle" ]] && ! grep -qF "$needle" "${@: -1}"; }; then
      echo "logging-record self-test: $label: exit $got, want $want" >&2
      fails=$((fails + 1))
    fi
  }
  printf '# Evaluation\n\nEvery claim holds.\n' >"$dir/summary.md"
  printf '### Performance (advisory)\n\nunjudged\n' >"$dir/advisory.md"
  check "a final release attaches the evaluation" 0 "Every claim holds." v1.0.0 false "$dir/summary.md" "$dir/none" "$dir/final.md"
  check "a final release with no evaluation is refused" 1 "" v1.0.0 false "$dir/none" "$dir/none" "$dir/refused.md"
  check "a candidate's evaluation carries the verdict" 0 "unjudged" v1.0.0-rc1 true "$dir/summary.md" "$dir/advisory.md" "$dir/rc.md"
  AUDIT_OUTCOME=failure check "an unjudged candidate still has a record" 0 "did not complete in this release candidate's run (step outcome: failure)" \
    v1.0.0-rc1 true "$dir/none" "$dir/advisory.md" "$dir/rc-none.md"
  check "a candidate with neither still has a record" 0 "gave no verdict" v1.0.0-rc1 true "$dir/none" "$dir/none" "$dir/rc-bare.md"
  rm -rf "${dir:?}"
  [[ "$fails" == 0 ]] || { echo "logging-record self-test FAILED ($fails)" >&2; exit 1; }
  echo "logging-record: self-test OK (a final release attaches the evaluation or is refused, a candidate always has a record with its verdict)"
}

[[ "$#" -ge 1 ]] || usage
case "$1" in
--self-test) self_test ;;
*) record "$@" ;;
esac

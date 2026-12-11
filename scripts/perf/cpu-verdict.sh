#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The verdict of the hot-path CPU budget over its nightly rounds (#6321,
# #7215).
#
# Each round leaves round-<n>.log, the budget test's table rows
# (`path | share (<= ceiling) | reference | ...`) and its messages, and
# round-<n>.model, the runner's CPU model (/proc/cpuinfo `model name`).
# A share is the request's CPU over a reference timed on the same thread,
# and that ratio moves with the CPU model (#7215), so:
#   - a round on a model MODELS does not list is unjudged, as is a round the
#     test refused as too noisy; an empty MODELS judges every model;
#   - a path's figure is the median of its shares over the judged rounds, and
#     the verdict fails when a median is above the path's ceiling and at
#     least two judged rounds are, so one slow runner never carries a breach
#     alone (#7413);
#   - a round that reported no table is lost and judges nothing;
#   - with no judged round left, the verdict fails when a round was lost and
#     passes with a warning when every round ran on an uncalibrated model.
# The ceilings in app/ferroehr-rest/tests/it/statement_budget/cpu.rs are set
# from the shares of judged models only. No specification governs this: our
# own design.
#
# Usage: scripts/perf/cpu-verdict.sh <round-dir> [models-file]
#        scripts/perf/cpu-verdict.sh --self-test
#   models-file defaults to scripts/perf/cpu-budget-models.txt: one CPU model
#   a line, `#` comments. Prints a Markdown summary on stdout. Exit 0 when
#   every judged median holds, 1 when one does not or no round measured, 2 on
#   a usage or data error.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
readonly HERE
readonly NOISY='the runner was too noisy to judge'

usage() {
  echo "usage: $0 <round-dir> [models-file] | --self-test" >&2
  exit 2
}

# calibrated MODELS_FILE MODEL: whether MODEL is listed, or the list is empty.
calibrated() {
  local file="$1" model="$2" listed
  listed="$(grep -v '^[[:space:]]*#' "$file" | sed -e 's/[[:space:]]*$//' -e '/^$/d' || true)"
  [ -z "$listed" ] && return 0
  grep -Fxq -- "$model" <<<"$listed"
}

verdict() {
  local dir="$1" models="$2"
  [ -d "$dir" ] || { echo "error: $dir is no directory" >&2; exit 2; }
  [ -f "$models" ] || { echo "error: $models does not exist" >&2; exit 2; }
  local -a logs
  shopt -s nullglob
  logs=("$dir"/round-*.log)
  shopt -u nullglob
  ((${#logs[@]} > 0)) || { echo "error: $dir holds no round-*.log" >&2; exit 2; }

  local judged_tables="" judged=0 lost=0 unjudged=0 log round model
  echo "| round | CPU model | outcome |"
  echo "|---|---|---|"
  for log in "${logs[@]}"; do
    round="${log##*/}"; round="${round%.log}"
    model="$(head -n1 "$dir/$round.model" 2>/dev/null || true)"
    model="${model:-unrecorded}"
    if ! grep -Eq ' \| [0-9]+ \(<= [0-9]+\) \| ' "$log"; then
      lost=$((lost + 1)); echo "| $round | $model | lost: no table |"
    elif grep -Fq "$NOISY" "$log"; then
      unjudged=$((unjudged + 1)); echo "| $round | $model | unjudged: too noisy |"
    elif ! calibrated "$models" "$model"; then
      unjudged=$((unjudged + 1)); echo "| $round | $model | unjudged: uncalibrated model |"
    else
      judged=$((judged + 1)); echo "| $round | $model | judged |"
      judged_tables+="$(awk -v r="$round" -F' \\| ' '
        $2 ~ /^[0-9]+ \(<= [0-9]+\)$/ && !seen[$1]++ {
          split($2, s, /[ ()<=]+/); print r "\t" $1 "\t" s[1] "\t" s[2]
        }' "$log")"$'\n'
    fi
  done
  echo
  if ((judged == 0)); then
    if ((lost > 0)); then
      echo "no round measured: $lost lost, $unjudged unjudged"
      return 1
    fi
    echo "::warning::no round ran on a calibrated CPU model; nothing is judged"
    return 0
  fi
  if ((judged == 1)); then
    echo "::warning::one judged round: a path is over only when two judged rounds are"
    echo
  fi
  printf '%s' "$judged_tables" | sed '/^$/d' | sort -t$'\t' -k2,2 -k3,3n | awk -F'\t' '
    function flush(   m, k) {
      if (path == "") return
      k = int(n / 2) + 1
      m = (n % 2) ? v[k] : (v[k - 1] + v[k]) / 2
      if (m > ceiling && above >= 2) {
        status = "**over**"; over++
      } else if (m > ceiling) {
        status = "one round above, not judged over"
      } else {
        status = "ok"
      }
      printf "| %s | %s | %s | %s |\n", path, m, ceiling, status
    }
    BEGIN { print "| path | median share | ceiling | |"; print "|---|---:|---:|---|" }
    $2 != path { flush(); path = $2; n = 0; above = 0; ceiling = $4 }
    { v[++n] = $3; if ($3 > ceiling) above++ }
    END { flush(); printf "\n%d of the paths are over their ceiling\n", over; exit (over > 0) }
  '
}

# The self-test: recorded rounds and built ones, each with the verdict and the
# summary line it must give.
self_test() {
  local work data="$HERE/testdata/cpu-verdict/47735109293" fails=0 cases=0
  work="$(mktemp -d)"
  trap 'rm -rf "$work"' RETURN
  : > "$work/none.txt"
  printf '# calibrated\nModel A\n' > "$work/a.txt"

  # One table row as the verdict prints it, from its cells.
  row() {
    printf '| %s ' "$@"
    printf '|'
  }

  check() {
    local name="$1" dir="$2" models="$3" want_status="$4" want_line="$5" out status=0
    cases=$((cases + 1))
    out="$(verdict "$dir" "$models" 2>&1)" || status=$?
    if [ "$status" -ne "$want_status" ] || ! grep -Fq -- "$want_line" <<<"$out"; then
      echo "self-test FAILED: $name (exit $status, wanted $want_status and '$want_line')" >&2
      echo "$out" >&2
      fails=$((fails + 1))
    fi
  }

  # Run 47735109293: round 2 breached three read ceilings, rounds 1 and 3 did
  # not; the median outvotes it.
  check "47735109293, every model judged" "$data" "$work/none.txt" 0 "$(row "read JSON" 431 680 ok)"
  check "47735109293, the breach outvoted" "$data" "$work/none.txt" 0 "0 of the paths are over"

  # The same rounds with round 2 on an uncalibrated model: it is unjudged.
  mkdir "$work/model"
  cp "$data"/round-*.log "$work/model/"
  echo "Model A" > "$work/model/round-1.model"
  echo "Model B" > "$work/model/round-2.model"
  echo "Model A" > "$work/model/round-3.model"
  check "47735109293, round 2 uncalibrated" "$work/model" "$work/a.txt" 0 "$(row round-2 "Model B" "unjudged: uncalibrated model")"
  check "47735109293, judged on rounds 1 and 3" "$work/model" "$work/a.txt" 0 "$(row "read JSON" 416.5 680 ok)"

  # Two rounds of three over one ceiling: the median is over.
  mkdir "$work/two"
  cp "$data"/round-*.log "$work/two/"
  sed 's/^read JSON | 402 /read JSON | 700 /' "$data/round-1.log" > "$work/two/round-1.log"
  check "two rounds over one ceiling" "$work/two" "$work/none.txt" 1 "$(row "read JSON" 700 680 "**over**")"

  # Run 48698027897 (#7413): one round on the calibrated model, slow on
  # every path. Alone it carries no breach, but it still counts towards one.
  mkdir "$work/one"
  cp "$data"/round-*.log "$work/one/"
  sed 's/^read JSON | 402 /read JSON | 700 /' "$data/round-1.log" > "$work/one/round-1.log"
  echo "Model A" > "$work/one/round-1.model"
  echo "Model B" > "$work/one/round-2.model"
  echo "Model B" > "$work/one/round-3.model"
  check "one judged round above" "$work/one" "$work/a.txt" 0 "$(row "read JSON" 700 680 "one round above, not judged over")"
  check "one judged round says so" "$work/one" "$work/a.txt" 0 "one judged round: a path is over only when two"
  echo "Model A" > "$work/one/round-3.model"
  check "two judged rounds, one above" "$work/one" "$work/a.txt" 0 "$(row "read JSON" 565.5 680 ok)"
  sed 's/^read JSON | [0-9]* /read JSON | 2000 /' "$data/round-1.log" > "$work/one/round-1.log"
  check "two judged rounds, a median over from one" "$work/one" "$work/a.txt" 0 "$(row "read JSON" 1215.5 680 "one round above, not judged over")"
  sed 's/^read JSON | [0-9]* /read JSON | 700 /' "$data/round-3.log" > "$work/one/round-3.log"
  check "two judged rounds, both above" "$work/one" "$work/a.txt" 1 "$(row "read JSON" 1350 680 "**over**")"

  # Every round on an uncalibrated model: nothing judged, a warning.
  mkdir "$work/foreign"
  cp "$data"/round-*.log "$work/foreign/"
  check "no calibrated model" "$work/foreign" "$work/a.txt" 0 "nothing is judged"

  # A round too noisy to judge is unjudged.
  mkdir "$work/noisy"
  cp "$data"/round-*.log "$work/noisy/"
  echo "$NOISY: [\"read JSON: 1300 ‰\"]" >> "$work/noisy/round-3.log"
  check "a noisy round" "$work/noisy" "$work/none.txt" 0 "$(row round-3 unrecorded "unjudged: too noisy")"

  # A lost round judges nothing; with every round lost the verdict fails.
  mkdir "$work/lost" "$work/gone"
  cp "$data"/round-*.log "$work/lost/"
  : > "$work/lost/round-2.log"
  check "one round lost" "$work/lost" "$work/none.txt" 0 "$(row round-2 unrecorded "lost: no table")"
  for n in 1 2 3; do : > "$work/gone/round-$n.log"; done
  check "every round lost" "$work/gone" "$work/none.txt" 1 "no round measured: 3 lost"

  if ((fails > 0)); then
    echo "cpu-verdict.sh self-test: $fails of $cases cases failed" >&2
    return 1
  fi
  echo "cpu-verdict.sh self-test: $cases cases passed"
}

case "${1:-}" in
--self-test) self_test ;;
"") usage ;;
*) verdict "$1" "${2:-$HERE/cpu-budget-models.txt}" ;;
esac

#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The records a visitor of the sandbox meets are invented and believable
# (#8892): this check renders the compositions of every demo patient from the
# facts under scripts/sandbox/seed/clinical/, as reseed.sh does, and refuses a
# vital sign outside the range that occurs at the patient's age, a date before
# the birth, after the death or after the run, an element that only repeats its
# own name, and a composition without a named composer and a time.
#
# Every patient has facts, except the one whose EHR is created first: it holds
# the generated example of each template, and its name says so. No generated
# example is committed into another patient's EHR.
#
# The ranges are wide on purpose: they tell a value a person can have from a
# generated one. They are no clinical reference.
#
# Usage:
#   scripts/checks/sandbox-seed-records.sh
#   scripts/checks/sandbox-seed-records.sh --self-test
set -euo pipefail

# shellcheck source=scripts/lib/guard-args.sh
. "$(dirname "$0")/../lib/guard-args.sh"
guard_known_flags "[--self-test]" "--self-test" "$@"

cd "$(dirname "$0")/../.."

today=$(($(date -u +%s) / 86400 * 86400))

# The findings in one patient's rendered record, one line each. Standard input is
# what render.jq writes; $1 the PERSON, $2 the date of death or nothing.
findings() {
  jq -rR --argjson today "$today" --slurpfile person "$1" --arg death "$2" -n '
    def day($d): $today + ($d | tonumber) * 86400 | strftime("%Y-%m-%d");
    def days: .[0:10] | strptime("%Y-%m-%d") | mktime / 86400;
    ([$person[0].details.items[] | select(.name.value == "Date of birth") | .value.value
      | gsub("__DATE:(?<d>-?[0-9]+)__"; day(.d))] | first) as $birth
    | (if $death == "" then day("0") else $death end) as $end
    # Each range for a first year of life, a child and an adult.
    | {"Systolic": [[40, 120], [70, 150], [80, 220]], "Diastolic": [[20, 80], [35, 95], [40, 120]],
       "Pulse/Heart beat": [[80, 200], [45, 150], [40, 150]], "Respiration": [[20, 70], [10, 45], [8, 40]],
       "Temperature": [[35, 41], [35, 41], [34, 41]], "SpO₂": [[80, 100], [80, 100], [80, 100]],
       "Weight": [[0.4, 14], [7, 110], [35, 200]], "Height/Length": [[25, 90], [65, 200], [135, 215]]} as $ranges
    | [inputs | split("\t") | {label: .[0], body: (.[1] | fromjson)}] as $record
    | (if [$record[] | select(.label == "vital signs")] | length < 2 then "fewer than two readings of vital signs" else empty end),
      ($record[] | .label as $label | .body
        | (if (.composer.name // "") == "" or .context.start_time.value == null
           then "\($label) names no composer or no time" else empty end),
          (.. | objects | select(._type? == "DV_DATE_TIME") | .value
            | if .[0:10] < $birth then "\($label) is dated \(.), before the birth on \($birth)"
              elif .[0:10] > $end then "\($label) is dated \(.), after \($end)" else empty end),
          (.. | objects | select(._type? == "ELEMENT") | select(.value.value? == .name.value)
            | "\($label) holds the placeholder \"\(.name.value)\""),
          (.content[]? | select(._type == "OBSERVATION") | .name.value as $observation | .data.events[]
            | ((.time.value | days) - ($birth | days)) as $age
            | (if $age < 366 then 0 elif $age < 6575 then 1 else 2 end) as $group
            | (.data.items[] | select(._type == "ELEMENT")
                | (.value.numerator // .value.magnitude // empty) as $value
                | (if .name.value == "Rate" then $observation else .name.value end) as $name
                | ($ranges[$name] // error("no range for \($name)"))[$group] as [$low, $high]
                | if $value < $low or $value > $high
                  then "\($label): \($name) \($value) is outside \($low) to \($high) at \($age) days of age" else empty end),
              (.data.items | map({key: .name.value, value: .value.magnitude?}) | from_entries
                | if .Systolic != null and .Systolic - .Diastolic < 15
                  then "\($label): blood pressure \(.Systolic)/\(.Diastolic)" else empty end)))'
}

# Checks the seed under $1, or only its patient $2; the exit status says whether it
# holds.
check() {
  local seed="$1" only="${2:-}" entry subject facts rendered found death slot rc=0
  rendered="$(mktemp)"
  while read -r entry; do
    subject=$(jq -r '.subject' <<< "$entry")
    facts=$(jq -r '.clinical // empty' <<< "$entry")
    slot=$(jq -r '.slot' <<< "$entry")
    if [[ "$(jq -r '.created_first // false' <<< "$entry")" == true ]]; then
      jq -e '.name.value | test("generated values")' "$seed/$(jq -r '.person' <<< "$entry")" > /dev/null || {
        echo "::error::$subject holds the generated examples and its name does not say so" >&2
        rc=1
      }
      continue
    fi
    if jq -e --argjson s "$slot" '[.adl14_templates[], .adl2.templates[] | select((.slug // "") | startswith("death-") | not)
        | .ehrs[]] + [.flat_compositions[].ehr] | index($s) != null' "$seed/manifest.json" > /dev/null; then
      echo "::error::a generated example is committed into the EHR of $subject" >&2
      rc=1
    fi
    if [[ -z "$facts" ]]; then
      echo "::error::$subject names no clinical facts" >&2
      rc=1
      continue
    fi
    death=""
    while read -r body; do
      death=$(jq -r '[.. | objects | select(.name?.value? == "Date/time of death") | .value.value[0:10]] | first // empty' \
        "$seed/compositions/$(basename "$body")")
    done < <(jq -r --argjson s "$slot" '.adl14_templates[] | select((.slug | startswith("death-")) and (.ehrs | index($s) != null)) | .example' "$seed/manifest.json")
    jq -r --argjson today "$today" -f "$seed/clinical/render.jq" "$seed/$facts" > "$rendered" || rc=1
    found=$(findings "$seed/$(jq -r '.person' <<< "$entry")" "$death" < "$rendered") || rc=1
    if [[ -n "$found" ]]; then
      while read -r line; do echo "::error file=$seed/$facts::$subject: $line" >&2; done <<< "$found"
      rc=1
    fi
  done < <(jq -c --arg only "$only" '.ehrs | to_entries[] | .value + {slot: .key}
    | select($only == "" or .subject == $only)' "$seed/manifest.json")
  rm -f "$rendered"
  return "$rc"
}

if [[ "${1:-}" == --self-test ]]; then
  work="$(mktemp -d)"
  trap 'rm -rf "$work"' EXIT
  failed=0
  # $1 the case, $2 the patient, $3 the file under the seed, $4 the jq edit, $5 what
  # the finding says.
  refuses() {
    rm -rf "$work/seed"
    cp -R scripts/sandbox/seed "$work/seed"
    jq "$4" "scripts/sandbox/seed/$3" > "$work/seed/$3"
    if check "$work/seed" "sandbox-patient-$2" 2> "$work/out"; then
      echo "self-test: $1 was not refused" >&2
      failed=1
    elif ! grep -qF -- "$5" "$work/out"; then
      echo "self-test: $1 was refused for another reason:" >&2
      cat "$work/out" >&2
      failed=1
    fi
  }
  facts=clinical/patient-01.json
  refuses "a generated blood pressure" 01 "$facts" '.vital_signs[0].systolic = 499.5' "Systolic 499.5 is outside"
  refuses "an adult's pulse in a newborn" 09 clinical/patient-09.json '.vital_signs[0].pulse = 62' "Pulse/Heart beat 62 is outside"
  refuses "a pressure turned around" 01 "$facts" '.vital_signs[0].diastolic = 118 | .vital_signs[0].systolic = 110' "blood pressure 110/118"
  refuses "a problem before the birth" 01 "$facts" '.problems[0].onset = "1970-01-01"' "before the birth"
  refuses "a letter after the death" 21 clinical/patient-21.json '.letters[0].day = "2026-12-24"' "after 2026-11-27"
  refuses "a reading after the run" 01 "$facts" '.vital_signs[0].day = 3' "vital signs is dated"
  refuses "a placeholder" 01 "$facts" '.medicines[0].name = "Medication item"' "holds the placeholder"
  refuses "a letter without a composer" 01 "$facts" '.letters[0].by = ""' "names no composer"
  refuses "a generated example in a patient's record" 04 manifest.json '.adl14_templates[0].ehrs += [3]' "committed into the EHR of sandbox-patient-04"
  refuses "a patient without facts" 05 manifest.json 'del(.ehrs[4].clinical)' "sandbox-patient-05 names no clinical facts"
  [[ "$failed" == 0 ]] || exit 1
  echo "self-test: every unbelievable record is refused"
  exit 0
fi

check scripts/sandbox/seed || exit 1
echo "the records of the sandbox's patients hold"

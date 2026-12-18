#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
#
# The SemVer judge of the eleven published openehr-* crates
# (.claude/rules/crates-publishing.md, #5353). The rule is The Cargo Book,
# "SemVer Compatibility" (https://doc.rust-lang.org/cargo/reference/semver.html)
# alone: a 0.y.z release "can treat changes in "y" as a major release, and "z"
# as a minor release", and "0.0.z releases are always major changes".
# cargo-semver-checks (https://github.com/obi1kenobi/cargo-semver-checks)
# compares each crate's public API in the tree with its newest release on
# crates.io, the baseline: main carries the last published version, or the
# planned one between the release pull request and the tag (#4555, #7091). A public
# dependency moved to another compatibility line (scripts/lib/public-deps.sh)
# breaks a crate where the judge cannot see it, so it counts as a break.
#
# Each crate is judged on the judge's default feature set (every feature but
# the unstable-named ones, which here is every feature) and, for a crate with
# features, on --only-explicit-features, what a dependant built with
# `default-features = false` compiles against: the cargo-semver-checks README
# (v0.51.0) says it does not catch "breaking changes that exist when only a
# subset of all crate features are activated". The same README says it does
# not catch "breaking type changes, for example in the type of a field or
# function parameter" on any feature set, so beside it cargo-public-api diffs
# each crate's public items, every feature on, against the same release: an
# item it reports removed or changed is a break, one it reports added an
# addition (#6998). That diff builds rustdoc JSON, which needs a nightly
# toolchain: the fuzz nightly docs/VERSIONS.md pins, which the toolchain
# watcher keeps building every published crate.
#
# No specification governs where the judge runs: our own design. CI runs
# `report` on a pull request and in the merge queue, publish-crates.sh plan
# takes the version from `next`, and scripts/release/plan.sh runs `check`
# over the version the release stamps.
#
#   semver.sh report
#       Judge the tree and say what the next publish needs; refuse nothing a
#       later stamp can still answer. Exit 1 only when the judge cannot judge.
#   semver.sh next <published>
#       Print the lockstep version that follows <published> for the change
#       the judge finds: 0.1.0 while <published> is 0.0.z (owner decision
#       2026-11-10, #5353), then 0.(y+1).0 for a break and 0.y.(z+1) for a
#       compatible change.
#   semver.sh check <version>
#       Exit 1 when publishing <version> does not answer the change since
#       each crate's newest release.
#   semver.sh --pin
#       Print the cargo-semver-checks version docs/VERSIONS.md pins.
#   semver.sh --install-public-api
#       Install the nightly and the cargo-public-api version docs/VERSIONS.md
#       pins, each only when missing.
#   semver.sh --self-test
#       Prove the version arithmetic, the summary reading and the diff reading
#       offline.
#
# The installed cargo-semver-checks and cargo-public-api must be the pinned
# versions. Exit 2 on a
# usage or setup error. Every match reads a here-string
# (scripts/checks/pipe-early-exit.sh).
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"
# shellcheck source=scripts/lib/public-deps.sh
. scripts/lib/public-deps.sh

readonly AGENT='User-Agent: ferroehr-semver (scripts/checks/semver.sh)'

usage() {
  echo "usage: semver.sh report | next <published> | check <version> | --pin | --install-public-api | --self-test" >&2
  exit 2
}

# The Pin cell of the row of tool $1 (default cargo-semver-checks) in
# docs/VERSIONS.md.
pin() {
  awk -F'|' -v tool="${1:-cargo-semver-checks}" '{ k = $2; gsub(/[` ]/, "", k) } k == tool { v = $3; sub(/\(.*/, "", v); gsub(/[^0-9.]/, "", v); print v; exit }' docs/VERSIONS.md
}

# The nightly the public-API diff builds rustdoc JSON with: the fuzz toolchain
# docs/VERSIONS.md pins.
nightly() {
  # shellcheck disable=SC2016 # the backticks are the table cell's, not a command
  sed -nE 's/^\| Fuzz toolchain \| `(nightly-[0-9]{4}-[0-9]{2}-[0-9]{2})`.*/\1/p' docs/VERSIONS.md
}

# The pinned cargo-public-api version and nightly, on one line; fatal when
# docs/VERSIONS.md pins either nowhere.
public_api_pins() {
  local want toolchain
  want="$(pin cargo-public-api)"
  toolchain="$(nightly)"
  [[ -n "$want" && -n "$toolchain" ]] || { echo "semver: docs/VERSIONS.md pins no cargo-public-api or no fuzz nightly" >&2; exit 2; }
  echo "$want $toolchain"
}

# Install the pinned nightly and cargo-public-api, each only when missing.
install_public_api() {
  local want toolchain
  read -r want toolchain <<<"$(public_api_pins)"
  rustup run "$toolchain" rustc --version >/dev/null 2>&1 || rustup toolchain install "$toolchain" --profile minimal
  [[ "$(cargo public-api --version 2>/dev/null || true)" == "cargo-public-api $want" ]] ||
    cargo install --locked "cargo-public-api@$want"
}

require_public_api() {
  local want toolchain installed
  read -r want toolchain <<<"$(public_api_pins)"
  installed="$(cargo public-api --version 2>/dev/null)" || {
    echo "semver: cargo-public-api is not installed; run semver.sh --install-public-api" >&2
    exit 2
  }
  [[ "$installed" == "cargo-public-api $want" ]] || {
    echo "semver: found '$installed', docs/VERSIONS.md pins $want" >&2
    exit 2
  }
  rustup run "$toolchain" rustc --version >/dev/null 2>&1 || {
    echo "semver: the toolchain $toolchain is not installed; run semver.sh --install-public-api" >&2
    exit 2
  }
}

# The cargo arguments that diff crate $1's public items, every feature on,
# against its release $2 on crates.io, one per line.
public_api_args() {
  printf '%s\n' "+$(nightly)" public-api --package "$1" --all-features --color never diff "$2"
}

# `removed R changed C added A` from a cargo-public-api diff on stdin, one
# count per item; `unread` when a section header is missing, so a run that
# printed no diff never reads as an unchanged API.
read_api_diff() {
  awk '
    /^Removed items from the public API$/ { section = "removed"; seen++; next }
    /^Changed items in the public API$/ { section = "changed"; seen++; next }
    /^Added items to the public API$/ { section = "added"; seen++; next }
    section == "removed" && /^-/ { removed++ }
    section == "changed" && /^-/ { changed++ }
    section == "added" && /^\+/ { added++ }
    END {
      if (seen != 3) print "unread"
      else printf "removed %d changed %d added %d\n", removed, changed, added
    }
  '
}

# The level a read diff needs: a removed or changed item is a break, an added
# one an addition.
api_level() {
  local diff_counts="$1"
  local removed changed added
  read -r _ removed _ changed _ added <<<"$diff_counts"
  if [[ "$removed" -gt 0 || "$changed" -gt 0 ]]; then
    echo major
  elif [[ "$added" -gt 0 ]]; then
    echo minor
  else
    echo none
  fi
}

require_tool() {
  local want installed
  want="$(pin)"
  [[ -n "$want" ]] || { echo "semver: docs/VERSIONS.md pins no cargo-semver-checks version" >&2; exit 2; }
  if ! installed="$(cargo semver-checks --version 2>/dev/null)"; then
    echo "semver: cargo-semver-checks is not installed; install $want (cargo install --locked cargo-semver-checks@$want)" >&2
    exit 2
  fi
  [[ "$installed" == "cargo-semver-checks $want" ]] || {
    echo "semver: found '$installed', docs/VERSIONS.md pins $want" >&2
    exit 2
  }
}

# The crates.io API document at path $1 under /api/v1/crates/.
crates_io() {
  local api_path="$1"
  curl --proto '=https' --tlsv1.2 -sSL --fail --retry 4 --retry-connrefused \
    -H "$AGENT" "https://crates.io/api/v1/crates/$api_path"
}

# The newest stable release of crate $1 on crates.io, or nothing when
# crates.io answers 404: the crate has no release yet, and its first one is
# published by hand. Any other failure is fatal, because an unanswered request
# must not read as "never published".
newest_release() {
  local crate="$1" body version code
  body="$(mktemp)"
  code="$(curl --proto '=https' --tlsv1.2 -sSL --retry 4 --retry-connrefused \
    -H "$AGENT" -o "$body" -w '%{http_code}' "https://crates.io/api/v1/crates/$crate")" \
    || { rm -f "$body"; echo "semver: crates.io did not answer for $crate" >&2; exit 2; }
  if [[ "$code" == 404 ]]; then
    rm -f "$body"
    return 0
  fi
  [[ "$code" == 200 ]] || { rm -f "$body"; echo "semver: crates.io answered $code for $crate" >&2; exit 2; }
  version="$(jq -r '.crate.max_stable_version // empty' "$body")"
  rm -f "$body"
  [[ -n "$version" ]] || { echo "semver: $crate has no stable release on crates.io" >&2; exit 2; }
  echo "$version"
}

# The level of the step from $1 to $2 by Cargo's rule, as cargo-semver-checks
# classifies it: major when the left-most non-zero component moves, minor
# when the next one does, patch otherwise.
step_level() {
  local a="$1" b="$2" a1 a2 a3 b1 b2 b3
  IFS=. read -r a1 a2 a3 <<<"$a"
  IFS=. read -r b1 b2 b3 <<<"$b"
  if [[ "$a1" != "$b1" ]]; then
    echo major
  elif [[ "$a2" != "$b2" ]]; then
    if [[ "$b1" == 0 ]]; then echo major; else echo minor; fi
  elif [[ "$a3" != "$b3" ]]; then
    if [[ "$b1" == 0 && "$b2" == 0 ]]; then
      echo major
    elif [[ "$b1" == 0 ]]; then
      echo minor
    else
      echo patch
    fi
  else
    echo none
  fi
}

rank() {
  local level="$1"
  case "$level" in
  none | patch) echo 0 ;;
  minor) echo 1 ;;
  major) echo 2 ;;
  *) echo "semver: unknown level '$level'" >&2; exit 2 ;;
  esac
}

# The higher of two judged levels.
max_level() {
  local first="$1" second="$2"
  if [[ "$(rank "$first")" -ge "$(rank "$second")" ]]; then echo "$first"; else echo "$second"; fi
}

# The version after $1 for the judged level $2 (none, minor or major).
next_version() {
  local published="$1" needed="$2" x y z
  IFS=. read -r x y z <<<"$published"
  if [[ "$x" == 0 && "$y" == 0 ]]; then
    # NOTE: owner decision 2026-11-10 (#5353): the line leaves 0.0.z at its next publish.
    echo "0.1.0"
  elif [[ "$x" == 0 ]]; then
    if [[ "$needed" == major ]]; then echo "0.$((y + 1)).0"; else echo "0.$y.$((z + 1))"; fi
  else
    case "$needed" in
    major)
      echo "semver: a break past $published needs the major, which is an owner decision (.claude/rules/crates-publishing.md)" >&2
      return 1
      ;;
    minor) echo "$x.$((y + 1)).0" ;;
    *) echo "$x.$y.$((z + 1))" ;;
    esac
  fi
}

# `crate level` lines, one per `Checking` the judge's log on stdin printed,
# the level read from the `Summary` after it: major, minor or none. The
# colour codes a CI terminal adds around the status word are dropped first.
read_summaries() {
  awk '
    { gsub(/\033\[[0-9;]*m/, "") }
    $1 == "Checking" { crate = $2; next }
    $1 == "Summary" && crate != "" {
      level = "none"
      if ($0 ~ /requires new major version/) level = "major"
      else if ($0 ~ /requires new minor version/) level = "minor"
      print crate, level
      crate = ""
    }
  '
}

# The public dependency lines of crate $1 in the tree, and of release $2 of it.
tree_lines() {
  local crate="$1"
  manifest_requirements Cargo.toml "crates/$crate/Cargo.toml" | public_lines
}
release_lines() {
  local body
  body="$(crates_io "$1/$2/dependencies")" || { echo "semver: crates.io did not answer for $1 $2" >&2; exit 2; }
  jq -r '.dependencies[] | select(.kind == "normal") | "\(.crate_id) \(.req)"' <<<"$body" | public_lines
}

note() {
  echo "$*" >&2
  [[ -z "${GITHUB_STEP_SUMMARY:-}" ]] || echo "$*" >>"$GITHUB_STEP_SUMMARY"
}

# Judge every crate against its newest release, and print the level the
# change needs over the eleven (none, minor or major) on stdout, with the
# per-crate verdict on stderr. Exit 1 when the judge cannot judge a crate.
judge() {
  local crates crate newest baseline=() group selection log status got want level="none" moved diff
  local -a api
  require_tool
  require_public_api
  crates=()
  while read -r crate; do crates+=("$crate"); done < <(bash scripts/release/publish-crates.sh list)
  local -a judged=()
  for crate in "${crates[@]}"; do
    newest="$(newest_release "$crate")"
    if [[ -z "$newest" ]]; then
      note "semver: $crate has no release on crates.io yet, so there is nothing to judge it against"
      continue
    fi
    baseline+=("$crate $newest")
    judged+=("$crate")
  done
  crates=("${judged[@]}")
  log="$(mktemp)"
  # shellcheck disable=SC2064 # expand $log now
  trap "rm -f '$log'" RETURN
  # One judge run per baseline version and feature set; lockstep makes it
  # one version unless a crate was published on its own.
  while read -r newest; do
    for selection in default only-explicit; do
      group=()
      for crate in "${crates[@]}"; do
        grep -Fxq "$crate $newest" <<<"$(printf '%s\n' "${baseline[@]}")" || continue
        if [[ "$selection" == only-explicit ]] && ! grep -q '^\[features\]' "crates/$crate/Cargo.toml"; then
          continue
        fi
        group+=(--package "$crate")
      done
      [[ "${#group[@]}" -gt 0 ]] || continue
      local -a run=(check-release "${group[@]}" --baseline-version "$newest" --release-type patch --color never)
      [[ "$selection" == default ]] || run+=(--only-explicit-features)
      note "semver: judging $(( ${#group[@]} / 2 )) crate(s) against $newest on the $selection feature set"
      status=0
      cargo semver-checks "${run[@]}" </dev/null >"$log" 2>&1 || status=$?
      cat "$log" >&2
      got="$(read_summaries <"$log")"
      want=$(( ${#group[@]} / 2 ))
      if [[ "$(grep -c . <<<"$got" || true)" -ne "$want" ]]; then
        echo "::error::semver: cargo-semver-checks judged $(grep -c . <<<"$got" || true) of $want crates against $newest on the $selection feature set (exit $status); see its output above." >&2
        return 1
      fi
      while read -r crate got; do
        note "semver: $crate on the $selection feature set needs: $got"
        level="$(max_level "$level" "$got")"
      done <<<"$got"
    done
  done < <(printf '%s\n' "${baseline[@]}" | awk '{ print $2 }' | sort -u)
  for crate in "${crates[@]}"; do
    newest="$(awk -v c="$crate" '$1 == c { print $2 }' <<<"$(printf '%s\n' "${baseline[@]}")")"
    mapfile -t api < <(public_api_args "$crate" "$newest")
    note "semver: diffing the public items of $crate against $newest, every feature on"
    status=0
    # The nightly's own manifest lints are no gate of ours: the stable lanes
    # hold the warnings, and CI's CARGO_BUILD_WARNINGS=deny would fail the diff.
    CARGO_BUILD_WARNINGS=allow cargo "${api[@]}" </dev/null >"$log" 2>&1 || status=$?
    cat "$log" >&2
    diff="$(read_api_diff <"$log")"
    if [[ "$status" -ne 0 || "$diff" == unread ]]; then
      echo "::error::semver: cargo-public-api could not diff $crate against $newest (exit $status); see its output above." >&2
      return 1
    fi
    got="$(api_level "$diff")"
    note "semver: $crate's public items against $newest: $diff; needs: $got"
    level="$(max_level "$level" "$got")"
    moved="$(moved_lines "$(release_lines "$crate" "$newest")" "$(tree_lines "$crate")")"
    if [[ -n "$moved" ]]; then
      note "semver: $crate moves a public dependency to another line ($moved), a break"
      level=major
    fi
  done
  echo "$level"
}

# The newest published version of the set, as publish-crates.sh plan reads it.
newest_of_set() {
  local crate newest top="0.0.0" list
  list="$(bash scripts/release/publish-crates.sh list)"
  while read -r crate; do
    newest="$(newest_release "$crate")"
    [[ -n "$newest" ]] || continue
    top="$(printf '%s\n%s\n' "$top" "$newest" | sort -V | tail -n 1)"
  done <<<"$list"
  echo "$top"
}

# The words for a judged level.
describe() {
  case "$1" in
  major) echo "a break" ;;
  minor) echo "an addition" ;;
  *) echo "no change to the public API" ;;
  esac
}

do_report() {
  local level published next
  level="$(judge)"
  published="$(newest_of_set)"
  if next="$(next_version "$published" "$level")"; then
    note "semver: against $published the judge finds $(describe "$level"); the next publish stamps $next"
  else
    note "semver: against $published the judge finds $(describe "$level"), which the line cannot take without an owner decision"
  fi
}

do_next() {
  local published="$1" level=none
  [[ "$published" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || usage
  # A step out of 0.0.z answers every change, so the judge is not asked.
  [[ "$published" == 0.0.* ]] || level="$(judge)"
  next_version "$published" "$level"
}

do_check() {
  local version="$1" published needed step
  [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || usage
  published="$(newest_of_set)"
  if [[ "$version" == "$published" ]]; then
    note "semver: $version is the newest release; the publish uploads nothing new"
    return 0
  fi
  [[ "$(printf '%s\n%s\n' "$published" "$version" | sort -V | tail -n 1)" == "$version" ]] || {
    echo "::error::semver: $version is below the newest release $published" >&2
    return 1
  }
  needed="$(judge)"
  step="$(step_level "$published" "$version")"
  if [[ "$(rank "$needed")" -gt "$(rank "$step")" ]]; then
    echo "::error::semver: $published -> $version is a $step-level step, and the change needs $needed (The Cargo Book, SemVer Compatibility; .claude/rules/crates-publishing.md)" >&2
    return 1
  fi
  note "semver: $published -> $version ($step) answers the change ($needed)"
}

self_test() {
  local fails=0
  expect() {
    local case_name="$1" got="$2" want="$3"
    if [[ "$got" != "$want" ]]; then
      echo "self-test: $case_name: got '$got', want '$want'" >&2
      fails=$((fails + 1))
    fi
  }
  expect "0.0.z to 0.1.0 is a major step" "$(step_level 0.0.136 0.1.0)" major
  expect "0.0.z to 0.0.z+1 is a major step" "$(step_level 0.0.136 0.0.137)" major
  expect "0.y.z to 0.y.z+1 is a minor step" "$(step_level 0.1.0 0.1.1)" minor
  expect "0.y to 0.y+1 is a major step" "$(step_level 0.1.4 0.2.0)" major
  expect "x.y to x.y+1 is a minor step" "$(step_level 1.2.3 1.3.0)" minor
  expect "x.y.z to x.y.z+1 is a patch step" "$(step_level 1.2.3 1.2.4)" patch
  expect "the line leaves 0.0.z for 0.1.0" "$(next_version 0.0.136 none)" 0.1.0
  expect "a break on 0.0.z still goes to 0.1.0" "$(next_version 0.0.136 major)" 0.1.0
  expect "a compatible change on 0.y moves the patch" "$(next_version 0.1.3 none)" 0.1.4
  expect "an addition on 0.y moves the patch" "$(next_version 0.1.3 minor)" 0.1.4
  expect "a break on 0.y moves the minor" "$(next_version 0.1.3 major)" 0.2.0
  expect "an addition past 1.0 moves the minor" "$(next_version 1.2.3 minor)" 1.3.0
  expect "a break past 1.0 is refused" "$(next_version 1.2.3 major 2>/dev/null || echo refused)" refused
  expect "a minor-level need fits a 0.y patch step" "$([[ "$(rank minor)" -le "$(rank "$(step_level 0.1.0 0.1.1)")" ]] && echo fits)" fits
  expect "a break does not fit a 0.y patch step" "$([[ "$(rank major)" -le "$(rank "$(step_level 0.1.0 0.1.1)")" ]] || echo refused)" refused
  expect "the summaries are read per crate" "$(read_summaries <<'EOF'
    Checking openehr-base v0.1.0 -> v0.1.0 (assume patch change)
     Summary no semver update required
    Checking openehr-rm v0.1.0 -> v0.1.0 (assume patch change)
     Summary semver requires new major version: 1 major and 0 minor checks failed
    Checking openehr-its v0.1.0 -> v0.1.0 (assume patch change)
     Summary semver requires new minor version: 0 major and 2 minor checks failed
EOF
)" $'openehr-base none\nopenehr-rm major\nopenehr-its minor'
  expect "a coloured summary is read" "$(printf '\033[1m\033[32m    Checking\033[0m openehr-adl v0.0.136 -> v0.0.128 (assume patch change)\n\033[1m\033[32m     Summary\033[0m no semver update required\n' | read_summaries)" "openehr-adl none"
  local field
  # The diff of openehr-query 0.6.1 against 0.6.0: #6995 changed the type of
  # a field behind the `federation` feature, which cargo-semver-checks passed.
  field="$(read_api_diff <<'DIFF'
 Documenting openehr-query v0.0.128 (crates/openehr-query)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1m 13s
Removed items from the public API
=================================
(none)

Changed items in the public API
===============================
-pub openehr_query::federation::Directive::ids: alloc::vec::Vec<alloc::string::String>
+pub openehr_query::federation::Directive::ids: core::option::Option<alloc::vec::Vec<alloc::string::String>>

Added items to the public API
=============================
(none)
DIFF
)"
  expect "a field-type change behind a feature is read as changed" "$field" "removed 0 changed 1 added 0"
  expect "a field-type change behind a feature is a break" "$(api_level "$field")" major
  expect "the diff turns every feature on" "$(public_api_args openehr-query 0.6.0 | grep -cx -- --all-features)" 1
  expect "a removed item is a break" "$(api_level "$(read_api_diff <<'DIFF'
Removed items from the public API
=================================
-pub fn openehr_query::federation::to_federated_aql(&openehr_query::federation::Federated) -> alloc::string::String

Changed items in the public API
===============================
(none)

Added items to the public API
=============================
(none)
DIFF
)")" major
  expect "an added item is an addition" "$(api_level "$(read_api_diff <<'DIFF'
Removed items from the public API
=================================
(none)

Changed items in the public API
===============================
(none)

Added items to the public API
=============================
+pub fn openehr_query::federation::parse_listless(&str) -> bool
DIFF
)")" minor
  expect "an unchanged API needs nothing" "$(api_level "removed 0 changed 0 added 0")" none
  expect "a run that printed no diff is unread" "$(read_api_diff <<<"error: could not build rustdoc JSON")" unread
  expect "a caret line of 0.y" "$(compat_line 0.16.3)" 0.16
  expect "an exact line of 0.0.z" "$(compat_line "=0.0.7")" 0.0.7
  expect "a moved line is named" "$(moved_lines $'ferrohealth-secret 0.2' $'ferrohealth-secret 0.3')" "ferrohealth-secret 0.2->0.3"
  expect "a sibling is no public dependency" "$(public_dependency openehr-base && echo public || echo private)" private
  [[ -n "$(pin)" ]] || { echo "self-test: docs/VERSIONS.md pins no cargo-semver-checks" >&2; fails=$((fails + 1)); }
  [[ -n "$(pin cargo-public-api)" ]] || { echo "self-test: docs/VERSIONS.md pins no cargo-public-api" >&2; fails=$((fails + 1)); }
  [[ -n "$(nightly)" ]] || { echo "self-test: docs/VERSIONS.md pins no fuzz nightly" >&2; fails=$((fails + 1)); }
  if [[ "$fails" -gt 0 ]]; then
    echo "semver.sh self-test FAILED ($fails case(s))" >&2
    exit 1
  fi
  echo "semver.sh self-test OK"
}

case "${1:-}" in
report) [[ "$#" -eq 1 ]] || usage; do_report ;;
next) [[ "$#" -eq 2 ]] || usage; do_next "$2" ;;
check) [[ "$#" -eq 2 ]] || usage; do_check "$2" ;;
--pin) [[ "$#" -eq 1 ]] || usage; pin ;;
--install-public-api) [[ "$#" -eq 1 ]] || usage; install_public_api ;;
--self-test) [[ "$#" -eq 1 ]] || usage; self_test ;;
*) usage ;;
esac

#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Apply the spec-text patches under docs/specs/openehr/<C>/patches/ to a copy
# of each vendored component, and fail on any patch that does not apply.
#
# FerroTASK keeps the corrections of the PROC and CDS text as zero-context
# patches named <issue>-<slug>.patch after the FerroTASK issue that records
# the defect, each header opening with `Issue: #<issue>`. FerroEHR carries
# the same patches, with the hunks on the files it vendors, so the
# authored-BMM class-table test reads the corrected text.
# The vendored tree is never written: each component is copied, its patches
# applied in issue-number order, and the result left in the ignored
# target/specs-patched/openehr/<C>/. A patch already present in the text, or
# one that no longer applies, stops the run with "drop or rebase this patch",
# so an upstream fix or a moved pin is noticed. No openEHR spec governs this:
# our own design.
#
# Usage: scripts/checks/spec-patches.sh [--into DIR] [--self-test]
set -euo pipefail

# shellcheck source=scripts/lib/guard-args.sh
. "$(dirname "$0")/../lib/guard-args.sh"

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

# apply SPECS INTO: apply every component's patches; print each refusal.
apply() {
  local specs="$1" into="$2" scratch fail=0
  scratch="$(mktemp -d)"
  # The copy is outside any repository, so git apply reads paths against it.
  GIT_CEILING_DIRECTORIES="$(dirname "$scratch")" apply_in "$specs" "$into" "$scratch" || fail=1
  rm -rf "$scratch"
  return "$fail"
}

apply_in() {
  local specs="$1" into="$2" scratch="$3" tree component copy patch name named header fail=0 broken
  for tree in "$specs"/*/patches; do
    [[ -d "$tree" ]] || continue
    component="$(basename "$(dirname "$tree")")"
    copy="$scratch/$component"
    cp -R "$(dirname "$tree")" "$copy"
    rm -rf "$copy/patches"
    broken=0
    while IFS= read -r patch; do
      name="docs/specs/openehr/$component/patches/$(basename "$patch")"
      named="$(basename "$patch")"
      if [[ ! "$named" =~ ^([0-9]+)-[a-z0-9-]+\.patch$ ]]; then
        echo "$name: not named <issue>-<slug>.patch"
        broken=1
        continue
      fi
      header="$(awk '/^--- / { exit } { print }' "$patch")"
      grep -qxF "Issue: #${BASH_REMATCH[1]}" <<<"$header" ||
        echo "$name: the header does not open with Issue: #${BASH_REMATCH[1]}"
      if awk '/^@@ / { h = 1; next } /^(--- |\+\+\+ )/ { h = 0; next } h && /^ / { found = 1 } END { exit !found }' "$patch"; then
        echo "$name: a context line; patches are zero-context (-U0)"
        broken=1
        continue
      fi
      # A patch that only deletes lines has no anchor to reverse-apply against;
      # once present, its forward apply fails instead.
      if grep -qE '^\+[^+]|^\+$' "$patch" &&
        (cd "$copy" && git apply --unidiff-zero --whitespace=nowarn -R --check "$patch") >/dev/null 2>&1; then
        echo "$name is already present in the text: drop or rebase this patch"
        broken=1
        continue
      fi
      if ! (cd "$copy" && git apply --unidiff-zero --whitespace=nowarn "$patch") >/dev/null 2>&1; then
        echo "$name no longer applies to the pinned text: drop or rebase this patch"
        broken=1
      fi
    done < <(find "$tree" -mindepth 1 -maxdepth 1 -type f | awk -F/ '{ print $NF "\t" $0 }' | LC_ALL=C sort -t- -k1,1n -k2 | cut -f2-)
    if [[ "$broken" -ne 0 ]]; then
      fail=1
    else
      mkdir -p "$into"
      rm -rf "${into:?}/$component"
      mv "$copy" "$into/$component"
    fi
  done
  return "$fail"
}

self_test() {
  local work failed=0 d out
  work="$(mktemp -d)"
  # check_case NAME WANT GREP: run apply on $d, check its exit and output.
  check_case() {
    local want="$2" got=0
    out="$(apply "$d/specs" "$d/out" 2>&1)" || got=1
    if [[ "$got" -ne "$want" ]] || { [[ -n "${3:-}" ]] && ! grep -qF -- "$3" <<<"$out"; }; then
      echo "spec-patches self-test FAILED: $1 (exit $got): $out" >&2
      failed=1
    fi
  }
  fixture() {
    d="$work/$1"
    mkdir -p "$d/specs/C/patches"
    printf 'one\nthe attribute test\nthree\n' >"$d/specs/C/text.adoc"
    printf 'Issue: #7\nAttribution: not an openEHR publication.\n\n--- a/text.adoc\n+++ b/text.adoc\n@@ -2 +2 @@\n-the attribute test\n+the attribute value\n' \
      >"$d/specs/C/patches/7-value.patch"
  }
  fixture ok
  check_case "a patch that applies" 0
  grep -q "attribute value" "$d/out/C/text.adoc" || { echo "spec-patches self-test FAILED: the copy is not patched" >&2; failed=1; }
  grep -q "attribute test" "$d/specs/C/text.adoc" || { echo "spec-patches self-test FAILED: the vendored text was written" >&2; failed=1; }
  fixture present
  printf 'one\nthe attribute value\nthree\n' >"$d/specs/C/text.adoc"
  check_case "a patch already present" 1 "drop or rebase this patch"
  fixture moved
  printf 'one\nthe attribute other\nthree\n' >"$d/specs/C/text.adoc"
  check_case "a patch that no longer applies" 1 "drop or rebase this patch"
  fixture deletion
  printf 'Issue: #7\nAttribution: not an openEHR publication.\n\n--- a/text.adoc\n+++ b/text.adoc\n@@ -2 +1,0 @@\n-the attribute test\n' \
    >"$d/specs/C/patches/7-value.patch"
  check_case "a patch that only deletes a line" 0
  fixture misnamed
  mv "$d/specs/C/patches/7-value.patch" "$d/specs/C/patches/value.patch"
  check_case "a patch not named by its issue" 1 "not named"
  fixture header
  mv "$d/specs/C/patches/7-value.patch" "$d/specs/C/patches/8-value.patch"
  check_case "a header naming another issue" 0 "does not open with Issue: #8"
  rm -rf "$work"
  [[ "$failed" -eq 0 ]] || exit 1
  echo "spec-patches: self-test OK (6 fixtures)."
}

into="$root/target/specs-patched/openehr"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --self-test)
      self_test
      exit 0
      ;;
    --into)
      [[ $# -ge 2 ]] || { echo "usage: $0 [--into DIR] [--self-test]" >&2; exit 2; }
      into="$2"
      shift 2
      ;;
    *)
      echo "usage: $0 [--into DIR] [--self-test]" >&2
      exit 2
      ;;
  esac
done

out="$(apply "$root/docs/specs/openehr" "$into" 2>&1)" || {
  printf 'spec-patches: a patch does not apply:\n%s\n' "$out" >&2
  exit 1
}
if [[ -n "$out" ]]; then
  printf 'spec-patches: a patch is malformed:\n%s\n' "$out" >&2
  exit 1
fi
echo "spec-patches: OK ($(find "$root"/docs/specs/openehr/*/patches -name '*.patch' | wc -l | tr -d '[:space:]') patches applied into ${into#"$root"/})."

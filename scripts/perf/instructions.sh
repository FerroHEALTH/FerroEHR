#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The CPU instructions of each codec micro-path (#6007): the canonical JSON
# and XML parse and render of a COMPOSITION, over the lab composition and the
# IPS composition, the check of the IPS composition against its template, and
# its FLAT and STRUCTURED documents (#8200), each counted by callgrind in a
# release build and held to its ceiling in perf/instructions.ceilings.
#
# A count is deterministic for one binary on one platform, so the lane runs
# on Linux only, where valgrind runs. Only the path itself is counted:
# `--toggle-collect` collects inside the example's `measured` function and
# nowhere else. No openEHR spec governs the cost of the codec: our own design.
#
# Usage:
#   scripts/perf/instructions.sh            measure, report, fail on a ceiling
#   scripts/perf/instructions.sh --no-build measure the example already built
#
# With INSTRUCTIONS_TRACES=<dir>, each path's callgrind trace is kept there as
# <path>-<fixture>.out with its per-function breakdown (callgrind_annotate)
# beside it as <path>-<fixture>.txt, so a breach can be read by function
# (#6912). A path measured without a ceiling (`report`) prints the head of its
# breakdown as well: by function, by function with what it calls, and the
# callers of the allocator. The template check is also timed, and its
# cache misses are counted in the state a commit makes it in, to tell what it
# computes from what it waits for (#8372). The misses are those of a simulated
# cache of a fixed size, so they compare between machines; the times do not.
# Without it the traces go to a temporary directory and are removed.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

ceilings="perf/instructions.ceilings"
codec="target/release/examples/codec_instructions"
template="target/release/examples/template_instructions"
declare -A fixtures=(
  [lab]="corpus/templates/ckm/generic-lab-test-result.example.json"
  [ips]="crates/openehr-its/tests/vendor/openehr_sdk/composition/canonical_json/ips_canonical.json"
)
# The template of each fixture, for the paths that need one.
declare -A templates=(
  [ips]="crates/openehr-its/tests/fixtures/sdk/ips.v0.opt"
)

command -v valgrind >/dev/null || {
  echo "instructions: valgrind is not installed" >&2
  exit 2
}
if [[ "${1:-}" != "--no-build" ]]; then
  cargo build --locked --release -p openehr-its --example codec_instructions
  cargo build --locked --release -p openehr-sdt --example template_instructions
fi

if [[ -n "${INSTRUCTIONS_TRACES:-}" ]]; then
  out="$INSTRUCTIONS_TRACES"
  mkdir -p "$out"
else
  out="$(mktemp -d)"
  trap 'rm -f -v "$out"/*.out >/dev/null; rmdir "$out"' EXIT
fi

# The head of a trace's breakdown: each function alone, each with what it
# calls, and who calls the allocator how often.
breakdown() {
  local trace="$1" kind
  for kind in no yes; do
    echo "-- instructions by function, inclusive=$kind"
    callgrind_annotate --inclusive="$kind" --auto=no "$trace" 2>/dev/null \
      | awk '/^-+$/ { next } /%\)/ && n < 45 { print substr($0, 1, 220); n++ }'
  done
  echo "-- callers of the allocator"
  callgrind_annotate --inclusive=yes --tree=caller --auto=no "$trace" 2>/dev/null \
    | awk '/ < / { held[++n] = $0; next }
           / \* .*(malloc|realloc|calloc)/ { for (i = 1; i <= n && shown < 80; i++) { print substr(held[i], 1, 220); shown++ }; print substr($0, 1, 160) }
           { n = 0 }'
}

# The cache misses of the template check as in a commit: 32 KiB beside 1 MiB, the
# first two levels of the CI machines' cores.
misses() {
  local trace="$out/template-in-commit.out"
  valgrind --tool=callgrind --toggle-collect='*measured*' --cache-sim=yes \
    --I1=32768,8,64 --D1=32768,8,64 --LL=1048576,16,64 \
    --callgrind-out-file="$trace" "$template" template-in-commit "$@" 2>/dev/null
  awk '/^events:/ { for (i = 2; i <= NF; i++) at[$i] = i }
       /^summary:/ { printf "template check as in a commit: %d data reads, %d missed 32 KiB, %d missed 1 MiB\n",
                       $at["Dr"], $at["D1mr"], $at["DLmr"] }' "$trace"
  echo "-- reads missed in 1 MiB, by function"
  callgrind_annotate --show=DLmr --sort=DLmr --auto=no "$trace" 2>/dev/null \
    | awk '/^-+$/ { next } /%\)/ && n < 30 { print substr($0, 1, 220); n++ }'
}

over=0
printf '%-16s %-4s %15s %15s\n' path fix instructions ceiling
while read -r path fixture ceiling; do
  [[ -z "$path" || "$path" == \#* ]] && continue
  file="${fixtures[$fixture]:-}"
  [[ -n "$file" ]] || {
    echo "instructions: unknown fixture \`$fixture\`" >&2
    exit 2
  }
  run=("$codec" "$path" "$file")
  if [[ "$path" == template || "$path" == *flat* || "$path" == structured* ]]; then
    run=("$template" "$path" "$file" "${templates[$fixture]:?no template for $fixture}")
  fi
  trace="$out/$path-$fixture.out"
  valgrind --tool=callgrind --toggle-collect='*measured*' \
    --callgrind-out-file="$trace" "${run[@]}" 2>/dev/null
  count="$(awk '/^summary:/ { print $2 }' "$trace")"
  if [[ -n "${INSTRUCTIONS_TRACES:-}" ]]; then
    callgrind_annotate --inclusive=no "$trace" >"$out/$path-$fixture.txt" 2>&1 || true
  fi
  [[ -n "$count" ]] || {
    echo "instructions: no count for $path $fixture" >&2
    exit 2
  }
  verdict=""
  if [[ "$ceiling" != "report" && "$count" -gt "$ceiling" ]]; then
    verdict="  OVER"
    over=1
  fi
  printf '%-16s %-4s %15s %15s%s\n' "$path" "$fixture" "$count" "$ceiling" "$verdict"
  if [[ "$ceiling" == "report" && -n "${INSTRUCTIONS_TRACES:-}" ]]; then
    breakdown "$trace"
    if [[ "$path" == template ]]; then
      misses "$file" "${templates[$fixture]}"
      sed -n 's/^model name[[:space:]]*: /timed on /p' /proc/cpuinfo | sed -n 1p
      "$template" template-time "$file" "${templates[$fixture]}"
    fi
  fi
done <"$ceilings"

if [[ "$over" -ne 0 ]]; then
  echo "instructions: a codec path exceeds its ceiling in $ceilings" >&2
  exit 1
fi

#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The terminology the shipped FerroTERM serves has ONE canonical home, two
# directories the compose stacks, the ferroehr image and the conformance lane
# read: docker/terminology/seed/ (the licence-free shaped seed) and
# docker/terminology/hl7/ (HL7's own value sets, scripts/vendor/hl7-terminology.sh).
# The Helm chart carries one copy of both under files/terminology/, so
# `terminology.enabled=true` renders a ConfigMap without a repository checkout
# (a chart's `.Files` may only read files packaged with the chart, so a symlink
# or a path outside the chart directory cannot serve here). This guard holds
# the copy byte-identical, in both directions: a file added, removed or edited
# on either side fails until the other follows.
#
# Usage: scripts/checks/terminology-seed-drift.sh   (no arguments)
set -euo pipefail

# shellcheck source=scripts/lib/guard-args.sh
. "$(dirname "$0")/../lib/guard-args.sh"
guard_no_args "$@"
cd "$(dirname "$0")/../.."

readonly CANONICAL=(docker/terminology/seed docker/terminology/hl7)
readonly CHART_COPY=deploy/helm/ferroehr/files/terminology

names_in() { find "$@" -maxdepth 1 -name '*.json' -exec basename {} \; | sort; }

for dir in "${CANONICAL[@]}" "$CHART_COPY"; do
  [[ -d "$dir" ]] || { echo "terminology-seed-drift: missing $dir" >&2; exit 1; }
  # A directory that has gone empty would otherwise pass every comparison below
  # while the chart renders a ConfigMap without its content.
  [[ -n "$(names_in "$dir")" ]] || { echo "terminology-seed-drift: no *.json under $dir" >&2; exit 1; }
done

canonical_files=$(names_in "${CANONICAL[@]}")
chart_files=$(names_in "$CHART_COPY")

status=0
if [[ "$canonical_files" != "$chart_files" ]]; then
  echo "terminology-seed-drift: ${CANONICAL[*]} and $CHART_COPY hold different files" >&2
  diff <(printf '%s\n' "$canonical_files") <(printf '%s\n' "$chart_files") >&2 || true
  status=1
fi

for dir in "${CANONICAL[@]}"; do
  while IFS= read -r name; do
    [[ -f "${CHART_COPY}/${name}" ]] || continue
    if ! cmp -s "${dir}/${name}" "${CHART_COPY}/${name}"; then
      echo "terminology-seed-drift: ${CHART_COPY}/${name} differs from ${dir}/${name}" >&2
      { diff -u "${dir}/${name}" "${CHART_COPY}/${name}" || true; } | sed -n 1,20p >&2
      status=1
    fi
  done < <(names_in "$dir")
done

if [[ "$status" -ne 0 ]]; then
  echo "copy the canonical files over the chart's: cp docker/terminology/{seed,hl7}/*.json ${CHART_COPY}/" >&2
  exit 1
fi
echo "terminology-seed-drift: OK."

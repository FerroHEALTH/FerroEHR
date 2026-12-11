#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Vendor the FerroHEALTH specification drafts FerroTASK publishes into
# tools/openehr-codegen/vendor/drafts/: the PROC 2.0.0 and CDS 3.0.0 draft
# BMM schemas `openehr-codegen -- emit-drafts` generates into openehr-proc and
# openehr-cds (plan::drafts), each draft's record of its sources, and the
# worked examples the openehr-proc and openehr-cds draft tests read back.
#
# The source is FerroHEALTH/FerroTASK, each file at its pinned commit and
# checked against its sha256. The copy is verbatim; move the pin, re-run, then
# regenerate (`cargo run -p openehr-codegen -- emit-drafts`) in the same
# change (.claude/rules/vendored-corpora.md).
#
# Usage:
#   scripts/vendor/ferrotask-drafts.sh
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
# shellcheck source=scripts/vendor/lib/pinned.sh
. "$ROOT/scripts/vendor/lib/pinned.sh"

REPO="FerroHEALTH/FerroTASK"
DEST="$ROOT/tools/openehr-codegen/vendor/drafts"
RETRIEVED="2026-12-11"

# `commit path sha256` per file, by its path under docs/drafts/ in the
# repository at that commit.
PINS=(
  "07eed1cdaa3f8b852bcdf5e9d8d5d5ff74e451a1 cds/SOURCES.md b25946a6842c789141485607be3f1ca858de765e9236794434dadaf2d4c92f59"
  "07eed1cdaa3f8b852bcdf5e9d8d5d5ff74e451a1 cds/examples/cha2ds2_vasc.module.json 14bb24d394bfbc12d100c1256cb51064d8ad048826132c9b09dfc5878eea72b2"
  "07eed1cdaa3f8b852bcdf5e9d8d5d5ff74e451a1 cds/openehr_cds_3.0.0-draft.bmm.json f85340f86a58ce0e81d6633ff3fa6745f836197fe3a5c206921aa19fe5d27220"
  "07eed1cdaa3f8b852bcdf5e9d8d5d5ff74e451a1 proc/SOURCES.md 3e58a695c1a725a7b75a336edc7b3f280d7b1e3eced71e7c8b38021c5f354d4d"
  "07eed1cdaa3f8b852bcdf5e9d8d5d5ff74e451a1 proc/examples/sepsis_screening.work_plan.json f869e1b364d27a36b02e2c806452b075a10c2a5a557248bc1495c30c88641e64"
  "07eed1cdaa3f8b852bcdf5e9d8d5d5ff74e451a1 proc/openehr_proc_2.0.0-draft.bmm.json 760acd3a4d4905be18907e6fbb5431dd9379c9e1f1169c55eadf4646305a11fd"
)

pinned_require curl shasum

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

rows=()
for pin in "${PINS[@]}"; do
  read -r commit path sha <<<"$pin"
  pinned_fetch "https://raw.githubusercontent.com/${REPO}/${commit}/docs/drafts/${path}" \
    "$work/tree/$path" "$sha"
  say "$path @ ${commit:0:12}"
  # shellcheck disable=SC2016 # the backticks are literal Markdown, not expansions
  rows+=("$(printf '| `%s` | `%s` | `%s` |' "$path" "$commit" "$sha")")
done

cat >"$work/tree/PROVENANCE.md" <<MD
<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Provenance: the FerroHEALTH PROC 2.0.0 and CDS 3.0.0 drafts

- Source: <https://github.com/${REPO}>, \`docs/drafts/\`
- Pin: each file at the FerroTASK commit below, checked against its sha256
- Documents: openEHR Task Planning 2.0.0 (\`proc/\`) and openEHR Decision
  Modules, CDS 3.0.0 (\`cds/\`), FerroHEALTH-authored drafts with no openEHR
  status; FerroTASK's own record of each draft (\`proc/SOURCES.md\`,
  \`cds/SOURCES.md\`) is vendored beside it
- Retrieved: ${RETRIEVED}
- Licence: Business Source License 1.1, Licensor Cadasto B.V., as FerroTASK
  states for both drafts. Cadasto B.V. is also FerroEHR's Licensor, and the
  Rust that \`openehr-codegen\` generates from these schemas into
  \`openehr-proc\` and \`openehr-cds\` ships under those crates' Apache-2.0
- What is taken: the two BMM schemas \`openehr-codegen\` reads
  (\`plan::drafts\`), FerroTASK's two records of them, and the two worked examples
  the \`openehr-proc\` and \`openehr-cds\` draft tests read back. The specification texts stay in
  FerroTASK
- Layout: the paths under FerroTASK's \`docs/drafts/\`, unchanged
- Fetched by: \`scripts/vendor/ferrotask-drafts.sh\`; never hand-edit, re-run
  the script to update (.claude/rules/vendored-corpora.md)

| File | Commit | sha256 |
|---|---|---|
$(printf '%s\n' "${rows[@]}")
MD

pinned_install "$work/tree" "$DEST"
say "vendored ${#PINS[@]} files into ${DEST#"$ROOT"/}"

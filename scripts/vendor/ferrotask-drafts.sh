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
RETRIEVED="2026-12-10"

# `commit path sha256` per file, by its path under docs/drafts/ in the
# repository at that commit.
PINS=(
  "f86bc91cc835b1ad4ccfaf87f2ec5a12a8a9e767 cds/SOURCES.md 614fe9d2bc61dfc7b80511578a09e6b18afbcd98efcb60b10469a9d3c49e2d8a"
  "f86bc91cc835b1ad4ccfaf87f2ec5a12a8a9e767 cds/examples/cha2ds2_vasc.module.json 12f5512d9a467be2128d4ebcaed4040fb7a6948afb18e7c2cace17f85d09751d"
  "f86bc91cc835b1ad4ccfaf87f2ec5a12a8a9e767 cds/openehr_cds_3.0.0-draft.bmm.json bdd672f97b3e1daf71e1d40f87ce47c282e91e0f129dbbd999bee826e5cada76"
  "a6e5e64daeefa471e4d02d8c8803eccf92e8e1ca proc/SOURCES.md 1ea2cbb5a88de3edb254d7c33cfe80baab201d225a6210278fd8d3de194aa6c8"
  "a6e5e64daeefa471e4d02d8c8803eccf92e8e1ca proc/examples/sepsis_screening.work_plan.json f869e1b364d27a36b02e2c806452b075a10c2a5a557248bc1495c30c88641e64"
  "a6e5e64daeefa471e4d02d8c8803eccf92e8e1ca proc/openehr_proc_2.0.0-draft.bmm.json c362c054b8fd700aaa441b8834349eb288dfa064ab009f265c6ff7d2b59364a4"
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

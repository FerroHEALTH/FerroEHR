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
  "757a273569bd0f6fdfd5e7e33bbdac3de2aa29f0 cds/SOURCES.md 5244080c480674a4187b63d1e3e3fe286065d46ec2f1539ed5f02316a113239c"
  "757a273569bd0f6fdfd5e7e33bbdac3de2aa29f0 cds/examples/cha2ds2_vasc.module.json 5490871331ca9806df8144bee5e7682a577ab63b9aa0e2fe681808593ba127a2"
  "757a273569bd0f6fdfd5e7e33bbdac3de2aa29f0 cds/openehr_cds_3.0.0-draft.bmm.json f49ad9b4d782b6d24b9a1a6c2212628185fe8c8327532a97592bc8b2344c2afb"
  "757a273569bd0f6fdfd5e7e33bbdac3de2aa29f0 proc/SOURCES.md 1ea2cbb5a88de3edb254d7c33cfe80baab201d225a6210278fd8d3de194aa6c8"
  "757a273569bd0f6fdfd5e7e33bbdac3de2aa29f0 proc/examples/sepsis_screening.work_plan.json f869e1b364d27a36b02e2c806452b075a10c2a5a557248bc1495c30c88641e64"
  "757a273569bd0f6fdfd5e7e33bbdac3de2aa29f0 proc/openehr_proc_2.0.0-draft.bmm.json c362c054b8fd700aaa441b8834349eb288dfa064ab009f265c6ff7d2b59364a4"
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

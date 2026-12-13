#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Vendor the FerroHEALTH specification drafts FerroTASK publishes into
# tools/openehr-codegen/vendor/drafts/: the PROC 2.0.0 and CDS 3.0.0 draft
# BMM schemas `openehr-codegen -- emit-drafts` generates into openehr-proc and
# openehr-cds (plan::drafts), each draft's record of its sources, and the
# worked examples the openehr-proc and openehr-cds draft tests read back,
# with the sepsis screen module's template and public key.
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
RETRIEVED="2026-12-13"

# `commit path sha256` per file, by its path under docs/drafts/ in the
# repository at that commit. The examples stay at the last commit that
# published them beside the drafts: FerroTASK rewrites them to the restructured
# drafts and publishes them again under FerroHEALTH/FerroTASK#896 and #902.
PINS=(
  "1fa34b0c5454af9785d0582760b2391200c51d72 cds/SOURCES.md 31831245697c1bcab5d51b93a597fb75bab96702f7648a6ca6cfe9f8ef044e7d"
  "4674316718fa66291853a849bac12a0d1abcbd09 cds/examples/cha2ds2_vasc.module.json 14bb24d394bfbc12d100c1256cb51064d8ad048826132c9b09dfc5878eea72b2"
  "4674316718fa66291853a849bac12a0d1abcbd09 cds/examples/sepsis_screen.module.json 795a8af670708e20752fa7b49c366bbc0b3c40fa2391371845bd5cc4841cbd4c"
  "4674316718fa66291853a849bac12a0d1abcbd09 cds/examples/sepsis_screen.opt 72e3275df3ad04b0120ac809a5df766f874e886111690f77c8d7abe054c26c55"
  "4674316718fa66291853a849bac12a0d1abcbd09 cds/examples/sepsis_screen.public.jwk.json 2c17640a1d203eeb84132960d0641aca3b0cbddc9fc6d57f033a2d3f55c31afa"
  "1fa34b0c5454af9785d0582760b2391200c51d72 cds/openehr_cds_3.0.0-draft.bmm.json 771f1e01c0543b33ada8c2fe42b8fe67645bbfd646bf2e056704c49439466b22"
  "1fa34b0c5454af9785d0582760b2391200c51d72 proc/SOURCES.md 6ad92388c2b648bfd7b7b6df83865260f6bbb27184239ac159dae1115c9ba007"
  "4674316718fa66291853a849bac12a0d1abcbd09 proc/examples/sepsis_screening.work_plan.json f869e1b364d27a36b02e2c806452b075a10c2a5a557248bc1495c30c88641e64"
  "1fa34b0c5454af9785d0582760b2391200c51d72 proc/openehr_proc_2.0.0-draft.bmm.json cb055eb8ab4913f36ace72e978903b245ff5540e123fdc076df6b616ba029896"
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
- Licence: the drafts take the licences openEHR publishes its own
  specifications under, as each \`SOURCES.md\` states: the two BMM schemas
  are under CC BY-SA 3.0 (<https://creativecommons.org/licenses/by-sa/3.0/>)
  and the two \`SOURCES.md\` under CC BY-ND 3.0
  (<https://creativecommons.org/licenses/by-nd/3.0/>), copyright Cadasto B.V.
  The worked examples, the template and the public key are under the Business
  Source License 1.1, Licensor Cadasto B.V. The Rust that \`openehr-codegen\`
  generates from the schemas into \`openehr-proc\` and \`openehr-cds\` ships
  under those crates' Apache-2.0
- Revisions: the schemas and the records are at the restructured drafts'
  commit; the worked examples, the template and the key are at the last
  commit that published them under \`docs/drafts/\`, and they follow the
  earlier draft revision until FerroTASK publishes them again
- What is taken: the two BMM schemas \`openehr-codegen\` reads
  (\`plan::drafts\`), FerroTASK's two records of them, the three worked examples
  the \`openehr-proc\` and \`openehr-cds\` draft tests read back, and the
  sepsis screen module's operational template and the public key of its
  signature. The key and signature are draft example material; no private key
  exists. The specification texts stay in FerroTASK
- Layout: the paths under FerroTASK's \`docs/drafts/\`, unchanged
- Fetched by: \`scripts/vendor/ferrotask-drafts.sh\`; never hand-edit, re-run
  the script to update (.claude/rules/vendored-corpora.md)

| File | Commit | sha256 |
|---|---|---|
$(printf '%s\n' "${rows[@]}")
MD

pinned_install "$work/tree" "$DEST"
say "vendored ${#PINS[@]} files into ${DEST#"$ROOT"/}"

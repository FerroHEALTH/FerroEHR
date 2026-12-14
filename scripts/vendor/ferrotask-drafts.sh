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
RETRIEVED="2026-12-14"

# `commit path sha256` per file, by its path under docs/drafts/ in the
# repository at that commit.
PINS=(
  "5543b1acbe9e4548cf64cbed836e9116a6deb6ef cds/SOURCES.md e86b90d72d1f56ed910642011aaad2ae890582b034d4a1063954a83093956a2f"
  "5543b1acbe9e4548cf64cbed836e9116a6deb6ef cds/examples/cha2ds2_vasc.module.json 5b6d026e2fa9665ce17fe9fadd03de33b1ae9e51348f32b94492859e41403003"
  "5543b1acbe9e4548cf64cbed836e9116a6deb6ef cds/examples/sepsis_screen.module.json ebad7e147feb6850627f90772c2bfc161af95daa7bf7155c3fca3a6360d0e99e"
  "5543b1acbe9e4548cf64cbed836e9116a6deb6ef cds/examples/sepsis_screen.opt 3d5d5e9e403033ded64c5adb764c60d6e770d0564708d892cb87037b46c07311"
  "5543b1acbe9e4548cf64cbed836e9116a6deb6ef cds/examples/sepsis_screen.public.jwk.json 7705a8073b153984153b2d346e8c25fb3c5db3c097dc0d320673b9c79e9d6237"
  "5543b1acbe9e4548cf64cbed836e9116a6deb6ef cds/openehr_cds_3.0.0-draft.bmm.json be83b9354629d6d4fb253079435fdcb58c7a788fcf747b27c4574665b9acc0b1"
  "5543b1acbe9e4548cf64cbed836e9116a6deb6ef proc/SOURCES.md 2c2048c6264f30157138c75010ebd36392a6ec98b8adaeb2d87dfc3d27fb5dac"
  "5543b1acbe9e4548cf64cbed836e9116a6deb6ef proc/examples/sepsis_screening.work_plan.json b0a02b06ddb843a245438d6f57bd4b4cc3fd3e15e78691044981c98595fd63d0"
  "5543b1acbe9e4548cf64cbed836e9116a6deb6ef proc/openehr_proc_2.0.0-draft.bmm.json 0fe993858a59aa337a0571793b22c7fba4cff41cf858f156c214f5a7324424be"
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
  The worked examples, the template and the public key are computable
  artefacts under CC BY-SA 3.0, which the template's header names. The Rust that \`openehr-codegen\`
  generates from the schemas into \`openehr-proc\` and \`openehr-cds\` ships
  under those crates' Apache-2.0
- Revisions: every file is at one FerroTASK commit, where the worked
  examples follow the restructured drafts the schemas define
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

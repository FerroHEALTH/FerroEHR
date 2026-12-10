#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Vendor the FerroHEALTH specification drafts FerroTASK publishes into
# tools/openehr-codegen/vendor/drafts/: the PROC 2.0.0 and CDS 3.0.0 draft
# BMM schemas `openehr-codegen -- emit-drafts` generates into openehr-proc and
# openehr-cds (plan::drafts), each draft's provenance record, and the CDS
# worked example the openehr-cds draft tests read back.
#
# The source is FerroHEALTH/FerroTASK at one commit of main, each file checked
# against its sha256. The copy is verbatim; move the pin, re-run, then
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
COMMIT="__COMMIT__"
BASE="https://raw.githubusercontent.com/${REPO}/${COMMIT}/docs/drafts"
DEST="$ROOT/tools/openehr-codegen/vendor/drafts"
RETRIEVED="__DATE__"

# `path sha256` per file, by its path under docs/drafts/ in the repository.
PINS=(
__PINS__
)

pinned_require curl shasum

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

pinned_fetch_all "$BASE" "$work/tree" "${PINS[@]}"

cat >"$work/tree/PROVENANCE.md" <<MD
<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Provenance: the FerroHEALTH PROC 2.0.0 and CDS 3.0.0 drafts

- Source: <https://github.com/${REPO}>, \`docs/drafts/\`
- Pin: commit \`${COMMIT}\` of \`main\`, each file checked against the
  sha256 below
- Documents: openEHR Task Planning 2.0.0 (\`proc/\`) and openEHR Decision
  Modules, CDS 3.0.0 (\`cds/\`), FerroHEALTH-authored drafts with no openEHR
  status; each directory's own \`PROVENANCE.md\` is FerroTASK's record of
  the draft, vendored beside it
- Retrieved: ${RETRIEVED}
- Licence: Business Source License 1.1, Licensor Cadasto B.V., as FerroTASK
  states for both drafts. Cadasto B.V. is also FerroEHR's Licensor, and the
  Rust \`openehr-codegen\` generates from these schemas into \`openehr-proc\`
  and \`openehr-cds\` ships under those crates' Apache-2.0
- What is taken: the two BMM schemas \`openehr-codegen\` reads
  (\`plan::drafts\`), the two provenance records, and the CDS worked example
  the \`openehr-cds\` draft tests read back. The specification texts stay in
  FerroTASK
- Layout: the paths under FerroTASK's \`docs/drafts/\`, unchanged
- Fetched by: \`scripts/vendor/ferrotask-drafts.sh\`; never hand-edit, re-run
  the script to update (.claude/rules/vendored-corpora.md)

| File | sha256 |
|---|---|
$(pinned_rows "${PINS[@]}")
MD

pinned_install "$work/tree" "$DEST"
say "vendored ${#PINS[@]} files into ${DEST#"$ROOT"/} @ ${COMMIT}"

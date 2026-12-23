#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Vendor the HL7 Terminology (THO) resources the shipped stacks' FerroTERM
# serves into docker/terminology/hl7/, and the chart's copy of them into
# deploy/helm/ferroehr/files/terminology/.
#
# The source is the `hl7.terminology.r4` package on the FHIR package registry,
# pinned by version and by the sha256 of its tarball; each file taken is pinned
# by sha256 too. The package is 70 MB unpacked, so what is taken is each value
# set the viewer asks for by address, with its code systems. The copy is
# verbatim; move a pin and re-run (.claude/rules/vendored-corpora.md).
#
# Usage:
#   scripts/vendor/hl7-terminology.sh
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
# shellcheck source=scripts/vendor/lib/pinned.sh
. "$ROOT/scripts/vendor/lib/pinned.sh"

VERSION="7.5.0"
PACKAGE_SHA256="1da3004587602c3f5120061abc2309fef1f96668a477a9964354fa9af6fa6e60"
URL="https://packages.fhir.org/hl7.terminology.r4/${VERSION}"
DEST="$ROOT/docker/terminology/hl7"
CHART="$ROOT/deploy/helm/ferroehr/files/terminology"
RETRIEVED="2026-12-23"

# `file sha256` per resource, by its name in the package.
PINS=(
  "CodeSystem-v3-ParticipationType.json 049bf640d647705d0de9c9b251fe0b6313e367b54ea491b5bb8304037d7850c4"
  "ValueSet-v3-ParticipationType.json d5b9895350208c145961fdf956f4f53d4eca91a301eda88c523f77f177327afb"
)

pinned_require curl shasum tar

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

pinned_fetch "$URL" "$work/package.tgz" "$PACKAGE_SHA256"
mkdir -p "$work/tree"
for pin in "${PINS[@]}"; do
  file="${pin% *}"
  tar -xzf "$work/package.tgz" -C "$work" "package/$file"
  got="$(pinned_sha256 "$work/package/$file")"
  [[ "$got" == "${pin##* }" ]] || die "$file hashes to $got, the pin records ${pin##* }"
  mv "$work/package/$file" "$work/tree/$file"
done

cat >"$work/tree/PROVENANCE.md" <<EOT
# Provenance: HL7 Terminology (THO)

- Source: the package \`hl7.terminology.r4\` ${VERSION}, <${URL}>
- Pin: the package tarball by sha256 \`${PACKAGE_SHA256}\`, and each file
  below by its own
- What is taken: the value set of the care roles
  (\`http://terminology.hl7.org/ValueSet/v3-ParticipationType\`) and the code
  system it includes whole. FerroTERM serves both beside the shaped seed in
  the compose overlay, the hosted sandbox, the Helm chart and the conformance
  stack.
- Retrieved: ${RETRIEVED}
- Upstream licence: CC0 1.0, as the package's \`license\` and each file's
  \`copyright\` state. \`REUSE.toml\` declares the tree \`CC0-1.0\`.
- Fetched by: \`scripts/vendor/hl7-terminology.sh\`; never hand-edit, re-run
  the script to update (.claude/rules/vendored-corpora.md)

| File | sha256 |
|---|---|
$(pinned_rows "${PINS[@]}")
EOT

pinned_install "$work/tree" "$DEST"
cp "$DEST"/*.json "$CHART/"
say "${#PINS[@]} files into docker/terminology/hl7/ and the chart"

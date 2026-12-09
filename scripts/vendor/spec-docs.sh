#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Vendors the openEHR specification *documentation* (the normative spec text)
# into docs/specs/openehr/, pinned per docs/VERSIONS.md. Text formats only
# (adoc/md/txt/csv/json/yaml) — bitmap images, UML .xmi, XSDs, and other
# binaries are excluded (fetch from the upstream repo at the pinned ref if
# needed). .robot/.xml/.opt are included for the executable CNF suite +
# canonical examples.
#
# ONE exception, and it is pinned like everything else: the FIGURES the
# vendored chapters actually reference. openEHR/specifications-AA_GLOBAL
# docs/boilerplate/global_vars.adoc defines three figure attributes, all
# resolved relative to a component's docs/ root:
#
#   :uml_diagrams_uri: UML/diagrams      -> docs/UML/diagrams/<file>
#   :diagrams_uri: {doc_name}/diagrams   -> docs/<doc_name>/diagrams/<file>
#   :images_uri:   {doc_name}/images     -> docs/<doc_name>/images/<file>
#
# `{doc_name}` is the document directory the referencing chapter lives in
# (docs/common, docs/AOM2, docs/bmm, …), which is why the per-document sets are
# derived per directory rather than globally. Every referenced file exists at
# the PINNED COMMIT of its component, so the vendored mirror keeps the upstream
# layout and the references resolve as published. Exactly the referenced files
# are copied (never a whole figure directory), from the same pinned checkout
# the text comes from; a reference with no file at the pin fails the run.
# Figures are copied byte-for-byte — never re-encoded, never optimized.
#
# This is REFERENCE DOCUMENTATION for spec-adherence checks. It is NOT a build
# input: codegen consumes the BMM under tools/openehr-codegen/vendor/bmm/ and
# the XSDs, JSON schemas and OAS under crates/openehr-its/{schemas,vendor}/,
# all fetched by scripts/vendor/codegen-inputs.sh at their own pins.
#
# Idempotent: wipes and re-vendors each component dir. Re-run after bumping a
# ref below (keep docs/VERSIONS.md in sync).
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
DEST="$REPO_ROOT/docs/specs/openehr"
INCLUDE_EXT=(adoc md txt csv json yaml yml robot xml opt g4)

# component | upstream repo | human ref | pinned commit
# Master pins: the latest published spec versions (RM 1.2.0, BASE 1.3.0,
# TERM 3.1.0, AM 2.4.0, LANG 1.1.0) have no GitHub release tags yet — they
# live on master. A master pin is the upstream HEAD at its last re-vendor. The
# ITS-JSON docs pin can run ahead of the schema pin recorded in
# crates/openehr-its/schemas/json/PROVENANCE.md when the delta leaves the
# schemas untouched (docs/VERSIONS.md names both).
COMPONENTS=(
  "BASE|specifications-BASE|master (BASE 1.3.0)|8c3b8514af0718c6e64360321cea2f4e95121443"
  "RM|specifications-RM|master (RM 1.2.0)|86bdc8c0bdf80e840a8a8e67a93c1c2b63680bb3"
  "AM|specifications-AM|master (AM 2.4.0 + ADL/AOM/OPT 1.4)|522fdc1eed440440516fc41938855d0b670c5927"
  "TERM|specifications-TERM|master (TERM 3.1.0)|fa5f6e7bd29dc125cb91a3e4734e030ef291f890"
  "LANG|specifications-LANG|master (LANG 1.1.0)|46406fe57c606aba7c0c7a9fd60a31bc7749c175"
  "QUERY|specifications-QUERY|Release-1.1.0|b03c48000d17eeae1e4f8868bfba3dfb59df8b3f"
  "CNF|specifications-CNF|master|239dfb4ed2c634ca713aee95df074604a6f5ab56"
  "ITS-REST|specifications-ITS-REST|Release-1.1.0 (released 19-Jul-2026; matches the vendored OAS identity)|24058992d5fa96e8dfbd855d9c133f328387fc09"
  "ITS-XML|specifications-ITS-XML|Release-2.0.0v2 (tag; the XSD bundles are tags Release-1.0.2v2 + Release-2.0.0v2)|de8b37ba6c9a5e126623a063cafba3b58ebf1107"
  "ITS-JSON|specifications-ITS-JSON|master (development pin)|14387ce9191f228d768b6bade3308b79aaf87471"
  "PROC|specifications-PROC|Release-1.7.0 (tag; Task Planning, the class tables openehr-proc is checked against)|4b367a8f305169b4477beb2d037c6b63c75f19ab"
  "CDS|specifications-CDS|Release-2.0.1 (tag; GDL2, the class tables openehr-cds is checked against)|99f5bb102e31d5ec76f041c9cac7930e21232d84"
)
# A figure reference with no file at the pin fails the run, except the ones
# listed here as component|path under docs/. Each sits in a chapter the
# component's own master.adoc does not include, so the published book never
# renders it; its PROVENANCE.md names it.
KNOWN_DANGLING=(
  "PROC|UML/diagrams/Planning-typical-instance.svg"
)
# ITS-BMM is deliberately absent: scripts/vendor/codegen-inputs.sh vendors its
# json and odin serializations (not yaml) at tools/openehr-codegen/vendor/bmm/.

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

# Upstream repo tooling is not spec text: exclude agent configs (AGENTS.md,
# CLAUDE.md, .claude/, .junie/) and CI. A vendored CLAUDE.md is worse than
# noise: agent harnesses load nested CLAUDE.md files as instructions.
#
# A spec repo's top-level `development/` directory is upstream's build tooling
# by the repos' own layout (TERM: the PHP terminology generator; ITS-REST: "All
# build tooling and scripts live here", its development/README.md), so it is
# excluded whole rather than file by file. Every PROVENANCE.md names the
# exclusions (TOOLING_NOTE below).
#
# `tmp-*` is upstream's own scratch-note prefix (e.g. the CNF repo's
# tmp-docs-how-to-get-code-coverage-from-all-tests.md, a JaCoCo/Java how-to
# with no conformance content) — noise in a tree we treat as an oracle.
#
# DEPENDENCY MANIFESTS of upstream's own build/test tooling are excluded by
# name, for a reason beyond noise: a vendored manifest makes this repository's
# dependency graph claim an ecosystem the workspace does not use (upstream's
# PHP artifact tooling, its stalled Python Robot harness), and the scanners
# then raise advisories against pinned third-party versions nothing here ever
# installs. This workspace's only dependency manifests are its own Cargo
# files. The list covers the common ecosystems so a future component's
# re-vendor cannot reintroduce the class.
MANIFESTS=(
  'requirements*.txt' 'Pipfile*' 'pyproject.toml' 'setup.py' 'setup.cfg'
  'composer.json' 'composer.lock'
  'package.json' 'package-lock.json' 'yarn.lock' 'pnpm-lock.yaml'
  'Gemfile*' '*.gemspec'
  'pom.xml' 'build.gradle*' 'go.mod' 'go.sum'
)
rsync_args=(--exclude='.git' --exclude='.claude' --exclude='.junie' --exclude='.github' --exclude='AGENTS.md' --exclude='CLAUDE.md' --exclude='tmp-*' --exclude='/development/')
TOOLING_NOTE="- Upstream repo tooling excluded: \`.git\`, \`.github\`, \`.claude\`, \`.junie\`,
  \`AGENTS.md\`, \`CLAUDE.md\`, \`tmp-*\` scratch notes, the top-level
  \`development/\` build-tooling directory and dependency manifests."
# CNF's abstract pseudo-code scripts are not vendored. Nothing in this
# repository reads them — the CNF material we use is the test schedule
# (docs/) and the Robot suites (tests/) — and every one of the 34 files
# carries a licence header naming CC-BY-SA 3.0 while linking
# creativecommons.org/licenses/by-nd/3.0 (NoDerivatives). Carrying a
# self-contradicting licence statement for material we do not consume buys
# nothing; the contradiction is reported upstream.
rsync_args+=(--exclude='scripts/openehr_platform/')
for manifest in "${MANIFESTS[@]}"; do
  rsync_args+=(--exclude="$manifest")
done
for ext in "${INCLUDE_EXT[@]}"; do
  rsync_args+=(--include="*.$ext")
done
rsync_args+=(--include='*/' --exclude='*')

mkdir -p "$DEST"
for entry in "${COMPONENTS[@]}"; do
  IFS='|' read -r name repo ref sha <<<"$entry"
  echo "==> $name ($repo @ $ref, $sha)"
  src="$TMP/$name"
  git init -q "$src"
  git -C "$src" remote add origin "https://github.com/openEHR/$repo.git"
  git -C "$src" fetch -q --depth 1 origin "$sha"
  git -C "$src" checkout -q FETCH_HEAD

  out="$DEST/$name"
  # The FerroTASK spec-text patches beside the vendored text are ours to keep
  # and survive a re-vendor (scripts/checks/spec-patches.sh applies them).
  if [[ -d "$out/patches" ]]; then
    mv "$out/patches" "$TMP/$name.patches"
  fi
  rm -rf "$out"
  mkdir -p "$out"
  rsync -a --prune-empty-dirs "${rsync_args[@]}" "$src/" "$out/"
  if [[ -d "$TMP/$name.patches" ]]; then
    mv "$TMP/$name.patches" "$out/patches"
  fi

  # The upstream LICENSE rides along verbatim (redistribution keeps the
  # source's own terms): the spec-docs repos carry CC-BY-SA 3.0, the ITS
  # artifact repos Apache-2.0. Anything else is unadjudicated — fail loud.
  if [[ ! -f "$src/LICENSE" ]]; then
    echo "ERROR: $name has no LICENSE at $sha — adjudicate before vendoring" >&2
    exit 1
  fi
  cp "$src/LICENSE" "$out/LICENSE"
  if grep -q "Attribution-ShareAlike 3.0" "$src/LICENSE"; then
    license="CC-BY-SA 3.0 Unported"
  elif grep -q "Apache License" "$src/LICENSE"; then
    license="Apache-2.0"
  else
    echo "ERROR: $name LICENSE at $sha is neither CC-BY-SA 3.0 nor Apache-2.0 — adjudicate before vendoring" >&2
    exit 1
  fi

  # The openehr-term crate embeds the TERM computable files, and its
  # asset_identity test byte-compares them against this vendored copy, so both
  # move from the same checkout. The XSDs ride along here although the spec
  # text above excludes them.
  if [[ "$name" == "TERM" ]]; then
    assets="$REPO_ROOT/crates/openehr-term/assets"
    for lang in en es ja pt zh; do
      cp "$src/computable/XML/$lang/openehr_terminology.xml" "$assets/$lang/openehr_terminology.xml"
    done
    cp "$src/computable/XML/openehr_external_terminologies.xml" "$assets/openehr_external_terminologies.xml"
    cp "$src/computable/XML/PropertyUnitData.xml" "$assets/PropertyUnitData.xml"
    cp "$src"/computable/XML/schema/*.xsd "$assets/schema/"
    sed -i.bak -E "s/^- Commit: \`[0-9a-f]{40}\`/- Commit: \`$sha\`/" "$assets/PROVENANCE.md"
    rm -f "$assets/PROVENANCE.md.bak"
  fi

  # The UML class diagrams the vendored chapters reference (see the header
  # note): derive the file list from the vendored text itself, then take
  # exactly those out of the same pinned checkout.
  refs="$(grep -rhoE '\{uml_diagrams_uri\}/[A-Za-z0-9._-]+' "$out" | sed 's|.*/||' | sort -u || true)"
  diagrams=0
  dangling=""
  if [[ -n "$refs" ]]; then
    mkdir -p "$out/docs/UML/diagrams"
    while IFS= read -r svg; do
      [[ -n "$svg" ]] || continue
      if [[ ! -f "$src/docs/UML/diagrams/$svg" ]]; then
        if [[ " ${KNOWN_DANGLING[*]} " == *" $name|UML/diagrams/$svg "* ]]; then
          dangling+="UML/diagrams/$svg "
          continue
        fi
        echo "ERROR: $name references UML/diagrams/$svg, which does not exist at $sha" >&2
        exit 1
      fi
      cp "$src/docs/UML/diagrams/$svg" "$out/docs/UML/diagrams/$svg"
      diagrams=$((diagrams + 1))
    done <<<"$refs"
  fi

  # The per-document figure sets (see the header note): `{diagrams_uri}` and
  # `{images_uri}` expand to `<doc_name>/diagrams` and `<doc_name>/images`, so
  # the file list is derived per document directory from that directory's own
  # chapter text, then taken out of the same pinned checkout.
  figures=0
  for docdir in "$out"/docs/*/; do
    [[ -d "$docdir" ]] || continue
    doc="$(basename "$docdir")"
    for kind in diagrams images; do
      frefs="$(grep -rhoE --include='*.adoc' "\{${kind}_uri\}/[A-Za-z0-9._-]+" "$docdir" | sed 's|.*/||' | sort -u || true)"
      [[ -n "$frefs" ]] || continue
      mkdir -p "$out/docs/$doc/$kind"
      while IFS= read -r fig; do
        [[ -n "$fig" ]] || continue
        if [[ ! -f "$src/docs/$doc/$kind/$fig" ]]; then
          echo "ERROR: $name references $doc/$kind/$fig, which does not exist at $sha" >&2
          exit 1
        fi
        cp "$src/docs/$doc/$kind/$fig" "$out/docs/$doc/$kind/$fig"
        figures=$((figures + 1))
      done <<<"$frefs"
    done
  done

  if [[ "$diagrams" -gt 0 ]]; then
    diagram_note="- Plus the $diagrams UML class-diagram SVG(s) under \`docs/UML/diagrams/\` that
  the vendored chapters reference as \`image::{uml_diagrams_uri}/<name>.svg\`,
  taken from the same pinned commit. Referenced files only — the upstream
  diagram directory is not mirrored wholesale."
  else
    diagram_note="- No UML class-diagram SVGs: the vendored chapters of this component
  reference none."
  fi

  if [[ -n "$dangling" ]]; then
    diagram_note+="
- Referenced but absent at the pinned commit, so not vendored: ${dangling% }
  (named in \`KNOWN_DANGLING\` of the vendoring script; the chapter that
  references it is not included by the document's \`master.adoc\`)."
  fi

  if [[ "$figures" -gt 0 ]]; then
    figure_note="- Plus the $figures per-document figure(s) under
  \`docs/<doc_name>/diagrams/\` and \`docs/<doc_name>/images/\` that the vendored
  chapters reference as \`image::{diagrams_uri}/<name>\` /
  \`image::{images_uri}/<name>\`, taken byte-for-byte from the same pinned
  commit. Referenced files only — the upstream figure directories are not
  mirrored wholesale."
  else
    figure_note="- No per-document figures: the vendored chapters of this component
  reference no \`{diagrams_uri}\`/\`{images_uri}\` file."
  fi
  patch_note=""
  if [[ -d "$out/patches" ]]; then
    patch_note="
- Beside the text, \`patches/\` holds the FerroTASK spec-text corrections,
  zero-context patches named by their FerroHEALTH/FerroTASK
  issue; \`scripts/checks/spec-patches.sh\` applies them to an ignored copy,
  and the vendored text stays as fetched."
  fi
  cat >"$out/PROVENANCE.md" <<EOF
# Vendored openEHR spec docs: $name

- Source: https://github.com/openEHR/$repo
- Ref: $ref
- Commit: \`$sha\`
- License: $license — the upstream \`LICENSE\` is vendored verbatim alongside
  this file, from the same pinned commit. Root reference copies:
  \`LICENSE-CC-BY-SA-3.0\` / \`LICENSE-APACHE-2.0\`.
- Vendored by: \`scripts/vendor/spec-docs.sh\` (text formats only: ${INCLUDE_EXT[*]})
$diagram_note
$figure_note$patch_note
$TOOLING_NOTE
- Unreferenced figures, UML \`.xmi\`/\`.mdzip\`, XSDs and other binaries
  excluded — fetch from the repo at the pinned commit.

Do not hand-edit files under this directory; re-run the script instead.
EOF
  echo "    $(find "$out" -type f | wc -l | tr -d ' ') files ($diagrams UML diagram(s), $figures document figure(s))"
done

# Requirements-level reference documents published outside the git spec repos
# (specifications.openehr.org release artifacts). PDF is allowed here — these
# are read-only reference statements, not build inputs.
REQ_OUT="$DEST/REQUIREMENTS"
mkdir -p "$REQ_OUT"
echo "==> REQUIREMENTS (release artifacts)"
curl -fsSL --proto '=https' --proto-redir '=https' -o "$REQ_OUT/iso18308_conformance.pdf" \
  "https://specifications.openehr.org/releases/1.0.2/requirements/iso18308_conformance.pdf"
cat >"$REQ_OUT/PROVENANCE.md" <<'EOF'
# Vendored openEHR requirements-conformance documents

- `iso18308_conformance.pdf` — openEHR ISO 18308 Conformance Statement
  (T. Beale, Rev 1.5.1, 2006-09-09; published release artifact at
  https://specifications.openehr.org/releases/1.0.2/requirements/iso18308_conformance.pdf).
  Maps the ISO 18308 EHR-architecture requirements (Structure, Process,
  Communication, Privacy & Security, Medico-legal, Ethical, Consumer/Cultural,
  Evolution) to openEHR features. A requirements-level reference statement;
  it is not a conformance oracle (the released openEHR components are).

## Licensing

The PDF predates the spec repos' CC-BY-SA licensing and carries its own
2006-era copyright notice (© Copyright openEHR Foundation 2001-2006, all
rights reserved): reading/printing for private non-commercial use and use
for non-commercial presentations and education that inform third parties
about openEHR are permitted, modification is not, and any use must include
the acknowledgement below. It is redistributed here unmodified, on that
non-commercial reference basis, with the required acknowledgement:

> © Copyright openEHR Foundation 2001-2006. All rights reserved.
> www.openEHR.org

Do not hand-edit files under this directory; re-run scripts/vendor/spec-docs.sh.
EOF
echo "    $(find "$REQ_OUT" -type f | wc -l | tr -d ' ') files"

echo "Done. Vendored into $DEST"

# Vendored openEHR spec docs: PROC

- Source: https://github.com/openEHR/specifications-PROC
- Ref: Release-1.7.0 (tag; Task Planning, the class tables openehr-proc is checked against)
- Commit: `4b367a8f305169b4477beb2d037c6b63c75f19ab`
- License: CC-BY-SA 3.0 Unported — the upstream `LICENSE` is vendored verbatim alongside
  this file, from the same pinned commit. Root reference copies:
  `LICENSE-CC-BY-SA-3.0` / `LICENSE-APACHE-2.0`.
- Vendored by: `scripts/vendor/spec-docs.sh` (text formats only: adoc md txt csv json yaml yml robot xml opt g4)
- Plus the 17 UML class-diagram SVG(s) under `docs/UML/diagrams/` that
  the vendored chapters reference as `image::{uml_diagrams_uri}/<name>.svg`,
  taken from the same pinned commit. Referenced files only — the upstream
  diagram directory is not mirrored wholesale.
- Referenced but absent at the pinned commit, so not vendored: UML/diagrams/Planning-typical-instance.svg
  (named in `KNOWN_DANGLING` of the vendoring script; the chapter that
  references it is not included by the document's `master.adoc`).
- Plus the 84 per-document figure(s) under
  `docs/<doc_name>/diagrams/` and `docs/<doc_name>/images/` that the vendored
  chapters reference as `image::{diagrams_uri}/<name>` /
  `image::{images_uri}/<name>`, taken byte-for-byte from the same pinned
  commit. Referenced files only — the upstream figure directories are not
  mirrored wholesale.
- Beside the text, `patches/` holds the FerroTASK spec-text corrections,
  zero-context patches named by their FerroHEALTH/FerroTASK
  issue; `scripts/checks/spec-patches.sh` applies them to an ignored copy,
  and the vendored text stays as fetched.
- Upstream repo tooling excluded: `.git`, `.github`, `.claude`, `.junie`,
  `AGENTS.md`, `CLAUDE.md`, `tmp-*` scratch notes, the top-level
  `development/` build-tooling directory and dependency manifests.
- Unreferenced figures, UML `.xmi`/`.mdzip`, XSDs and other binaries
  excluded — fetch from the repo at the pinned commit.

Do not hand-edit files under this directory; re-run the script instead.

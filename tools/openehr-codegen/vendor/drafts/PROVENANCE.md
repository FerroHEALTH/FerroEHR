<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Provenance: the FerroHEALTH PROC 2.0.0 and CDS 3.0.0 drafts

- Source: <https://github.com/FerroHEALTH/FerroTASK>, `docs/drafts/`
- Pin: commit `bd059d2c84dac03a491b421268d6bf8fa607cd8a` of `main`, each file checked against the
  sha256 below
- Documents: openEHR Task Planning 2.0.0 (`proc/`) and openEHR Decision
  Modules, CDS 3.0.0 (`cds/`), FerroHEALTH-authored drafts with no openEHR
  status; FerroTASK's own record of each draft (`proc/PROVENANCE.md`,
  `cds/SOURCES.md`) is vendored beside it
- Retrieved: 2026-12-10
- Licence: Business Source License 1.1, Licensor Cadasto B.V., as FerroTASK
  states for both drafts. Cadasto B.V. is also FerroEHR's Licensor, and the
  Rust that `openehr-codegen` generates from these schemas into
  `openehr-proc` and `openehr-cds` ships under those crates' Apache-2.0
- What is taken: the two BMM schemas `openehr-codegen` reads
  (`plan::drafts`), FerroTASK's two records of them, and the CDS worked example
  the `openehr-cds` draft tests read back. The specification texts stay in
  FerroTASK
- Layout: the paths under FerroTASK's `docs/drafts/`, unchanged
- Fetched by: `scripts/vendor/ferrotask-drafts.sh`; never hand-edit, re-run
  the script to update (.claude/rules/vendored-corpora.md)

| File | sha256 |
|---|---|
| `cds/SOURCES.md` | `614fe9d2bc61dfc7b80511578a09e6b18afbcd98efcb60b10469a9d3c49e2d8a` |
| `cds/examples/cha2ds2_vasc.module.json` | `00fa8cae36025a9f9fded3f9b4c43075674c77fdb1017dbe87c6886ccf08e513` |
| `cds/openehr_cds_3.0.0-draft.bmm.json` | `bdd672f97b3e1daf71e1d40f87ce47c282e91e0f129dbbd999bee826e5cada76` |
| `proc/PROVENANCE.md` | `b6f97604a71338da2a782e201e68343d6407d5e2619c0adf0fd6b1dd54310b9c` |
| `proc/openehr_proc_2.0.0-draft.bmm.json` | `6fa86756d13a1949e08e36a5ee7bb7da65f1a2b1275289d284a2e249fdfb0594` |

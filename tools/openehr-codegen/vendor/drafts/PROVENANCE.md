<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Provenance: the FerroHEALTH PROC 2.0.0 and CDS 3.0.0 drafts

- Source: <https://github.com/FerroHEALTH/FerroTASK>, `docs/drafts/`
- Pin: each file at the FerroTASK commit below, checked against its sha256
- Documents: openEHR Task Planning 2.0.0 (`proc/`) and openEHR Decision
  Modules, CDS 3.0.0 (`cds/`), FerroHEALTH-authored drafts with no openEHR
  status; FerroTASK's own record of each draft (`proc/SOURCES.md`,
  `cds/SOURCES.md`) is vendored beside it
- Retrieved: 2026-12-11
- Licence: Business Source License 1.1, Licensor Cadasto B.V., as FerroTASK
  states for both drafts. Cadasto B.V. is also FerroEHR's Licensor, and the
  Rust that `openehr-codegen` generates from these schemas into
  `openehr-proc` and `openehr-cds` ships under those crates' Apache-2.0
- What is taken: the two BMM schemas `openehr-codegen` reads
  (`plan::drafts`), FerroTASK's two records of them, and the two worked examples
  the `openehr-proc` and `openehr-cds` draft tests read back. The specification texts stay in
  FerroTASK
- Layout: the paths under FerroTASK's `docs/drafts/`, unchanged
- Fetched by: `scripts/vendor/ferrotask-drafts.sh`; never hand-edit, re-run
  the script to update (.claude/rules/vendored-corpora.md)

| File | Commit | sha256 |
|---|---|---|
| `cds/SOURCES.md` | `07eed1cdaa3f8b852bcdf5e9d8d5d5ff74e451a1` | `b25946a6842c789141485607be3f1ca858de765e9236794434dadaf2d4c92f59` |
| `cds/examples/cha2ds2_vasc.module.json` | `07eed1cdaa3f8b852bcdf5e9d8d5d5ff74e451a1` | `14bb24d394bfbc12d100c1256cb51064d8ad048826132c9b09dfc5878eea72b2` |
| `cds/openehr_cds_3.0.0-draft.bmm.json` | `07eed1cdaa3f8b852bcdf5e9d8d5d5ff74e451a1` | `f85340f86a58ce0e81d6633ff3fa6745f836197fe3a5c206921aa19fe5d27220` |
| `proc/SOURCES.md` | `07eed1cdaa3f8b852bcdf5e9d8d5d5ff74e451a1` | `3e58a695c1a725a7b75a336edc7b3f280d7b1e3eced71e7c8b38021c5f354d4d` |
| `proc/examples/sepsis_screening.work_plan.json` | `07eed1cdaa3f8b852bcdf5e9d8d5d5ff74e451a1` | `f869e1b364d27a36b02e2c806452b075a10c2a5a557248bc1495c30c88641e64` |
| `proc/openehr_proc_2.0.0-draft.bmm.json` | `07eed1cdaa3f8b852bcdf5e9d8d5d5ff74e451a1` | `760acd3a4d4905be18907e6fbb5431dd9379c9e1f1169c55eadf4646305a11fd` |

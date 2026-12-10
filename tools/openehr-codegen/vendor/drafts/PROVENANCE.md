<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Provenance: the FerroHEALTH PROC 2.0.0 and CDS 3.0.0 drafts

- Source: <https://github.com/FerroHEALTH/FerroTASK>, `docs/drafts/`
- Pin: each file at the FerroTASK commit below, checked against its sha256
- Documents: openEHR Task Planning 2.0.0 (`proc/`) and openEHR Decision
  Modules, CDS 3.0.0 (`cds/`), FerroHEALTH-authored drafts with no openEHR
  status; FerroTASK's own record of each draft (`proc/SOURCES.md`,
  `cds/SOURCES.md`) is vendored beside it
- Retrieved: 2026-12-10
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
| `cds/SOURCES.md` | `757a273569bd0f6fdfd5e7e33bbdac3de2aa29f0` | `5244080c480674a4187b63d1e3e3fe286065d46ec2f1539ed5f02316a113239c` |
| `cds/examples/cha2ds2_vasc.module.json` | `757a273569bd0f6fdfd5e7e33bbdac3de2aa29f0` | `5490871331ca9806df8144bee5e7682a577ab63b9aa0e2fe681808593ba127a2` |
| `cds/openehr_cds_3.0.0-draft.bmm.json` | `757a273569bd0f6fdfd5e7e33bbdac3de2aa29f0` | `f49ad9b4d782b6d24b9a1a6c2212628185fe8c8327532a97592bc8b2344c2afb` |
| `proc/SOURCES.md` | `757a273569bd0f6fdfd5e7e33bbdac3de2aa29f0` | `1ea2cbb5a88de3edb254d7c33cfe80baab201d225a6210278fd8d3de194aa6c8` |
| `proc/examples/sepsis_screening.work_plan.json` | `757a273569bd0f6fdfd5e7e33bbdac3de2aa29f0` | `f869e1b364d27a36b02e2c806452b075a10c2a5a557248bc1495c30c88641e64` |
| `proc/openehr_proc_2.0.0-draft.bmm.json` | `757a273569bd0f6fdfd5e7e33bbdac3de2aa29f0` | `c362c054b8fd700aaa441b8834349eb288dfa064ab009f265c6ff7d2b59364a4` |

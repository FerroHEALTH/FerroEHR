<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Provenance: the FerroHEALTH PROC 2.0.0 and CDS 3.0.0 drafts

- Source: <https://github.com/FerroHEALTH/FerroTASK>, `docs/drafts/`
- Pin: each file at the FerroTASK commit below, checked against its sha256
- Documents: openEHR Task Planning 2.0.0 (`proc/`) and openEHR Decision
  Modules, CDS 3.0.0 (`cds/`), FerroHEALTH-authored drafts with no openEHR
  status; FerroTASK's own record of each draft (`proc/SOURCES.md`,
  `cds/SOURCES.md`) is vendored beside it
- Retrieved: 2026-12-13
- Licence: the drafts take the licences openEHR publishes its own
  specifications under, as each `SOURCES.md` states: the two BMM schemas
  are under CC BY-SA 3.0 (<https://creativecommons.org/licenses/by-sa/3.0/>)
  and the two `SOURCES.md` under CC BY-ND 3.0
  (<https://creativecommons.org/licenses/by-nd/3.0/>), copyright Cadasto B.V.
  The worked examples, the template and the public key are under the Business
  Source License 1.1, Licensor Cadasto B.V. The Rust that `openehr-codegen`
  generates from the schemas into `openehr-proc` and `openehr-cds` ships
  under those crates' Apache-2.0
- Revisions: the schemas and the records are at the restructured drafts'
  commit; the worked examples, the template and the key are at the last
  commit that published them under `docs/drafts/`, and they follow the
  earlier draft revision until FerroTASK publishes them again
- What is taken: the two BMM schemas `openehr-codegen` reads
  (`plan::drafts`), FerroTASK's two records of them, the three worked examples
  the `openehr-proc` and `openehr-cds` draft tests read back, and the
  sepsis screen module's operational template and the public key of its
  signature. The key and signature are draft example material; no private key
  exists. The specification texts stay in FerroTASK
- Layout: the paths under FerroTASK's `docs/drafts/`, unchanged
- Fetched by: `scripts/vendor/ferrotask-drafts.sh`; never hand-edit, re-run
  the script to update (.claude/rules/vendored-corpora.md)

| File | Commit | sha256 |
|---|---|---|
| `cds/SOURCES.md` | `1fa34b0c5454af9785d0582760b2391200c51d72` | `31831245697c1bcab5d51b93a597fb75bab96702f7648a6ca6cfe9f8ef044e7d` |
| `cds/examples/cha2ds2_vasc.module.json` | `4674316718fa66291853a849bac12a0d1abcbd09` | `14bb24d394bfbc12d100c1256cb51064d8ad048826132c9b09dfc5878eea72b2` |
| `cds/examples/sepsis_screen.module.json` | `4674316718fa66291853a849bac12a0d1abcbd09` | `795a8af670708e20752fa7b49c366bbc0b3c40fa2391371845bd5cc4841cbd4c` |
| `cds/examples/sepsis_screen.opt` | `4674316718fa66291853a849bac12a0d1abcbd09` | `72e3275df3ad04b0120ac809a5df766f874e886111690f77c8d7abe054c26c55` |
| `cds/examples/sepsis_screen.public.jwk.json` | `4674316718fa66291853a849bac12a0d1abcbd09` | `2c17640a1d203eeb84132960d0641aca3b0cbddc9fc6d57f033a2d3f55c31afa` |
| `cds/openehr_cds_3.0.0-draft.bmm.json` | `1fa34b0c5454af9785d0582760b2391200c51d72` | `771f1e01c0543b33ada8c2fe42b8fe67645bbfd646bf2e056704c49439466b22` |
| `proc/SOURCES.md` | `1fa34b0c5454af9785d0582760b2391200c51d72` | `6ad92388c2b648bfd7b7b6df83865260f6bbb27184239ac159dae1115c9ba007` |
| `proc/examples/sepsis_screening.work_plan.json` | `4674316718fa66291853a849bac12a0d1abcbd09` | `f869e1b364d27a36b02e2c806452b075a10c2a5a557248bc1495c30c88641e64` |
| `proc/openehr_proc_2.0.0-draft.bmm.json` | `1fa34b0c5454af9785d0582760b2391200c51d72` | `cb055eb8ab4913f36ace72e978903b245ff5540e123fdc076df6b616ba029896` |

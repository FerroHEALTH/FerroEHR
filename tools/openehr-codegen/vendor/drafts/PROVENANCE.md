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
| `cds/SOURCES.md` | `25da69b573e23453769f01d8a596fbf3241acf3e` | `77cf8dbbf7b551bc2c84fbf88877883105ce85a67abdf287c1057500c986c71b` |
| `cds/examples/cha2ds2_vasc.module.json` | `25da69b573e23453769f01d8a596fbf3241acf3e` | `5490871331ca9806df8144bee5e7682a577ab63b9aa0e2fe681808593ba127a2` |
| `cds/openehr_cds_3.0.0-draft.bmm.json` | `25da69b573e23453769f01d8a596fbf3241acf3e` | `f85340f86a58ce0e81d6633ff3fa6745f836197fe3a5c206921aa19fe5d27220` |
| `proc/SOURCES.md` | `25da69b573e23453769f01d8a596fbf3241acf3e` | `9778097d690d8a10f9e4dfe72f0af55f8e456ec2588de2ccf402c4360beba587` |
| `proc/examples/sepsis_screening.work_plan.json` | `25da69b573e23453769f01d8a596fbf3241acf3e` | `f869e1b364d27a36b02e2c806452b075a10c2a5a557248bc1495c30c88641e64` |
| `proc/openehr_proc_2.0.0-draft.bmm.json` | `25da69b573e23453769f01d8a596fbf3241acf3e` | `56f9b4b000a28ddd8a68007bea49d52c3fa9dfce2a972b7da4f64f72c935b2c3` |

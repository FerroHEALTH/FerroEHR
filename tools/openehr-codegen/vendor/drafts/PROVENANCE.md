<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Provenance: the FerroHEALTH PROC 2.0.0 and CDS 3.0.0 drafts

- Source: <https://github.com/FerroHEALTH/FerroTASK>, `docs/drafts/`
- Pin: each file at the FerroTASK commit below, checked against its sha256
- Documents: openEHR Task Planning 2.0.0 (`proc/`) and openEHR Decision
  Modules, CDS 3.0.0 (`cds/`), FerroHEALTH-authored drafts with no openEHR
  status; FerroTASK's own record of each draft (`proc/SOURCES.md`,
  `cds/SOURCES.md`) is vendored beside it
- Retrieved: 2026-12-14
- Licence: the drafts take the licences openEHR publishes its own
  specifications under, as each `SOURCES.md` states: the two BMM schemas
  are under CC BY-SA 3.0 (<https://creativecommons.org/licenses/by-sa/3.0/>)
  and the two `SOURCES.md` under CC BY-ND 3.0
  (<https://creativecommons.org/licenses/by-nd/3.0/>), copyright Cadasto B.V.
  The worked examples, the template and the public key are computable
  artefacts under CC BY-SA 3.0, which the template's header names. The Rust that `openehr-codegen`
  generates from the schemas into `openehr-proc` and `openehr-cds` ships
  under those crates' Apache-2.0
- Revisions: every file is at one FerroTASK commit, where the worked
  examples follow the restructured drafts the schemas define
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
| `cds/SOURCES.md` | `5543b1acbe9e4548cf64cbed836e9116a6deb6ef` | `e86b90d72d1f56ed910642011aaad2ae890582b034d4a1063954a83093956a2f` |
| `cds/examples/cha2ds2_vasc.module.json` | `5543b1acbe9e4548cf64cbed836e9116a6deb6ef` | `5b6d026e2fa9665ce17fe9fadd03de33b1ae9e51348f32b94492859e41403003` |
| `cds/examples/sepsis_screen.module.json` | `5543b1acbe9e4548cf64cbed836e9116a6deb6ef` | `ebad7e147feb6850627f90772c2bfc161af95daa7bf7155c3fca3a6360d0e99e` |
| `cds/examples/sepsis_screen.opt` | `5543b1acbe9e4548cf64cbed836e9116a6deb6ef` | `3d5d5e9e403033ded64c5adb764c60d6e770d0564708d892cb87037b46c07311` |
| `cds/examples/sepsis_screen.public.jwk.json` | `5543b1acbe9e4548cf64cbed836e9116a6deb6ef` | `7705a8073b153984153b2d346e8c25fb3c5db3c097dc0d320673b9c79e9d6237` |
| `cds/openehr_cds_3.0.0-draft.bmm.json` | `5543b1acbe9e4548cf64cbed836e9116a6deb6ef` | `be83b9354629d6d4fb253079435fdcb58c7a788fcf747b27c4574665b9acc0b1` |
| `proc/SOURCES.md` | `5543b1acbe9e4548cf64cbed836e9116a6deb6ef` | `2c2048c6264f30157138c75010ebd36392a6ec98b8adaeb2d87dfc3d27fb5dac` |
| `proc/examples/sepsis_screening.work_plan.json` | `5543b1acbe9e4548cf64cbed836e9116a6deb6ef` | `b0a02b06ddb843a245438d6f57bd4b4cc3fd3e15e78691044981c98595fd63d0` |
| `proc/openehr_proc_2.0.0-draft.bmm.json` | `5543b1acbe9e4548cf64cbed836e9116a6deb6ef` | `0fe993858a59aa337a0571793b22c7fba4cff41cf858f156c214f5a7324424be` |

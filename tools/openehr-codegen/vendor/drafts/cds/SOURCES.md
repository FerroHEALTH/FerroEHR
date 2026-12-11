<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Sources: openEHR Decision Modules, CDS 3.0.0-draft

This directory holds a FerroHEALTH-authored draft specification for openEHR
clinical decision support, the candidate successor to GDL2. It is not an
openEHR publication. Issue #450 tracks it, and the research behind it is
#432 with its design issues.

| File | What it is |
|---|---|
| `openehr_cds.adoc`, which includes `master01` to `masterB` | The specification text, in the chapter structure of an openEHR specification |
| `openehr_cds_3.0.0-draft.bmm.json` | A P_BMM 2.4 schema of every class the text defines, for FerroEHR's `openehr-codegen` |
| `examples/cha2ds2_vasc.module.json` | A worked module with three test cases, synthetic and not for clinical use |

## Licence

**Decision: the text, the schema and the example are under the Business
Source License 1.1**, Licensor Cadasto B.V., Change License Apache 2.0 four
years after each version, like every first-party file of this repository.

Ground:

- `.claude/memory/license-busl.md` puts all of FerroTASK's own code and text
  under BUSL-1.1, and `scripts/checks/versions.sh` refuses a first-party
  file that claims another licence. The JSON files carry no header, since
  JSON has no comment syntax, and the guard exempts them; they are under the
  same licence.
- Only generator-emitted code is Apache-2.0 in the family. This schema is
  hand-designed, so it is BUSL-1.1 like FerroEHR's authored CDS and PROC
  schemas (`tools/openehr-codegen/authored/bmm/PROVENANCE.md` in FerroEHR).
- The text contains no openEHR prose, so the CC BY-ND 3.0 of the openEHR
  specifications does not reach it. Where it builds on an openEHR concept it
  cites the document and section.

Offering the draft to openEHR under the licence openEHR uses for its
specifications, or under a more open one, is a relicensing that only the
Licensor can grant. The openEHR consultation on relicensing Task Planning
(Discourse topic 16969, June 2026) is the precedent to watch.

## Sources

Every source is cited by version or commit in the text (chapters Preface,
Base versions, and Sources). The openEHR development line is pinned by
commit, by the owner decision of 2026-12-10:

| Source | Pin |
|---|---|
| openEHR BASE (development) | `openEHR/specifications-BASE` at `8c3b8514af0718c6e64360321cea2f4e95121443` |
| openEHR RM (development) | `openEHR/specifications-RM` at `86bdc8c0bdf80e840a8a8e67a93c1c2b63680bb3` |
| openEHR QUERY, AQL (development) | `openEHR/specifications-QUERY` at `28575a39d6cda11b588892cc8d3376724e645b2e` |
| openEHR LANG, EL and BMM 3 (development) | `openEHR/specifications-LANG` at `46406fe57c606aba7c0c7a9fd60a31bc7749c175` |
| openEHR AM (development) | `openEHR/specifications-AM` at `522fdc1eed440440516fc41938855d0b670c5927` |
| openEHR ITS-REST (development) | `openEHR/specifications-ITS-REST` at `9d25ea783f790512e05f908ef743626b4f7e8d2c` |
| openEHR ITS-BMM (P_BMM shapes) | `openEHR/specifications-ITS-BMM` at `1c67840603911a4e8a3e5ec74cd1593b76ce0e3d` |
| EL grammar | `openEHR/openEHR-antlr4` at `767ce2137eef5fbf4e74251280244a831c2c874c` |
| openEHR CDS, GDL2 | Release-2.0.1 at `99f5bb102e31d5ec76f041c9cac7930e21232d84`; development at `0d5c97ccac8483168b83d946b1e27679803e5742` |
| openEHR PROC, Decision Language | Release-1.7.0 at `4b367a8f305169b4477beb2d037c6b63c75f19ab` |
| FHIR | R4 4.0.1; R6 6.0.0-ballot5 |
| CRMI | 2.0.0 (STU2) |
| CPG-on-FHIR | 2.0.0 (STU2) |
| CQL | Normative Release 1 and 2.0.0 |
| CDS Hooks | 2.0.1 |
| Arden Syntax | 3.0 STU (2023), 2.10 |
| OMG DMN | 1.5 (formal/24-01-01), 1.6 beta |
| UCUM | 2.2 |

No source file is vendored here: the openEHR texts FerroTASK vendors live
under `docs/specs/` with their own provenance, and the development pins are
commit citations.

## How the schema is built

The schema is generated from the class tables of the text by
`cargo run -p ferrotask-draft-bmm` (`tools/ferrotask-draft-bmm`) and is
never edited by hand; `scripts/checks/draft-bmm.sh` fails CI when it
differs from what the text gives, so the two cannot disagree: each `=== NAME class` or `=== NAME enumeration` table gives one
class definition, with its attributes, cardinalities, functions and
literals. The includes are `openehr_base_1.3.0` and `openehr_rm_1.2.0` from
the `computable/BMM/` directories of the BASE and RM repositories at the
pins above (the ITS-BMM commit gives the P_BMM shapes and does not yet
republish them); where both define a name (`AUTHORED_RESOURCE` and
its closure), the BASE class applies. That is the include FerroEHR's
`tools/openehr-codegen` takes for a draft schema (its `plan::drafts` table),
so the schema can be generated into `openehr-cds` as a draft module. A
trial run on FerroEHR at `1376271726` (in a scratch clone, FerroEHR
untouched) emitted 174 draft files with `emit-drafts`, `openehr-cds`
compiled with them, and the example read and wrote back unchanged through
the generated codec. The schema carries every class invariant of the text
by name.
Function signatures with a type parameter are widened to its constraint,
which the schema's description states.

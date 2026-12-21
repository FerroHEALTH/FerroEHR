# Vendored openEHR BMM meta-model (ITS-BMM), verbatim

Source: https://github.com/openEHR/specifications-ITS-BMM
Pinned commit: `1c67840603911a4e8a3e5ec74cd1593b76ce0e3d` (master)
Re-pinned: 2026-11-05 from `37b317396eb9b5f03c4c422296a15bdd665028dd`. The six
commits between them add repository scaffolding (`.claude/`, `AGENTS.md`,
`.gitignore`) and the design note `docs/bmm-sync.md`; `components/` is
byte-identical at both commits, so the vendored tree and the generated crates
do not change, and ITS-BMM still republishes none of the overlays below.
Fetched: 2026-07-04 · Layout: **verbatim upstream `components/`** mirror,
`json/` and `odin/` serializations (the `yaml/` one is not vendored: nothing
here reads it).
Reproduced by: `scripts/vendor/codegen-inputs.sh` (`--check` proves the
committed tree, overlays included, matches the pins below byte for byte).
License: Apache-2.0 (the ITS-BMM repo's `LICENSE`; root reference copy
`LICENSE-APACHE-2.0`). The six component-repo overlay files below come from
`specifications-BASE`, `specifications-RM`, `specifications-AM`,
`specifications-TERM` and `specifications-LANG`, whose repos are CC-BY-SA 3.0 — each is the same BMM artifact ITS-BMM redistributes
under Apache-2.0, taken from the component repo only until ITS-BMM
republishes it.

## Component-repo overlays (json only)

ITS-BMM had not republished these versions at our ITS-BMM pin, so the json
file is vendored verbatim from the component repo ITS-BMM redistributes from.
Each is byte-identical to its reference twin under
`docs/specs/openehr/<C>/computable/BMM/`, and `codegen-inputs.sh` fails when a
twin is missing or differs. The component repos publish json only, so the
ITS-BMM `odin/` serialization of each of these six versions predates the
overlay; `codegen-inputs.sh` drops it rather than vendor a second, different
text of the release (see "The odin serialization" below). Fold each back to a plain ITS-BMM pin at
the next ITS-BMM bump.

| File | Component repo | Commit | Adopted | Why |
|---|---|---|---|---|
| `components/BASE/json/openehr_base_1.3.0.bmm.json` | specifications-BASE | `25169ab434e7f4de66626a1b5920d7127e7c90cd` | 2026-12-21 | SPECBASE-51, schema revision `1.3.0.4`: `Proper_interval` drops the invariant `Inv_not_point`, so its limits may be equal, and `Multiplicity_interval` gains `Lower_bounded` (`not lower_unbounded`) and `Lower_valid` (`lower >= 0`); before it, @ `8c3b8514` (2026-12-07), SPECPR-184: the `Iso8601_timezone` documentation names the extended form `±hh[:mm]` beside the compact `±hh[mm]` (documentation string only); before it, @ `93abaf9f` (2026-10-26), SPECBASE-42 `TEMPLATE_ID` aligned with the HRID (its `value: Hrid` with `Value_valid` and the HRID functions), and the bracketed `Interval.has()` post-condition; before it, SPECBASE-49 `Hrid` primitive, SPECBASE-35/50 `ARCHETYPE_ID.value: Hrid` with `Value_valid` and the namespace/major/minor/patch functions; before it, SPECBASE-48 invariants, SPECAM-82 CODE_PHRASE package move, SPECPR-426/386/460 fixes |
| `components/RM/json/openehr_rm_1.2.0.bmm.json` | specifications-RM | `96efa9292f5c72222f1233872ae56a327757bb65` | 2026-12-21 | SPECRM-121, schema revision `1.2.0.4`: `EVALUATION` gains the optional `time_asserted: DV_DATE_TIME`, the time the Evaluation was last asserted; before it, @ `86bdc8c0` (2026-11-11), SPECPR-386: the `DV_DURATION.magnitude` documentation links `Iso8601_duration` to the BASE Foundation Types page (documentation string only); before it, @ `09e481e9` (2026-11-02), `TRANSLATION_DETAILS.accreditaton` renamed `accreditation` (upstream PR #43, schema revision `1.2.0.3`); before it, SPECRM-103: the `INTERVAL_EVENT.time` documentation states the time is where the interval ends (documentation string only); before it, the asterisk-entity normalization of upstream PR #33 |
| `components/AM/json/openehr_am_1.4.0.bmm.json` | specifications-AM | `522fdc1eed440440516fc41938855d0b670c5927` | 2026-12-07 | SPECPR-376 restores the `C_BOOLEAN` invariant `Binary_consistency` (`true_valid or false_valid`); SPECPR-427 corrects the `ARCHETYPE.concept_name()` post-condition; SPECPR-372 and SPECPR-261 reword the `C_OBJECT.occurrences` and the date, time and duration constraint documentation (documentation strings only); before it, @ `8de22a9c` (2026-11-13), schema revision `1.4.0.3`: SPECAM-109 gives `C_QUANTITY_ITEM` the optional `units_system` and `units_display_name` (as on RM `DV_QUANTITY`), and SPECPR-515 removes the `HIER_OBJECT_ID` redefinition of `ARCHETYPE.uid`, so `uid` is the `UUID` inherited from BASE `AUTHORED_RESOURCE` (`AOM1.4/master03-archetype_package.adoc` §Machine Identifier) |
| `components/AM/json/openehr_am_2.4.0.bmm.json` | specifications-AM | `522fdc1eed440440516fc41938855d0b670c5927` | 2026-12-07 | SPECPR-512 makes `AUTHORED_ARCHETYPE.build_uid` (and its persisted `P_AUTHORED_ARCHETYPE` twin) optional (`AOM2/master03-archetype_package.adoc` §Archetype Identification); SPECPR-457 corrects the generic parameter order of the `c_conforms_to()` `rmcc` argument to `FUNCTION<TUPLE2<String, String>, Boolean>`; the ITS-BMM pin carries neither |
| `components/TERM/json/openehr_term_3.1.0.bmm.json` | specifications-TERM | `cec544c91c1fbe4f0887b591e93aaea97e1a95ef` | 2026-12-21 | BMM unchanged since `1232e59b` (SPECTERM-31, SPECTERM-36 and SPECPR-274 touch the computable XML only); | `status` default facet `""` -> `"active"` on CODE_SET, TERMINOLOGY_GROUP, CODE, TERMINOLOGY_CONCEPT; `includes` names `openehr_base_1.3.0` |
| `components/LANG/json/openehr_lang_1.1.0.bmm.json` | specifications-LANG | `71ce92422eb5179ac838c05d261fd3c6234edebc` | 2026-12-21 | byte-identical to `f80763ab` (the commits between re-render the class tables or, SPECBASE-51, reword one EL table row); at `f80763ab`, SPECLANG-16: `P_BMM_SCHEMA.primitive_types` and `class_definitions`, `P_BMM_CLASS.ancestor_defs` and `P_BMM_GENERIC_TYPE.generic_parameter_defs` become keyed `Hash` collections, with the `Generic_parameters_valid` invariant; `root_type` marked persisted; schema revision `1.1.0.3`. The `-bmm3` file is byte-identical at both pins and stays on the ITS-BMM pin |

One knock-on of the BASE overlay: ITS-BMM had independently fixed a doc typo
(`senstive`->`sensitive`) in `RESOURCE_DESCRIPTION_ITEM.other_details` (see
the 2026-07-04 note below); the specifications-BASE file still carries the
typo, so the generated doc comment regresses to authentic component-repo text.

The ITS-BMM `components/` tree is vendored under `components/` here — all
released versions in two serializations (**json**: 18 files; **odin**: 12, the
six overlaid versions dropped).
The `json` files are upstream's source of truth (`odin`/`yaml` are generated
from them by `bmm-publisher`); we consume **json** for codegen. Upstream's
`yaml/` serialization is excluded by `codegen-inputs.sh` because no code,
test or script reads it.

## Codegen input (the pinned versions `openehr-codegen` loads)

`openehr-codegen`'s `main.rs` loads these JSON files (paths relative to this
dir), per `docs/VERSIONS.md`:

| Const | Path |
|---|---|
| BASE | `components/BASE/json/openehr_base_1.3.0.bmm.json` |
| RM   | `components/RM/json/openehr_rm_1.2.0.bmm.json` |
| TERM | `components/TERM/json/openehr_term_3.1.0.bmm.json` |
| AM 1.4 | `components/AM/json/openehr_am_1.4.0.bmm.json` |
| AM 2.4 | `components/AM/json/openehr_am_2.4.0.bmm.json` |
| LANG | `components/LANG/json/openehr_lang_1.1.0.bmm.json` |
| LANG (BMM-3) | `components/LANG/json/openehr_lang_1.1.0-bmm3.bmm.json` |

Why LANG spans two files: the primary one carries the persisted-BMM (`P_BMM_*`),
the `EXPR_*` model, and `STATEMENT_SET`/`ASSERTION` (referenced by AM's
`rules`/`includes`); the `-bmm3` file carries the full `BMM_*` object model and
the `EL_*` expression language (referenced by AM's persisted-archetype `rules`).
Neither alone resolves every AM reference, so both are merged
(`BmmSchema::combined`).

## Everything else vendored (available, not currently codegen input)

All other versions are present for completeness / future spec bumps: RM
1.0.2/1.0.3/1.0.4/1.1.0; BASE 1.0.4/1.1.0/1.2.0; AM 2.2.0/2.3.0; LANG 1.0.0;
TERM 3.0.0, plus the `odin/` serialization of every version not overlaid.

The json files are the deterministic input to `openehr-codegen`.

## The odin serialization (reference, read by `openehr-lang` tests)

The `odin/` files are not codegen input. `openehr-lang`'s
`tests/it/bmm_json_reader.rs` reads every json/odin pair of one release through
both P_BMM readers and requires the same `P_BMM_SCHEMA` value. The other
`openehr-lang` tests over the component schemas (`tests/it/vendor_bmm_schema.rs`,
`tests/it/el_assertions.rs`) read the json files codegen reads. For BASE 1.3.0,
RM 1.2.0, AM 1.4.0, TERM 3.1.0 and LANG 1.1.0 (the P_BMM file; its `-bmm3` twin keeps its
ODIN file) no ODIN file is vendored: the ITS-BMM copies at
`1c678406…` predate the json overlays above, and `codegen-inputs.sh` drops them.

Note (drift caught 2026-07-04): re-vendoring verbatim at this commit corrected a
one-character doc typo (`senstive`->`sensitive`) in BASE's
`RESOURCE_DESCRIPTION_ITEM.other_details`, so the generated `openehr-base` doc
comment now matches authentic upstream.

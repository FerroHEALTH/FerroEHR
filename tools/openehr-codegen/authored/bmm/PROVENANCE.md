# FerroHEALTH-authored BMM schemas (unofficial)

openEHR publishes no BMM for the PROC or CDS components.
`openEHR/specifications-ITS-BMM` at `1c67840603911a4e8a3e5ec74cd1593b76ce0e3d`
(its head on 2026-12-09) holds AM, BASE, LANG, RM and TERM schemas only, and
`specifications-PROC` and `specifications-CDS` publish their models as
MagicDraw files. FerroHEALTH wrote the two schemas here so that
`openehr-codegen` generates `openehr-proc` and `openehr-cds` like every other
openEHR model in the family (#7361).

| File | Specification | Vendored text it is checked against |
|---|---|---|
| `openehr_proc_1.7.0.bmm.json` | PROC Release-1.7.0, Task Planning (tag `Release-1.7.0`, `4b367a8f305169b4477beb2d037c6b63c75f19ab`) | `docs/specs/openehr/PROC/` |
| `openehr_cds_2.0.1.bmm.json` | CDS Release-2.0.1, GDL2 (tag `Release-2.0.1`, `99f5bb102e31d5ec76f041c9cac7930e21232d84`) | `docs/specs/openehr/CDS/` |

- **Author and licence:** FerroHEALTH, under this repository's licence
  (BUSL-1.1). Unofficial: no openEHR body reviewed or published them.
- **Format:** P_BMM 2.4 JSON, the format and version of the vendored ITS-BMM
  schemas, read by the same loader.
- **What is taken from the class tables:** class names, attribute names,
  types and existence, inheritance, generic parameters, enumeration literals,
  and function signatures.
- **What is not taken:** specification prose. Each class's documentation is
  its section number, chapter file and class-table file; each attribute's and
  function's is its qualified name and class-table file.
- **Includes:** `openehr_base_1.2.0`, `openehr_rm_1.1.0` and, for PROC,
  `openehr_lang_1.0.0`: the released generations the class tables link.
- **Scope:** the class tables each document's `master.adoc` includes, plus
  the UML-export tables named in the corrections below. The PROC Decision
  Language document is a separate specification and is not modelled.

## Corrections

`tools/openehr-codegen/src/plan/authored.rs` holds the machine-readable list,
and its test fails on any difference from the tables that the list does not
declare. The FerroTASK ids are the entries of its errata file
(`docs/profile/errata.yaml` in FerroHEALTH/FerroTASK). Where an entry is a
misspelling, FerroTASK corrects the text with a patch and this schema uses
the corrected name only.

### PROC Release-1.7.0 Task Planning

| Change | Ground | FerroTASK |
|---|---|---|
| `EVENT` is `TP_EVENT` | RM 1.1.0 defines `EVENT`, and a BMM schema merged with its includes holds one class per name; the TP class is abstract, so no instance carries the name | none |
| `TASK_NOTIFICATION_RECORD.reciever` is `receiver`, the Rust field and the canonical-JSON wire name alike | §10.2.5 misspells it | ERR-TP-006 |
| `SYSTEM_CALL.definition` is absent | §5.3.3.1 types it `@@` | ERR-TP-005 |
| the context-value subclasses' parameter `TT` is `T`, and every context-value parameter is bound to `EL_TYPE_DEF` | §5.2.1.2 types context values by type-definition classes; the subclass tables rename the parameter | ERR-TP-011 |
| `TASK<TA: TASK_ACTION>`, `DISPATCHABLE_TASK<TA: DISPATCHABLE_ACTION>`, `PERFORMABLE_TASK<TA: PERFORMABLE_ACTION>`, `EVENT_WAIT<P: TP_EVENT>` | the tables carry no bounds; §6.4.1, §6.5, §6.9.3.1 | none |
| `I_TASK_PLAN_DEFINITION` and `I_WORK_PLAN_MATERIALISED` come from the UML export's tables; `etc` is dropped and `link_perfomed_action` is `link_performed_action` | §11.4.3 and §11.4.4 repeat two other interfaces, and `I_WORK_PLAN_DEFINITION.plan()` returns a class only the export defines; the export table misspells `performed` | ERR-TP-004, ERR-TP-012 |
| `M_CALENDAR`, `M_CALLBACK`, `M_PLAN_DATA_CONTEXT`, `M_TIMELINE` and `VALUE_SNAPSHOT` come from the UML export's tables | the included tables name them; the document does not include their tables | none |
| kept: `DECISION_GROUP.value` | §7.1.3 evaluates `test` | ERR-TP-002 |
| kept: `TASK_PLAN_EXECUTION_HISTORY` | §8.1.1 and §10.1 name `EXECUTION_HISTORY` | ERR-TP-003 |
| kept: `PARAMETER_DEF.type: EL_TYPE_DEF` | §5.2 names `EXPR_TYPE_DEF`; the table's class resolves in LANG 1.0.0 | ERR-TP-011 |
| kept: `EXECUTION_RULE` with no attributes | §6.3.7.4 | ERR-TP-010 |
| kept: the `TASK_LIFECYCLE` literals | §7.3 names an `initial` state, and the transitions exist only in Figure 13 | ERR-TP-001, ERR-TP-007 |

### CDS Release-2.0.1 GDL2

| Change | Ground | FerroTASK |
|---|---|---|
| `ELEMENT` is `GDL2_ELEMENT` | RM 1.1.0 defines `ELEMENT`, and a BMM schema merged with its includes holds one class per name | none |
| `DATA_BINDING.bindings` is `elements` | every example of the release carries `elements` | ERR-GDL2-002 |
| `TERMINOLOGY.has_terminology()` and `has_term_code()` return `Boolean` | §5.4.2.1 spells `boolean` | ERR-GDL2-018 |
| kept: `RULE` | §5.2.2.3, §4.3.5 and the class description disagree on what a `when` reads | ERR-GDL2-004 |
| added: `REAL_CONSTANT`, a `CONSTANT` whose `name` is the decimal literal's exact spelling and whose `value` is a `Double` | §5.3.2 defines no real constant, while the §4.3.3 examples use decimal literals; BASE and LANG define no exact decimal type | ERR-GDL2-009 |

The other FerroTASK reports (#106, #107, #109 to #114) concern the expression
grammars, licences, examples and execution semantics, and change no class
structure.

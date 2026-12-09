# FerroHEALTH-authored BMM schemas (unofficial)

openEHR publishes no BMM for the PROC or CDS components.
`openEHR/specifications-ITS-BMM` at `1c67840603911a4e8a3e5ec74cd1593b76ce0e3d`
(its head on 2026-12-09) holds AM, BASE, LANG, RM and TERM schemas only, and
`specifications-PROC` and `specifications-CDS` publish their models as
MagicDraw files. FerroHEALTH wrote the two schemas here so that
`openehr-codegen` generates `openehr-proc` and `openehr-cds` like every other
openEHR model in the family (#7361).

| File | Specification | Text it is checked against |
|---|---|---|
| `openehr_proc_1.7.0.bmm.json` | PROC Release-1.7.0, Task Planning (tag `Release-1.7.0`, `4b367a8f305169b4477beb2d037c6b63c75f19ab`) | `docs/specs/openehr/PROC/` with its `patches/` applied |
| `openehr_cds_2.0.1.bmm.json` | CDS Release-2.0.1, GDL2 (tag `Release-2.0.1`, `99f5bb102e31d5ec76f041c9cac7930e21232d84`) | `docs/specs/openehr/CDS/` with its `patches/` applied |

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
  the UML-export tables named in the modelling choices below. The PROC Decision
  Language document is a separate specification and is not modelled.

## The patched text

The class tables are read with the FerroTASK spec-text patches applied: the
zero-context `<issue>-<slug>.patch` files under
`docs/specs/openehr/<C>/patches/`, each named by the FerroHEALTH/FerroTASK
issue that records the defect, with the hunks on the files FerroEHR vendors.
`scripts/checks/spec-patches.sh` applies them to an ignored copy and fails on
a patch that no longer applies; the vendored text is never written.

| Patch | Text |
|---|---|
| `PROC/patches/60-global-work-plan-timeout.patch` | the global work plan timeout of TP §6.9.5 |
| `PROC/patches/61-task-dispatching.patch` | the dispatching of TP §7.2 |
| `PROC/patches/99-task-initial-state.patch` | the initial task state of TP §6.2.3.2 and §7.3 |
| `PROC/patches/100-decision-group-value.patch` | TP §7.1.3 evaluates `DECISION_GROUP.value` |
| `PROC/patches/101-task-plan-execution-history.patch` | TP §8.1.1 and §10.1 name `TASK_PLAN_EXECUTION_HISTORY` |
| `PROC/patches/102-service-interface-classes.patch` | TP §11.4 includes `I_TASK_PLAN_DEFINITION` and `I_WORK_PLAN_MATERIALISED` |
| `PROC/patches/103-system-call-definition.patch` | `SYSTEM_CALL` without the untyped `definition` |
| `PROC/patches/104-task-notification-receiver.patch` | `TASK_NOTIFICATION_RECORD.receiver` |
| `PROC/patches/105-task-lifecycle-transitions.patch` | the task lifecycle transitions of TP §6.2.3 |
| `PROC/patches/112-override-type-prohibited.patch` | what `OVERRIDE_TYPE` `prohibited` prohibits |
| `PROC/patches/113-dispatch-without-wait.patch` | what a dispatchable task with `wait = False` records |
| `PROC/patches/137-execution-rule.patch` | no `EXECUTION_RULE` is defined, so `TASK_GROUP.execution_rules` is empty |
| `PROC/patches/220-link-performed-action.patch` | `I_TASK_PLAN_DEFINITION.link_performed_action` |
| `PROC/patches/225-i-task-plan-definition-etc.patch` | `I_TASK_PLAN_DEFINITION` without the placeholder function `etc` |
| `PROC/patches/226-type-definition-class.patch` | TP §5.2 and `CONTEXT_VALUE` name `EL_TYPE_DEF` |
| `CDS/patches/45-data-binding-predicates-paths.patch` | what a `DATA_BINDING.predicates` entry may name |
| `CDS/patches/48-assertion-no-exception.patch` | what a false `ASSERTION` does |
| `CDS/patches/107-gdl2-grammar-link.patch` | the GDL2 §6.1 grammar link |
| `CDS/patches/108-data-binding-elements.patch` | `DATA_BINDING.elements` |
| `CDS/patches/109-component-index-grammar.patch` | the component index's grammar link |
| `CDS/patches/123-real-constant.patch` | `REAL_CONSTANT`, a `CONSTANT` with `value: Real` |
| `CDS/patches/134-operator-kind-fired.patch` | `OPERATOR_KIND.FIRED` |
| `CDS/patches/135-guideline-version-2-1-members.patch` | `GUIDELINE.uuid`, `date`, `tags`, `keywords`, `translatedKeywords` and `translatedDescriptions`, with `TRANSLATED_KEYWORDS` and `TRANSLATED_DESCRIPTION` |
| `CDS/patches/138-rule-when-sequential.patch` | what a `RULE.when` reads and a `RULE.then` assigns |
| `CDS/patches/191-rule-gt0026-variable-reference.patch` | the §2.3 example reads `$gt0009.value` |
| `CDS/patches/221-terminology-boolean.patch` | `TERMINOLOGY.has_terminology()` and `has_term_code()` return `Boolean` |
| `CDS/patches/230-guideline-ontology.patch` | `GUIDELINE.ontology` |
| `CDS/patches/231-rule-then-statements.patch` | `USE_TEMPLATE`, a `STATEMENT`; `RULE.then` is a `List<STATEMENT>` |
| `CDS/patches/321-variable-attribute-path.patch` | `VARIABLE.attribute` and `path`, and `NULL_CONSTANT` |
| `CDS/patches/323-json-form-tables.patch` | the tables of the GDL2 JSON form: `GUIDELINE` without `AUTHORED_RESOURCE`, with `GUIDELINE_LANGUAGE`, `GDL2_RESOURCE_DESCRIPTION` and `GDL2_RESOURCE_DESCRIPTION_ITEM`; `TERMINOLOGY` with `TERM_DEFINITIONS` and `TERM_BINDING` with `TERM_BINDING_CODES`; `TERM` with `id`; the optional `DATA_BINDING.id`, `ELEMENT.data_type`, `allowed_values` and `units`, and `RULE.description`, and an optional `OUTPUT_TEMPLATE.name` |
| `CDS/patches/335-expression-constants-and-template-object.patch` | `OPERATOR_KIND.UNARY_MINUS`, `DATE_CONSTANT` with `value: Iso8601_date`, the `e` exponent of a `REAL_CONSTANT`, and `OUTPUT_TEMPLATE.object` as the template's JSON object text |

## Modelling choices

`tools/openehr-codegen/src/plan/authored.rs` holds the machine-readable list,
and its test fails on any difference from the patched tables that the list
does not declare.

### PROC Release-1.7.0 Task Planning

| Choice | Ground | FerroTASK |
|---|---|---|
| `EVENT` is `TP_EVENT` | RM 1.1.0 defines `EVENT`, and a BMM schema merged with its includes holds one class per name; the TP class is abstract, so no instance carries the name | none |
| each context-value subclass keeps its `TT`, binds its ancestor with it (`CONTEXT_VALUE<TT>` through P_BMM `ancestor_defs`) and bounds it by `EL_TYPE_DEF`, as `CONTEXT_VALUE<T>` is | §5.2.1.2 types context values by `EL_TYPE_DEF` descendants; the tables state no bound | none |
| `TASK<TA: TASK_ACTION>`, `DISPATCHABLE_TASK<TA: DISPATCHABLE_ACTION>`, `PERFORMABLE_TASK<TA: PERFORMABLE_ACTION>`, `EVENT_WAIT<P: TP_EVENT>` | the tables carry no bounds; §6.4.1, §6.5, §6.9.3.1 | none |
| `M_CALENDAR`, `M_CALLBACK`, `M_PLAN_DATA_CONTEXT`, `M_TIMELINE` and `VALUE_SNAPSHOT` come from the UML export's tables | the included tables name them; the document does not include their tables | none |

### CDS Release-2.0.1 GDL2

| Choice | Ground | FerroTASK |
|---|---|---|
| `ELEMENT` is `GDL2_ELEMENT` | RM 1.1.0 defines `ELEMENT`, and a BMM schema merged with its includes holds one class per name | none |

The other FerroTASK reports (#106, #107, #109 to #114) concern the expression
grammars, licences, examples and execution semantics, and change no class
structure.

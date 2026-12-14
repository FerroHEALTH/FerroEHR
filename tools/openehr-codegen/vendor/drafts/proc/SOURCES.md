<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: CC-BY-ND-3.0 -->

# Sources: openEHR Task Planning 2.0.0, a FerroHEALTH draft

## What this directory holds

| File | What it is |
|---|---|
| `openehr_proc.adoc` | The specification text: overview, definition model, execution model, history model, timing and events, decision calls, service model and conformance, with every class table and the task state machine. |
| `openehr_proc_2.0.0-draft.bmm.json` | The computable form: a P_BMM 2.4 schema, id `openehr_proc_2.0.0-draft`, with the 74 classes and 25 enumerations of the text, their functions and their invariants by name, generated from the text's class tables by `cargo run -p ferrotask-draft-bmm` (`tools/ferrotask-draft-bmm`) and never edited by hand; `scripts/checks/draft-bmm.sh` fails CI when it differs from what the text gives. |
| `examples/sepsis_screening.work_plan.json` | The worked plan of the authoring guide (appendix "Writing a plan"), complete and in the strict JSON form; synthetic, not for clinical use. |
| `SOURCES.md` | This file. |

## Authorship

FerroHEALTH (Cadasto B.V.) wrote every file here. Nothing here is fetched,
vendored or copied: the text and the schema are original work. This is an
unofficial draft and no openEHR publication; it carries no openEHR status
and makes no claim to be endorsed by the openEHR Foundation or openEHR
International.

The draft builds on concepts of openEHR PROC Task Planning Release-1.7.0 and
cites the PROC section for each concept it takes. It reproduces no PROC
prose and adapts none: the PROC documents are published under CC BY-ND 3.0,
which allows implementing them and forbids publishing an adapted copy. The
schema carries structure and one-line documentation of its own, and no PROC
text.

## What PROC 1.7.0 had that the draft leaves out

| PROC 1.7.0 concept | Reason |
|---|---|
| The materialised `M_*` classes (PROC TP §9) and the copy of the definition into each plan (PROC TP §8.1.1) | Replaced by the execution records of "Execution model", which name definition items by id. PROC TP §9.1 itself calls the materialised model non-normative. |
| `LINKED_PLAN._target_` holding a whole `TASK_PLAN` | Replaced by references (principle 2). The nesting is what made definitions grow with link depth and forced copies of shared sub-plans. |
| Two unordered history lists per plan (PROC TP §10) | Replaced by one ordered, segmented history per work plan execution ("History model"). |
| Generic classes on the wire (`DISPATCHABLE_TASK<T>`, `EVENT_WAIT<P>`, `CONTEXT_VALUE<T>`) | Replaced by concrete classes, so the type name in a serialised instance is always one class name. |
| Stored reference lists (`WORK_PLAN._event_wait_states_`, `PLAN_TIMELINE._timers_`) | Replaced by functions of `WORK_PLAN`, computed from the items, so nothing is stored twice. |
| `CALENDAR_ENTRY` and `RESOURCE_PARTICIPATION` (PROC TP §6.2, §8.2.3) | Scheduling and resource allocation belong to the scheduling system. A plan references an external appointment through `APPOINTMENT_EVENT` and states the kind of performer through `PERFORMER_SPEC`. |
| Cost tracking (PROC TP §6.10) | Cost accounting belongs to the financial systems, which read the history and the entries. |
| `WORK_PLAN` and `TASK_PLAN` as `CONTENT_ITEM` (PROC TP §4.7) | Definitions are artefacts, never EHR content; the RM has no place for them. |
| The Decision Language (PROC DL, PAUSED) | Decision logic lives in the companion Decision Modules, called through `DECISION_CALL`; conditions are EL expressions. |
| The order tracking classes (PROC TP §6.8) | An execution names its orders in `_based_on_`, and a task that records a careflow step names its `ism_transition`; the instruction state machine of the RM tracks the order itself. |
| Resume to an arbitrary location (PROC TP §7.2.4) | Replaced by `retry` of a terminal task execution as a new execution and by the execution operations of "Service model". PROC TP §7.2.4 lets a resume jump across branches and leaves open what happens to the tasks it passes and to work already underway, which an engine cannot decide safely. |

## Licence

The drafts take the licences openEHR publishes its own specifications
under, as the RM and AM releases do (the owner's decision of 2026-12-13):

- the specification text, every `.adoc` and `.md` file here, is under the
  Creative Commons Attribution-NoDerivs 3.0 licence, CC BY-ND 3.0
  (<https://creativecommons.org/licenses/by-nd/3.0/>);
- the computable artefact, the P_BMM schema, is under the Creative Commons Attribution-ShareAlike 3.0
  licence, CC BY-SA 3.0 (<https://creativecommons.org/licenses/by-sa/3.0/>).

The copyright holder is Cadasto B.V. A text file carries
`SPDX-License-Identifier: CC-BY-ND-3.0`, a computable file that has a
comment syntax `CC-BY-SA-3.0`, and the schema, which is JSON and carries no
header, names its licence in its `schema_description`;
`scripts/checks/versions.sh` holds every file under `docs/drafts/` to
exactly these and every other first-party file of the repository to the
Business Source License 1.1.

## Sources

Each openEHR source is pinned by commit on its default branch, as the
draft's "Base versions" section lists them; a watcher triages the commits
made after each pin.

### openEHR specifications

| Source | Pin | Licence of the text | Used for |
|---|---|---|---|
| PROC, `openEHR/specifications-PROC` | Release-1.7.0 at `4b367a8f305169b4477beb2d037c6b63c75f19ab` (RETIRED); development `6e4559bc462f97db3b84f2d009e307e86940964e` (PAUSED), equal in content | CC BY-ND 3.0 (documents) | concepts, cited by section; vendored verbatim in `docs/specs/proc/` |
| PROC Overview | as above | CC BY-ND 3.0 | §6.2, the split of plans and decision logic |
| BASE, `openEHR/specifications-BASE` | `8c3b8514af0718c6e64360321cea2f4e95121443` (2026-12-04); release 1.2.0 | CC BY-ND 3.0 | foundation and base types; the Artefact Identification text (`docs/artefact_identification/`): HRID grammar, namespaces, version numbering, lifecycle, referencing |
| RM, `openEHR/specifications-RM` | `86bdc8c0bdf80e840a8a8e67a93c1c2b63680bb3` (2026-11-06); release 1.1.0 | CC BY-ND 3.0 | `LOCATABLE`, `PARTY_PROXY`, `ENTRY`, data types, `ENTRY.workflow_id` |
| LANG, `openEHR/specifications-LANG` | `46406fe57c606aba7c0c7a9fd60a31bc7749c175` (2026-10-31); release 1.0.0 | CC BY-ND 3.0 | EL (DEVELOPMENT), BMM v2 (STABLE) and v3 (PAUSED), BEL (STABLE, superseded), P_BMM 2.4 |
| AM, `openEHR/specifications-AM` | `522fdc1eed440440516fc41938855d0b670c5927` (2026-12-07); release 2.3.0 | CC BY-ND 3.0 | AOM2 and ADL2: `C_STRING` patterns, `ARCHETYPE_SLOT`, `C_ARCHETYPE_ROOT`, rules |
| QUERY, `openEHR/specifications-QUERY` | `28575a39d6cda11b588892cc8d3376724e645b2e` (2026-10-30); release 1.1.0 | CC BY-ND 3.0 | AQL; the version predicates and the `LATEST_VERSION` default (SPECQUERY-38) |
| ITS-REST, `openEHR/specifications-ITS-REST` | `9d25ea783f790512e05f908ef743626b4f7e8d2c` (2026-10-16); release 1.1.0 | CC BY-ND 3.0 (documents), Apache-2.0 (repository) | stored queries by name and version; the resource style of the informative layout |
| ITS-BMM, `openEHR/specifications-ITS-BMM` | `1c67840603911a4e8a3e5ec74cd1593b76ce0e3d` (2026-10-12) | CC BY-SA 3.0 (computable artefacts, governance page) | the P_BMM JSON shapes; the included `openehr_base_1.3.0` and `openehr_rm_1.2.0` come from the BASE and RM repositories' `computable/BMM/` at the pins above, as FerroEHR's codegen vendors them |
| CDS, `openEHR/specifications-CDS` | `0d5c97ccac8483168b83d946b1e27679803e5742`; release 2.0.1 | CC BY-ND 3.0 | GDL2, the predecessor of the companion draft |
| Companion draft, FerroHEALTH CDS 3.0.0 | `docs/drafts/cds/openehr_cds.adoc`, schema `openehr_cds_3.0.0-draft` | CC BY-ND 3.0 (text), CC BY-SA 3.0 (schema) | `MODULE_ID`, `DATA_REQUIREMENT`, `MODULE_SIGNATURE`, `EVALUATION_RESULT`, `EVALUATION_REQUEST`, `NAMED_VALUE`, `DECISION_SERVICE`, `DEFINITION`, `VALUE_STATE`, and the chapters on the EL profile, the decision context, absent and unknown values, and temporal semantics |

### openEHR community and implementers

- openEHR TP-examples at `74a458e8573ced3301a02a7a9e939697994ddd9b`
  (CC BY-SA 3.0, vendored in `docs/specs/tp-examples/`):
  `issues_tp_references.adoc` (Marand and DIPS on references and ADL
  constraints), `issues.adoc` (queues and ordering),
  `issues_callback.adoc` (callback kinds and an error state, 2018).
- openEHR Discourse: "Is task planning (PROC) retired or not?" (June 2026),
  <https://discourse.openehr.org/t/is-task-planning-proc-retired-or-not/16969>;
  "Task Planning Related Ecosystem?" (January 2026),
  <https://discourse.openehr.org/t/task-planning-related-ecosystem/11704>;
  "Simple tasks for some task planning?" (Better's simple tasks outside the
  EHR, 2024), <https://discourse.openehr.org/t/simple-tasks-for-some-task-planning/5280>;
  "Multiple Instances in TP", <https://discourse.openehr.org/t/multiple-instances-in-tp/1188>;
  "Apply and interrupt a therapy. Sync between tasks",
  <https://discourse.openehr.org/t/apply-and-interrupt-a-therapy-sync-between-tasks/1069>;
  "Task Planning Specification questions",
  <https://discourse.openehr.org/t/task-planning-specification-questions/867>;
  "Major update to openEHR Task Planning (workflow) draft specification"
  (2017), <https://discourse.openehr.org/t/major-update-to-openehr-task-planning-workflow-draft-specification/15489>;
  "FOR REVIEW: Proposed major RM extension specification - Planned Tasks"
  (2017), <https://discourse.openehr.org/t/for-review-proposed-major-rm-extension-specification-planned-tasks/16558>.
- Better, "Better Task Planning" presentation on the openEHR specifications
  wiki, <https://specifications.openehr.org/wiki/download/attachments/582877214/Better+Task+Planning+%28non+tech%29.pdf?version=2>.
- openEHR Archie, the unofficial PROC BMMs 1.0.0 to 1.6.0 under
  `referencemodels/src/main/resources/bmm/openEHR/components/PROC/`
  (read for comparison, not used).
- Iglesias N, Juarez JM, Campos M. Business Process Model and Notation and
  openEHR Task Planning for Clinical Pathway Standards in Infections:
  Critical Analysis. J Med Internet Res 2022;24(9):e29927.

### HL7

- FHIR R5 Workflow (§12.0), Task (§12.1, the state machine §12.1.2.2 and the
  queue §12.1.2.1), Appointment (§12.14), ServiceRequest (§12.18),
  PlanDefinition (§12.23), RequestOrchestration (§14.17), CarePlan (§9.5),
  SubscriptionTopic (§2.14): <https://hl7.org/fhir/>.
- FHIR R4 DataRequirement and TriggerDefinition:
  <https://hl7.org/fhir/R4/metadatatypes.html>.
- FHIR R6 build (v6.0.0-snapshot1, read 2026-12-10): Task (Normative; adds
  the `unknown` status, removes `instantiatesCanonical` from core),
  RequestOrchestration (Normative; `relatedAction` with `endRelationship`,
  condition kinds `applicability`, `start`, `stop`):
  <https://build.fhir.org/task.html>, <https://build.fhir.org/requestorchestration.html>.
- CPG-on-FHIR 2.0.0, case features (asserted and inferred) and
  `CPGCaseFeatureDefinition`: <https://hl7.org/fhir/uv/cpg/>.

### OMG

- BPMN 2.0.2 (`CallActivity`, `SubProcess`, boundary events,
  `MultiInstanceLoopCharacteristics`): <https://www.omg.org/spec/BPMN/2.0.2/>.
- CMMN 1.1 (`PlanItemDefinition`, `PlanItem`, exit criteria, `PlanningTable`,
  discretionary items, `RepetitionRule`): <https://www.omg.org/spec/CMMN/1.1/>.
- DMN 1.5: <https://www.omg.org/spec/DMN/1.5/>.

### Workflow engines

- Temporal, event history and limits:
  <https://docs.temporal.io/workflow-execution/event>,
  <https://docs.temporal.io/workflow-execution/limits>,
  <https://docs.temporal.io/workflow-execution/continue-as-new>.
- Camunda 8, process instance migration and incidents:
  <https://docs.camunda.io/docs/components/concepts/process-instance-migration/>,
  <https://docs.camunda.io/docs/components/concepts/incidents/>.

### Law

- Regulation (EU) 2016/679 (GDPR), Art 5(1)(c), 5(1)(d), 5(2), 22 and 25.

### Standards for the text

- BCP 14 (RFC 2119, RFC 8174) for the requirement key words.

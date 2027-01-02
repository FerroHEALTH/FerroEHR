# Hazard log: the logging component

This page is the clinical safety hazard log of FerroEHR's European logging
software component, the part of the EHR system that "provides logging
information related to access by health professionals or other individuals to
priority categories of personal electronic health data" (EHDS Art. 2(2)(o),
Regulation (EU) 2025/327). EHDS Annex II 1.1 asks that the harmonised software
components "achieve the performance intended by its manufacturer" and be
designed so that, "during normal conditions of use, they are suitable for their
intended purpose and their use does not put at risk patient safety".

The Regulation names no method or standard for showing that, so the form of
this log is FerroEHR's own design. For each hazard it states the cause, what
could happen to a patient, the control, the test that shows the control holds,
and what remains. "Normal conditions of use" are those of the
[intended-purpose statement](intended-purpose.md). The log is the EHDS-side
companion of the [CRA risk assessment](cra-risk-assessment.md), and it is
versioned with the release like every page of this book. The performance
side of Annex II 1.1, the component's stated performance and the test that
measures it on every release, is on
[the logging component's intended performance](logging-performance.md).

<!-- toc -->

> [!WARNING]
> The quotations are from the Official Journal text vendored in the repository
> at
> [`docs/law/eu/ehds/text.html`](https://github.com/FerroHEALTH/FerroEHR/blob/main/docs/law/eu/ehds/text.html)
> ([EUR-Lex](https://eur-lex.europa.eu/eli/reg/2025/327/oj)). A control and a
> passing test show what the software does; they do not show that the
> component meets Annex II, which no conformity assessment has examined.

## The component and the surface it records

The component is, in the code: the FerroHEALTH products' shared crates
`ehds-logging` 0.50.1 (the Annex II 3.2 access record, the Art. 14(1)
categories and their classification, the Art. 9(2) retention floor and the
emergency mark) and `ihe-atna` 0.50.1 (the BALP and DICOM renderings and the
ATNA sender), from FerroAUDIT; `ferroehr::system_log` (the access-event model,
the audit store, what each rendering says and the sinks),
`ferroehr-rest::system_log` (the middleware that records every API access and
classifies it), the ITI-81 `GET /fhir/r4/AuditEvent` retrieval with the FHIR
read of one record by its id, and the retention register in
`ferroehr::storage::marks`. The middleware is installed outermost on the API
router, around the authentication layer, so it sees every response of the
openEHR REST surface, refusals included. What each record holds, field by
field against Annex II 3.2, is on the
[audit trail](../ehds-logging.md#the-ehds-logging-elements-mapped) page.

Test paths below are relative to the repository root. Each was read for this
log; "no test" means none exists.

## H1: an access is not recorded

**Cause:** a route the middleware does not classify; a record dropped when
the emission queue is full or the store is unreachable; a domain-level
access (resolving a subject to an EHR, an EHR Extract export) that skips
the middleware; a query whose record does not say whose data it read; reads
made straight against the database.

**Effect:** a patient, or the organisation investigating a breach, cannot
learn that their record was read. Under EHDS Art. 9 a patient has a right to
that information.

**Control:** every generated ITS-REST operation has an explicit audit
classification, and an operation without one has no class to be recorded
under, so every mounted route is held to its own.
The extension routes that change a record carry one too: the physical delete
of a demographic party is recorded as a delete of that party, as the physical
EHR delete is of the EHR. A rejected access (`401`, `403`) is always recorded.
Every record of a request is written into the audit store before the
response leaves, and a request whose record cannot be written is answered
`503`; the domain-level operations withhold their result the same way. No
record waits in memory, so a crash, a restart or overload loses none of a
request already answered. An AQL execution names every EHR it served, a
`SELECT DISTINCT` excepted: the record of the one EHR it served, or one record
with a member per EHR, each read as the record of that EHR. `deployment.profile = "production"` refuses audit switched off
unless it is accepted by name.

**Shown by:**

- `app/ferroehr-rest/src/system_log/classify.rs`:
  `every_generated_operation_is_explicit`,
  `every_read_operation_produces_an_access_record`,
  `an_operation_without_a_row_has_no_audit_class`,
  `representative_mappings`;
- `app/ferroehr/tests/it/operator_acts.rs`:
  `a_party_deletion_is_recorded_naming_the_party`;
- `app/ferroehr-rest/tests/it/audit_e2e.rs`: one test per resource family
  (for example `composition_get_emits_read_record`,
  `aql_execute_emits_execute_record`), `unauthenticated_request_emits_401_record`,
  `a_response_leaves_after_its_record_is_stored`,
  `a_request_whose_record_cannot_be_written_is_refused`,
  `the_refusal_carries_an_openehr_error_body_and_retry_after`,
  `aql_execute_emits_one_access_record_per_served_ehr`;
- `app/ferroehr/tests/it/access_event_fail_closed.rs`:
  `a_subject_lookup_is_withheld_when_its_record_is_rejected`,
  `an_extract_export_is_withheld_when_its_record_is_rejected`;
- `app/ferroehr/src/config/deployment/tests.rs`:
  `production_refuses_each_open_gap_and_names_the_remedy`;
- `app/ferroehr/tests/it/legal_marks.rs`:
  `setting_and_lifting_a_mark_is_recorded_in_the_access_trail`;
- `app/ferroehr-rest/tests/it/audit_route_coverage.rs`:
  `every_route_writes_exactly_one_access_record` enumerates every route the
  assembled router mounts, the extension routes included, drives each one
  once, and asserts exactly one access record carrying its operation id. The
  routes it exempts (the health probes, the public status and discovery
  documents, the OpenAPI document and Swagger UI, the `OPTIONS` manifest and
  the management surface) are listed in the test with the reason.

**Remains:** a write's record is written after its clinical commit, in the
audit cluster, so a process that dies between the two commits loses that
write's record until the durable reservation of
[#5762](https://github.com/FerroHEALTH/FerroEHR/issues/5762) closes the
window. A `SELECT DISTINCT` and an aggregate over more than 10,000 parties are recorded with who asked, when
and how many rows were served, and without whose data they read
([what the record holds](../audit.md#what-a-querys-record-does-not-name)),
so the effect above stands for them: the person cannot learn of that access from
their log, and it cannot be established afterwards. In the releases from 5.1.0 to
6.0.0-rc17 it stands for every AQL query over parties (`FROM PERSON`, `FROM PARTY`
and the other demographic classes).
Database access outside the server is recorded nowhere.

## H2: a record names the wrong person, organisation or patient

**Cause:** the actor taken from something other than the verified
credential; an organisation guessed when the token carries none; the EHR
taken from the wrong part of the request; one record written for an AQL
page that served several patients.

**Effect:** an access is attributed to a professional who did not make it,
or recorded against the wrong patient, so a patient is told of an access to
someone else's record and the real one goes unseen.

**Control:** the principal comes from the authenticated credential; a `401`
records the caller as unknown and never fabricates one. The organisation is
the provider of the caller's party binding, read from the CDR, and is never
taken from a token claim. The EHR comes from the resource
the dispatch resolved, or from the request path where none exists. An AQL
execution records each served EHR separately. A token's issuer classifies
its caller: the record carries the acting mode (`person`, or `client` for a
delegate acting for a person) and the person the token names; with `[authz.assurance]` configured, it carries the
assurance level the token maps to, and a token below the configured minimum is
refused with a step-up challenge. The DICOM message and the FHIR
`AuditEvent` give the client and this server the same data-flow role (DICOM
PS3.15 §A.5.2.7, IHE BALP): on a read the server is the source and the client
the destination, on a write or a query the client is the source. A FHIR
record of a delete carries the agent types the BALP `Delete` profile fixes
(the client as DCM `110150` Application, the server as `custodian`). The
FHIR `AuditEvent` names the object a read, create, update or delete touched
by its openEHR object id, as `entity.what.identifier` in the system
`urn:openehr:object-id`, and ITI-81 finds it by `entity.identifier`. The
syslog form of an EHR-level record names the same object beside the patient,
as a URI participant object, so the record of an EHDS Art. 3(3) hold names
the held composition (`access-delay:<vo>`).

**Shown by:**

- `app/ferroehr/tests/it/audit_ehds_mapping.rs`:
  `element_a_the_accessing_organisation_is_recorded_and_rendered_in_fhir`,
  `element_b_the_person_who_accessed_is_recorded_and_rendered`,
  `element_b_the_professional_behind_a_client_is_recorded_and_rendered`,
  `the_assurance_level_is_recorded_and_reaches_the_fhir_rendering_as_a_level`,
  `nen_7513_the_actor_roles_are_recorded_and_rendered_in_both_formats`;
- `app/ferroehr/tests/it/audit_store.rs`:
  `access_fields_round_trip_on_both_write_paths`,
  `the_accessing_provider_round_trips_on_both_write_paths`,
  `the_actor_roles_round_trip_on_both_write_paths`,
  `both_inserts_persist_the_authentication_columns`;
- `app/ferroehr-rest/tests/it/patient_data_assurance.rs`:
  `a_token_below_the_minimum_gets_the_step_up_challenge`,
  `a_delegate_acting_for_a_professional_passes_and_is_recorded`;
- `app/ferroehr-rest/src/system_log/middleware/tests.rs`:
  `ehr_id_from_the_matched_route`, `object_id_from_template_paths`,
  `object_id_from_query_paths`, `object_id_from_demographic_paths`;
- `app/ferroehr-rest/tests/it/audit_e2e.rs`:
  `unauthenticated_request_emits_401_record`,
  `aql_execute_emits_one_access_record_per_served_ehr`;
- `app/ferroehr/src/system_log/fhir/tests.rs`:
  `dicom_and_fhir_agree_on_the_data_flow_direction`,
  `delete_carries_the_agent_types_balp_delete_fixes`,
  `a_classified_read_names_its_object_by_identifier`;
- `app/ferroehr/src/system_log/message.rs`:
  `an_access_delay_record_names_the_patient_and_the_held_composition`.

**Remains:** the assurance block is off by default, and a system client's
credential is recorded as that client. A Basic user is bound to a person by
its key; with a minimum configured, Basic is refused on patient data. The DICOM format has no element for the assurance
level, so the syslog feed carries none; the FHIR record carries the level as
the BALP `ihe-assuranceLevel` extension, and the raw claim value stays in the
local store's column.

## H3: the category of the data is not recorded

**Cause:** a template or archetype missing from the deployment's
audit category register; a record type the classifier does not reach.

**Effect:** a record cannot say whether the access reached a patient
summary, a prescription or a test result, which Annex II 3.2(c) asks for
and the patient's information under EHDS Art. 9(2)(c) depends on.

**Control:** each access is classified when it happens by `ehds-logging`, by
template id, then root archetype id, then the query's positive constraints,
every one of which must be mapped. A logical delete is
classified by the version it deleted, a `VERSIONED_COMPOSITION` read by the
composition it holds, a `CONTRIBUTION` read (with or without
`Prefer: resolve_refs`) by the versions it committed, and an EHR Extract
export or import by the versions it carried or landed. `EHR`, `EHR_STATUS`,
`EHR_ACCESS` and the directory are recorded `none` by resource kind. While
the audit category register declares no template and no archetype, the map
FerroEHR ships for the published CKM templates and COMPOSITION archetypes of
one priority category applies, and `deployment.profile = "production"`
refuses a register write that switches it off with nothing declared. An access the map
cannot classify is recorded `unclassified`, with the ids as evidence, and is
never refused. Each record carries the digest of the map that classified it.

**Shown by:**

- `app/ferroehr-rest/tests/it/audit_categories.rs`:
  `an_unmapped_template_is_unclassified_with_its_ids_as_evidence`,
  `a_multi_category_query_records_every_category_it_served`,
  `a_leaf_only_query_is_classified_from_its_constraints`,
  `a_zero_row_query_is_classified_from_its_constraints`,
  `a_not_contains_operand_never_counts`,
  `a_flat_write_is_classified_by_its_template`,
  `a_logical_delete_is_classified_by_the_version_it_deletes`,
  `a_versioned_composition_read_is_classified_by_its_composition`,
  `a_contribution_read_is_classified_by_its_versions`,
  `the_shipped_map_classifies_an_undeclared_deployment`;
- `app/ferroehr/tests/it/service_message_audit.rs`:
  `the_extract_records_carry_the_categories_of_the_data`;
- `app/ferroehr/src/config/deployment/tests.rs`:
  `production_requires_a_category_map_unless_accepted`;
- `app/ferroehr/tests/it/audit_ehds_mapping.rs`:
  `element_c_the_priority_category_is_recorded_and_rendered_in_fhir_only`.

**Remains:** the shipped map covers only the published CKM templates and
archetypes whose data sit in one priority category, and a deployment's own
map replaces it whole, so a map that misses a template the deployment uses
yields `unclassified` records. Records in the
demographic domain carry no classification, because no priority category
lives there. A deployment's own map is the audit category register, an admin
register at the shipped map until it is written.

## H4: a record misstates where the data came from

**Cause:** a body's `FEEDER_AUDIT` provenance ignored; an AQL page's
origins taken from one row only.

**Effect:** a patient or a reviewer is told the wrong system created the
data that was read (Annex II 3.2(e)).

**Control:** each committed version records the distinct originating systems
of its body; a body with none records the origin of the committer's
`data_origin` grant in the CDR, or this server; a read records the origins of
what it served, an AQL page the union, with the true count beside a capped
set. The FHIR `AuditEvent` of a read or a query carries the origins of the
data it served.

**Shown by:** `app/ferroehr/tests/it/access_origins.rs`:
`a_body_without_feeder_audit_has_this_server_as_its_origin`,
`a_granted_origin_stamps_a_direct_commit`,
`feeder_audits_anywhere_in_the_body_count_once_each`,
`an_aql_page_records_the_union_of_the_origins_it_served`,
`an_unstamped_row_is_assessed_from_the_body_at_read`;
`app/ferroehr-rest/tests/it/audit_e2e.rs`:
`composition_get_records_the_origins_of_the_served_data`;
`app/ferroehr/src/system_log/fhir/tests.rs`:
`query_record_carries_the_origins_of_the_served_data`.

**Remains:** the DICOM rendering carries no origins, because PS3.15 defines no
element for them; the local store and the FHIR export carry them.

## H5: the log is lost, or reaped too early

**Cause:** a retention period shorter than the law requires; a reaper that
deletes more than it should; the database that holds the local store lost;
a forwarding sink down.

**Effect:** the information a patient has a right to for "at least three
years from each date of access" (EHDS Art. 9(2)) no longer exists.

**Control:** the controller's access policy states the period with the floors
and ceilings its law sets, and a policy write whose period is under a declared
floor, or under the three years of Art. 9(2) for a controller in the Union, is
refused. With no period declared every record is kept without end, and the
`log_retention` readiness indicator reads degraded. The reaper deletes only
records past their end, in calendar years where the period is given in years, and
the chain stays verifiable after it runs. The forwarding outboxes keep
records in the store until the sink takes them, and the syslog route closes
its connection with a TLS `close_notify` when it stops, so the records it
sent last are not lost to a reset. `production` refuses audit switched off
unless accepted by name.

**Shown by:**

- `app/ferroehr-rest/tests/it/access_policy_http.rs`:
  `a_log_retention_that_breaks_a_bound_is_refused_and_one_that_holds_applies`;
- `app/ferroehr/src/system_log/retention.rs`:
  `the_floor_is_art_9_2_or_the_longest_declared_floor`;
- `app/ferroehr/tests/it/audit_store.rs`:
  `reap_deletes_only_rows_past_the_horizon`,
  `reap_years_deletes_only_rows_past_the_calendar_horizon`;
- `app/ferroehr/tests/it/audit_chain.rs`:
  `retention_reaping_leaves_a_verifiable_trail`;
- `app/ferroehr/tests/it/audit_feed.rs`:
  `arr_outage_leaves_rows_pending_then_delivers_on_recovery`;
- `app/ferroehr/tests/it/system_log_tls_roundtrip.rs`:
  `the_route_closes_its_connection_with_close_notify_when_it_stops`.

**Remains:** a local store shares the fate of its database, so backups and
an off-box sink are the deploying organisation's
([B7](../threat-model.md#b7-the-audit-trail)).

## H6: a patient cannot read their log

**Cause:** the log reachable only with an administrator credential; no
retrieval scoped to one patient.

**Effect:** the information EHDS Art. 9 gives a patient cannot be produced.

**Control:** ITI-81 `GET /fhir/r4/AuditEvent` searches the log by patient,
agent, action and date, and a caller holding a `read_subject_audit` grant in
the CDR reads one subject's records and nothing else. EHDS Art. 9(2) has the information
provided "through electronic health data access services", which the Member
States establish (Art. 4(1)); FerroEHR serves the log to such a service and
has no patient-facing interface of its own. Where a deployment turns on the
EHDS Art. 3(3) delay (the access-delay register), the subject-scoped read leaves out
the records about a held composition until a professional releases it or the
hold expires, and then serves them with their original times
(`ehds-logging` 0.3.3); the syslog and FHIR feeds and the event stream are
controller feeds and carry those records unfiltered.

**Shown by:** `app/ferroehr-rest/tests/it/audit_iti81.rs`:
`searchset_bundle_with_filters_and_paging`,
`a_subject_audit_grant_reads_one_subjects_log_and_nothing_else`,
`rbac_gates_the_audit_surface_to_admins`;
`app/ferroehr-rest/tests/it/access_delay_trail.rs`:
`a_record_about_a_held_composition_appears_in_the_persons_trail_at_release`,
`a_record_about_a_held_composition_appears_in_the_persons_trail_at_expiry`;
`app/ferroehr/tests/it/access_delay_sinks.rs`:
`the_syslog_feed_carries_a_record_about_a_held_composition`,
`the_fhir_feed_carries_a_record_about_a_held_composition`,
`the_event_stream_carries_the_commit_of_a_held_composition`.

**Remains:** `[authz.grants] allowed` does not allow `read_subject_audit` by
default, so the log is admin-only until the deployment allows it and grants
it to the service that serves the person. A deployment that passes a
controller feed to the person shows them the records about a held composition
before its release.

## H7: the access log is altered

**Cause:** a record changed or deleted in the database, by a compromised
application role or by someone with direct access.

**Effect:** an access disappears, or appears to have been made by someone
else, and the record a patient or a court relies on is false.

**Control:** both logs are sealed in windows (#6242): the system records
and the access log's entries. A system record's content digest, computed by
the writer, covers every column but its position and the digest, its search
tokens included. About once a minute every committed record of each log past
its last window is sealed with the SHA-256 of its records' ids and content
digests, each seal following the one before it and signed with the
keyring's key, and the verifier recomputes every window, every system
record's content digest and every column the access log derives from an
entry's content. Each render policy a record names is checked against its
own digest, and each search token and token set against its content.
`UPDATE`, `DELETE` and `TRUNCATE` on either log are refused by its triggers
and the runtime role's grants; a record newer than the last seal (at most a
minute and the frontier's lag) is protected by those refusals alone. The application role cannot run DDL or
rewrite the log. The server verifies one minute after boot and then every
`[audit.store] verify_interval` (default one hour), logs a finding at
`ERROR`, counts it in `atna_audit_chain_findings` and shows it on the
`audit_chain` readiness indicator; forwarding puts copies off the box.

**Shown by:**

- `app/ferroehr/tests/it/audit_chain.rs`:
  `a_modified_audit_record_is_detected_and_named`,
  `a_deleted_audit_record_is_detected_in_the_middle_and_at_the_end`,
  `the_audit_table_refuses_mutation_deletion_and_truncation`,
  `the_application_role_cannot_run_ddl_or_rewrite_the_audit_trail`,
  `the_batched_write_path_is_sealed_too`,
  `the_chain_check_reports_a_tampered_record_on_the_health_surface`,
  `the_audit_subsystem_schedules_the_chain_check`,
  `the_digest_covers_every_column`,
  `every_hashed_column_is_tamper_evident`,
  `a_changed_or_missing_render_policy_is_reported`,
  `a_changed_search_token_or_set_is_reported`;
- `app/ferroehr/tests/it/system_log_seal.rs`:
  `a_window_never_covers_a_record_a_transaction_still_writes_or_holds`,
  `a_changed_record_in_a_sealed_window_is_reported`,
  `a_removed_record_in_a_sealed_window_is_reported`,
  `an_inserted_record_in_a_sealed_window_is_reported`,
  `a_window_folds_only_once_every_record_of_it_is_reaped`;
- `app/ferroehr/tests/it/audit_store.rs`:
  `the_access_trail_refuses_rewriting_deletion_and_truncation`;
- `app/ferroehr/tests/it/access_log_seal.rs`:
  `a_window_never_covers_an_entry_a_transaction_still_writes`,
  `a_changed_record_in_a_sealed_window_is_reported`,
  `a_removed_record_in_a_sealed_window_is_reported`,
  `an_inserted_record_in_a_sealed_window_is_reported`,
  `the_fold_removes_whole_sealed_windows_only`.

**Remains:** the seals give evidence of tampering and do not prevent it,
and a record of either log newer than the last seal is protected by the
refused changes alone.
A deployment that sets `verify_interval = 0` finds a broken seal only
when an operator runs the check. The indicator never flips readiness, so a
finding reaches someone only through an alert on the counter or the
indicator, which the deploying organisation sets up.

## H8: the log discloses more than it should

**Cause:** the category classification or identifying content copied into
request logs, spans or metrics; the log served to a caller with no right to
it.

**Effect:** the log of who read a patient's record becomes a disclosure of
that record.

**Control:** the classification stays in the access log; telemetry carries
no identified data; the ITI-81 surface is authorised like any other.

**Shown by:** `app/ferroehr-rest/tests/it/audit_categories.rs`:
`the_classification_never_reaches_spans_logs_or_metrics`;
`app/ferroehr/tests/it/privacy_leak.rs`:
`the_atna_records_carry_the_opaque_pseudonym_and_nothing_else`;
`app/ferroehr-rest/tests/it/audit_iti81.rs`:
`rbac_gates_the_audit_surface_to_admins`;
`app/ferroehr-rest/tests/it/audit_record_read.rs`:
`the_read_is_admin_only`, `the_read_writes_its_access_record`.

**Remains:** the log names patients and actions by design, so whoever holds
ITI-81 access reads that.

## H9: an emergency access to data restricted under EHDS Art. 8 is not marked

**Cause:** a natural person restricts the access of health professionals to
some of their data (EHDS Art. 8), and a professional reaches that data
anyway because the person's vital interests require it (Art. 11(5)). Without
a mark, the access record of that emergency looks like any other.

**Effect:** EHDS Art. 9(1) includes "access provided in accordance with
Article 11(5)" in what a patient is told about, and Art. 11(5) asks that such
cases be "logged in a clear and understandable format" and be "easily
accessible for the data subject". An unmarked emergency access hides that it
happened.

**Control:** an emergency is a justification of the controller's access
policy (`ACCESS_POLICY.justifications` with `emergency` set), invoked by the
callers it names with a declared purpose and a reason in `x-access-reason`.
Without the reason it is refused before any directive is read. An access
that rested on it is recorded from the access decision, never from the
declared purpose alone: the `justification` column holds the kind and the
reason, the access-log entry names the `emergency` authorisation with the
reason, and the FHIR `AuditEvent` carries the reason as the text of the
purpose of use and the `ehds-logging` entity `ehds-emergency-access`, which
states the mark in plain words. The person's own subject-scoped ITI-81
retrieval serves that document. A GDPR Art. 18 restriction refuses an
emergency as any access, and an access-service caller that reads an EHR
whose person opted out of the access services (EHDS Art. 10) under the
Art. 10(2) override is recorded the same way, with an
`access-opt-out-override` record against the EHR, whether the request named
it in its path or a query served it. A query stated as such an emergency
whose result could not say which EHRs it served is refused with `400`,
so the override it makes is never left unrecorded.

**Shown by:** `app/ferroehr-rest/tests/it/access_justified_http.rs`:
`an_emergency_lifts_an_overridable_restriction_and_is_marked`,
`the_subjects_own_log_shows_the_reason`,
`a_gdpr_restriction_refuses_a_justified_access`;
`app/ferroehr/tests/it/audit_ehds_mapping.rs`:
`art_11_5_the_emergency_mark_reaches_the_fhir_rendering_only`;
`app/ferroehr/tests/it/audit_store.rs`:
`both_inserts_persist_the_justification_and_it_cannot_be_rewritten`;
`app/ferroehr-rest/tests/it/access_opt_out_http.rs`:
`the_vital_interest_override_reads_the_ehr_and_is_recorded`;
`app/ferroehr-rest/tests/it/access_opt_out_override_http.rs`:
`a_query_over_several_ehrs_records_the_override_of_each_opted_out_one`,
`an_emergency_query_that_cannot_say_whom_it_served_is_refused_by_its_shape`;
`app/ferroehr/tests/it/access_eval_steps/steps_justification.rs`:
`an_emergency_needs_a_reason_and_lifts_an_overridable_restriction`.

**Remains:** the Art. 8 restriction hides restricted data from every
professional route, query and export, and only a caller an emergency
justification names, stating a reason, reads it
(`app/ferroehr-rest/tests/it/access_restriction_http.rs`:
`only_an_emergency_access_reads_restricted_data_and_is_marked`). Whether the
reason is true is the clinician's responsibility and the reviewer's to
check; FerroEHR records it as stated. The DICOM syslog rendering has no
element for the mark.

## When the log is reviewed

The log is reviewed in the release that changes any module of the component
listed above, with the hazards, controls and test names checked against that
release's tree. It is also reviewed when an incident, a complaint or a
vulnerability shows a hazard the log does not name. The
[technical documentation](https://ferrohealth.eu/docs/ehds/technical-documentation.html) cites it as the
EHDS-side risk assessment of the component.

| Version | Date | Change |
|---|---|---|
| 1 | 2026-10-06 | First log, nine hazards |
| 2 | 2026-10-07 | H9 names the EHDS Art. 8 restriction; the emergency mark and the subject-scoped retrieval are its control |
| 3 | 2026-10-08 | Reviewed for release 4.3.6 (changes since 4.3.5: the assurance level and the natural person, the emergency mark, the FHIR connector removed beside the ITI-81 route); every named test exists and asserts its control; no hazard added |
| 4 | 2026-10-15 | Reviewed for release 4.3.9 (changes since 4.3.6: digest version 2 of the audit chain over every column, audit migration 0011 (#3686); one data-flow direction for the DICOM and FHIR renderings (#3687) and the BALP `Delete` agent types (#3750); the physical party delete classified and its party named (#3683); every audit-store and retention-register checkout through the typed database acquire (#3749)); every named test exists and asserts its control; H1, H2 and H7 name the new tests, H7 the version 1 records; no hazard added |
| 5 | 2026-10-20 | Reviewed for release 5.1.0 (changes since 5.0.0: the audit FHIR feed authenticates with an OAuth 2.0 client-credentials token, and a token endpoint that refuses or cannot be reached is a transport error, so the records stay pending and are delivered on recovery as H5 states (#3829); the assurance and professional rules the access record carries move under `[authz]` (#3872)); every named test exists and asserts its control; no hazard added |
| 6 | 2026-10-20 | Reviewed for release 5.2.0 (changes since 5.1.0: the EHDS Art. 8 restriction of access lands, so H9's control is the restriction with its emergency override and the mark on that access record (#3682); a read of a party's protected identifiers is recorded per scheme (#3776); the access context carries whether a request enforces the restriction); every named test exists and asserts its control; no hazard added |
| 7 | 2026-10-20 | Reviewed for the move onto FerroAUDIT (#3887): the access record, its categories and their classification, the retention floor and the emergency mark come from `ehds-logging` 0.1.1, the BALP and DICOM renderings and the ATNA sender from `ihe-atna` 0.1.1; the syslog feed sends over TLS only; H2, H3 and H9 name the moved tests; every named test exists and asserts its control; no hazard added |
| 8 | 2026-10-22 | Reviewed for release 5.3.2 (changes since 5.2.0: the move onto FerroAUDIT of review 7 (#3887), then `ehds-logging` and `ihe-atna` 0.2.4 (#3902), so the record carries the token's `jti`, the operation subtype, `outcomeDesc` and the optional DICOM elements again, a Basic user is recorded with no issuer, a retention without end or under three years is stated as such, and archetype ids are compared as openEHR BASE 1.3.0 asks with each id kept as the access named it (#3908); the ITI-81 search form-decodes its query string (#3891)); every named test exists and asserts its control; no hazard added |
| 9 | 2026-10-24 | Reviewed for release 5.4.0 (changes since 5.3.3: `ehds-logging` and `ihe-atna` 0.2.5, and the audit drain closes its syslog connection with a TLS `close_notify` when it exits, logging and counting a close that fails, so the records it sent last are not lost to a reset (#3959); H5 names its test); every named test exists and asserts its control; no hazard added |
| 10 | 2026-10-27 | Reviewed for release 5.5.0 (changes since 5.4.2: syslog frames are delivered from `ihe-atna`'s spool with retries, and `[audit.fhir_feed] batch_size` and `max_retries` are gone (#4029); the ITI-81 query is read and answered by `ihe-atna`'s `retrieve` and requires a `date` (#4030, #4040); each access record is deleted at its own retention end (#3899); the chain check verifies from the last intact link, and the FHIR feed owes only the records written while it is configured (#4100, #4102); the access record and its renderings carry the data permit (#3379, #4120); the source address comes from the family server stack, believing a forwarded address only from a trusted proxy (#4025); every access to one EHR names the EHR and the user, so H2 names `ehr_id_from_the_matched_route`, the test #4192 put in place of `ehr_id_from_various_paths`); every named test exists; no hazard added |
| 11 | 2026-10-28 | Reviewed for release candidate 5.6.0-rc1 (changes since 5.5.0: the store keeps each record's facts in columns and renders its `AuditEvent` on read under the render policy the record names, the chain digest covers every column in one version, and audit migration 0017 refuses a store holding records of an earlier release, so no record keeps an older digest and H7 drops that remainder (#4300); the `recorded_at` indexes ascend (#4302); every ITI-81 parameter answers through search tokens the chain covers (#4313); the ITI-81 retrieval moves to `/ferroehr/rest/fhir/r4/AuditEvent` (#4330); a deployment that declares no category map records the published CKM priority-category templates and archetypes through the shipped map, so H3 names its test and its remainder no longer says FerroEHR ships none (#4298); H7 names the render-policy and search-token tests and the digest test #4300 renamed); every named test exists; no hazard added |
| 12 | 2026-10-29 | Reviewed for release candidate 5.6.0-rc2 (changes since the 5.6.0-rc1 review: a body without `FEEDER_AUDIT` committed directly by a client the `[[authz.origin]]` register names records that client's origin, so H4 names it and its test, and the retention register keys a period on the origin of the data (#4299); H3's remainder said the binary ships no category map, which #4298 changed; the FHIR rendering of an access record `ehds-logging` does not classify carries the BALP `entity:data` slice its profile requires (#4353); the component's intended performance is stated and measured (#4293), and its ATNA transactions are exercised against independent implementations (#4296)); every named test exists; no hazard added |
| 13 | 2026-10-29 | Reviewed for release candidate 5.6.0-rc3 (changes since the 5.6.0-rc2 review: FerroEHR takes `ehds-logging` and `ihe-atna` 0.3.2, and the FHIR `AuditEvent` names the object it touched by its openEHR object id as `entity.what.identifier` where it wrote a `what.reference` no FHIR server resolves, so H2 states it and names its test (#4366); the audit store writes a drained batch, its search tokens and its token sets in one transaction on one connection, and the GIN index on `search_tokens` collects new entries in a 512 kB fast-update list (GIN `fastupdate`) that audit migration 0019 sets, which changes no control H5 or H7 states (#4375, #4424); the ITI-81 route answers an authentication refusal as an `OperationOutcome`, the fail-closed `503` is RFC 9457 problem details, and `fail_closed_503_carries_openehr_error_body_and_retry_after` asserts the problem body (#4342)); every named test exists; no hazard added |
| 14 | 2026-11-01 | Reviewed for release candidate 5.6.0-rc6 (changes since the 5.6.0-rc3 review; the logging component did not change in 5.6.0-rc4 or 5.6.0-rc5: FerroEHR takes `ehds-logging` and `ihe-atna` 0.3.3, and with the EHDS Art. 3(3) delay turned on the subject-scoped ITI-81 read leaves out the records about a held composition until it is released or expires, while the syslog and FHIR feeds and the event stream carry them as controller feeds, so H6 states the hold and its remainder and names its tests (#4351, #4521); placing, releasing and expiry of a hold are access records (#4351); ITI-81 `entity.identifier` finds a request id or a created version uid from the record's own columns through a hash index (audit migration 0020), and retention deletes the search tokens no remaining record names while the database still refuses to delete one a kept record names, which changes no control H7 states (#4524); the Service Model vocabulary leaves the component's identifiers with no test renamed (#4213)); every named test exists; no hazard added |
| 15 | 2026-11-01 | Reviewed for release candidate 5.6.0-rc7 (changes since the 5.6.0-rc6 review: the syslog form of an EHR-level record names its object beside the patient as a URI participant object, so the record of an Art. 3(3) hold names the held composition as its FHIR `AuditEvent` does, and H2 states it and names its test (#4569); the EHDS Art. 10 opt-out lands, the access context carries whether a request enforces it, an access-service caller's read under the Art. 10(2) override carries the emergency mark and a route that names the EHR adds an `access-opt-out-override` record, and recording, reversing and reading the register are access records, so H9 states the override's mark and names its test (#4516)); every named test exists; no hazard added |
| 16 | 2026-11-02 | Reviewed for release candidate 5.6.0-rc8 (changes since the 5.6.0-rc7 review: the access classification reads one operation table with every operation's audit class unchanged, and `every_generated_operation_is_explicit` and `unrecognised_operation_fails_closed_to_default` still hold it (#4721); the ADL 1.4 to ADL 2 conversion routes are access records, the template conversion a read of the template it names and the archetype conversion through the fail-closed default (#4655); a rejected access record refuses the request with `503` through the one service error type (#4657); the audit store's batch insert takes one batch-column struct, and functions no path called are deleted from the store and the chain check (#4746, #4747); audit migration 0021 drops the linkage domain, and the subject crossings keep their `linkage`-domain access records (#4684); a COMPOSITION tag read's access record names the tagged COMPOSITION (#4768); under `deployment.spec_profile = "stable"` a party read records one access to each party it discloses through `reverse_relationships`, beside the read's own record, as an AQL statement does for each EHR it serves (#4775)); every named test exists; no hazard added |
| 17 | 2026-11-02 | Reviewed for release candidate 5.6.0-rc9 (changes since the 5.6.0-rc8 review; 5.6.0-rc8 was tagged and not published: audit migration 0022 drops the three horizon reap functions nothing called, and the unused store method that called `audit.reap_audit_events` is deleted, so the trail is reaped only through `audit.reap_audit_events_due` and each record's own retention end, which H5 states; `reap_deletes_only_rows_past_the_horizon` and `reap_years_deletes_only_rows_past_the_calendar_horizon` exercise that path (#4770)); every named test exists; no hazard added |
| 18 | 2026-11-02 | Reviewed for release candidate 5.6.0-rc10 (changes since the 5.6.0-rc9 review; 5.6.0-rc9 was tagged and not published, and the logging component's paths did not change: the access record of a VERSION read names the content it served and, for a COMPOSITION, the origins of its data, as the bare reads already did, with the parsed EHR id (#4660); every read of the outbox feed is an access record (#4786)); every named test exists; no hazard added |
| 19 | 2026-11-04 | Reviewed for release 5.6.0 (changes since the 5.6.0-rc10 review: the logging component's modules changed only by refactors that change no record: one macro declares every guarded REST handler (#4887), every route calls its operation's handler with no operation-string match (#4662), the last REST and service forwarders go (#4663), and the committer context, the audit borrows and the service error move below the service (#4835); outside them, a manifest export under the EHDS Art. 10(2) override records the override against the EHR it exports (#4870), and the scope of the logging component names FerroBRIDGE's recording of its FHIR facade's accesses from FerroBRIDGE 0.0.16 (#4822)); every named test exists; no hazard added |
| 20 | 2026-11-05 | Reviewed for release 5.6.1 (changes since the 5.6.0 review: no module of the logging component changed; the application code is unchanged and a viewer test reads the hosted sandbox posture (#4985); the deployment artifacts pin FerroPIX 0.0.16, FerroBRIDGE 0.0.20 and four FerroSYS crate releases that change no behaviour (#4987)); every named test exists; no hazard added |
| 21 | 2026-11-10 | Reviewed for release candidate 5.7.0-rc1 (changes since the 5.6.1 review; 5.6.2 and 5.6.3 changed no module of the logging component: every access record of an authenticated request carries the outcome of the party binding with the bound party, its groups, the provider acted for and the representation, and the FHIR `AuditEvent`, the DICOM message and the syslog feed render them (#5043, #5118, audit migration 0023); a delegated access records `acting_mode = "delegated"` where it recorded `client`, and a system caller's `system` (#5118); every refused request is an access record through the gated path, with the `refused-*` code of a binding or caller-kind refusal, its own code per caller kind and the name of a missing key claim, and the refusals of tokens that failed verification are budgeted by source network (#5119, #5139, #5140, audit migrations 0024 and 0025); the recorded client is the one the issuer profile admitted, never another `client_id` claim (#5194); `[audit.syslog]` reads its TLS from `[audit.syslog.tls]` (#5217); the family crates move to `ehds-logging` and `ihe-atna` 0.9.1, and the FHIR feed tries a delivery again as `[audit.fhir_feed.endpoint] retry` states while its outbox still keeps every record until the sink takes it, as H5 states (#5209, #5259, #5331); H5 named its four floor tests in `config/mod.rs`, which #5259 moved to `config/audit_tests.rs`, and its member-state test in `system_log/config.rs`, which moves with the retention bounds to `system_log/retention.rs` (#5331), so it names both files; the audit keys take the 5.7.0 configuration tree (#5259); H2 named two assurance tests #5003 renamed, so it names `a_person_token_through_an_unlisted_client_is_refused` and `a_delegate_acting_for_a_professional_passes_and_is_recorded`); every named test exists; no hazard added |
| 22 | 2026-11-11 | Reviewed for release candidate 5.7.0-rc3 (changes since the 5.7.0-rc1 review; 5.7.0-rc2 changed no module of the logging component: the access record takes the purposes of use and the professional roles an IHE IUA access token states, in the new `token_attributes` column (audit migration 0026, chain digest version 3), renders them in the EHDS access record and the BALP `AuditEvent`, and refuses and records a request whose `[audit] purpose_header` names a purpose the token does not state (#5323); a purpose the token states marks an emergency access as a declared one does, so H9 names it and its test; a contact point's request message id is recorded (#5011); `[audit.syslog] url` renders with its credentials masked (#5322); the component moves to `ehds-logging` and `ihe-atna` 0.12.0 (#5320)); every named test exists; no hazard added |
| 23 | 2026-11-13 | Reviewed for release candidate 5.7.1-rc1 (changes since the 5.7.0-rc3 review; 5.7.0-rc4 and 5.7.0 changed no module of the logging component: FerroEHR takes `ehds-logging` and `ihe-atna` 0.16.0 (#5417, #5422, #5465) and then 0.18.0 with `ferrohealth-smart` 0.24.1 (#5437, #5438); the category map is the audit category register, an admin register written by `[authz.rbac] admin_role` with every version kept and every read and write recorded, and a new version classifies the next access on every replica, so H3 states the register and names `production_requires_a_category_map_unless_accepted`, the test that a production deployment refuses a register write leaving the map empty (#5442); a body without `FEEDER_AUDIT` records the origin of the committer's `data_origin` grant in the CDR in place of the `[[authz.origin]]` register, and H4 names the test under its new name, `a_granted_origin_stamps_a_direct_commit` (#5439); the recorded client is the one the policy grants admitted (#5436); the ITI-81 retrieval reads one subject's log for a caller holding a `read_subject_audit` grant in the CDR, and an access-service caller is one holding an `access_service` grant, in place of the removed `[authz.rbac] subject_audit_role` and `access_service_roles`, so H6 states the grant, names `a_subject_audit_grant_reads_one_subjects_log_and_nothing_else` and says the ceiling keeps the log admin-only until the deployment allows the grant (#5521); every access of a representative in the patient portal is recorded bound to the representative's `PERSON`, naming the subject and the relationship, and a former representative is refused and never recorded as the patient (#5446, #5532); the v5.7.0 removal aids of the audit keys are deleted (#5463)); H7 states the shipped `verify_interval` of one hour; every named test exists and asserts its control; no hazard added |
| 24 | 2026-11-25 | Test names checked against the v6.0.0 tree for [the EHDS logging checklist](logging-checklist.md): H1 names the classification test that replaced the fallback, since an operation without an audit class has none to fall back to, and the deployment tests in their own file; H2 names the provider round trip and the middleware and FHIR tests in their own files, and drops the unlisted-client test the portal removal took; H4 names the FHIR test in its own file; H5 names the access policy test that refuses a retention breaking a bound and the Art. 9(2) floor test, which replaced the configuration tests when the retention moved to the access policy; every named test exists; no hazard added |
| 25 | 2026-11-28 | Reviewed for release candidate 6.0.0-rc1 (changes since the 5.7.1-rc1 review: every record is written before its response, an access whose record cannot be written is refused, and `[audit] fail_mode` is gone (#5747); a write reserves its records in its own commit and the reconciler resolves what a stopped replica left (#5762); each access-log entry and each system audit record is written once with its content digest and sealed in signed windows, which the scheduled check verifies in place of a per-row chain walk, and each sink reads both logs by a cursor of its own with a parked set (#6242); the log retention is the controller's `ACCESS_POLICY.log_retention` (#5660); a justified access outside the care relationships records its purpose and the clinician's reason, and an emergency is marked only when it rests on an emergency justification of the access policy, which replaced `[audit] emergency_purpose_codes` and `[authz.rbac] emergency_access_role` (#6587); the access record names the care ground of an attested or rule-exception access (#6173) and carries no guest (#6490); the legal basis is the typed `[audit.regulatory]` (#6770); the audit migrations are one baseline (#6139); the component moves to `ehds-logging` and `ihe-atna` 0.32.0, and the ITI-20 syslog connection under `[audit.syslog.tls] trust_roots_file` connects only once a revocation check cleared the repository's chain (#6814)); the component paragraph names the 0.32.0 pins; every test the hazards name exists; no hazard added |
| 26 | 2026-11-28 | Reviewed for release candidate 6.0.0-rc2 (6.0.0-rc1 was tagged and not published, so review 25 stands for what it carried; since then no module of the logging component changed: the changes are the administrative EHR delete's statement plans (#6834), a template's stored text served from the definition copies (#6840) and the release notes and the performance job of the release run (#6858, #6859)); every named test exists; no hazard added |
| 27 | 2026-11-29 | Reviewed for release candidate 6.0.0-rc3 (6.0.0-rc2 was tagged and not published, so reviews 25 and 26 stand for what it carried; since then: an access-log entry's text columns are taken in one array by the intake, with every column and digest unchanged (#6862); the logging performance evaluation of the release run sets only the `[audit]` keys 6.0.0 reads, so it runs again, and a release candidate always attaches its record (#6866)); every named test exists; no hazard added |
| 28 | 2026-12-06 | Reviewed for release candidate 6.0.0-rc4 (changes since the 6.0.0-rc3 review: `[audit.access_log.witness]` deposits each access-log checkpoint with an external append-only witness, and a contradiction or a refused deposit fails the run and logs at `ERROR` with an `alert` field (#7059); a read that runs again on its party copies writes its access records once, when it is the answer, and a record that cannot be written still answers `503` (#7012); the ITI-20 `AuditEvent` codes the assurance level as the eIDAS level's URI (#7027); an access-log entry's digests are sent as bytes and its parts are cut in one pass, with every stored column, digest and seal unchanged (#7079, #7111); audit migration 0009 sets the analyze thresholds of the append-only audit tables and changes nothing in how or when a record is written, held or sealed (#6932); the index catch-up counts a round once it has indexed its entries, and a token search waiting for it keeps no audit connection (#6981, #7031); FerroEHR takes `ihe-atna` and `ehds-logging` 0.43 (#7095)); every named test exists; no hazard added |
| 29 | 2026-12-08 | Reviewed for release candidate 6.0.0-rc5 (changes since the 6.0.0-rc4 review: every served subject keeps its access record when two writers mark one response, where a `reverse_relationships` read that revealed a care subject without an EHR lost that subject's record (#7232); a care relationship a path reveals gets one access-log entry per subject, by its EHR, or an access record by its `PERSON` when it has none (#7205); an access-log batch writes in time that grows with its entries (#7154); the search index follows the log every tenth of a second under load and rests at once a second while the logs are idle, and an ITI-81 page reads a bounded tail by key, with audit migration 0010 (#7166, #7200, #7307); the index derives an entry's search tokens once per batch and holds its lock only for the copy, with every index row and search result unchanged (#7213, #7235); new search tokens are stored in one order, with audit migration 0011, so two writers cannot deadlock and fail a search (#7268, #7272); the request's caller is carried in one task-local scope, with every record's actor unchanged (#7138); FerroEHR takes `ihe-atna` and `ehds-logging` 0.44.1 (#7274), and the component section names that pin in place of 0.32.0); every named test exists; no hazard added |
| 30 | 2026-12-08 | Reviewed for release candidate 6.0.0-rc6 (6.0.0-rc5 was tagged and not published, so review 29 stands for what it carried; since then no module of the logging component changed: the change is the crate SBOM leg of the release run, which runs only for a release (#7333)); every named test exists; no hazard added |
| 31 | 2026-12-08 | Reviewed for release candidate 6.0.0-rc7 (6.0.0-rc6 was tagged and not published, so reviews 29 and 30 stand for what it carried; since then no module of the logging component changed: the change is the OpenVEX judgement of four glibc findings in the images (#7337)); every named test exists; no hazard added |
| 32 | 2026-12-10 | Reviewed for release candidate 6.0.0-rc8 (changes since the 6.0.0-rc7 review: the access record names the RFC 8693 actor chain of every token that carries `act`, and a caller no party binding names is recorded with the chain alone (#7364); a strong system client's access record names its exemption from the assurance minimum as its `assurance_value` (#7366); audit migration 0012 gives the search-token function a PostgreSQL 18 form with the same rows, ordering and grants (#7435); the logging component moves to FerroAUDIT 0.45.0 (#7335)); every named test exists; no hazard added |
| 33 | 2026-12-10 | Reviewed for release candidate 6.0.0-rc9 (6.0.0-rc8 was tagged and not published, so review 32 stands for what it carried; since then no module of the logging component changed: the changes are the OpenVEX judgement of CVE-2026-148636 in the `ferroehr-postgres` image (#7459), the hosted launcher and a CI guard); every named test exists; no hazard added |
| 34 | 2026-12-12 | Reviewed for release candidate 6.0.0-rc10 (changes since the 6.0.0-rc9 review: the chainer and the reservation reconciler rest while the logs are idle and wake on this replica's writes, with the two-minute grace before a held record is resolved unchanged, so H1's remaining window is unchanged (#7478); a change-feed read that serves no event writes no access record, since it discloses no personal electronic health data, and a read that serves an event and a refused read are recorded as before (#7478); the logging component moves to FerroAUDIT 0.48.0 (#7524, #7526)); every named test exists; no hazard added |
| 35 | 2026-12-17 | Reviewed for release candidate 6.0.0-rc11 (changes since the 6.0.0-rc10 review: each access-log entry is written once with its ITI-81 search tokens and search indexes on its own row, and the index copy with its catch-up is removed, so every committed entry is searchable from its commit (#7552); an entry keeps no column another column decides, and the verifier still compares each column the content decides, so H7's control is unchanged (#7634); a clinical write and an EHR create whose audit store shares the clinical database write their entries in their own statement and commit once, so the write and its record become durable by one WAL flush, and a deployment with the audit store in another database keeps the reservation, where H1's remaining window is unchanged (#7557, #7611); a population request's entries go to a gathered writer of their own and `[audit.store] gather_writers` sets the writes in flight, each entry still written durably before its response (#7154, #7659); an AQL statement that served several EHRs writes one entry with a member per EHR, each member carrying only its own EHR's categories, origins and counts, as H1 and H3 state (#7667); storing, listing and reading a stored query's definition is a system record and no longer an access to EHR data, which it never was, and running a stored query keeps its entry (#7677); a system record's write and the access log's intake send less and lock no token row, with the stored columns, digests and search tokens unchanged (#7710, #7721); the logging component moves to FerroAUDIT 0.49.0 (#7552)); every named test exists; no hazard added |
| 36 | 2026-12-21 | Reviewed for release candidate 6.0.0-rc12 (changes since the 6.0.0-rc11 review: a clinical write whose guarded statement writes its own access-log entries takes no audit connection it sends nothing on, and a write whose records need the audit pool takes its connection when it needs it, so each record is still written durably before its response and H1's remaining window is unchanged (#7743); an ITI-81 page reads its records' render policy and each shared part once per page, with audit migration 0018, and serves the same records and fields, so no stored record changes (#7722); the patient list writes an access-log entry for each EHR and `PERSON` it serves, and no search value reaches a log line (#7762); the logging component moves to FerroAUDIT 0.50.0, whose change is the RFC 9980 proof feature's OpenPGP crate; the ITI-20 syslog connection takes rustls 0.23.49, and its tests assert the key exchange groups it offers, with the connection unchanged (#7933)); every named test exists; no hazard added |
| 37 | 2026-12-23 | Reviewed for release candidate 6.0.0-rc13 (changes since the 6.0.0-rc12 review: each `AuditEvent` the ITI-81 search serves carries its logical id, and the FHIR read of one record by that id takes the admin role, answers `404` for an id no record carries and is itself recorded as a read of the log, so H8's control covers it (#7876); the purpose-of-use check reads its term with an empty attribute list and decides as before (#7805); no stored column or digest changes; the opening names the read and the `ehds-logging` and `ihe-atna` pin, 0.50.0, which it still gave as 0.45.0). Outside this component, four clinical hazards of the rewritten viewer, which this log does not cover, were found, three of them in 6.0.0-rc12, the gravest first: it drew a record it could not read as an empty one, "No allergy or intolerance recorded" among it, where the CDR refused the record or the record was not queryable, restricted or under a research objection (#8041, corrected in 6.0.0-rc13); its "Edit as a new version" deleted durations, ordinals and scales and dropped the magnitude status, normal status, accuracy, precision, hyperlinks and node names of a composition it saved, so a result of "<5" was saved as "5" (#8022, corrected; found by replaying the save code of the 6.0.0-rc12 tag against the FLAT reader with one example per data type, not in a running 6.0.0-rc12; the version before each such write is stored whole); it offers no justified or emergency access to a record the CDR refuses, which the viewer up to 6.0.0-rc11 did (#8025, a known gap of 6.0.0-rc13, named in its release notes); and its party and access settings editors, in no release, lost data on a save that changed nothing (#8023, corrected). In each of them the CDR decided and recorded every access as before, so no hazard of this log changes; every named test exists; no hazard added |
| 38 | 2026-12-23 | Reviewed for release candidate 6.0.0-rc14 (6.0.0-rc13 was tagged and not published, so review 37 stands for what it carried, and what it names as corrected in 6.0.0-rc13 reaches users first in 6.0.0-rc14; since then no module of the logging component changed: the changes are the OpenVEX judgements of CVE-2026-120664 and CVE-2026-144715 in the images (#8076), the lists of a record's tags and contributions and the cohort query, which hold only what the caller may read, the tag list's `If-Match` (#8027), and in the viewer the access to a refused record on a stated purpose and reason, in an emergency too, which review 37 names as a gap (#8025): the CDR decides and records it as before; the access records these routes write stay as they were); every named test exists; no hazard added. Corrected on 2026-12-23, after the cut: against a real CDR the viewer of 6.0.0-rc14 does not offer the form for a purpose and a reason, because it does not ask for the refusal's code (#8082), so the gap review 37 names stands in 6.0.0-rc14 |
| 39 | 2026-12-23 | Reviewed for release candidate 6.0.0-rc15 (changes since the 6.0.0-rc14 review: no module of the logging component changed. A refusal is the same for a record its person restricted as for another, and the access record still names the restriction as the step that decided (#8052). A directory names only what its reader may read, and a client's signature the server cannot store over the tree it commits writes one new kind of record, `directory-signature-not-stored`, which names the directory and no content. The gap reviews 37 and 38 name is closed: against a real CDR the viewer offers the form for a purpose and a reason, and the hospital scenario opens a refused record through it on both sign-in providers (#8082, #8060)); every named test exists; no hazard added |
| 40 | 2026-12-24 | Reviewed for release candidate 6.0.0-rc16 (changes since the 6.0.0-rc15 review: the logging component moves to FerroAUDIT 0.50.1, which the opening now names. Each audit repository's cursor keeps its last delivery and the class of its last failure, with no record content, and the viewer shows an administrator what waits and offers it again (#7882, #7867). The audit search takes a `POST`, under the same rules and with the same access record (#8006). The log's verification could report the tombstone of an erased entry as modified when it was not, when its time ended in half a microsecond; it now reads the time as PostgreSQL stores it, so a real change stands out again (#8304). Every read of a record under a restriction of processing is refused; a few still answered (#8046). The parties and the access settings in force are the versions added last (#8318), and the entries written before keep what was decided then. The log can name the address of the person who works in the viewer, where it named the viewer's own (#8119)). Outside this component, faults of the viewer that this log does not cover were found in 6.0.0-rc15 and corrected, the gravest first: a result with a bound stood as an exact value and some kinds of result as an empty cell (#8171, #8181); an entry about a donor or a relative stood among the patient's own, and a cancelled order among the active ones (#8192); a restriction could read as wider than it is (#8226); an archived record looked empty (#8224); the audit trail could name the wrong patient where two namespaces issued one number (#8259). In each of these the CDR held the right data; every named test exists; no hazard added |
| 41 | 2026-12-26 | Reviewed for release candidate 6.0.0-rc17 (changes since the 6.0.0-rc16 review: the pins of `ehds-logging` and `ihe-atna` stay 0.50.1. A record names what the operation addressed where the response does not, as in a refusal, and a streamed dump or load, which outlives its request, writes its records under the caller, the purpose and the reason of that request and with its own outcome (#8162). No stored column or digest changes. **H1 is corrected:** it said that an AQL execution names every EHR it served, and named neither exception. An AQL query over parties is recorded without the parties it served, in every release since 5.1.0, and a `SELECT DISTINCT` without the EHRs; the first was found by reading the code, and the second stood on the audit page and not here. Who asked, when and how many rows are recorded; the person's own log does not show the access, so H6 does not reach it either. The repair of the first comes with the next release candidate; the second has none yet). Extent: the changes of the component's modules, H1, H6 and the changed pages of this book were read; the other hazards and their tests were not read again. No hazard added |
| 42 | 2026-12-28 | Reviewed for release candidate 6.0.0-rc18 (changes since the 6.0.0-rc17 review: the pins of `ehds-logging` and `ihe-atna` stay 0.50.1. **H1 and H6 are reached for queries over parties:** such a query names each party it served, and a person without an EHR reads the entries about themselves (#8429); a `SELECT DISTINCT` without the ids and an aggregate over more than 10,000 rows of parties remain, and each record says so (#8430). H1 and H5: a write refused inside its commit could leave records held, which stopped the seal and the delivery of that log and hid nothing from a read; they are removed at once, and those that were left after the upgrade (#8418). H8: the person's view gives no reason of a refusal, since it could tell of an exclusion or a marking, which are the controller's to know (#8527). Access rules on a category reach records loaded from an archive, whose category the log could not name (#8463)). Extent: the changelog of the component since 6.0.0-rc17, its audit migrations, H1 and the audit page were read; the other hazards and their tests were not read again. No hazard added |
| 43 | 2026-12-29 | Reviewed for release candidate 6.0.0-rc19 (changes since the 6.0.0-rc18 review: the pins of `ehds-logging` and `ihe-atna` stay 0.50.1. H2: the record of an administrative act names the EHR and the patient it was about (#8365), and each record names its request (#8435). A server that kept running while its database was restored could file a record under search tokens of another one, so a search missed it or listed it in the wrong place; the record itself was right, and the server notices the restore at its first write now (#8571). H5: two writes that each hold a system record and an access-log entry no longer wait for each other until the database ends one (#8550); a shorter statement writes a record whose parts are all stored, and it is durable before the answer as before (#8471). H8: a person is not told of an act on a document that is held from them (#8365). An access that a changed policy decides anew is recorded once, under the policy that decided it (#8594). H1, not a change: an access that passed a rule before the repairs of GHSA-4jfr-xcw5-q2j3, GHSA-6c8h-xqx9-7344, GHSA-6cpf-vf98-w2xp and GHSA-r3xq-8m7q-7mfp is in the log as any other, and the advisories say how to look for it). Extent: the changelog entries of the component since 6.0.0-rc18, its audit migration and the five advisories were read; the hazards and their tests were not read again. No hazard added |
| 44 | 2026-12-29 | Reviewed for release candidate 6.0.0-rc20 (changes since the 6.0.0-rc19 review: the pins of `ehds-logging` and `ihe-atna` stay 0.50.1. H8: a person and a representative are shown less where an entry could tell of a document that is held or kept from them: no counts, no categories of an entry that names no single document, and, for a representative, no entry about what they may not read (#8555). A reviewer reads the whole log as before, and who accessed, when and for which purpose stays. H1: a record of a request for a composition or a contribution names it also when the request failed, except where a person's own request did (#8555); the record of a `SELECT DISTINCT` names the versions its values came from (#8646). After a restore, what was withdrawn since the backup is in force before the server serves (#8361)). Extent: the changelog entries of the component since 6.0.0-rc19 and the changed lines of its subject view were read; the hazards and their tests were not read again. No hazard added |
| 45 | 2026-12-31 | Reviewed for release candidate 6.0.0-rc21 (changes since the 6.0.0-rc20 review. H1: the access record of a query over several EHRs or parties takes a shorter statement and holds the same fields (#8471); a refused import and a load that brings an erased record back on purpose are recorded with what they name (#8695, #8719). H8: a person reads no name of a stored query while the access-delay register is on, and in an entry that names no document neither the grounds nor the stated reason; a representative never reads the name of a stored query. The entry stays, with who, when and for which purpose, and the reviewer reads all of it). Extent: the changelog entries of the component since 6.0.0-rc20 were read; the hazards and their tests were not read again. No hazard added |
| 46 | 2027-01-01 | Reviewed for release candidate 6.0.0-rc22 (changes since the 6.0.0-rc21 review. H1: an import that leaves a directory without references it had is recorded, with no more told to its caller than they may read (#8603), and the record of an import has the number of images it named (#8712)). Extent: the changelog entries of the component since 6.0.0-rc21 were read; the hazards and their tests were not read again. No hazard added |
| 47 | 2027-01-01 | Reviewed for release candidate 6.0.0-rc23 (changes since the 6.0.0-rc22 review. H1: the erasure of a `PERSON` whose merge waits names the EHRs that stay, and each is recorded as read (#8877); a document moved out of a record in doubt says so in the audits of both versions (#8847). The viewer shows the name of who looked where the reader may read that party, and the log itself is unchanged (#8891)). Extent: the changelog entries since 6.0.0-rc22 were read; the hazards and their tests were not read again. No hazard added |

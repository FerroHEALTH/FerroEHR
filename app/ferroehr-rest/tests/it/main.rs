// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Integration tests for `ferroehr-rest` — the ITS-REST protocol adapter: the
//! assembled axum router end to end (routing, content negotiation, committal and
//! versioning headers, the status/error table), every API group's wire behaviour
//! (EHR / COMPOSITION / DIRECTORY / CONTRIBUTION, definitions, demographics,
//! query, admin, message), the Simplified Formats surface, authentication
//! (Basic + Bearer) with the RBAC/ABAC PEP and SMART scope enforcement, the ATNA
//! audit middleware, and the flagged extensions (the ITI-81 audit retrieval,
//! management, tenancy, event subscriptions, TLS).
//!
//! One binary per crate, split into topic modules
//! (`.claude/rules/testing.md` §One integration-test binary per crate).

#![expect(
    clippy::disallowed_types,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::missing_assert_message,
    clippy::panic,
    clippy::string_slice,
    clippy::unwrap_used,
    reason = "this binary is test code: a panicking assertion, an `expect` on a fixture \
              and direct fixture indexing are how a test fails (the Rust Book ch11), and \
              its fixtures and wire assertions are raw JSON (.claude/rules/testing.md \
              §Test-fixture construction); clippy.toml's `allow-*-in-tests` reaches only \
              `#[test]` functions, so the binary relaxes these once, here (owner \
              approval 2026-11-02, #4767)"
)]

mod aql_named_statements;
mod aql_render_differential;
mod attested_care_http;
mod attested_versions_http;
mod booting;
mod canonical_json_literals;
mod cold_start_burst;
mod cold_start_pools;
mod commit_regrant;
mod common;

mod access_category_http;
mod access_confidentiality_http;
mod access_delay_http;
mod access_delay_trail;
mod access_directory_http;
mod access_evaluator_http;
mod access_evaluator_patient_http;
mod access_evaluator_patient_routes_http;
mod access_evaluator_representative_routes_http;
mod access_justified_http;
mod access_log_aql_http;
mod access_log_erasure;
mod access_log_filters_http;
mod access_log_http;
mod access_log_management_http;
mod access_log_queries_http;
mod access_log_reads_http;
mod access_marking_view_http;
mod access_opt_out_http;
mod access_opt_out_override_http;
mod access_opt_out_replicas_http;
mod access_policy_care_http;
mod access_policy_http;
mod access_purposes_http;
mod access_reach_http;
mod access_record_served_facts;
mod access_restriction_http;
mod access_writes_http;
mod admin_http;
mod agreement_parties;
mod audit_categories;
mod audit_data_permit;
mod audit_e2e;
mod audit_ehr_subject;
mod audit_iti81;
mod audit_record_read;
mod audit_route_coverage;
mod audit_search_post;
mod authz_route_matrix;
mod base_path_http;
mod basic_binding_http;
mod basic_person_records_http;
mod basic_person_scopes_http;
mod behind_ferrosmart;
mod binding_callers_http;
mod binding_commits_http;
mod binding_issuers_http;
mod binding_purposes_http;
mod binding_refusals_http;
mod body_uid_http;
mod book_examples_http;
mod caller_kinds_http;
mod care_writer_review_http;
mod cohort_http;
mod commit_contention_http;
mod commit_set_rules_http;
mod committal_headers_http;
mod composition_not_modified;
mod composition_notices_http;
mod composition_validation_http;
mod compressed_request_http;
mod connection_bounds;
mod connection_per_request;
mod contact_point_http;
mod contribution_answer_http;
mod contribution_uid_http;
mod controller_rules_http;
mod credential_separation;
mod definition_adl2_http;
mod definition_adl2_opt2_http;
mod definition_archetype_http;
mod definition_conversion_http;
mod demographic_aql_access_http;
mod demographic_contribution_answer_http;
mod demographic_ehr_join_http;
mod demographic_http;
mod demographic_party_writers_http;
mod demographic_refusals_http;
mod demographic_tags_http;
mod demographic_template_http;
mod development_model_http;
mod directory_http;
mod dpop_public_url;
mod dpop_replay;
mod drafts_http;
mod ehds_person_inserted_http;
mod ehr_access_gate;
mod ehr_access_read_http;
mod ehr_access_repair_http;
mod ehr_access_replicas;
mod ehr_access_write_http;
mod ehr_create_replicas;
mod ehr_existence_http;
mod ehr_lookup_access_http;
mod error_chain;
mod example_http;
mod exchanged_patient_token_http;
mod exclusion_conflict_http;
mod extensions_openapi;
mod federation_http;
mod fixture_smoke;
mod flat_http;
mod format_goldens;
mod headers;
mod hospital;
mod http;
mod import_holds_http;
mod import_rules_http;
mod item_tag_http;
mod json_coding_http;
mod language_tag_http;
mod legal_marks_http;
mod local_ehr_index_posture;
mod management;
mod management_flamegraph_signing;
mod marks_after_move_http;
mod message_extension_http;
#[cfg(feature = "multimedia")]
mod multimedia_lost_http;
#[cfg(feature = "multimedia")]
mod multimedia_named_http;
mod multimedia_readable_http;
mod multimedia_scopes_http;
mod multimedia_spool_http;
mod nul_character_http;
mod object_kind_http;
mod order_in_words_http;
mod other_records_http;
mod outbox_http;
mod overload_http;
mod own_access_http;
mod own_person_http;
mod own_person_query_http;
mod own_reach_http;
mod party_binding_http;
mod party_key_space_replicas;
mod party_reverse_relationships_http;
mod party_source_relationships_http;
mod patient_data_assurance;
mod patient_representative_http;
mod pdf_original_http;
mod person_log_while_held_http;
mod pmir_approved_http;
mod pmir_contact_point_http;
mod pmir_feed_http;
mod pmir_signed_in_http;
mod pmir_taken_off_http;
mod pmir_waits_told_http;
mod policy_fixture;
mod policy_grants_http;
mod policy_registers_http;
mod portal_callers_http;
mod portal_representatives_http;
mod precompressed_read_http;
mod protocol_tail;
mod query_caseload_http;
mod query_ehr_id_header;
mod query_notices_http;
mod query_refusals_http;
mod rbac_e2e;
mod readable_versions_http;
mod reference_pages;
mod relayed_persons_http;
mod release_before_render;
mod released_entry_http;
mod rendered_read_http;
mod repeated_member_names_http;
mod representation_http;
mod ride_rerun_http;
mod sandbox_seed_http;
mod scim_endpoint;
mod scim_protocol;
mod scim_users_http;
mod served_openapi;
mod served_openapi_snapshot;
mod server_tls;
mod server_tls_ml_dsa;
mod service_query;
mod settings_moved_http;
mod single_event_http;
mod smart_contribution_http;
mod smart_delete_http;
mod smart_extract_http;
mod smart_http;
mod smart_imported_http;
mod smart_metadata_file;
mod smart_query_scopes_http;
mod spec_profile_http;
mod stale_if_match_http;
mod statement_budget;
mod stored_answer_http;
mod stored_before_a_rule_http;
mod stored_query_definition_http;
mod subject_query_privacy;
mod system_grants;
mod template_adl14_http;
mod third_name_http;
mod trace_shape;
mod unread_write_http;
mod version_id_argument_http;
mod warm_start;
mod withdrawal_journal_http;
mod xml_commit_keeps_text_http;
mod xml_document_roots_http;

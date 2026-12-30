// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Integration tests for `ferroehr` — the platform library: the service
//! layer (EHR / `EHR_STATUS` / COMPOSITION / DIRECTORY / CONTRIBUTION,
//! definitions, demographics, query, validity, admin, terminology, message,
//! subject proxy), change control + version signing, the AQL engine, the
//! storage/node codec, validation, telemetry, the IHE ATNA system log, and the
//! quarantined extensions (the outbox feed, multimedia) and the FHIR audit and
//! terminology clients.
//!
//! One binary per crate, split into topic modules
//! (`.claude/rules/testing.md` §One integration-test binary per crate).

#![expect(
    clippy::disallowed_types,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::panic_in_result_fn,
    clippy::print_stdout,
    clippy::string_slice,
    clippy::too_many_lines,
    clippy::unwrap_used,
    let_underscore_drop,
    reason = "this binary is test code: a panicking assertion, an `expect` on a fixture \
              and direct fixture indexing are how a test fails (the Rust Book ch11), and \
              its fixtures and wire assertions are raw JSON (.claude/rules/testing.md \
              §Test-fixture construction); clippy.toml's `allow-*-in-tests` reaches only \
              `#[test]` functions, so the binary relaxes these once, here (owner \
              approval 2026-11-02, #4767)"
)]

mod access_care_stale;
mod access_caseload;
mod access_classes;
mod access_delay_sinks;
mod access_eval_aql;
mod access_eval_examples;
mod access_eval_steps;
mod access_event_fail_closed;
mod access_fence;
mod access_fence_listen;
mod access_log_aql;
mod access_log_checkpoint;
mod access_log_gaps;
mod access_log_imported;
mod access_log_members;
mod access_log_party_members;
mod access_log_retention;
mod access_log_seal;
mod access_log_shared_collect;
mod access_log_storage;
mod access_log_store;
mod access_log_verify_steps;
mod access_log_wal;
mod access_log_witness;
mod access_origins;
mod access_path_metrics;
mod access_policy;
mod access_settings_facts_plans;
mod adl14_knowledge_archetypes;
mod adl14_pre_release_commit;
mod adl14_specialised_conversion;
mod adl2_content_commit;
mod adl2_delete;
mod adl2_fixture;
mod adl2_mandatory_node;
mod adl2_quantity_property;
mod adl2_resolution;
mod adl2_vetdf;
mod adl2_vetdf_ferroterm;
mod adl2_write_race;
mod admin_existence;
mod admin_fixture;
mod aql_aggregate_order;
mod aql_code_anchor;
mod aql_composition_reads;
mod aql_depth_bound;
mod aql_distinct_served;
mod aql_dropped_parts;
mod aql_entry_by_estimate;
mod aql_event_time_order;
mod aql_first_row_revisions;
mod aql_matches_anchor;
mod aql_newest_page;
mod aql_or_condition;
mod aql_party_anchor;
mod aql_people_pages;
mod aql_planner;
mod aql_population_entry;
mod aql_population_reads;
mod aql_range_anchor;
mod aql_range_beside_archetype;
mod aql_root_text;
mod aql_served_parties;
mod aql_served_version;
mod aql_single_ehr_buffers;
mod aql_template_like;
mod aql_text_parts;
mod archived_ehr;
mod archived_party;
mod attested_role_query;
mod audit_chain;
mod audit_delivery;
mod audit_delivery_status;
mod audit_ehds_mapping;
mod audit_feed;
mod audit_idle;
mod audit_intake;
mod audit_intake_concurrency;
mod audit_intake_token_order;
mod audit_known_tokens;
mod audit_reservation;
mod audit_search_pages;
mod audit_store;
mod audit_text;
mod audit_token_plans;
mod branches_of_two_systems;
mod bulk_statistics;
mod caller_facts;
mod candidate_upgrade;
mod canonical_json_literals;
mod care_bounds;
mod care_caseload_plans;
mod care_end;
mod care_episodes;
mod care_roles_ferroterm;
mod care_roles_query;
mod care_writer_marking;
mod care_writer_scope;
mod change_control_integrity;
mod client_identifier_policy;
mod codec_corpus;
mod cohort_bench;
mod cohort_query;
mod cohort_subjects;
mod commit_audit_erasure;
mod commit_audit_golden;
mod commit_contention;
mod commit_directory_contention;
mod commit_held_records;
mod commit_inline_records;
mod commit_lock_order;
mod commit_status_contention;
mod committer_binding;
mod committer_check;
mod committer_plans;
mod composer_binding;
mod composition_passthrough;
#[cfg(test)]
mod composition_read_buffers;
mod composition_version_copy;
mod console_request_lines;
mod contribution_answer;
mod contribution_stored_form;
mod db_lease;
mod db_outage;
mod db_request_scope;
mod decommission;
mod definition_copies;
mod definition_load;
mod demographic_contribution_answer;
mod directory_in_force;
mod directory_item_refs;
mod directory_slot_lock;
mod ehr_create_race;
mod ehr_index_ihe;
mod episode_placement;
mod erasure_beside_commit;
mod erasure_of_an_archive;
mod erasure_reach;
mod ext_functions;
mod external_callers;
mod extract_parties;
mod federation_agreements;
mod federation_node;
mod fixtures;
mod former_definitions;
mod gate_plans;
mod header_tags;
mod import_commit_rules;
mod import_concurrency;
mod import_of_an_erased_ehr;
mod imported_template;
mod instances;
mod item_tag_fixture;
mod journal_replay;
mod kept_plan;
mod latest_head;
mod latest_head_fan_out;
mod latest_version;
mod legal_marks;
mod licence_id30_vectors;
mod licence_stamp;
mod load_of_the_erased;
mod manufacturer;
mod membership_relationships;
mod moved_document_erased;
mod moved_import_erased;
mod multimedia_cloud;
mod multimedia_collected;
mod multimedia_s3;
mod node_compact;
mod node_header;
mod node_lean_plans;
mod node_readers;
mod node_shared;
mod node_transport;
mod node_version_integrity;
mod one_schema_per_statement;
mod operator_acts;
mod opt_resource_meta;
mod outbound_ml_dsa;
mod outbox_access;
mod outbox_feed;
mod outbox_lifted;
mod outbox_withheld;
mod parent_statistics_early;
mod party_binding_adopt;
mod party_binding_check;
mod party_binding_config;
mod party_binding_differential;
mod party_binding_live;
mod party_binding_source;
mod party_commit_contention;
mod party_delete_retires;
mod party_inline_relationships;
mod party_key_spaces;
mod party_mapping;
mod party_mapping_templates;
mod party_reverse_paths;
mod patient_fixtures;
mod patient_index;
mod patient_names;
mod persistence;
mod pmir_apart;
mod pmir_chain;
mod pmir_consumer;
mod pmir_demographics;
mod pmir_erased;
mod pmir_holders;
mod pmir_late;
mod pmir_no_holder;
mod pmir_operator;
mod pmir_person;
mod pmir_read_back;
mod pmir_refusals;
mod pmir_registry;
mod pmir_shared;
mod pmir_subscription;
mod pmir_undone;
mod policy_elements;
mod policy_fixtures;
mod policy_grants;
mod policy_listeners;
mod policy_parties;
mod policy_parties_aql;
mod post_quantum;
mod privacy_leak;
mod privacy_policy;
mod privacy_rules;
mod privacy_verbatim_replay;
mod provider_plans;
mod pseudonymisation_boundary;
mod record_subject;
#[cfg(feature = "fhir")]
mod recovery_replay;
mod registered_templates;
mod relationship_commit_contention;
mod relationship_commit_parity;
mod relocated_domain_preparation;
mod replica_chains;
mod report;
mod restored_store;
mod schema_preparation_concurrency;
mod schema_preparation_credential;
mod scim_users;
mod secondary_use_batch;
mod served_q;
mod service_admin;
mod service_aql;
mod service_aql_attestation;
mod service_aql_bounded_value;
mod service_aql_class_predicate;
mod service_aql_committer;
mod service_aql_demographic;
mod service_aql_distinct;
mod service_aql_every_class;
mod service_aql_folder_uid;
mod service_aql_functions;
mod service_aql_list_rows;
mod service_aql_min_max_stored;
mod service_aql_predicate_paths;
mod service_aql_subject_is_self;
mod service_aql_sum_amount;
mod service_aql_temporal_binding;
mod service_aql_terminology;
mod service_aql_value_edges;
mod service_aql_values_by_class;
mod service_aql_version_containment;
mod service_aql_version_predicate;
mod service_aql_whole_value;
mod service_branching;
mod service_committal_kept;
mod service_contribution;
mod service_definition;
mod service_demographic;
mod service_demographic_refs;
mod service_dump_load;
mod service_ehr;
mod service_ehr_access;
mod service_ehr_access_view;
mod service_ehr_package;
mod service_events;
mod service_extract;
mod service_import;
mod service_import_check;
mod service_message_audit;
mod service_party_template;
mod service_relationship_index;
mod service_signing;
mod service_spec_profile;
mod service_system_id;
mod service_template;
mod service_template_ordinal_shape;
mod service_template_own_schema;
mod service_validation;
mod service_version_identity;
mod shared_content;
mod shared_part_race;
mod signing_pgp;
mod sql_injection;
mod stated_commit_attributes;
mod stated_commit_texts;
mod storage_parity;
mod storage_plans;
mod subject_pseudonym_guard;
mod system_callers;
mod system_grants;
mod system_log_seal;
mod system_log_tls_roundtrip;
mod system_migration;
mod telemetry;
mod telemetry_metrics;
mod telemetry_samplers;
mod terminology_fhir;
mod terminology_oauth;
mod terminology_wire;
mod typed_body;
mod usage_report;
mod validation_opt;
mod validation_opt14_writer;
mod version_body_gzip;
mod whole_repository;
mod withdrawals;
mod withdrawn_access;

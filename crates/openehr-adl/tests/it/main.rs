// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Integration tests for `openehr-adl` over the vendored corpora, one binary
//! split into topic modules.

#![expect(
    clippy::disallowed_types,
    reason = "test fixtures and wire assertions are raw JSON by the testing rule \
              (.claude/rules/testing.md §Test-fixture construction)"
)]

mod adl14_aom14_revision;
mod adl14_assertions;
mod adl14_at_coded;
mod adl14_cadl_gates;
mod adl14_cnf_fixture_slot;
mod adl14_container_node_ids;
mod adl14_conversion;
mod adl14_conversion_ckm_cases;
mod adl14_conversion_metadata;
mod adl14_custom_constraints;
mod adl14_dadl_breadth;
mod adl14_header_sections;
mod adl14_silent_existence;
mod assembly;
mod c_string_constraint;
mod canonical_json_keyed;
mod ckm_adl2_generated;
mod ckm_archetype_packs;
mod ckm_conversion_breadth;
mod copied_nodes;
mod corpus_coverage;
mod corpus_definition_parse;
mod corpus_definition_structure;
mod corpus_lex;
mod corpus_outer_parse;
mod corpus_roundtrip;
mod corpus_rules_parse;
mod corpus_validity_integrity;
mod corpus_validity_parent_conformance;
mod corpus_validity_rm;
mod default_value_forms;
mod default_value_intervals;
mod flattener_spec;
mod instance_check;
mod language_tags;
mod legacy14_corpus;
mod nested_differential_path;
mod nesting_bounds;
mod opt14_conversion;
mod opt_adl14_occurrences;
mod opt_adl14_specialised;
mod opt_archetype_scope;
mod opt_ckm_parent;
mod opt_languages;
mod opt_prohibited_attributes;
mod opt_spec;
mod opt_specialisation_statement;
mod opt_term_constraint;
mod repository_versions;
mod rules_parse;
mod slot_origin;
mod specialised_exclusion;
mod task_planning_rm;
mod template_constituents;
mod templates_corpus;
mod use_archetype_body;
mod validate_source_flat_form;
mod validation_adl14;
mod validation_integrity_cases;
mod vcarm_quantity_property;
mod vetdf_terminology;
mod vttbk_use_node;

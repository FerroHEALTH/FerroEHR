// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Integration tests for `openehr-sdt`, one binary split into topic modules.
#![expect(
    clippy::disallowed_types,
    reason = "test fixtures and wire assertions are raw JSON by the testing rule \
              (.claude/rules/testing.md §Test-fixture construction)"
)]

mod answer_size;
mod common;
mod repeated_texts;

mod action_archetype_id;
mod adl2_content_constraints;
mod adl2_leaf_constraints;
mod allowed_instances;
mod archetype_id_grammar;
mod canonical_json_literals;
mod cardinality_unique;
mod category_default;
mod ckm_full_pack;
mod cnf_vitals_template;
mod coded_name_constraint;
mod coded_names;
mod constraint_binding_capture;
mod content_constraint_capture;
mod content_existence_capture;
mod example_committable;
mod example_golden;
mod example_rm_validity;
mod example_roots;
mod example_stub;
mod flat;
mod flat_context_and_flags;
mod form_fields;
mod format_parity;
mod generic_entry;
mod internal_reference;
mod list_families;
mod mandatory_nodes;
mod master05_tables;
mod model_walkgen;
mod named_beside_slot;
mod nothing_passed_over;
mod null_flavour;
mod number_of_a_code;
mod one_item_of_several;
mod ordinal_terminology;
mod party_build;
mod plain_leaf_constraints;
mod prohibited_context;
mod raw_attributes;
mod read_once;
mod renamed_nodes;
mod shape_tolerance;
mod slot_admission;
mod slot_rule_agreement;
mod slot_semantics_by_origin;
mod slot_without_room;
mod spec_vectors;
mod string_pattern;
mod structured;
mod structured_text;
mod template_navigation;
mod template_size;
mod temporal_patterns;
mod third_name;
mod typed_conformance_parity;
mod typed_validation_parity;
mod untagged_nodes;
mod validation;
mod validation_checklist;
mod validation_golden;
mod validation_rules;
mod value_alternatives;
mod value_without_input;
mod webtemplate;
mod webtemplate_v2_4;
mod webtemplate_v2_4_adl14_specialised;
mod webtemplate_v2_4_inferred;
mod webtemplate_v2_4_siblings;
mod whole_record;

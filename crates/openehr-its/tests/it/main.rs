// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Integration tests for `openehr-its`: the openEHR Implementation
//! Technology Specification surfaces — canonical JSON (fidelity, contract,
//! codec parity, ITS-JSON schema validation), canonical XML (round-trip,
//! namespaces, C14N/hash, locatable attributes), the generated ITS-REST
//! contract with its client half (wiremock contract tests), its server half
//! (the generated routers, driven without a socket) and the operation matcher,
//! and the wire-boundary RM validation dispatch.
//!
//! One binary per crate, split into topic modules
//! (`.claude/rules/testing.md` §One integration-test binary per crate);
//! `common` is the shared corpus plumbing, never a test binary of its own.

#![expect(
    clippy::disallowed_types,
    reason = "test fixtures and wire assertions are raw JSON by the testing rule \
              (.claude/rules/testing.md §Test-fixture construction)"
)]

mod common;

mod aom14_quantity_item;
mod aom2_model_xml;
mod aom2_xml;
mod attested_version;
mod canonical_contract;
mod canonical_json_literals;
mod ckm_archetype_xml;
mod corpus;
mod dispatch_lockstep;
mod draft_validation;
mod fidelity;
mod fixture_twins;
mod its_json_delta;
mod its_json_keyed_hash;
mod its_json_keyless_hash;
mod json_codec_parity;
mod nesting_limit;
mod nonempty_wire;
mod oas_update_version_sync;
mod one_pass_write;
mod opt14_corpus;
mod opt14_ordinal_symbol;
mod opt14_schema_fixtures;
mod opt14_unknown_xsi_type;
mod opt14_v1_4_divergence;
mod opt14_writer;
mod released_expressible;
mod rest_client;
mod rest_client_runtime;
mod rest_contract;
mod rest_routes;
mod rest_server;
mod rm_access;
mod rm_validation;
mod tag_anywhere;
mod undeclared_key_scan;
mod xml_abstract_root;
mod xml_c14n;
mod xml_closed_content;
mod xml_diagnostics;
mod xml_ehrbase;
mod xml_hash;
mod xml_hostile_input;
mod xml_locatable_attr;
mod xml_namespace;
mod xml_reads_all_text;
mod xml_refuses_excess;
mod xml_released_rm;
mod xml_roundtrip;
mod xml_smoke;
mod xml_string_dictionary_id;
mod xml_unrepresentable;
mod xml_xsd_demographic;
mod xml_xsd_validity;

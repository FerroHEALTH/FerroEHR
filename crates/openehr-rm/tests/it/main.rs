// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Integration tests for `openehr-rm`: the generated RM type layer, in both
//! emitted generations (`v1_1` + `v1_2`) — the static RM attribute/type model
//! the AQL planner reads, and the canonical-JSON `_type` dispatch of
//! abstract/polymorphic RM slots.
//!
//! One binary per crate, split into topic modules
//! (`.claude/rules/testing.md` §One integration-test binary per crate).

#![expect(
    clippy::disallowed_types,
    reason = "test fixtures and wire assertions are raw JSON by the testing rule \
              (.claude/rules/testing.md §Test-fixture construction)"
)]

mod canonical_fast_path;
mod canonical_form_rfc8785;
mod canonical_reference;
mod canonical_serializer;
#[cfg(feature = "draft")]
mod draft;
mod enforcement_reach;
mod layout;
mod nonempty_rules;
mod release;
mod rm_model;
mod type_dispatch;
mod version_canonical_form;

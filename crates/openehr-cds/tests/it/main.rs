// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: Apache-2.0

//! Integration tests for `openehr-cds`: the emitted canonical-JSON impls
//! read and write GDL2 object-model instances.

#![expect(
    clippy::disallowed_types,
    reason = "test fixtures and wire assertions are raw JSON by the testing rule \
              (.claude/rules/testing.md §Test-fixture construction)"
)]

mod canonical_json;
#[cfg(feature = "draft")]
mod draft;
mod patched_shapes;

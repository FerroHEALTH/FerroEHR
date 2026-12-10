// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: Apache-2.0

//! Integration tests for `openehr-proc`: the emitted canonical-JSON impls
//! read and write a Task Plan.

#![expect(
    clippy::disallowed_types,
    reason = "test fixtures and wire assertions are raw JSON by the testing rule \
              (.claude/rules/testing.md §Test-fixture construction)"
)]
#![expect(
    clippy::expect_used,
    reason = "the test helpers fail the test on a refused spawn or join, outside the \
              #[test] fns the clippy.toml scoping reaches"
)]

mod canonical_json;
#[cfg(feature = "draft")]
mod draft;
mod nested_hand_off;

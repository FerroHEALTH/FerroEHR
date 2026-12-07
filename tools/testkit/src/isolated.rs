// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A database on a `PostgreSQL` cluster that no shared-server test reaches
//! (#7198).
//!
//! Some quantities a test can only read for the whole cluster: the oldest
//! snapshot's `xmin`, which the access log's frontier waits on, and the WAL,
//! whose commit records name no database. On the shared server every other
//! test process adds its own transactions to them, so a bound on them measures
//! the load beside the test as much as the code under test. Such a test takes
//! its database here and runs in the nextest test group `isolated-cluster`,
//! one test at a time, so the cluster carries its work alone; [`db`] refuses
//! a test nextest runs in another group.
//!
//! The server is `FERROEHR_TEST_PG_ISOLATED_URL` when set (CI gives each test
//! shard a second service container), otherwise the reusable named container
//! `ferroehr-isolated-pg19`. Two `cargo nextest` runs on one host at once
//! share that container, as they share the main one. The template, the clones
//! and their leases work as on the shared server. No openEHR spec governs test
//! infrastructure: our own design.

use crate::cluster::Cluster;
use crate::{TestDb, TestkitError};

/// The nextest test group that runs the isolated cluster's tests one at a
/// time (`.config/nextest.toml`).
const GROUP: &str = "isolated-cluster";

// NOTE: our own design (#7198), Docker's `name` filter matches a substring, so no name of this
// cluster may contain the shared container's, or the shared harness adopts this one.
/// The isolated cluster: `FERROEHR_TEST_PG_ISOLATED_URL`, else the reusable
/// container `ferroehr-isolated-pg19`.
static ISOLATED: Cluster = Cluster::new("FERROEHR_TEST_PG_ISOLATED_URL", "ferroehr-isolated-pg19");

/// Returns a fresh, fully migrated database on the isolated cluster.
///
/// The test that calls it belongs in the nextest test group
/// `isolated-cluster`, so no other test runs on the cluster beside it.
///
/// # Errors
///
/// Returns [`TestkitError::NotIsolated`] for a test nextest runs in another
/// group, and otherwise [`TestkitError`] when the cluster cannot be acquired,
/// the template cannot be built, or the clone or its pool fails.
pub async fn db() -> Result<TestDb, TestkitError> {
    in_group()?;
    ISOLATED.db().await
}

/// Refuses a test nextest runs outside [`GROUP`], read from the
/// `NEXTEST_TEST_GROUP` variable nextest sets for every test it runs
/// (<https://nexte.st/docs/configuration/env-vars/>). A run outside nextest,
/// which sets no group, is not checked.
#[expect(
    clippy::disallowed_methods,
    reason = "`NEXTEST_TEST_GROUP` is the test runner's own contract with the \
              test process; testkit is test tooling, outside the server's \
              config tree that ban protects"
)]
fn in_group() -> Result<(), TestkitError> {
    match std::env::var("NEXTEST_TEST_GROUP") {
        Ok(group) if group != GROUP => Err(TestkitError::NotIsolated {
            group,
            expected: GROUP,
        }),
        _ => Ok(()),
    }
}

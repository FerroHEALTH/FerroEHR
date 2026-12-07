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
//! `ferroehr-isolated-pg19`. Two `cargo nextest` runs on one host at
//! once share that container, as they share the main one. The template, the
//! clones and their leases work as on the shared server. No openEHR spec
//! governs test infrastructure: our own design.

use sqlx::Connection as _;
use testcontainers::ContainerAsync;
use testcontainers_modules::postgres::Postgres;
use tokio::sync::OnceCell;

use crate::seeded::Source;
use crate::{
    TestDb, TestkitError, connect_ready, ensure_template, provision, resolve_server_url,
    startup_sweep,
};

/// The environment variable naming the isolated cluster's admin DSN.
const ENV_URL: &str = "FERROEHR_TEST_PG_ISOLATED_URL";

/// The nextest test group that runs the isolated cluster's tests one at a
/// time (`.config/nextest.toml`).
const GROUP: &str = "isolated-cluster";

/// The fixed name of the reusable local container of the isolated cluster.
// NOTE: our own design (#7198), Docker's `name` filter matches a substring, so no name of this
// cluster may contain the shared container's, or the shared harness adopts this one.
const CONTAINER_NAME: &str = "ferroehr-isolated-pg19";

/// The isolated cluster's admin DSN, resolved once per test process.
static SERVER: OnceCell<String> = OnceCell::const_new();

/// The reusable container guard of the isolated cluster.
static CONTAINER: OnceCell<ContainerAsync<Postgres>> = OnceCell::const_new();

/// The migrated template on the isolated cluster.
static TEMPLATE: OnceCell<String> = OnceCell::const_new();

/// The isolated cluster's admin DSN, acquired once per test process, with
/// the readiness wait and the startup sweep the shared server runs.
async fn server() -> Result<&'static str, TestkitError> {
    SERVER
        .get_or_try_init(|| async {
            let url = resolve_server_url(ENV_URL, &CONTAINER, CONTAINER_NAME).await?;
            let mut admin = connect_ready(&url).await?;
            startup_sweep(&mut admin).await;
            drop(admin.close().await);
            Ok(url)
        })
        .await
        .map(String::as_str)
}

/// Returns a fresh, fully migrated database on the isolated cluster.
///
/// The test that calls it belongs in the nextest test group
/// `isolated-cluster`, so no other test runs on the cluster beside it.
///
/// # Errors
///
/// Returns [`TestkitError`] when the cluster cannot be acquired, the template
/// cannot be built, or the clone or its pool fails.
pub async fn db() -> Result<TestDb, TestkitError> {
    in_group()?;
    let server = server().await?;
    let template = TEMPLATE.get_or_try_init(|| ensure_template(server)).await?;
    provision(server, Source::Migrated(template)).await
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

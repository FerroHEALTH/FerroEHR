// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A copy of a test database, as a restore finds one.

use std::time::{Duration, Instant};

use ferroehr::db::{self, DbConfig, domain::Domain};
use sqlx::{Connection, PgPool};

use crate::seeded::Source;
use crate::{TestDb, TestkitError, admission, connect_ready, provision, server};

impl TestDb {
    /// A backup of this database as it is now: a copy of it that goes on by itself.
    ///
    /// Nobody may use a database while it is copied (`PostgreSQL` docs § CREATE DATABASE),
    /// so every session on it ends and this one gets a new pool: a service made before is
    /// made again.
    ///
    /// # Errors
    ///
    /// Returns [`TestkitError`] when the copy or a pool fails.
    pub async fn backup(&mut self) -> Result<Self, TestkitError> {
        self.pool.close().await;
        let server = server().await?;
        let mut admin = connect_ready(server).await?;
        sqlx::query(
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
             WHERE datname = $1 AND pid <> pg_backend_pid()",
        )
        .bind(&self.name)
        .execute(&mut admin)
        .await?;
        drop(admin.close().await);
        let copy = provision(server, Source::Seeded(&self.name)).await?;
        self.pool = pooled(&self.url).await?;
        Ok(copy)
    }
}

/// A pool on the clone at `url`.
pub(crate) async fn pooled(url: &str) -> Result<PgPool, TestkitError> {
    const POOL_DEADLINE: Duration = Duration::from_secs(15);
    // Every clone pool shares one server, which admits the clones it has
    // room for (`admission`).
    let mut config = DbConfig::new(url.to_owned());
    config.max_connections = Some(admission::POOL);
    config.min_connections = Some(0);
    // Retry ESTABLISHMENT only: under a full-parallel nextest run the shared
    // server's accept path is briefly saturable, which is load, not a defect.
    let start = Instant::now();
    loop {
        match db::connect_domain(&config, Domain::Clinical).await {
            Ok(pool) => return Ok(pool),
            Err(error) => {
                if start.elapsed() >= POOL_DEADLINE {
                    return Err(TestkitError::from(error));
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

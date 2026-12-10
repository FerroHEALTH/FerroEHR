// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The version gate of the boot path: every domain's server must run a
//! `PostgreSQL` release FerroEHR is built and tested on, 18 or newer, and
//! the one statement form that differs between 18 and 19.
//!
//! Each domain pool reads `server_version_num` once (`PostgreSQL` 19 docs,
//! "Preset Options"), since a deployment may place a domain in a database,
//! or on a server, of its own. No specification governs the minimum: our
//! own design, the oldest release the CI suite runs on.

use sqlx::PgConnection;

use super::DbError;
use super::domain::{Domain, DomainPools};

/// The oldest `PostgreSQL` FerroEHR runs on, as a `server_version_num`.
pub const MINIMUM: i32 = 180_000;

/// The first `server_version_num` whose `INSERT` takes `ON CONFLICT DO SELECT`.
const DO_SELECT: u32 = 190_000;

/// How the store finds a row by its unique key or stores it when the table
/// holds none, chosen from the server version a connection reported at
/// startup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FindOrStore {
    /// One `INSERT ... ON CONFLICT DO SELECT RETURNING` (`PostgreSQL` 19,
    /// `INSERT`), which also returns a row a concurrent writer committed
    /// while the insert waited on it.
    DoSelect,
    /// `INSERT ... ON CONFLICT DO NOTHING`, then a read of the row in a
    /// statement of its own: the insert waits for a concurrent writer of the
    /// same key, so under `READ COMMITTED` the read's snapshot holds its row
    /// (`PostgreSQL` 18, "Transaction Isolation", Read Committed).
    InsertThenRead,
}

impl FindOrStore {
    /// The form `conn`'s server takes. A connection that reported no version
    /// takes [`FindOrStore::InsertThenRead`], which is correct on every
    /// supported release.
    #[must_use]
    pub fn of(conn: &PgConnection) -> Self {
        match conn.server_version_num() {
            Some(found) if found >= DO_SELECT => Self::DoSelect,
            _ => Self::InsertThenRead,
        }
    }
}

/// Refuses the first domain whose server is older than [`MINIMUM`].
///
/// # Errors
///
/// [`DbError::UnsupportedServer`] naming the domain and both versions, and
/// [`DbError::Sqlx`] when the setting cannot be read.
pub async fn verify(pools: &DomainPools) -> Result<(), DbError> {
    for domain in [Domain::Clinical, Domain::Party, Domain::Audit] {
        let found: i32 = sqlx::query_scalar("SELECT current_setting('server_version_num')::int")
            .fetch_one(pools.get(domain))
            .await?;
        supported(domain, found)?;
    }
    Ok(())
}

/// Refuses a `server_version_num` older than [`MINIMUM`] for `domain`.
fn supported(domain: Domain, found: i32) -> Result<(), DbError> {
    if found < MINIMUM {
        return Err(DbError::UnsupportedServer {
            domain,
            found,
            required: MINIMUM,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::supported;
    use crate::db::DbError;
    use crate::db::domain::Domain;

    #[test]
    fn a_server_older_than_postgresql_18_is_refused_naming_the_domain_and_both_versions() {
        let refused = supported(Domain::Audit, 170_009).expect_err("PostgreSQL 17.9 is refused");
        assert!(matches!(
            refused,
            DbError::UnsupportedServer {
                domain: Domain::Audit,
                found: 170_009,
                required: 180_000
            }
        ));
        assert!(
            refused
                .to_string()
                .ends_with("database runs PostgreSQL server_version_num 170009, and FerroEHR needs 180000 or newer"),
            "{refused}"
        );
    }

    #[test]
    fn postgresql_18_19_and_newer_are_accepted() {
        for found in [180_000, 180_007, 190_000, 190_003, 200_000] {
            assert!(supported(Domain::Clinical, found).is_ok(), "{found}");
        }
    }
}

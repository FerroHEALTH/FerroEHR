// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The boot refusal of a database that a version before 6 made, whose migration
//! sets the v6.0.0 baseline replaced.
//!
//! No openEHR spec governs migration bookkeeping: our own design.

use sqlx::PgConnection;

use crate::db::DbError;

/// One retired migration set: the schema it ran in, and how to recognise its
/// bookkeeping.
#[derive(Debug, Clone, Copy)]
struct RetiredSet {
    /// The schema the retired set ran in.
    schema: &'static str,
    /// The description sqlx recorded for that set's version 1, when a later
    /// set reused the schema name; `None` when this build owns no set of that
    /// name and any bookkeeping in it is the signature.
    ///
    /// sqlx derives the description from the file name after the version
    /// number, with underscores replaced by spaces, so `0001_baseline.sql`
    /// records `baseline`.
    first_description: Option<&'static str>,
}

/// The retired migration sets, which this build does not migrate and cannot
/// read: a database that carries one is refused at boot (#6139).
///
/// Where a schema name survives (`ext`, `audit`, `clinical`, `party`), the
/// signature is the description of the set's migration version 1, the one
/// row a set can never lack. For `ehr`, `demographic` and `linkage`, which
/// this build owns no set for, any bookkeeping table is the signature.
const RETIRED_SETS: &[RetiredSet] = &[
    RetiredSet {
        schema: "ehr",
        first_description: None,
    },
    RetiredSet {
        schema: "demographic",
        first_description: None,
    },
    RetiredSet {
        schema: "ext",
        first_description: Some("openehr functions"),
    },
    RetiredSet {
        schema: "audit",
        first_description: Some("baseline"),
    },
    RetiredSet {
        schema: "ext",
        first_description: Some("schema and roles"),
    },
    RetiredSet {
        schema: "clinical",
        first_description: Some("schema and grants baseline"),
    },
    RetiredSet {
        schema: "party",
        first_description: Some("schema and grants baseline"),
    },
    RetiredSet {
        schema: "audit",
        first_description: Some("schema and roles"),
    },
    RetiredSet {
        schema: "linkage",
        first_description: None,
    },
];

/// Refuse a database that carries a retired migration set.
///
/// Left to itself the sequence would create this build's schemas beside the old
/// ones, or apply its baseline over one of them, and serve an empty or broken
/// repository with the operator's data unreachable in the same database.
///
/// The signature is [`RETIRED_SETS`]: bookkeeping in a schema this build owns
/// no set for, or bookkeeping whose version 1 names the file a retired set
/// opened that schema with.
///
/// `to_regclass` answers `NULL` for a missing relation instead of failing
/// (<https://www.postgresql.org/docs/18/functions-info.html>), so the presence
/// probe is one statement over a fresh database and an old one alike.
pub(super) async fn guard(conn: &mut PgConnection) -> Result<(), DbError> {
    for set in RETIRED_SETS {
        let present: bool =
            sqlx::query_scalar("SELECT to_regclass($1 || '._sqlx_migrations') IS NOT NULL")
                .bind(set.schema)
                .fetch_one(&mut *conn)
                .await?;
        if !present {
            continue;
        }
        let retired = match set.first_description {
            // This build owns no set of that name, so the bookkeeping can only
            // be a retired set's.
            None => true,
            Some(signature) => {
                // The schema name survives, so which migration ran FIRST is
                // what separates the sets. `set.schema` is one of the literals
                // in `RETIRED_SETS` above, never input.
                let sql = format!(
                    "SELECT description FROM {}._sqlx_migrations WHERE version = 1",
                    set.schema
                );
                let first: Option<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
                    .fetch_optional(&mut *conn)
                    .await?;
                first.as_deref() == Some(signature)
            }
        };
        if retired {
            return Err(DbError::BeforeVersion6 { schema: set.schema });
        }
    }
    Ok(())
}

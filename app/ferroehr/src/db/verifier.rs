// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The role that reads which migrations ran, and nothing else (#8391).
//!
//! A server on `[database] migrations = "verify"` changes no schema, and reads
//! the bookkeeping of every one: `_sqlx_migrations` of `ext` and of each
//! domain, which no serving role reaches. A login of this role is enough for
//! it, so the serving process holds no credential that can change a schema.
//! No openEHR spec governs database roles: our own design.

use sqlx::{PgConnection, PgPool};

use super::DbError;
use super::acquire::acquire;
use super::domain::Domain;

/// The role, `NOLOGIN`, a member of none and owner of nothing.
pub(super) const ROLE: &str = "ferroehr_verifier";

/// Lets the role read the bookkeeping of `ext` and of each domain in
/// `domains`, on the connection that owns them.
///
/// It runs with every preparation and not in a migration, so a role a
/// deployment makes later is granted at the next one. Nothing is written when
/// the role does not exist or holds the grants already.
///
/// # Errors
/// [`DbError::Sqlx`] when a catalog read or a grant fails.
pub(super) async fn grant(conn: &mut PgConnection, domains: &[Domain]) -> Result<(), DbError> {
    for schema in std::iter::once("ext").chain(domains.iter().map(|domain| domain.as_str())) {
        // NOTE: PostgreSQL 19, "System Information Functions", has_table_privilege raises an
        // error for a role that does not exist, so the CASE asks for the role first.
        let lacks: bool = sqlx::query_scalar(
            "SELECT CASE WHEN EXISTS (SELECT FROM pg_roles WHERE rolname = $1)
                 THEN NOT (has_schema_privilege($1, $2, 'USAGE')
                           AND has_table_privilege($1, $2 || '._sqlx_migrations', 'SELECT'))
                 ELSE false END",
        )
        .bind(ROLE)
        .bind(schema)
        .fetch_one(&mut *conn)
        .await?;
        if !lacks {
            continue;
        }
        // Both names are literals of this module and of `Domain::as_str`, never
        // input; GRANT takes no bind placeholder.
        for grant in [
            format!("GRANT USAGE ON SCHEMA {schema} TO {ROLE}"),
            format!("GRANT SELECT ON TABLE {schema}._sqlx_migrations TO {ROLE}"),
        ] {
            sqlx::query(sqlx::AssertSqlSafe(grant))
                .execute(&mut *conn)
                .await?;
        }
    }
    Ok(())
}

/// Refuses a role that reaches more than the bookkeeping: a relation of the
/// four schemas it can read or write, or a bookkeeping table it can write.
///
/// A database without the role passes: a deployment that prepares its schema
/// at the start needs none.
///
/// # Errors
/// [`DbError::VerifierReachesMore`] naming the relation, or [`DbError::Sqlx`]
/// when the catalog read fails.
pub(super) async fn verify(pool: &PgPool) -> Result<(), DbError> {
    let schemas: Vec<&str> = std::iter::once("ext")
        .chain(Domain::ALL.into_iter().map(Domain::as_str))
        .collect();
    let reached: Option<String> = sqlx::query_scalar(
        "SELECT n.nspname || '.' || c.relname
         FROM pg_roles r
         CROSS JOIN pg_class c
         JOIN pg_namespace n ON n.oid = c.relnamespace
         WHERE r.rolname = $1
           AND n.nspname = ANY($2)
           AND c.relkind IN ('r', 'p', 'v', 'm', 'f', 'S')
           AND CASE WHEN c.relkind = 'S'
                    THEN has_sequence_privilege(r.oid, c.oid, 'SELECT,USAGE,UPDATE')
                    ELSE has_table_privilege(r.oid, c.oid, 'INSERT,UPDATE,DELETE,TRUNCATE')
                         OR (c.relname <> '_sqlx_migrations'
                             AND has_table_privilege(r.oid, c.oid, 'SELECT'))
               END
         ORDER BY 1
         LIMIT 1",
    )
    .bind(ROLE)
    .bind(&schemas)
    .fetch_optional(&mut *acquire(pool).await?)
    .await?;
    match reached {
        Some(relation) => Err(DbError::VerifierReachesMore { relation }),
        None => Ok(()),
    }
}

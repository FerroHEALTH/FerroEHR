// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Row I/O for `stored_query`, the registered queries keyed by their
//! `(reverse_domain_name, semantic_id)` name and their SEMVER.
//!
//! The name compares case-insensitively and the version exactly (BASE
//! `master05-identification_package.adoc` §Composite Identifiers and Case).
//! Versions order numerically segment by segment
//! (`string_to_array(semver, '.')::int[]`). No openEHR spec governs the SQL:
//! our own design.

use openehr_its::rest::stored_query::{
    QualifiedQueryName, QueryNamePattern, QueryVersion, VersionPattern,
};
use sqlx::{PgConnection, PgPool, Row as _};

use crate::db::acquire::acquire;
use crate::storage::error::StorageError;

/// The namespace a name without one is stored under.
///
/// NOTE: ITS-REST `Qualified_query_name.md` makes the namespace optional and names no default:
/// our own design, one key per query so `q` and `misc::q` address the same row.
const DEFAULT_NAMESPACE: &str = "misc";

/// The `(reverse_domain_name, semantic_id)` key `name` is stored under.
fn key(name: &QualifiedQueryName) -> (&str, &str) {
    (name.namespace().unwrap_or(DEFAULT_NAMESPACE), name.name())
}

/// One `stored_query` row.
#[derive(Debug, Clone)]
pub struct StoredQueryRow {
    /// The namespace segment, case-preserved.
    pub reverse_domain_name: String,
    /// The query-name segment, case-preserved.
    pub semantic_id: String,
    /// The SEMVER the query is stored at.
    pub semver: String,
    /// The query formalism.
    pub query_type: String,
    /// The query text.
    pub query_text: String,
    /// When the query was stored.
    pub created_at: jiff::Timestamp,
}

fn stored_query_row(row: &sqlx::postgres::PgRow) -> Result<StoredQueryRow, StorageError> {
    Ok(StoredQueryRow {
        reverse_domain_name: row.try_get("reverse_domain_name")?,
        semantic_id: row.try_get("semantic_id")?,
        semver: row.try_get("semver")?,
        query_type: row.try_get("query_type")?,
        query_text: row.try_get("query_text")?,
        created_at: row
            .try_get::<jiff_sqlx::Timestamp, _>("created_at")?
            .to_jiff(),
    })
}

/// Store the AQL `query_text` under `name` at `version`, replacing the text a
/// case-variant of the name holds at that version, on `tx`, the caller's
/// transaction.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn replace(
    tx: &mut PgConnection,
    name: &QualifiedQueryName,
    version: QueryVersion,
    query_text: &str,
) -> Result<(), StorageError> {
    let (reverse_domain_name, semantic_id) = key(name);
    let version = version.to_string();
    sqlx::query(
        "DELETE FROM stored_query \
         WHERE lower(reverse_domain_name) = lower($1) \
         AND lower(semantic_id) = lower($2) AND semver = $3",
    )
    .bind(reverse_domain_name)
    .bind(semantic_id)
    .bind(&version)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO stored_query \
         (reverse_domain_name, semantic_id, semver, query_type, query_text) \
         VALUES ($1, $2, $3, 'AQL', $4)",
    )
    .bind(reverse_domain_name)
    .bind(semantic_id)
    .bind(&version)
    .bind(query_text)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Store the AQL `query_text` under `name` at `version` unless any
/// case-variant of the name is stored at that version; `false`, with nothing
/// written, when one is.
///
/// One statement, race-safe: `ON CONFLICT DO NOTHING` names no target, so
/// every unique index arbitrates, the case-insensitive
/// `ux_stored_query_name_version_ci` and the exact-case key it implies, and a
/// concurrent store of a case variant waits for the first and inserts
/// nothing (#6233).
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn insert(
    tx: &mut PgConnection,
    name: &QualifiedQueryName,
    version: QueryVersion,
    query_text: &str,
) -> Result<bool, StorageError> {
    let (reverse_domain_name, semantic_id) = key(name);
    let inserted = sqlx::query(
        "INSERT INTO stored_query \
         (reverse_domain_name, semantic_id, semver, query_type, query_text) \
         VALUES ($1, $2, $3, 'AQL', $4) \
         ON CONFLICT DO NOTHING",
    )
    .bind(reverse_domain_name)
    .bind(semantic_id)
    .bind(version.to_string())
    .bind(query_text)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    Ok(inserted > 0)
}

/// A `stored_query` read with `door` first in its select list and `tail`
/// after its columns.
macro_rules! stored_query_select {
    ($door:expr; $tail:expr) => {
        concat!(
            "SELECT ",
            $door,
            "reverse_domain_name, semantic_id, semver, query_type, query_text, created_at \
             FROM stored_query ",
            $tail
        )
    };
}

/// The party store's revisions and the policy and definition revisions a
/// ride's stored-query read selects first, so the request sends no confirm
/// read of its own (#6837); `$held` binds the ride's door snapshot.
macro_rules! stored_query_ride {
    ($held:literal) => {
        concat!(party_revisions!($held), request_revisions!(), ", ")
    };
}

/// The `WHERE` of a read of one version of one name.
macro_rules! find_exact {
    () => {
        "WHERE lower(reverse_domain_name) = lower($1) AND lower(semantic_id) = lower($2) \
         AND semver = $3"
    };
}

/// The `WHERE` and order of a read of the highest version under a prefix;
/// `left(...)` rather than LIKE, so no pattern metacharacter needs escaping.
macro_rules! find_prefix {
    () => {
        "WHERE lower(reverse_domain_name) = lower($1) AND lower(semantic_id) = lower($2) \
         AND left(semver, length($3)) = $3 \
         ORDER BY string_to_array(semver, '.')::int[] DESC LIMIT 1"
    };
}

/// The `WHERE` and order of a read of the highest version of a name.
macro_rules! find_latest {
    () => {
        "WHERE lower(reverse_domain_name) = lower($1) AND lower(semantic_id) = lower($2) \
         ORDER BY string_to_array(semver, '.')::int[] DESC LIMIT 1"
    };
}

/// Where a stored-query read's request confirms its copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirms {
    /// On the read's own statement, when the request rides (#6837).
    Here,
    /// On a later statement of the request, which reads the revisions itself:
    /// a stored query's run confirms them on its query.
    Later,
}

/// The stored query of `name` at the highest version `version` selects, or
/// at the highest stored version when `version` is `None`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure or a column that does not
/// decode.
pub async fn find(
    pool: &PgPool,
    name: &QualifiedQueryName,
    version: Option<&VersionPattern>,
    confirms: Confirms,
) -> Result<Option<StoredQueryRow>, StorageError> {
    let (reverse_domain_name, semantic_id) = key(name);
    let ride = confirms == Confirms::Here && crate::party_binding::request::reads_door();
    let (statement, third) = match (version, ride) {
        (Some(VersionPattern::Exact(exact)), false) => (
            stored_query_select!(""; find_exact!()),
            Some(exact.to_string()),
        ),
        (Some(VersionPattern::Exact(exact)), true) => (
            stored_query_select!(stored_query_ride!("$4"); find_exact!()),
            Some(exact.to_string()),
        ),
        (Some(prefix), false) => (
            stored_query_select!(""; find_prefix!()),
            Some(format!("{prefix}.")),
        ),
        (Some(prefix), true) => (
            stored_query_select!(stored_query_ride!("$4"); find_prefix!()),
            Some(format!("{prefix}.")),
        ),
        (None, false) => (stored_query_select!(""; find_latest!()), None),
        (None, true) => (
            stored_query_select!(stored_query_ride!("$3"); find_latest!()),
            None,
        ),
    };
    let door = crate::party_binding::request::door();
    let mut query = sqlx::query(statement)
        .bind(reverse_domain_name)
        .bind(semantic_id);
    if let Some(third) = third {
        query = query.bind(third);
    }
    if ride {
        query = query.bind(door.as_deref());
    }
    let Some(row) = query.fetch_optional(&mut *acquire(pool).await?).await? else {
        return Ok(None);
    };
    if ride {
        crate::storage::access_projection::observe_revisions(&row)?;
    }
    stored_query_row(&row).map(Some)
}

/// The `WHERE` and order of a list under a qualified pattern.
macro_rules! list_qualified {
    () => {
        "WHERE ($1::text IS NULL OR lower(reverse_domain_name) = lower($1)) \
           AND left(lower(semantic_id), length($2)) = lower($2) \
         ORDER BY reverse_domain_name, semantic_id, string_to_array(semver, '.')::int[]"
    };
}

/// The `WHERE` and order of a list under a name prefix, or of every query.
macro_rules! list_prefix {
    () => {
        "WHERE left(lower(CASE WHEN reverse_domain_name = '' THEN semantic_id \
                    ELSE reverse_domain_name || '::' || semantic_id END), \
               length($1)) = lower($1) \
            OR left(lower(reverse_domain_name || '::' || semantic_id), \
               length($2)) = lower($2) \
         ORDER BY reverse_domain_name, semantic_id, string_to_array(semver, '.')::int[]"
    };
}

/// Every stored version of every query `pattern` matches, case-insensitively,
/// or of every query when it is `None`.
///
/// A pattern without `::` is a prefix of the qualified name, and also matches
/// under the default namespace; one with `::` matches the namespace it names
/// (any, when empty) and the query names its name starts with. The rows are
/// ordered by name, then numerically by version. A ride's statement takes
/// the confirm reads on each row; a list of no rows leaves them to the
/// request's own read.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure or a column that does not
/// decode.
pub async fn list(
    pool: &PgPool,
    pattern: Option<&QueryNamePattern>,
) -> Result<Vec<StoredQueryRow>, StorageError> {
    // NOTE: PostgreSQL 18 §9.4 `left`, each part is compared as a bound value, so `%` and `_`
    // in a pattern match themselves, as no `LIKE` reads them.
    let ride = crate::party_binding::request::reads_door();
    let qualified = pattern.filter(|pattern| pattern.is_qualified());
    let statement = match (qualified.is_some(), ride) {
        (true, false) => stored_query_select!(""; list_qualified!()),
        (true, true) => stored_query_select!(stored_query_ride!("$3"); list_qualified!()),
        (false, false) => stored_query_select!(""; list_prefix!()),
        (false, true) => stored_query_select!(stored_query_ride!("$3"); list_prefix!()),
    };
    let (first, second) = match qualified {
        Some(pattern) => (
            pattern.namespace().map(str::to_owned),
            Some(pattern.name().to_owned()),
        ),
        None => (
            Some(
                pattern
                    .map(QueryNamePattern::name)
                    .unwrap_or_default()
                    .to_owned(),
            ),
            pattern.map(|pattern| format!("{DEFAULT_NAMESPACE}::{}", pattern.name())),
        ),
    };
    let door = crate::party_binding::request::door();
    let mut query = sqlx::query(statement).bind(first).bind(second);
    if ride {
        query = query.bind(door.as_deref());
    }
    let rows = query.fetch_all(&mut *acquire(pool).await?).await?;
    if ride && let Some(row) = rows.first() {
        crate::storage::access_projection::observe_revisions(row)?;
    }
    rows.iter().map(stored_query_row).collect()
}

/// Delete the stored query of `name` at exactly `version`; `false` when none
/// was stored.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn delete(
    conn: &mut PgConnection,
    name: &QualifiedQueryName,
    version: QueryVersion,
) -> Result<bool, StorageError> {
    let (reverse_domain_name, semantic_id) = key(name);
    let version = version.to_string();
    let deleted = sqlx::query(
        "DELETE FROM stored_query \
         WHERE lower(reverse_domain_name) = lower($1) \
           AND lower(semantic_id) = lower($2) AND semver = $3",
    )
    .bind(reverse_domain_name)
    .bind(semantic_id)
    .bind(&version)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    Ok(deleted > 0)
}

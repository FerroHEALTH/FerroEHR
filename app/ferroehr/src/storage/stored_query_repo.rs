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
/// One statement, race-safe: the case-insensitive
/// `ux_stored_query_name_version_ci` arbitrates, and the stored row takes the
/// name's case of this store and its time (#6835).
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
    let door = crate::party_binding::request::gate_reads_door();
    let query = sqlx::query(if door { REPLACE_DOOR } else { REPLACE })
        .bind(reverse_domain_name)
        .bind(semantic_id)
        .bind(version.to_string())
        .bind(query_text);
    if door {
        let row = query
            .bind(crate::party_binding::request::door().as_deref())
            .fetch_one(&mut *tx)
            .await?;
        door_read(&row)?;
    } else {
        query.execute(&mut *tx).await?;
    }
    Ok(())
}

/// The upsert of [`replace`].
const REPLACE: &str = concat!(
    "INSERT INTO stored_query ",
    "(reverse_domain_name, semantic_id, semver, query_type, query_text) ",
    "VALUES ($1, $2, $3, 'AQL', $4) ",
    "ON CONFLICT (lower(reverse_domain_name), lower(semantic_id), semver) DO UPDATE ",
    "SET reverse_domain_name = EXCLUDED.reverse_domain_name, ",
    "semantic_id = EXCLUDED.semantic_id, query_type = EXCLUDED.query_type, ",
    "query_text = EXCLUDED.query_text, created_at = EXCLUDED.created_at"
);

/// [`REPLACE`] in a ride that may commit (#6838, #7104): the statement also
/// selects the party store's revisions through the clinical door and the
/// snapshot the store's write rests on, so the request sends no read of the
/// party store of its own.
const REPLACE_DOOR: &str = concat!(
    "WITH written AS (",
    "INSERT INTO stored_query ",
    "(reverse_domain_name, semantic_id, semver, query_type, query_text) ",
    "VALUES ($1, $2, $3, 'AQL', $4) ",
    "ON CONFLICT (lower(reverse_domain_name), lower(semantic_id), semver) DO UPDATE ",
    "SET reverse_domain_name = EXCLUDED.reverse_domain_name, ",
    "semantic_id = EXCLUDED.semantic_id, query_type = EXCLUDED.query_type, ",
    "query_text = EXCLUDED.query_text, created_at = EXCLUDED.created_at RETURNING 1) ",
    "SELECT ",
    party_revisions!("$5"),
    "pg_current_snapshot()::text AS fence_snapshot, ",
    "(SELECT count(*) FROM written) AS written"
);

/// Notes what a door statement of a ride read (#6838): the snapshot the
/// write rests on, and the party store's revisions, which the ride's commit
/// is judged by ([`crate::party_binding::request::write_held`]).
///
/// # Errors
/// [`StorageError`] when a column does not read.
fn door_read(row: &sqlx::postgres::PgRow) -> Result<(), StorageError> {
    let fence: String = row.try_get("fence_snapshot")?;
    crate::party_binding::request::confirmed(&std::sync::Arc::new(crate::db::snapshot::read(
        fence,
    )?));
    crate::storage::access_projection::observe_revisions(row)?;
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
    let door = crate::party_binding::request::gate_reads_door();
    let query = sqlx::query(if door { INSERT_DOOR } else { INSERT })
        .bind(reverse_domain_name)
        .bind(semantic_id)
        .bind(version.to_string())
        .bind(query_text);
    if door {
        let row = query
            .bind(crate::party_binding::request::door().as_deref())
            .fetch_one(&mut *tx)
            .await?;
        door_read(&row)?;
        return Ok(row.try_get::<i64, _>("written")? > 0);
    }
    Ok(query.execute(&mut *tx).await?.rows_affected() > 0)
}

/// The insert of [`insert`].
const INSERT: &str = concat!(
    "INSERT INTO stored_query ",
    "(reverse_domain_name, semantic_id, semver, query_type, query_text) ",
    "VALUES ($1, $2, $3, 'AQL', $4) ",
    "ON CONFLICT DO NOTHING"
);

/// [`INSERT`] in a ride that may commit, selecting what [`REPLACE_DOOR`]
/// selects, with whether a row was written.
const INSERT_DOOR: &str = concat!(
    "WITH written AS (",
    "INSERT INTO stored_query ",
    "(reverse_domain_name, semantic_id, semver, query_type, query_text) ",
    "VALUES ($1, $2, $3, 'AQL', $4) ",
    "ON CONFLICT DO NOTHING RETURNING 1) ",
    "SELECT ",
    party_revisions!("$5"),
    "pg_current_snapshot()::text AS fence_snapshot, ",
    "(SELECT count(*) FROM written) AS written"
);

/// A `stored_query` read: `$extra` before its columns, with `beside` the
/// policy and definition revisions of `request_revisions` after them (#6837),
/// and the `WHERE` and order `$tail`.
macro_rules! stored_query_select {
    ($extra:expr, beside; $tail:expr) => {
        concat!(
            "SELECT ",
            $extra,
            "reverse_domain_name, semantic_id, semver, query_type, query_text, \
             created_at, rr.policy AS policy_revision, rr.definitions AS definition_revision \
             FROM stored_query CROSS JOIN request_revisions rr ",
            $tail
        )
    };
    ($extra:expr, alone; $tail:expr) => {
        concat!(
            "SELECT ",
            $extra,
            "reverse_domain_name, semantic_id, semver, query_type, query_text, \
             created_at FROM stored_query ",
            $tail
        )
    };
}

/// The four forms of one `stored_query` read with the `WHERE` and order
/// `$tail`: alone, with the policy and definition revisions, with the party
/// store's revisions of a ride bound at `$held` (#7212), and with both.
macro_rules! stored_query_forms {
    ($held:literal; $tail:expr) => {
        Forms {
            alone: stored_query_select!("", alone; $tail),
            beside: stored_query_select!("", beside; $tail),
            ride: stored_query_select!(party_revisions!($held), alone; $tail),
            ride_beside: stored_query_select!(party_revisions!($held), beside; $tail),
        }
    };
}

/// The forms of one `stored_query` read ([`stored_query_forms!`]).
struct Forms {
    alone: &'static str,
    beside: &'static str,
    ride: &'static str,
    ride_beside: &'static str,
}

impl Forms {
    /// The form that reads the party store's revisions when `ride`, and the
    /// policy and definition revisions when `beside`.
    const fn chosen(&self, ride: bool, beside: bool) -> &'static str {
        match (ride, beside) {
            (false, false) => self.alone,
            (false, true) => self.beside,
            (true, false) => self.ride,
            (true, true) => self.ride_beside,
        }
    }
}

/// Notes what a read of [`Forms`] read beside its rows: the policy and
/// definition revisions when `beside`, else the party store's revisions when
/// `ride`.
///
/// # Errors
/// [`StorageError`] when a column does not decode.
fn observe(row: &sqlx::postgres::PgRow, ride: bool, beside: bool) -> Result<(), StorageError> {
    if beside {
        crate::storage::access_projection::observe_revisions(row)?;
    } else if ride {
        crate::storage::access_projection::observe_party_revisions(row)?;
    }
    Ok(())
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

/// The forms of a read of one version of one name.
const FIND_EXACT: Forms = stored_query_forms!("$4"; find_exact!());

/// The forms of a read of the highest version under a prefix.
const FIND_PREFIX: Forms = stored_query_forms!("$4"; find_prefix!());

/// The forms of a read of the highest version of a name.
const FIND_LATEST: Forms = stored_query_forms!("$3"; find_latest!());

/// The forms of a list under a qualified pattern.
const LIST_QUALIFIED: Forms = stored_query_forms!("$3"; list_qualified!());

/// The forms of a list under a name prefix, or of every query.
const LIST_PREFIX: Forms = stored_query_forms!("$3"; list_prefix!());

/// The stored query of `name` at the highest version `version` selects, or
/// at the highest stored version when `version` is `None`.
///
/// With `confirm`, inside a request that confirms its policy copies after it
/// ran, the statement also reads the policy and definition revisions, which
/// that request then needs no read of its own for (#6837), and in a ride that
/// has not read the party store's revisions yet, those too (#7212).
///
/// # Errors
/// [`StorageError::Database`] on a driver failure or a column that does not
/// decode.
pub async fn find(
    pool: &PgPool,
    name: &QualifiedQueryName,
    version: Option<&VersionPattern>,
    confirm: bool,
) -> Result<Option<StoredQueryRow>, StorageError> {
    let (reverse_domain_name, semantic_id) = key(name);
    let beside = confirm && crate::policy_register::observed::confirming_after();
    // NOTE: our own design (#7212), a run's AQL statement reads the party revisions itself.
    let ride = confirm && crate::party_binding::request::reads_door();
    let (forms, third) = match version {
        Some(VersionPattern::Exact(exact)) => (&FIND_EXACT, Some(exact.to_string())),
        Some(prefix) => (&FIND_PREFIX, Some(format!("{prefix}."))),
        None => (&FIND_LATEST, None),
    };
    let mut query = sqlx::query(forms.chosen(ride, beside))
        .bind(reverse_domain_name)
        .bind(semantic_id);
    if let Some(third) = third {
        query = query.bind(third);
    }
    if ride {
        query = query.bind(crate::party_binding::request::door().as_deref());
    }
    let Some(row) = query.fetch_optional(&mut *acquire(pool).await?).await? else {
        return Ok(None);
    };
    observe(&row, ride, beside)?;
    stored_query_row(&row).map(Some)
}

/// Every stored version of every query `pattern` matches, case-insensitively,
/// or of every query when it is `None`.
///
/// A pattern without `::` is a prefix of the qualified name, and also matches
/// under the default namespace; one with `::` matches the namespace it names
/// (any, when empty) and the query names its name starts with. The rows are
/// ordered by name, then numerically by version. Inside a request that
/// confirms its policy copies after it ran, each row also carries the policy
/// and definition revisions, so a list of rows needs no read of its own for
/// them (#6837).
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
    let beside = crate::policy_register::observed::confirming_after();
    let ride = crate::party_binding::request::reads_door();
    let qualified = pattern.filter(|pattern| pattern.is_qualified());
    let forms = if qualified.is_some() {
        &LIST_QUALIFIED
    } else {
        &LIST_PREFIX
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
    let mut query = sqlx::query(forms.chosen(ride, beside))
        .bind(first)
        .bind(second);
    if ride {
        query = query.bind(crate::party_binding::request::door().as_deref());
    }
    let rows = query.fetch_all(&mut *acquire(pool).await?).await?;
    if let Some(row) = rows.first() {
        observe(row, ride, beside)?;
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

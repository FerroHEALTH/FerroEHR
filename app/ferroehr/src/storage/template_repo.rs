// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Row I/O for `template_store`, the OPT 1.4 operational templates keyed by
//! their wire `template_id`, and for `template_ref`, the registry of every
//! template address a stored version names.
//!
//! The registry holds the provisioned addresses, which a commit may name, and
//! those a copied composition states that this server does not hold.
//!
//! Identity is case-insensitive while storage is case-preserving (BASE
//! `master05-identification_package.adoc` §Composite Identifiers and Case), so
//! every lookup compares `lower(template_id) = lower($1)`. No openEHR spec
//! governs the SQL: our own design.

use std::collections::BTreeSet;

use sqlx::{PgConnection, PgPool, Row as _};

use crate::db::acquire::acquire;
use crate::storage::error::StorageError;

/// One `template_store` row, without its XML content.
#[derive(Debug, Clone)]
pub struct TemplateRow {
    /// The wire `template_id`, case-preserved.
    pub template_id: String,
    /// The template's `concept`, when one was stored.
    pub concept: Option<String>,
    /// The root archetype id, when one was stored.
    pub root_archetype: Option<String>,
    /// When the template was stored.
    pub created_at: jiff::Timestamp,
}

/// One operational template to store.
#[derive(Debug, Clone, Copy)]
pub struct NewTemplate<'a> {
    /// The wire `template_id`.
    pub template_id: &'a str,
    /// The template's `concept`.
    pub concept: Option<&'a str>,
    /// The root archetype id.
    pub root_archetype: Option<&'a str>,
    /// The canonical OPT 1.4 XML, stored verbatim.
    pub content: &'a str,
}

fn template_row(row: &sqlx::postgres::PgRow) -> Result<TemplateRow, StorageError> {
    Ok(TemplateRow {
        template_id: row.try_get("template_id")?,
        concept: row.try_get("concept")?,
        root_archetype: row.try_get("root_archetype")?,
        created_at: row
            .try_get::<jiff_sqlx::Timestamp, _>("created_at")?
            .to_jiff(),
    })
}

/// Store an operational template and register its wire address in
/// `template_ref`, on `tx`, the caller's transaction.
///
/// The insert is arbitrated on the case-insensitive unique index
/// (`lower(template_id)`), so an exact or case-variant duplicate inserts
/// nothing and returns `None`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn insert_template(
    tx: &mut PgConnection,
    template: NewTemplate<'_>,
) -> Result<Option<TemplateRow>, StorageError> {
    let Some(row) = sqlx::query(
        "INSERT INTO template_store (template_id, concept, root_archetype, content) \
         VALUES ($1, $2, $3, $4) \
         ON CONFLICT (lower(template_id)) DO NOTHING \
         RETURNING template_id, concept, root_archetype, created_at",
    )
    .bind(template.template_id)
    .bind(template.concept)
    .bind(template.root_archetype)
    .bind(template.content)
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(None);
    };
    register_template_ref(&mut *tx, template.template_id).await?;
    template_row(&row).map(Some)
}

/// The stored OPT 1.4 XML of `template_id`, or `None` when none is stored.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn template_xml(
    pool: &PgPool,
    template_id: &str,
) -> Result<Option<String>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT content FROM template_store WHERE lower(template_id) = lower($1)",
    )
    .bind(template_id)
    .fetch_optional(&mut *acquire(pool).await?)
    .await?)
}

/// The statements of [`template_exists`]: `present`, with `$extra` the
/// columns a request reads beside it, and `$from` what they are read from.
macro_rules! template_exists_select {
    ($extra:expr, $from:expr) => {
        concat!(
            "SELECT ",
            $extra,
            "EXISTS(SELECT 1 FROM template_store WHERE lower(template_id) = lower($1)) AS present",
            $from
        )
    };
}

/// The policy and definition revisions [`template_exists`] reads beside the
/// template (#6837).
macro_rules! beside_revisions {
    () => {
        ", rr.policy AS policy_revision, rr.definitions AS definition_revision \
         FROM request_revisions rr"
    };
}

/// The four forms of [`template_exists`]: alone, with the policy and
/// definition revisions, with the party store's revisions of a ride (#7212),
/// and with both.
const TEMPLATE_EXISTS: [&str; 4] = [
    template_exists_select!("", ""),
    template_exists_select!("", beside_revisions!()),
    template_exists_select!(party_revisions!("$2"), ""),
    template_exists_select!(party_revisions!("$2"), beside_revisions!()),
];

/// Whether an OPT 1.4 template with this id is stored, without moving its XML.
///
/// Inside a request that confirms its policy copies after it ran, the
/// statement also reads the policy and definition revisions, which that
/// request then needs no read of its own for (#6837). In a ride that has not
/// read the party store's revisions yet, it reads them through the clinical
/// door, so the ride sends no party read of its own (#7212).
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn template_exists(pool: &PgPool, template_id: &str) -> Result<bool, StorageError> {
    let beside = crate::policy_register::observed::confirming_after();
    let ride = crate::party_binding::request::reads_door();
    let statement = match (ride, beside) {
        (false, false) => TEMPLATE_EXISTS[0],
        (false, true) => TEMPLATE_EXISTS[1],
        (true, false) => TEMPLATE_EXISTS[2],
        (true, true) => TEMPLATE_EXISTS[3],
    };
    let mut query = sqlx::query(statement).bind(template_id);
    if ride {
        query = query.bind(crate::party_binding::request::door().as_deref());
    }
    let row = query.fetch_one(&mut *acquire(pool).await?).await?;
    if beside {
        crate::storage::access_projection::observe_revisions(&row)?;
    } else if ride {
        crate::storage::access_projection::observe_party_revisions(&row)?;
    }
    Ok(row.try_get("present")?)
}

/// Whether `template_id` is provisioned in `template_ref`, compared
/// case-insensitively: an address a committed version may name, which one only a
/// copied composition states is not.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn template_ref_exists(pool: &PgPool, template_id: &str) -> Result<bool, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM template_ref \
         WHERE lower(template_id) = lower($1) AND provisioned)",
    )
    .bind(template_id)
    .fetch_one(&mut *acquire(pool).await?)
    .await?)
}

/// Every stored template's row, ordered by `template_id`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure or a column that does not
/// decode.
pub async fn list_templates(pool: &PgPool) -> Result<Vec<TemplateRow>, StorageError> {
    let rows = sqlx::query(
        "SELECT template_id, concept, root_archetype, created_at \
         FROM template_store ORDER BY template_id",
    )
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    rows.iter().map(template_row).collect()
}

/// The channel a `template_ref` registration or release notifies when it
/// commits, and every replica's registered-template copy listens on (#5775).
pub const CHANNEL: &str = "ferroehr_template_ref";

/// Every provisioned template address, lower-cased.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn registered_template_ids(pool: &PgPool) -> Result<BTreeSet<String>, StorageError> {
    let ids: Vec<String> =
        sqlx::query_scalar("SELECT lower(template_id) FROM template_ref WHERE provisioned")
            .fetch_all(&mut *acquire(pool).await?)
            .await?;
    Ok(ids.into_iter().collect())
}

/// Register `template_id` in `template_ref`, the target of the
/// `version.template_id` foreign key.
///
/// An address already registered by either template dialect stays as it is, and
/// one a copied composition stated is provisioned from now on.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn register_template_ref(
    tx: &mut PgConnection,
    template_id: &str,
) -> Result<(), StorageError> {
    // NOTE: PostgreSQL 18 NOTIFY (sql-notify) delivers at commit, to every listening replica.
    sqlx::query(
        "WITH r AS (INSERT INTO template_ref (template_id) VALUES ($1) \
         ON CONFLICT (template_id) DO UPDATE SET provisioned = true \
         WHERE NOT template_ref.provisioned RETURNING 1) SELECT pg_notify($2, '') FROM r",
    )
    .bind(template_id)
    .bind(CHANNEL)
    .execute(tx)
    .await?;
    Ok(())
}

/// The longest template name a copied composition may state, in bytes: an index
/// entry holds at most about a third of a page, 2704 bytes (`PostgreSQL` 18,
/// "B-Tree Indexes"), and the column is indexed.
pub(crate) const MAX_STATED_BYTES: usize = 2048;

/// Keeps `names`, which copied compositions state, in `template_ref`, so
/// `version.template_id` can name them; one this server provisions stays
/// provisioned, and any other is not taken for a template of this server.
///
/// The names go in by their order, so two imports never wait for each other.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn name_stated_templates(
    tx: &mut PgConnection,
    names: &BTreeSet<&str>,
) -> Result<(), StorageError> {
    if names.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO template_ref (template_id, provisioned) \
         SELECT s.name, false FROM unnest($1::text[]) WITH ORDINALITY AS s(name, place) \
         ORDER BY s.place ON CONFLICT DO NOTHING",
    )
    .bind(names.iter().copied().collect::<Vec<&str>>())
    .execute(tx)
    .await?;
    Ok(())
}

/// Marks as provisioned every name of `template_ref` a definition of this server
/// provides.
///
/// A replica of an earlier release registers an uploaded template without the mark,
/// and leaves the name of one a copied composition stated as it is.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn provision_held_templates(conn: &mut PgConnection) -> Result<(), StorageError> {
    sqlx::query(
        "UPDATE template_ref r SET provisioned = true WHERE NOT r.provisioned \
         AND (EXISTS (SELECT 1 FROM template_store t \
                      WHERE lower(t.template_id) = lower(r.template_id)) \
              OR EXISTS (SELECT 1 FROM adl2_artefact a WHERE lower(a.hrid) = lower(r.template_id) \
                         AND a.kind IN ('template', 'operational_template')))",
    )
    .execute(conn)
    .await?;
    Ok(())
}

/// The first of `names` that `template_ref` does not hold as provisioned.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn first_unprovisioned(
    tx: &mut PgConnection,
    names: &BTreeSet<&str>,
) -> Result<Option<String>, StorageError> {
    if names.is_empty() {
        return Ok(None);
    }
    Ok(sqlx::query_scalar(
        "SELECT s.name FROM unnest($1::text[]) AS s(name) \
         WHERE NOT EXISTS (SELECT 1 FROM template_ref r \
                           WHERE r.template_id = s.name AND r.provisioned) \
         ORDER BY s.name LIMIT 1",
    )
    .bind(names.iter().copied().collect::<Vec<&str>>())
    .fetch_optional(tx)
    .await?)
}

/// Deregister `template_id` from `template_ref` unless an OPT 1.4 template or
/// a template-kind ADL2 artefact still claims it, so the registry stays the
/// union of both dialects' addresses.
///
/// The `version.template_id` foreign key refuses the delete when a commit
/// referenced the address after its caller counted the references.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn release_template_ref(
    tx: &mut PgConnection,
    template_id: &str,
) -> Result<(), StorageError> {
    // NOTE: PostgreSQL 18 NOTIFY (sql-notify) delivers at commit, to every listening replica.
    sqlx::query(
        "WITH r AS (DELETE FROM template_ref WHERE template_id = $1 \
         AND NOT EXISTS (SELECT 1 FROM template_store WHERE lower(template_id) = lower($1)) \
         AND NOT EXISTS (SELECT 1 FROM adl2_artefact WHERE lower(hrid) = lower($1) \
                         AND kind IN ('template', 'operational_template')) \
         RETURNING 1) SELECT pg_notify($2, '') FROM r",
    )
    .bind(template_id)
    .bind(CHANNEL)
    .execute(tx)
    .await?;
    Ok(())
}

/// How many committed versions name exactly `template_id`, the stored
/// case-preserved address, over both storage tiers (`version` is one relation
/// partitioned by tier).
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn template_use_count(
    tx: &mut PgConnection,
    template_id: &str,
) -> Result<i64, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM version WHERE template_id = $1")
            .bind(template_id)
            .fetch_one(tx)
            .await?,
    )
}

/// The stored, case-preserved `template_id` of the OPT 1.4 template whose id
/// equals `template_id` case-insensitively, or `None`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn stored_template_id(
    tx: &mut PgConnection,
    template_id: &str,
) -> Result<Option<String>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT template_id FROM template_store WHERE lower(template_id) = lower($1)",
    )
    .bind(template_id)
    .fetch_optional(tx)
    .await?)
}

/// Delete the OPT 1.4 template stored under exactly `template_id`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn delete_template(tx: &mut PgConnection, template_id: &str) -> Result<(), StorageError> {
    sqlx::query("DELETE FROM template_store WHERE template_id = $1")
        .bind(template_id)
        .execute(tx)
        .await?;
    Ok(())
}

/// The `definition_revision` as `tx` sees it, after its own changes of
/// `template_store` or `adl2_artefact` moved it (#5948).
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn definition_revision(tx: &mut PgConnection) -> Result<i64, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT revision FROM definition_revision WHERE singleton")
            .fetch_one(tx)
            .await?,
    )
}

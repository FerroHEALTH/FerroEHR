// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Row I/O of the physical erasure of an EHR or a party: the rows the
//! cascade leaves behind, the rows it must read before they go, and the
//! erasure tombstone the change-event outbox carries.
//!
//! Every function but the pool reads runs on the erasure's own transaction.
//! The EHR erasure reads its id arrays by `unnest` from a kept subquery, which
//! gives the custom and generic plans one row estimate (#6401), so each
//! statement settles on its generic plan (#6834), and that estimate is an
//! array's, so the plans reach the EHRs' rows by their indexes (#7178).
//! No openEHR spec governs the cascade or the foreign-key graph: our own
//! design over the greenfield schema.

use std::collections::BTreeMap;

use sqlx::{PgConnection, PgPool, Row as _};
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::ids::{EhrId, VoId};
use crate::storage::error::StorageError;
use crate::storage::stored_text::{bind_body, body_of};

/// Every EHR id in the repository.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn all_ehr_ids(pool: &PgPool) -> Result<Vec<EhrId>, StorageError> {
    Ok(sqlx::query_scalar("SELECT id FROM ehr")
        .fetch_all(&mut *acquire(pool).await?)
        .await?)
}

/// Locks the head rows and the versions of `vo_ids` until the erasure ends, in one
/// order, and no row of another object.
///
/// Every commit of a version holds the head row of its object until it ends, and
/// every attestation the version it is of, so one under way ends first and the
/// statements after this one see what it wrote. A version that comes later finds no
/// head to follow and is refused (`head_follows_a_version`, #8691); an attestation
/// finds no version.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn lock_objects(tx: &mut PgConnection, vo_ids: &[VoId]) -> Result<(), StorageError> {
    for sql in [
        "SELECT 1 FROM vo_head WHERE vo_id = ANY($1) ORDER BY vo_id FOR UPDATE",
        "SELECT 1 FROM version WHERE vo_id = ANY($1) ORDER BY vo_id, sys_version FOR UPDATE",
    ] {
        sqlx::query(sql).bind(vo_ids).execute(&mut *tx).await?;
    }
    Ok(())
}

/// The statement of [`delete_ehrs`]: the node rows and the notices have no foreign
/// key into `version` (#5969), so it deletes them through the versions the cascade
/// removes, each version's rows by their primary key, and the events withheld from
/// a feed reader by their EHR. The attestations go in it too: the cascade reaches the
/// CONTRIBUTIONs before the versions, and an attestation holds its CONTRIBUTION. The
/// decisions on an undone merge have no foreign key into `ehr`, whose cascade is one
/// more statement for every EHR. A move into an erased EHR, one that stopped half way too,
/// stays decided in every record its document passed, unnamed, which empties the document
/// there (`moved_document_erased`). Each of those documents goes into the register of erased
/// ones and is named for the journal, also when its first record is gone or goes now. The
/// move of one that went on to an EHR that stays, and into no erased one after, names that
/// EHR (`moved_through`).
/// The statement also writes the deletion register, reads whether the journal takes a line
/// and whether a restriction is in force, and answers the commit audits.
macro_rules! delete_ehrs {
    () => {
        // NOTE: our own design (#8670), an EHR restored and erased again has its row; ON CONFLICT
        // writes one WAL record more for every new row, and the lock on the EHR excludes a second erasure.
        "WITH e AS (SELECT t.id FROM (SELECT $1::uuid[] AS ids OFFSET 0) a \
         CROSS JOIN LATERAL unnest(a.ids) AS t (id)), \
              n AS (DELETE FROM node n USING version v, e \
                 WHERE v.ehr_id = e.id AND n.tier = v.tier AND n.vo_id = v.vo_id \
                 AND n.sys_version = v.sys_version), \
              t AS (DELETE FROM vo_attestation t USING version v, e \
                 WHERE v.ehr_id = e.id AND t.tier = v.tier AND t.vo_id = v.vo_id \
                 AND t.sys_version = v.sys_version), \
              q AS (DELETE FROM version_notice q USING version v, e \
                 WHERE v.ehr_id = e.id AND q.vo_id = v.vo_id \
                 AND q.sys_version = v.sys_version), \
              l AS (DELETE FROM version_without_template l USING vo_head h, e \
                 WHERE h.ehr_id = e.id AND l.vo_id = h.vo_id), \
              w AS (DELETE FROM event_outbox_withheld w USING e WHERE w.ehr_id = e.id), \
              b AS (DELETE FROM moved_document_back b USING e WHERE b.ehr_id = e.id), \
              c AS (UPDATE moved_document_back c SET to_ehr_id = NULL, became = NULL \
                 WHERE c.to_ehr_id = ANY($1) AND c.ehr_id <> ALL($1) RETURNING c.ehr_id), \
              i AS MATERIALIZED (SELECT i.merge_id, i.vo_id, i.ehr_id FROM moved_into($1) i), \
              m AS MATERIALIZED (SELECT m.merge_id, m.vo_id, m.to_ehr_id, m.moved_to \
                 FROM moved_through($1) m WHERE NOT EXISTS (SELECT 1 FROM i \
                 WHERE i.merge_id = m.merge_id AND i.vo_id = m.vo_id)), \
              u AS (DELETE FROM undone_merge_decision u USING e \
                 WHERE u.ehr_id = e.id AND NOT EXISTS (SELECT 1 FROM m \
                 WHERE m.merge_id = u.merge_id AND m.vo_id = u.vo_id)), \
              g AS (UPDATE undone_merge_decision g SET reason = '', dismissed = (SELECT coalesce(jsonb_agg(d.one - 'reason'), '[]') \
                 FROM jsonb_array_elements(g.dismissed) AS d (one)), \
                 decision = CASE WHEN k.erased THEN 'leave' ELSE g.decision END, \
                 to_ehr_id = k.to_ehr_id, moved_to = k.moved_to, \
                 done_at = CASE WHEN k.erased OR g.ehr_id = ANY($1) \
                     THEN COALESCE(g.done_at, now()) ELSE g.done_at END, \
                 leased_until = CASE WHEN k.erased THEN NULL ELSE g.leased_until END \
                 FROM (SELECT m.merge_id, m.vo_id, m.to_ehr_id, m.moved_to, false AS erased FROM m \
                     UNION ALL SELECT i.merge_id, i.vo_id, NULL, NULL, true FROM i \
                      WHERE i.ehr_id <> ALL($1)) k \
                 WHERE g.merge_id = k.merge_id AND g.vo_id = k.vo_id \
                 RETURNING g.vo_id, g.ehr_id, k.erased), \
              s AS (SELECT g.vo_id FROM g JOIN ehr s ON s.id = g.ehr_id WHERE g.erased), \
              z AS (INSERT INTO document_deletion (vo_id) SELECT DISTINCT i.vo_id FROM i \
                 ON CONFLICT (vo_id) DO UPDATE SET deleted_at = EXCLUDED.deleted_at), \
              j AS (INSERT INTO withdrawal_note (object_id) \
                 SELECT i.vo_id FROM i CROSS JOIN withdrawal_head h WHERE h.kept UNION \
                 SELECT g.ehr_id FROM g CROSS JOIN withdrawal_head h WHERE h.kept \
                 AND g.ehr_id <> ALL($1) UNION \
                 SELECT c.ehr_id FROM c CROSS JOIN withdrawal_head h WHERE h.kept), \
              x AS (DELETE FROM ehr x USING e WHERE x.id = e.id RETURNING x.id), \
              r AS (UPDATE ehr_deletion r SET deleted_at = now(), \
                 request_id = $2::text, journaled = NOT h.kept, moves_named = true \
                 FROM x CROSS JOIN withdrawal_head h WHERE r.ehr_id = x.id \
                 RETURNING r.ehr_id), \
              d AS (INSERT INTO ehr_deletion (ehr_id, request_id, journaled, moves_named) \
                 SELECT x.id, $2::text, NOT h.kept, true FROM x CROSS JOIN withdrawal_head h \
                 WHERE NOT EXISTS (SELECT 1 FROM r WHERE r.ehr_id = x.id)), \
              a AS (SELECT r.ehr_id, array_agg(r.commit_audit_id) AS ids FROM ( \
                 SELECT v.ehr_id, v.commit_audit_id FROM version v JOIN e ON v.ehr_id = e.id \
                 UNION \
                 SELECT c.ehr_id, c.commit_audit_id FROM contribution c JOIN e ON c.ehr_id = e.id \
                 ) r GROUP BY r.ehr_id) \
         SELECT x.id, CASE WHEN h.refusing THEN 'refusing' WHEN EXISTS (SELECT 1 \
                 FROM restriction c WHERE c.ehr_id = ANY($1) AND c.lifted_at IS NULL) \
                 THEN 'restricted' WHEN EXISTS (SELECT 1 FROM s) THEN 'moved' ELSE '' END, a.ids, \
                (SELECT min(b.since) FROM ehr y JOIN record_doubt b ON b.value = lower(y.subject_id) \
                   AND b.namespace = y.subject_namespace \
                  WHERE y.id = x.id AND b.standing IN ('own', 'kept', 'closed', 'nobody')) FROM x CROSS JOIN withdrawal_head h \
              LEFT JOIN a ON a.ehr_id = x.id"
    };
}

/// Deletes `ehr_ids`, cascading through the foreign-key graph across both tier
/// partitions, and records each in the deletion register under `request_id`.
///
/// The caller drops the transaction where a restriction it has to keep to is in force.
///
/// # Errors
/// [`StorageError::JournalRefuses`] while the journal of withdrawals cannot be
/// written, whose transaction the caller drops, and [`StorageError::Database`] on a
/// driver failure.
pub async fn delete_ehrs(
    tx: &mut PgConnection,
    ehr_ids: &[EhrId],
    request_id: Option<&str>,
) -> Result<Deleted, StorageError> {
    let rows = sqlx::query(delete_ehrs!())
        .bind(ehr_ids)
        .bind(request_id)
        .fetch_all(tx)
        .await?;
    let mut deleted = Deleted {
        ehr_ids: Vec::with_capacity(rows.len()),
        commit_audits: Vec::new(),
        restricted: false,
        moved: false,
        in_doubt_since: None,
    };
    for row in &rows {
        match row.try_get(1)? {
            "refusing" => return Err(StorageError::JournalRefuses),
            "restricted" => deleted.restricted = true,
            held => deleted.moved |= held == "moved",
        }
        deleted.ehr_ids.push(row.try_get(0)?);
        let audits: Option<Vec<Uuid>> = row.try_get(2)?;
        deleted.commit_audits.extend(audits.unwrap_or_default());
        let since: Option<jiff_sqlx::Timestamp> = row.try_get(3)?;
        let since = since.map(jiff_sqlx::Timestamp::to_jiff);
        deleted.in_doubt_since = deleted.in_doubt_since.into_iter().chain(since).min();
    }
    Ok(deleted)
}

/// What [`delete_ehrs`] deleted.
#[derive(Debug)]
pub struct Deleted {
    /// The EHRs that existed.
    pub ehr_ids: Vec<EhrId>,
    /// The commit audits their versions and CONTRIBUTIONs named, for
    /// [`delete_commit_audits`].
    pub commit_audits: Vec<Uuid>,
    /// Whether a restriction of processing was in force on one of them, or on an object in
    /// one (GDPR Art. 18).
    pub restricted: bool,
    /// Whether a move into one of them was settled, where none was `restricted`.
    pub moved: bool,
    /// Since when one of them, or another record of its patient, was in doubt.
    pub in_doubt_since: Option<jiff::Timestamp>,
}

/// How many restrictions of processing are in force in `ehr_ids` and on the documents that
/// were moved into them, where they came from, and the first EHR that has one.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn restrictions_over(
    pool: &PgPool,
    ehr_ids: &[EhrId],
) -> Result<(i64, Option<EhrId>), StorageError> {
    Ok(sqlx::query_as(
        "WITH m AS MATERIALIZED (SELECT i.ehr_id, i.vo_id FROM moved_into($1) i) \
         SELECT count(*), (array_agg(r.ehr_id ORDER BY r.ehr_id))[1] FROM restriction r \
          WHERE r.lifted_at IS NULL AND (r.ehr_id = ANY($1) OR EXISTS (SELECT 1 FROM m \
                 WHERE m.ehr_id = r.ehr_id AND (r.vo_id IS NULL OR r.vo_id = m.vo_id)))",
    )
    .bind(ehr_ids)
    .fetch_one(pool)
    .await?)
}

/// One EHR id as the existence check reads it: whether an `ehr` row holds it,
/// and the deletion the register holds for it.
pub type ExistenceRow = (Uuid, bool, Option<jiff_sqlx::Timestamp>, Option<String>);

/// The existence of each of `ehr_ids`, in their order.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn existence(
    conn: &mut PgConnection,
    ehr_ids: &[EhrId],
) -> Result<Vec<ExistenceRow>, StorageError> {
    Ok(sqlx::query_as(
        "SELECT q.id, EXISTS (SELECT 1 FROM ehr e WHERE e.id = q.id), d.deleted_at, \
                d.request_id \
         FROM unnest($1::uuid[]) WITH ORDINALITY AS q (id, n) \
         LEFT JOIN ehr_deletion d ON d.ehr_id = q.id \
         ORDER BY q.n",
    )
    .bind(ehr_ids)
    .fetch_all(conn)
    .await?)
}

/// What of an extract the store holds or erased, as [`erased_among`] reads it.
#[derive(Debug, sqlx::FromRow)]
pub struct ErasedAmong {
    /// Whether the store holds the EHR the extract goes to.
    pub target_held: bool,
    /// Whether an EHR of that id was erased here and no older one came back.
    pub target_erased: bool,
    /// Whether the EHR the extract was made of was erased here and did not come back.
    pub source_erased: bool,
    /// The documents whose content was erased here.
    pub documents: Vec<Uuid>,
    /// The objects an EHR other than the target holds.
    pub held: Vec<Uuid>,
}

/// Whether the EHR `target`, the EHR `source` an extract was made of and the `documents` it
/// brings were erased here, and which of its `objects` another EHR holds. An EHR that is back has the time it was first created.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn erased_among(
    conn: &mut PgConnection,
    target: EhrId,
    source: Option<EhrId>,
    (objects, documents): (&[VoId], &[VoId]),
) -> Result<ErasedAmong, StorageError> {
    Ok(sqlx::query_as(
        "WITH erased AS (SELECT d.ehr_id FROM ehr_deletion d WHERE d.ehr_id IN ($1, $2) \
            AND NOT EXISTS (SELECT 1 FROM ehr e WHERE e.id = d.ehr_id \
                             AND e.time_created < d.deleted_at)) \
         SELECT EXISTS (SELECT 1 FROM ehr e WHERE e.id = $1) AS target_held, \
                EXISTS (SELECT 1 FROM erased WHERE ehr_id = $1) AS target_erased, \
                EXISTS (SELECT 1 FROM erased WHERE ehr_id = $2) AS source_erased, \
                ARRAY(SELECT d.vo_id FROM document_deletion d WHERE d.vo_id = ANY($3) \
                      ORDER BY d.vo_id) AS documents, \
                ARRAY(SELECT h.vo_id FROM vo_head h WHERE h.vo_id = ANY($4) \
                       AND h.ehr_id <> $1 ORDER BY h.vo_id) AS held",
    )
    .bind(target)
    .bind(source)
    .bind(documents)
    .bind(objects)
    .fetch_one(conn)
    .await?)
}

/// Those of `documents` whose content was erased here, with when.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn erased_documents(
    conn: &mut PgConnection,
    documents: &[VoId],
) -> Result<BTreeMap<VoId, jiff::Timestamp>, StorageError> {
    let rows: Vec<(VoId, jiff_sqlx::Timestamp)> =
        sqlx::query_as("SELECT vo_id, deleted_at FROM document_deletion WHERE vo_id = ANY($1)")
            .bind(documents)
            .fetch_all(conn)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(id, at)| (id, at.to_jiff()))
        .collect())
}

/// Those of `vo_ids`, parties and relationships, that were erased here and are not in
/// the store, with when.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn erased_parties(
    conn: &mut PgConnection,
    vo_ids: &[VoId],
) -> Result<BTreeMap<Uuid, jiff::Timestamp>, StorageError> {
    let rows: Vec<(Uuid, jiff_sqlx::Timestamp)> = sqlx::query_as(
        "SELECT d.vo_id, d.deleted_at FROM party_deletion d WHERE d.vo_id = ANY($1) \
         AND NOT EXISTS (SELECT 1 FROM vo_head h WHERE h.vo_id = d.vo_id)",
    )
    .bind(vo_ids)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, at)| (id, at.to_jiff()))
        .collect())
}

/// Whether the EHR of `ehr_id` was erased here and what has the id now, if anything, was
/// created since. A record that is back has the time it was first created.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn erased_id(conn: &mut PgConnection, ehr_id: EhrId) -> Result<bool, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM ehr_deletion d WHERE d.ehr_id = $1 \
         AND NOT EXISTS (SELECT 1 FROM ehr e WHERE e.id = d.ehr_id \
         AND e.time_created < d.deleted_at))",
    )
    .bind(ehr_id)
    .fetch_one(conn)
    .await?)
}

/// Whether the store holds the party or the relationship `vo_id`, and when it was erased
/// here, if it was.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn party_existence(
    conn: &mut PgConnection,
    vo_id: VoId,
) -> Result<(bool, Option<jiff_sqlx::Timestamp>), StorageError> {
    Ok(sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM version WHERE vo_id = $1 AND ehr_id IS NULL), \
                (SELECT d.deleted_at FROM party_deletion d WHERE d.vo_id = $1)",
    )
    .bind(vo_id)
    .fetch_one(conn)
    .await?)
}

/// When the EHR `ehr_id` was created; `None` when the store holds none.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn ehr_created(
    conn: &mut PgConnection,
    ehr_id: EhrId,
) -> Result<Option<jiff::Timestamp>, StorageError> {
    let created: Option<jiff_sqlx::Timestamp> =
        sqlx::query_scalar("SELECT time_created FROM ehr WHERE id = $1")
            .bind(ehr_id)
            .fetch_optional(conn)
            .await?;
    Ok(created.map(jiff_sqlx::Timestamp::to_jiff))
}

/// Delete the commit-audit rows `ids` with what is stated beside them, which
/// nothing may reference: none is deleted when a stored version or contribution still names one.
///
/// # Errors
/// [`StorageError::DanglingReference`] when a stored row still names one of
/// `ids`, and [`StorageError::Database`] on a driver failure.
pub async fn delete_commit_audits(tx: &mut PgConnection, ids: &[Uuid]) -> Result<(), StorageError> {
    if ids.is_empty() {
        return Ok(());
    }
    let named: i64 = sqlx::query_scalar(
        "WITH k AS (SELECT t.id FROM (SELECT $1::uuid[] AS ids OFFSET 0) a \
         CROSS JOIN LATERAL unnest(a.ids) AS t (id)), \
              named AS (SELECT count(*) AS n FROM commit_audit_facts a JOIN k ON a.id = k.id \
                    WHERE EXISTS (SELECT 1 FROM version v WHERE v.commit_audit_id = a.id) \
                       OR EXISTS (SELECT 1 FROM contribution c WHERE c.commit_audit_id = a.id)), \
              d AS (DELETE FROM commit_audit_facts a USING k \
                    WHERE a.id = k.id AND (SELECT n FROM named) = 0 RETURNING a.id), \
              s AS (DELETE FROM commit_audit_stated s USING d WHERE s.id = d.id) \
         SELECT n FROM named",
    )
    .bind(ids)
    .fetch_one(tx)
    .await?;
    if named > 0 {
        return Err(StorageError::DanglingReference("commit audit"));
    }
    Ok(())
}

/// The externalized blob URIs the versions of `ehr_ids`, and of the documents that were
/// moved into them, reference, from the `blob_ref` index the write path maintains.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn ehr_blob_uris(
    tx: &mut PgConnection,
    ehr_ids: &[EhrId],
) -> Result<Vec<String>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT b.uri FROM blob_ref b \
         JOIN version v ON v.tier = b.tier AND v.vo_id = b.vo_id \
             AND v.sys_version = b.sys_version \
         WHERE v.ehr_id = ANY($1) \
         UNION \
         SELECT b.uri FROM moved_into($1) m JOIN vo_head h ON h.vo_id = m.vo_id \
         JOIN blob_ref b ON b.tier = h.tier AND b.vo_id = h.vo_id",
    )
    .bind(ehr_ids)
    .fetch_all(tx)
    .await?)
}

/// The externalized blob URIs the versions of `vo_ids` reference.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn object_blob_uris(
    tx: &mut PgConnection,
    vo_ids: &[VoId],
) -> Result<Vec<String>, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT DISTINCT uri FROM blob_ref WHERE vo_id = ANY($1)")
            .bind(vo_ids)
            .fetch_all(tx)
            .await?,
    )
}

/// The URIs of `uris` that a stored version of this pool's domain still
/// references.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn referenced_blob_uris(
    pool: &PgPool,
    uris: &[String],
) -> Result<Vec<String>, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT DISTINCT uri FROM blob_ref WHERE uri = ANY($1)")
            .bind(uris)
            .fetch_all(&mut *acquire(pool).await?)
            .await?,
    )
}

/// Every `PARTY_RELATIONSHIP` versioned object whose `source` or `target`
/// `PARTY_REF` names `party_id`, in any version.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn relationships_naming(
    tx: &mut PgConnection,
    party_id: VoId,
) -> Result<Vec<VoId>, StorageError> {
    // The two refs are read as every reader reads a member (crate::storage::shared).
    const SQL: &str = concat!(
        "SELECT DISTINCT n.vo_id FROM node n \
         JOIN version v ON v.vo_id = n.vo_id AND v.sys_version = n.sys_version \
         WHERE v.kind = 'PARTY_RELATIONSHIP' AND ((",
        crate::storage::shared::member_data_text!(concat, "n", "'source'"),
        ") #>> '{source,id,value}' = $1 OR (",
        crate::storage::shared::member_data_text!(concat, "n", "'target'"),
        ") #>> '{target,id,value}' = $1)"
    );
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(SQL))
        .bind(party_id.to_string())
        .fetch_all(tx)
        .await?)
}

/// The contribution ids the versions and attestations of `vo_ids` reference.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn object_contribution_ids(
    tx: &mut PgConnection,
    vo_ids: &[VoId],
) -> Result<Vec<Uuid>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT contribution_id FROM version WHERE vo_id = ANY($1) \
         UNION \
         SELECT contribution_id FROM vo_attestation WHERE vo_id = ANY($1)",
    )
    .bind(vo_ids)
    .fetch_all(tx)
    .await?)
}

/// The commit-audit ids the versions of `vo_ids` and the contributions
/// `contribution_ids` reference.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn object_commit_audit_ids(
    tx: &mut PgConnection,
    vo_ids: &[VoId],
    contribution_ids: &[Uuid],
) -> Result<Vec<Uuid>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT commit_audit_id FROM version WHERE vo_id = ANY($1) \
         UNION \
         SELECT commit_audit_id FROM contribution WHERE id = ANY($2)",
    )
    .bind(vo_ids)
    .bind(contribution_ids)
    .fetch_all(tx)
    .await?)
}

/// Delete every version of `vo_ids` and their `node` rows, cascading their
/// `vo_attestation` rows, over both tier partitions.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn delete_object_versions(
    tx: &mut PgConnection,
    vo_ids: &[VoId],
) -> Result<(), StorageError> {
    sqlx::query(
        "WITH n AS (DELETE FROM node n USING version v \
             WHERE v.vo_id = ANY($1) AND n.tier = v.tier AND n.vo_id = v.vo_id \
             AND n.sys_version = v.sys_version) \
         DELETE FROM version WHERE vo_id = ANY($1)",
    )
    .bind(vo_ids)
    .execute(tx)
    .await?;
    Ok(())
}

/// Delete the contributions of `ids` that no surviving version or attestation
/// references.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn delete_orphan_contributions(
    tx: &mut PgConnection,
    ids: &[Uuid],
) -> Result<(), StorageError> {
    sqlx::query(
        "DELETE FROM contribution c WHERE c.id = ANY($1) \
           AND NOT EXISTS (SELECT 1 FROM version v WHERE v.contribution_id = c.id) \
           AND NOT EXISTS (SELECT 1 FROM vo_attestation a WHERE a.contribution_id = c.id)",
    )
    .bind(ids)
    .execute(tx)
    .await?;
    Ok(())
}

/// Delete the commit-audit rows of `ids` that no surviving version or
/// contribution references, with what is stated beside them.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn delete_orphan_commit_audits(
    tx: &mut PgConnection,
    ids: &[Uuid],
) -> Result<(), StorageError> {
    sqlx::query(
        "WITH d AS (DELETE FROM commit_audit_facts a WHERE a.id = ANY($1) \
           AND NOT EXISTS (SELECT 1 FROM version v WHERE v.commit_audit_id = a.id) \
           AND NOT EXISTS (SELECT 1 FROM contribution c WHERE c.commit_audit_id = a.id) \
           RETURNING a.id) \
         DELETE FROM commit_audit_stated s USING d WHERE s.id = d.id",
    )
    .bind(ids)
    .execute(tx)
    .await?;
    Ok(())
}

/// Delete the reverse-relationship index rows naming any of `vo_ids` at
/// either end, the item tags on them, and their head rows, which carry their
/// archive marker among the rest of their state.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn delete_object_index_rows(
    tx: &mut PgConnection,
    vo_ids: &[VoId],
) -> Result<(), StorageError> {
    sqlx::query(
        "WITH r AS (DELETE FROM party_relationship_target \
             WHERE source_vo_id = ANY($1) OR target_party_id = ANY($1)), \
              i AS (DELETE FROM item_tag WHERE target_vo_id = ANY($1)) \
         DELETE FROM vo_head WHERE vo_id = ANY($1)",
    )
    .bind(vo_ids)
    .execute(tx)
    .await?;
    Ok(())
}

/// Append one erasure tombstone to the change-event outbox, holding the outbox
/// lock shared to the transaction's end as every outbox insert does.
///
/// `ehr_id` is the erased EHR, or `None` for the erasure of a party or of one document.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
#[expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the PHI-free event envelope is open \
              operational JSON stored as jsonb (family 6, event rows)"
)]
pub async fn write_erase_tombstone(
    tx: &mut PgConnection,
    ehr_id: Option<EhrId>,
    envelope: &serde_json::Value,
) -> Result<(), StorageError> {
    sqlx::query(
        "WITH gate AS (SELECT pg_advisory_xact_lock_shared( \
             hashtext(current_schema() || '.event_outbox'), 0)) \
         INSERT INTO event_outbox (ehr_id, envelope, committed_at) \
         SELECT $1::uuid, $2, now() FROM gate",
    )
    .bind(ehr_id)
    .bind(envelope)
    .execute(tx)
    .await?;
    Ok(())
}

/// Every version of `vo_id` in `sys_version` order with its stored body
/// (`None` on a logical delete), each row locked for the erasure of part of
/// its content.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn locked_version_bodies(
    tx: &mut PgConnection,
    vo_id: VoId,
) -> Result<Vec<(i32, Option<String>)>, StorageError> {
    let rows = sqlx::query(
        "SELECT sys_version, body FROM version WHERE vo_id = $1 ORDER BY sys_version FOR UPDATE",
    )
    .bind(vo_id)
    .fetch_all(tx)
    .await?;
    rows.iter()
        .map(|row| Ok((row.try_get("sys_version")?, body_of(row, "body")?)))
        .collect()
}

/// Replaces the stored body of one version of `vo_id` with `body`, its
/// content digest with `digest`, and voids its signature, which was taken
/// over the content the erasure removed part of.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn replace_version_body(
    tx: &mut PgConnection,
    vo_id: VoId,
    sys_version: i32,
    body: &str,
    digest: &[u8],
) -> Result<(), StorageError> {
    let kind: String =
        sqlx::query_scalar("SELECT kind FROM version WHERE vo_id = $1 AND sys_version = $2")
            .bind(vo_id)
            .bind(sys_version)
            .fetch_one(&mut *tx)
            .await?;
    let query = sqlx::query(
        "UPDATE version SET body = $3, content_digest = $4, signature = NULL, \
                signature_client_supplied = false \
         WHERE vo_id = $1 AND sys_version = $2",
    )
    .bind(vo_id)
    .bind(sys_version);
    bind_body(query, &kind, Some(body))
        .bind(digest)
        .execute(tx)
        .await?;
    Ok(())
}

#[cfg(test)]
#[path = "erasure_tests.rs"]
mod tests;

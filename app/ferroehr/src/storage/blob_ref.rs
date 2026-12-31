// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The multimedia blob reference index: which stored version references which
//! externalized blob.
//!
//! `DV_MULTIMEDIA` may carry its content by reference
//! (`docs/specs/openehr/RM/docs/UML/classes/org.openehr.rm.data_types.dv_multimedia.adoc`:
//! `uri` is a "URI reference to electronic information stored outside the
//! record as a file, database entry etc"), and the multimedia extension holds
//! those bytes in an object store. After a physical delete the collector has to
//! answer "does any surviving version still reference this blob"; the rows
//! written here answer it as an index probe over `blob_ref` instead of a scan
//! of every `node` row. No openEHR spec governs multimedia offload — our own
//! design/extension.
//!
//! The rows are written by the node write path, in the same transaction as the
//! nodes they describe, and the `blob_ref` foreign key into `version` carries
//! them across the archival tier move and removes them with the version, so
//! nothing else maintains them.
//!
//! A row naming a blob the collector has deleted is refused by the trigger
//! `blob_ref_holds` until the blob is uploaded again ([`collect`], #8703).

use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::aql::sql::composition_reads::CompositionReads;
use crate::db::acquire::acquire;
use crate::ids::{EhrId, VoId};
use crate::storage::error::StorageError;

/// The URI scheme an externalized blob is addressed by
/// (`ferroehr_ext::multimedia::BlobStore::uri_for` writes
/// `s3://<bucket>/<digest>`).
///
/// The detection is scheme-driven rather than bucket-driven so the storage
/// layer needs no multimedia configuration and the index stays correct in a
/// build compiled without the extension. Recording a foreign `s3://` URI a
/// client supplied costs nothing: the collector only ever asks about URIs this
/// deployment minted, and an extra row can only keep a blob, never delete one.
pub(crate) const EXTERNAL_BLOB_SCHEME: &str = "s3://";

/// Record `uris` ([`crate::storage::render::blob_uris`]), the external blob
/// URIs version `sys_version` of `vo_id` references.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver/insert failure.
pub async fn record_uris(
    tx: &mut PgConnection,
    vo_id: VoId,
    sys_version: i32,
    uris: &[String],
) -> Result<(), StorageError> {
    let vo_ids = vec![vo_id.0; uris.len()];
    let sys_versions = vec![sys_version; uris.len()];
    let uris: Vec<&str> = uris.iter().map(String::as_str).collect();
    insert(tx, &vo_ids, &sys_versions, &uris).await
}

/// Writes `uris`, whose last versions `tx` erases, as wanted: the collector takes
/// them out of the object store once `tx` is committed, though the server stops.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn want(tx: &mut PgConnection, uris: &[String]) -> Result<(), StorageError> {
    if uris.is_empty() {
        return Ok(());
    }
    // NOTE: our own design (#8703), the new id keeps the wish of a second erasure from a
    // collection that read the first one's.
    sqlx::query(
        "INSERT INTO blob_collected AS c (uri, state) \
         SELECT DISTINCT n, 'wanted' FROM unnest($1::text[]) AS n ORDER BY n \
         ON CONFLICT (uri) DO UPDATE SET id = gen_random_uuid(), at = clock_timestamp() \
         WHERE c.state = 'wanted'",
    )
    .bind(uris)
    .execute(tx)
    .await?;
    Ok(())
}

/// The notes on those of `uris` whose deletion has ended: the object store said so,
/// or ten minutes have passed, which no request to it takes.
///
/// Read before an upload; [`settle`] lifts them after it, and no later one.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn collected(pool: &PgPool, uris: &[String]) -> Result<Vec<Uuid>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT id FROM blob_collected WHERE uri = ANY($1) AND (state = 'gone' \
             OR state = 'noted' AND at <= clock_timestamp() - interval '10 minutes')",
    )
    .bind(uris)
    .fetch_all(&mut *acquire(pool).await?)
    .await?)
}

/// A note on a blob a write names: a deletion that ended, or one that may run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Noted {
    /// The note.
    pub id: Uuid,
    /// The blob's URI.
    pub uri: String,
    /// The seconds its deletion has run, while it may still; `None` once it has
    /// ended ([`collected`]).
    pub running: Option<u64>,
}

/// The notes on those of `uris` that are deleted or being deleted.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn noted(pool: &PgPool, uris: &[String]) -> Result<Vec<Noted>, StorageError> {
    let rows: Vec<(Uuid, String, Option<i64>)> = sqlx::query_as(
        "SELECT id, uri, CASE WHEN state = 'noted' \
                 AND at > clock_timestamp() - interval '10 minutes' \
             THEN extract(epoch FROM clock_timestamp() - at)::bigint END \
         FROM blob_collected WHERE uri = ANY($1) AND state <> 'wanted'",
    )
    .bind(uris)
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, uri, running)| Noted {
            id,
            uri,
            running: running.map(i64::unsigned_abs),
        })
        .collect())
}

/// The condition that the version of the row `b` is a COMPOSITION of a template
/// read: `$3` whether every version is, `$4` the template ids and `$5` the
/// patterns (`CompositionReads::bounds`).
///
/// A scalar subquery stays one lookup by the key of the version for each row, where
/// PostgreSQL may turn an `EXISTS` into a scan of every version.
macro_rules! version_read {
    () => {
        "($3 OR (SELECT v.kind = 'COMPOSITION' \
          AND (v.template_id = ANY($4) OR v.template_id ~ ANY($5)) \
          FROM version v WHERE v.tier = b.tier AND v.vo_id = b.vo_id \
          AND v.sys_version = b.sys_version))"
    };
}

/// The external blob URIs the versions of `vo_id` reference, by version ordinal.
///
/// With an EHR and the templates the caller reads, only those of
/// versions of such a template, of an object of that EHR.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn named_by(
    pool: &PgPool,
    vo_id: VoId,
    within: Option<(EhrId, &CompositionReads)>,
) -> Result<Vec<(String, i32)>, StorageError> {
    let statement = match within {
        Some((ehr_id, reads)) => {
            let (exact, patterns) = reads.bounds().unwrap_or_default();
            sqlx::query_as(concat!(
                "SELECT b.uri, b.sys_version FROM blob_ref b JOIN vo_head h ON h.vo_id = b.vo_id \
                 WHERE b.vo_id = $1 AND h.ehr_id = $2 AND ",
                version_read!()
            ))
            .bind(vo_id.0)
            .bind(ehr_id.0)
            .bind(reads.every())
            .bind(exact)
            .bind(patterns)
        }
        None => {
            sqlx::query_as("SELECT uri, sys_version FROM blob_ref WHERE vo_id = $1").bind(vo_id.0)
        }
    };
    Ok(statement.fetch_all(&mut *acquire(pool).await?).await?)
}

/// How many objects of an EHR [`naming`] answers for one blob at most.
const NAMING: i64 = 200;

/// [`naming`]: `$1` the EHR, `$2` the URIs, `$3` to `$5` the templates read
/// (`CompositionReads::bounds`), `$6` the most objects per URI.
///
/// `OFFSET 0` keeps the search for the image apart from the question for its
/// templates; without it PostgreSQL asks each document of the EHR for the image.
pub const NAMING_OBJECTS: &str = concat!(
    "SELECT n.uri, o.vo_id, o.versions FROM unnest($2::text[]) AS n(uri) \
     CROSS JOIN LATERAL ( \
         SELECT b.vo_id, array_agg(b.sys_version) AS versions FROM ( \
             SELECT r.tier, r.vo_id, r.sys_version \
             FROM blob_ref r JOIN vo_head h ON h.vo_id = r.vo_id \
             WHERE r.uri = n.uri AND h.ehr_id = $1 AND h.restricted_at IS NULL OFFSET 0) AS b \
         WHERE ",
    version_read!(),
    " GROUP BY b.vo_id ORDER BY b.vo_id DESC LIMIT $6) AS o"
);

/// The objects of `ehr_id` that name one of `uris` in a version `reads` covers.
///
/// Each comes as `(uri, object, ordinals of those versions)`, at most the newest 200 for each
/// URI, and none whose processing is restricted (GDPR Art. 18(2)).
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn naming(
    conn: &mut PgConnection,
    ehr_id: EhrId,
    uris: &[String],
    reads: &CompositionReads,
) -> Result<Vec<(String, VoId, Vec<i32>)>, StorageError> {
    let (exact, patterns) = reads.bounds().unwrap_or_default();
    let rows: Vec<(String, Uuid, Vec<i32>)> = sqlx::query_as(NAMING_OBJECTS)
        .bind(ehr_id.0)
        .bind(uris)
        .bind(reads.every())
        .bind(exact)
        .bind(patterns)
        .bind(NAMING)
        .fetch_all(conn)
        .await?;
    Ok(rows
        .into_iter()
        .map(|(uri, vo_id, versions)| (uri, VoId(vo_id), versions))
        .collect())
}

/// How a collection ended for a blob.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The object store has deleted it.
    Gone,
    /// The object store holds it, for a version that names it or will.
    Kept,
    /// Nothing was deleted, and a later collection tries again; until then it refuses
    /// no commit.
    Wanted,
}

/// Records `outcome` for the blobs of `notes`, and sends nothing when there are none.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn settle(pool: &PgPool, outcome: Outcome, notes: &[Uuid]) -> Result<(), StorageError> {
    if notes.is_empty() {
        return Ok(());
    }
    let statement = match outcome {
        Outcome::Gone => "UPDATE blob_collected SET state = 'gone' WHERE id = ANY($1)",
        Outcome::Kept => "DELETE FROM blob_collected WHERE id = ANY($1)",
        Outcome::Wanted => {
            "UPDATE blob_collected SET state = 'wanted', at = clock_timestamp() \
             WHERE id = ANY($1)"
        }
    };
    sqlx::query(statement)
        .bind(notes)
        .execute(&mut *acquire(pool).await?)
        .await?;
    Ok(())
}

/// What a domain answers about one blob a collection asks for.
#[derive(Debug, sqlx::FromRow)]
pub struct Asked {
    /// The blob's URI.
    #[sqlx(rename = "blob")]
    pub uri: String,
    /// The note, once the caller may delete the blob.
    pub note: Option<Uuid>,
    /// Whether a version of the domain names it, so it stays. Without a note
    /// either, a commit or another collection is at it.
    pub held: bool,
}

/// Notes those of `uris` no version of the domain names as collected.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn collect(pool: &PgPool, uris: &[String]) -> Result<Vec<Asked>, StorageError> {
    if uris.is_empty() {
        return Ok(Vec::new());
    }
    Ok(
        sqlx::query_as("SELECT blob, note, held FROM collect_blobs($1)")
            .bind(uris)
            .fetch_all(&mut *acquire(pool).await?)
            .await?,
    )
}

/// Forgets that `uris` were to go, which versions of the other domain name: the wanted
/// ones, and those noted more than ten minutes ago, whose blob an upload has brought
/// back since.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn forget(pool: &PgPool, uris: &[String]) -> Result<(), StorageError> {
    if !uris.is_empty() {
        sqlx::query(
            "DELETE FROM blob_collected WHERE uri = ANY($1) AND (state = 'wanted' \
                 OR state = 'noted' AND at <= clock_timestamp() - interval '10 minutes')",
        )
        .bind(uris)
        .execute(&mut *acquire(pool).await?)
        .await?;
    }
    Ok(())
}

/// At most `most` blobs whose collection is not finished, the oldest first: the wanted
/// ones, and those whose deletion ended with nobody to record it.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn unfinished(pool: &PgPool, most: i64) -> Result<Vec<String>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT uri FROM blob_collected WHERE state = 'wanted' \
             OR state = 'noted' AND at <= clock_timestamp() - interval '10 minutes' \
         ORDER BY at LIMIT $1",
    )
    .bind(most)
    .fetch_all(&mut *acquire(pool).await?)
    .await?)
}

/// Removes the notes of deletions that ended more than a day ago, and answers how many:
/// each names the digest of an erased person's image.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn expire(pool: &PgPool) -> Result<u64, StorageError> {
    Ok(sqlx::query(
        "DELETE FROM blob_collected \
         WHERE state = 'gone' AND at < clock_timestamp() - interval '1 day'",
    )
    .execute(&mut *acquire(pool).await?)
    .await?
    .rows_affected())
}

/// Insert one `blob_ref` row per index of the three aligned columns, with no
/// statement when they are empty.
async fn insert(
    tx: &mut PgConnection,
    vo_ids: &[Uuid],
    sys_versions: &[i32],
    uris: &[&str],
) -> Result<(), StorageError> {
    if uris.is_empty() {
        return Ok(());
    }
    // The version row is written by the same transaction and the tier defaults
    // to `hot` there, so the reference lands in the partition its version is
    // in. ON CONFLICT covers a replay of the same body into the same version.
    sqlx::query(
        "INSERT INTO blob_ref (vo_id, sys_version, uri) \
         SELECT * FROM unnest($1::uuid[], $2::int[], $3::text[]) \
         ON CONFLICT DO NOTHING",
    )
    .bind(vo_ids)
    .bind(sys_versions)
    .bind(uris)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    reason = "the test states the walk over a canonical fragment"
)]
mod tests {
    use serde_json::json;

    use crate::storage::render::blob_uris;
    use crate::storage::render::index::render;

    /// The walk finds an externalized reference at any depth and leaves inline
    /// content and foreign URIs alone.
    #[test]
    fn collects_externalized_references_only() {
        let fragment = json!({
            "_type": "ELEMENT",
            "value": {
                "_type": "DV_MULTIMEDIA",
                "uri": {"_type": "DV_URI", "value": "s3://blobs/aabbcc"},
                "thumbnail": {
                    "_type": "DV_MULTIMEDIA",
                    "uri": {"_type": "DV_URI", "value": "s3://blobs/ddeeff"}
                }
            },
            "other": [
                {"_type": "DV_MULTIMEDIA", "data": "AAEC"},
                {"_type": "DV_MULTIMEDIA",
                 "uri": {"_type": "DV_URI", "value": "https://example.test/scan.png"}}
            ]
        });
        assert_eq!(
            blob_uris(&render(&fragment).unwrap()),
            ["s3://blobs/aabbcc", "s3://blobs/ddeeff"]
        );
    }
}

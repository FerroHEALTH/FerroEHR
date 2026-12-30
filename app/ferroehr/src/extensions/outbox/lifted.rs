// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The commits a legal mark hid, written again when the last mark on them is
//! lifted (#8432).
//!
//! A reader that starts, that lost rows to the prune, or that was restored
//! from a backup reads the record itself. That read shows nothing of an EHR
//! under a restriction (GDPR Art. 18) or a research objection (Art. 21(6)),
//! nor of a document under a restriction of its own, and the server cannot
//! know which reader read what. So a lift writes the commits again for every
//! reader, which knows the ones it has by their `contribution_id`.
//!
//! For a whole EHR they are written while the mark still stands, a step at a
//! time and each step in a transaction of its own, so a read of the feed waits
//! for one step at most. The feed serves no event of a marked EHR and records
//! it as withheld from a reader that passed it, so nothing is told or lost
//! before the lift. A lift that is cut off leaves the mark, and the next one
//! writes only what the feed does not hold yet ([`held`]).
//!
//! The feed does not look at the restriction of a single document, so a reader
//! would be told of it, be refused and acknowledge. Its few commits are written
//! in the transaction of the lift. No openEHR spec governs eventing: our own
//! design.

use std::collections::BTreeMap;

use serde_json::Value;
use sqlx::PgConnection;
use sqlx::types::Json;
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;
use crate::storage::version_repo::commit::{outbox_envelope, outbox_version};
use crate::versioning::audit::change_type;
use crate::versioning::object_version_id::TreeId;

/// How many commits one step writes.
const STEP: usize = 500;

/// A legal mark that hides data from the readers of the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mark {
    /// The restriction of the whole EHR, or of one document of it.
    Restriction(Option<VoId>),
    /// The research objection of the EHR that no ground overrides.
    ResearchObjection,
}

/// What the lift of a mark brings back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Shown {
    /// The one document, or `None` for the whole EHR.
    document: Option<VoId>,
    /// Since when the EHR is hidden, for the whole EHR.
    since: Option<jiff::Timestamp>,
    /// The documents a restriction of their own still hides.
    hidden: Vec<Uuid>,
}

/// The digests of the envelopes the feed holds already, by contribution.
type Held = BTreeMap<Uuid, Vec<i64>>;

/// One version, or one attestation of a version, as an event names it.
#[derive(sqlx::FromRow)]
struct EntryRow {
    contribution_id: Uuid,
    committed_at: jiff_sqlx::Timestamp,
    vo_id: Uuid,
    kind: String,
    sys_version: i32,
    trunk_version: i32,
    branch_number: i32,
    branch_version: i32,
    change_type: String,
    template_id: Option<String>,
}

impl EntryRow {
    /// The entry as the event of the commit names it.
    fn entry(&self) -> Value {
        let tree =
            TreeId::from_columns(self.trunk_version, self.branch_number, self.branch_version);
        outbox_version(
            self.vo_id,
            &self.kind,
            self.sys_version,
            &tree.to_string(),
            &self.change_type,
            self.template_id.as_deref(),
        )
    }
}

/// One commit, with the entries its event names.
struct Commit {
    id: Uuid,
    committed_at: jiff::Timestamp,
    entries: Vec<EntryRow>,
}

/// What lifting `mark` of `ehr_id` would bring back; `None` when the EHR does
/// not carry it or another mark still hides the same.
///
/// The EHR's row stays locked to the end of the transaction, so of two lifts
/// at once the later one sees what the earlier one left.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn shown_by(
    tx: &mut PgConnection,
    ehr_id: EhrId,
    mark: Mark,
) -> Result<Option<Shown>, StorageError> {
    let marks: Option<(bool, bool, Option<jiff_sqlx::Timestamp>)> = sqlx::query_as(
        "SELECT restricted_at IS NOT NULL, \
                 research_objected_at IS NOT NULL AND research_objection_ground IS NULL, \
                 hidden_at \
             FROM ehr WHERE id = $1 FOR UPDATE",
    )
    .bind(ehr_id)
    .fetch_optional(&mut *tx)
    .await?;
    let mut hidden: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT vo_id FROM restriction \
         WHERE ehr_id = $1 AND vo_id IS NOT NULL AND lifted_at IS NULL ORDER BY vo_id",
    )
    .bind(ehr_id)
    .fetch_all(&mut *tx)
    .await?;
    let (document, since) = match (mark, marks) {
        (Mark::Restriction(None), Some((true, false, since)))
        | (Mark::ResearchObjection, Some((false, true, since))) => {
            (None, since.map(jiff_sqlx::Timestamp::to_jiff))
        }
        (Mark::Restriction(Some(vo_id)), Some((false, false, _))) if hidden.contains(&vo_id.0) => {
            hidden.retain(|held| *held != vo_id.0);
            (Some(vo_id), None)
        }
        _ => return Ok(None),
    };
    Ok(Some(Shown {
        document,
        since,
        hidden,
    }))
}

impl Shown {
    /// Whether the feed withholds the events until the lift, so they are written
    /// before it; those of a single document are written with it.
    pub(crate) const fn before_the_lift(&self) -> bool {
        self.document.is_none()
    }
}

/// The entries of the versions of `$from`, which names them `v`.
macro_rules! versions {
    ($from:expr) => {
        concat!(
            "SELECT v.contribution_id, v.vo_id, v.kind, v.sys_version, v.trunk_version, \
                 v.branch_number, v.branch_version, a.change_type, v.template_id, \
                 false AS attested ",
            $from,
            " AND v.vo_id <> ALL($2)"
        )
    };
}

/// The entries of the attestations `t` of `$from` added to a version `v` that was
/// there; one signed with its version has none, as in the first event.
macro_rules! attestations {
    ($from:expr) => {
        concat!(
            "SELECT t.contribution_id, v.vo_id, v.kind, v.sys_version, v.trunk_version, \
                 v.branch_number, v.branch_version, $3::text, NULL::text, true ",
            $from,
            " AND v.vo_id <> ALL($2) AND NOT t.at_committal"
        )
    };
}

/// `$entries`, each with when its contribution was committed, commit by commit.
macro_rules! by_commit {
    ($with:expr, $entries:expr) => {
        concat!(
            $with,
            "SELECT e.contribution_id, ca.time_committed AS committed_at, e.vo_id, e.kind, \
                 e.sys_version, e.trunk_version, e.branch_number, e.branch_version, \
                 e.change_type, e.template_id FROM (",
            $entries,
            ") e JOIN contribution c ON c.id = e.contribution_id \
             JOIN commit_audit_facts ca ON ca.id = c.commit_audit_id \
             ORDER BY ca.time_committed, c.id, e.attested, e.vo_id, e.sys_version"
        )
    };
}

/// Every commit of the EHR `$1`. The versions are found from their heads, by the
/// key each tier has: the cold tier has no index on the EHR or the contribution.
const OF_EHR: &str = by_commit!(
    "",
    concat!(
        versions!(
            "FROM vo_head h \
             JOIN version v ON v.tier = h.tier AND v.vo_id = h.vo_id \
             JOIN commit_audit_facts a ON a.id = v.commit_audit_id WHERE h.ehr_id = $1"
        ),
        " UNION ALL ",
        attestations!(
            "FROM vo_head h \
             JOIN vo_attestation t ON t.tier = h.tier AND t.vo_id = h.vo_id \
             JOIN version v ON v.tier = t.tier AND v.vo_id = t.vo_id \
                 AND v.sys_version = t.sys_version WHERE h.ehr_id = $1"
        )
    )
);

/// The commits of the EHR `$1` that wrote or attested the document `$4`, whole:
/// in the hot tier by the contribution, in the cold one from the archived heads.
const OF_DOCUMENT: &str = by_commit!(
    "WITH own AS MATERIALIZED ( \
         SELECT v.contribution_id AS id FROM vo_head h \
         JOIN version v ON v.tier = h.tier AND v.vo_id = h.vo_id WHERE h.vo_id = $4 \
         UNION \
         SELECT t.contribution_id FROM vo_head h \
         JOIN vo_attestation t ON t.tier = h.tier AND t.vo_id = h.vo_id WHERE h.vo_id = $4) ",
    concat!(
        versions!(
            "FROM own JOIN version v ON v.tier = 'hot' AND v.contribution_id = own.id \
             JOIN commit_audit_facts a ON a.id = v.commit_audit_id WHERE v.ehr_id = $1"
        ),
        " UNION ALL ",
        versions!(
            "FROM vo_head h JOIN version v ON v.tier = 'cold' AND v.vo_id = h.vo_id \
             JOIN own ON own.id = v.contribution_id \
             JOIN commit_audit_facts a ON a.id = v.commit_audit_id \
             WHERE h.ehr_id = $1 AND h.tier = 'cold'"
        ),
        " UNION ALL ",
        attestations!(
            "FROM own JOIN vo_attestation t ON t.tier = 'hot' AND t.contribution_id = own.id \
             JOIN version v ON v.tier = 'hot' AND v.vo_id = t.vo_id \
                 AND v.sys_version = t.sys_version WHERE v.ehr_id = $1"
        ),
        " UNION ALL ",
        attestations!(
            "FROM vo_head h JOIN vo_attestation t ON t.tier = 'cold' AND t.vo_id = h.vo_id \
             JOIN own ON own.id = t.contribution_id \
             JOIN version v ON v.tier = 'cold' AND v.vo_id = t.vo_id \
                 AND v.sys_version = t.sys_version \
             WHERE h.ehr_id = $1 AND h.tier = 'cold'"
        )
    )
);

/// The commits of `ehr_id` that `shown` names, oldest first. An event names what
/// its commit wrote, a document that stays hidden left out: its versions, then
/// the attestations it added.
async fn commits(
    conn: &mut PgConnection,
    ehr_id: EhrId,
    shown: &Shown,
) -> Result<Vec<Commit>, StorageError> {
    let statement = sqlx::query_as(if shown.document.is_some() {
        OF_DOCUMENT
    } else {
        OF_EHR
    })
    .bind(ehr_id)
    .bind(&shown.hidden)
    .bind(change_type::ATTESTATION);
    let rows: Vec<EntryRow> = match shown.document {
        Some(document) => statement.bind(document),
        None => statement,
    }
    .fetch_all(&mut *conn)
    .await?;
    let mut commits: Vec<Commit> = Vec::new();
    for row in rows {
        match commits
            .last_mut()
            .filter(|last| last.id == row.contribution_id)
        {
            Some(last) => last.entries.push(row),
            None => commits.push(Commit {
                id: row.contribution_id,
                committed_at: row.committed_at.to_jiff(),
                entries: vec![row],
            }),
        }
    }
    Ok(commits)
}

/// The events earlier lifts wrote before they were cut off, while the EHR was
/// hidden as it is since `since`, each as its contribution and the digest of its
/// envelope.
///
/// One written before that was served, and a reader that holds it may have been
/// refused its content since (#8517).
///
/// Only one that every reader still has before it, or has recorded as withheld,
/// counts, so the rows past the furthest reader and those recorded as withheld
/// are read, each by its key. The first event of a commit never counts, since a
/// reader can have read it before the mark.
async fn held(
    conn: &mut PgConnection,
    ehr_id: EhrId,
    since: Option<jiff::Timestamp>,
) -> Result<Held, StorageError> {
    let rows: Vec<(Uuid, i64)> = sqlx::query_as(
        "WITH read AS (SELECT COALESCE(max(last_seq), 0) AS through FROM event_outbox_reader), \
         kept AS ( \
             SELECT o.* FROM event_outbox o WHERE o.seq > (SELECT through FROM read) \
             UNION ALL \
             SELECT o.* FROM event_outbox o \
              WHERE o.seq = ANY(ARRAY(SELECT p.seq FROM event_outbox_withheld p WHERE p.ehr_id = $1)) \
                AND o.seq <= (SELECT through FROM read)) \
         SELECT o.contribution_id, hashtextextended(o.envelope::text, 0) \
         FROM kept o \
         WHERE o.ehr_id = $1 AND o.reader IS NULL AND o.contribution_id IS NOT NULL \
           AND o.committed_at > $2::timestamptz \
           AND o.committed_at > (o.envelope ->> 'committed_at')::timestamptz \
           AND NOT EXISTS (SELECT 1 FROM event_outbox_reader r \
                 WHERE r.last_seq >= o.seq AND NOT EXISTS ( \
                     SELECT 1 FROM event_outbox_withheld w \
                     WHERE w.reader = r.reader AND w.seq = o.seq))",
    )
    .bind(ehr_id)
    .bind(since.map(|since| since.to_string()))
    .fetch_all(&mut *conn)
    .await?;
    let mut held = Held::new();
    for (contribution, digest) in rows {
        held.entry(contribution).or_default().push(digest);
    }
    Ok(held)
}

/// Writes the events of `commits` for every reader, but for those `held`, and
/// returns how many.
///
/// What was recorded as withheld of a commit goes with its new event, so a
/// reader is served one for the two.
async fn write(
    conn: &mut PgConnection,
    ehr_id: EhrId,
    commits: &[Commit],
    held: &Held,
) -> Result<u64, StorageError> {
    let (known, digests): (Vec<Uuid>, Vec<i64>) = commits
        .iter()
        .filter_map(|commit| held.get(&commit.id).map(|digests| (commit.id, digests)))
        .flat_map(|(id, digests)| digests.iter().map(move |digest| (id, *digest)))
        .unzip();
    let (ids, envelopes): (Vec<Uuid>, Vec<Json<Value>>) = commits
        .iter()
        .map(|commit| {
            let entries: Vec<Value> = commit.entries.iter().map(EntryRow::entry).collect();
            let envelope = outbox_envelope(commit.id, Some(ehr_id), commit.committed_at, &entries);
            (commit.id, Json(envelope))
        })
        .unzip();
    // The retention of a row counts from now, as of one written again for one reader. The
    // CONTRIBUTIONs are held, so one that an erasure deletes meanwhile gets no event and an
    // erasure that comes later finds those written here (#8785).
    let written = sqlx::query(
        "WITH gate AS (SELECT pg_advisory_xact_lock_shared( \
             hashtext(current_schema() || '.event_outbox'), 0)), \
         fresh AS MATERIALIZED ( \
             SELECT c.id, c.envelope, c.n \
             FROM unnest($2::uuid[], $3::jsonb[]) WITH ORDINALITY c (id, envelope, n) \
             JOIN contribution k ON k.id = c.id \
             WHERE (c.id, hashtextextended(c.envelope::text, 0)) NOT IN ( \
                 SELECT h.id, h.digest FROM unnest($4::uuid[], $5::bigint[]) h (id, digest)) \
             FOR KEY SHARE OF k), \
         replaced AS ( \
             DELETE FROM event_outbox_withheld \
             WHERE ehr_id = $1 AND contribution_id IN (SELECT id FROM fresh)) \
         INSERT INTO event_outbox (contribution_id, ehr_id, envelope, committed_at) \
         SELECT f.id, $1, f.envelope, now() FROM gate CROSS JOIN fresh f ORDER BY f.n",
    )
    .bind(ehr_id)
    .bind(&ids)
    .bind(&envelopes)
    .bind(&known)
    .bind(&digests)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    Ok(written)
}

/// Writes the commits of the one document `shown` names again for every reader,
/// inside `tx`, the transaction that has lifted its restriction.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn write_with_the_lift(
    tx: &mut PgConnection,
    ehr_id: EhrId,
    shown: &Shown,
) -> Result<(), StorageError> {
    let commits = commits(tx, ehr_id, shown).await?;
    let written = write(tx, ehr_id, &commits, &Held::new()).await?;
    log(written);
    Ok(())
}

/// Logs that `written` commits are in the feed again.
fn log(written: u64) {
    tracing::info!(
        written,
        "the commits a legal mark hid are written to the change feed again"
    );
}

impl FerroEhrService {
    /// Writes the commits of `ehr_id` that `shown` names again for every reader,
    /// [`STEP`] commits to a transaction, while the mark of the EHR stands. What
    /// a lift that was cut off wrote already is not written a second time.
    ///
    /// # Errors
    /// A database failure; the steps before it stay written.
    pub(crate) async fn write_before_the_lift(
        &self,
        ehr_id: EhrId,
        shown: &Shown,
    ) -> Result<(), ServiceError> {
        let mut conn = acquire(&self.pool).await?;
        let held = held(&mut conn, ehr_id, shown.since)
            .await
            .map_err(ServiceError::Storage)?;
        let commits = commits(&mut conn, ehr_id, shown)
            .await
            .map_err(ServiceError::Storage)?;
        drop(conn);
        let mut written = 0_u64;
        for step in commits.chunks(STEP) {
            let mut conn = acquire(&self.pool).await?;
            written = written.saturating_add(
                write(&mut conn, ehr_id, step, &held)
                    .await
                    .map_err(ServiceError::Storage)?,
            );
        }
        log(written);
        Ok(())
    }
}

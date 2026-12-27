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
//! They are written while the mark still stands, a step at a time and each
//! step in a transaction of its own, so a commit or a read of the feed waits
//! for one step at most. The feed serves no event of a marked EHR, and a lift
//! that fails midway leaves the mark, so repeating it writes them all.
//! No openEHR spec governs eventing: our own design.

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
    /// The documents a restriction of their own still hides.
    hidden: Vec<Uuid>,
}

/// One version, or one attestation of a version, as an event names it.
#[derive(sqlx::FromRow)]
struct EntryRow {
    contribution_id: Uuid,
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
    let marks: Option<(bool, bool)> = sqlx::query_as(
        "SELECT restricted_at IS NOT NULL, \
             research_objected_at IS NOT NULL AND research_objection_ground IS NULL \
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
    let document = match (mark, marks) {
        (Mark::Restriction(None), Some((true, false)))
        | (Mark::ResearchObjection, Some((false, true))) => None,
        (Mark::Restriction(Some(vo_id)), Some((false, false))) if hidden.contains(&vo_id.0) => {
            hidden.retain(|held| *held != vo_id.0);
            Some(vo_id)
        }
        _ => return Ok(None),
    };
    Ok(Some(Shown { document, hidden }))
}

impl FerroEhrService {
    /// Writes the commits of `ehr_id` that `shown` names again for every
    /// reader, oldest first, [`STEP`] commits to a transaction.
    ///
    /// An event names what its commit wrote, a document that stays hidden left
    /// out. What was recorded as withheld of such a commit goes, so a reader
    /// is served one event for the two.
    ///
    /// # Errors
    /// A database failure; the steps before it stay written.
    pub(crate) async fn write_again(
        &self,
        ehr_id: EhrId,
        shown: &Shown,
    ) -> Result<(), ServiceError> {
        let commits: Vec<(Uuid, jiff_sqlx::Timestamp)> = sqlx::query_as(
            "SELECT c.id, a.time_committed \
             FROM contribution c JOIN commit_audit_facts a ON a.id = c.commit_audit_id \
             WHERE c.ehr_id = $1 AND ($2::uuid IS NULL OR c.id IN ( \
                 SELECT contribution_id FROM version WHERE vo_id = $2 \
                 UNION ALL SELECT contribution_id FROM vo_attestation WHERE vo_id = $2)) \
             ORDER BY a.time_committed, c.id",
        )
        .bind(ehr_id)
        .bind(shown.document)
        .fetch_all(&mut *acquire(&self.pool).await?)
        .await?;
        let mut attested = self.attested(ehr_id, &shown.hidden).await?;
        let mut written = 0_u64;
        for step in commits.chunks(STEP) {
            written = written.saturating_add(
                self.write_step(ehr_id, step, &shown.hidden, &mut attested)
                    .await?,
            );
        }
        tracing::info!(
            written,
            "the commits a legal mark hid are written to the change feed again"
        );
        Ok(())
    }

    /// The entries of the attestations added to a version of `ehr_id` after
    /// its commit, by the contribution that added them; one signed with its
    /// version has no entry of its own, as in the first event.
    async fn attested(
        &self,
        ehr_id: EhrId,
        hidden: &[Uuid],
    ) -> Result<BTreeMap<Uuid, Vec<Value>>, ServiceError> {
        let rows: Vec<EntryRow> = sqlx::query_as(
            "SELECT t.contribution_id, v.vo_id, v.kind, v.sys_version, v.trunk_version, \
                 v.branch_number, v.branch_version, $3::text AS change_type, \
                 NULL::text AS template_id \
             FROM version v JOIN vo_attestation t \
                 ON t.tier = v.tier AND t.vo_id = v.vo_id AND t.sys_version = v.sys_version \
             WHERE v.ehr_id = $1 AND v.vo_id <> ALL($2) AND NOT t.at_committal \
             ORDER BY t.time_committed, t.id",
        )
        .bind(ehr_id)
        .bind(hidden)
        .bind(change_type::ATTESTATION)
        .fetch_all(&mut *acquire(&self.pool).await?)
        .await?;
        let mut entries: BTreeMap<Uuid, Vec<Value>> = BTreeMap::new();
        for row in rows {
            entries
                .entry(row.contribution_id)
                .or_default()
                .push(row.entry());
        }
        Ok(entries)
    }

    /// Writes one step of `commits`, each with its versions and then its
    /// entries of `attested`; a commit with neither gets no event. Returns how
    /// many it wrote.
    async fn write_step(
        &self,
        ehr_id: EhrId,
        commits: &[(Uuid, jiff_sqlx::Timestamp)],
        hidden: &[Uuid],
        attested: &mut BTreeMap<Uuid, Vec<Value>>,
    ) -> Result<u64, ServiceError> {
        let ids: Vec<Uuid> = commits.iter().map(|(id, _)| *id).collect();
        let mut conn = acquire(&self.pool).await?;
        let rows: Vec<EntryRow> = sqlx::query_as(
            "SELECT v.contribution_id, v.vo_id, v.kind, v.sys_version, v.trunk_version, \
                 v.branch_number, v.branch_version, a.change_type, v.template_id \
             FROM version v JOIN commit_audit_facts a ON a.id = v.commit_audit_id \
             WHERE v.ehr_id = $1 AND v.contribution_id = ANY($2) AND v.vo_id <> ALL($3) \
             ORDER BY v.vo_id, v.sys_version",
        )
        .bind(ehr_id)
        .bind(&ids)
        .bind(hidden)
        .fetch_all(&mut *conn)
        .await?;
        let mut entries: BTreeMap<Uuid, Vec<Value>> = BTreeMap::new();
        for row in rows {
            entries
                .entry(row.contribution_id)
                .or_default()
                .push(row.entry());
        }
        let (ids, envelopes): (Vec<Uuid>, Vec<Json<Value>>) = commits
            .iter()
            .filter_map(|(id, committed_at)| {
                let mut named = entries.remove(id).unwrap_or_default();
                named.extend(attested.remove(id).unwrap_or_default());
                (!named.is_empty()).then(|| {
                    let at = committed_at.to_jiff();
                    (*id, Json(outbox_envelope(*id, Some(ehr_id), at, &named)))
                })
            })
            .unzip();
        // The retention of a row counts from now, as of one written again for one reader.
        let written = sqlx::query(
            "WITH gate AS (SELECT pg_advisory_xact_lock_shared( \
                 hashtext(current_schema() || '.event_outbox'), 0)), \
             replaced AS ( \
                 DELETE FROM event_outbox_withheld \
                 WHERE ehr_id = $1 AND contribution_id = ANY($2)) \
             INSERT INTO event_outbox (contribution_id, ehr_id, envelope, committed_at) \
             SELECT c.id, $1, c.envelope, now() \
             FROM gate CROSS JOIN unnest($2::uuid[], $3::jsonb[]) \
                 WITH ORDINALITY c (id, envelope, n) \
             ORDER BY c.n",
        )
        .bind(ehr_id)
        .bind(&ids)
        .bind(&envelopes)
        .execute(&mut *conn)
        .await?
        .rows_affected();
        Ok(written)
    }
}

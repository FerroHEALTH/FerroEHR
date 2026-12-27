// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The commits of an EHR a reader missed because it caught up outside the
//! feed while the EHR carried a legal mark (#8432).
//!
//! A reader that starts, or that lost rows to the prune, reads the record
//! itself and then acknowledges. That read shows nothing of an EHR under a
//! restriction (GDPR Art. 18) or a research objection (Art. 21(6)), and the
//! feed holds no event of it to record as withheld. So the lift of a mark
//! writes the commits of the EHR again for each reader that caught up while
//! the mark stood. Before the lift nothing tells of the EHR. No openEHR spec
//! governs eventing: our own design.

use std::collections::BTreeMap;

use serde_json::Value;
use sqlx::PgConnection;
use sqlx::types::Json;
use uuid::Uuid;

use crate::ids::EhrId;
use crate::storage::error::StorageError;
use crate::storage::version_repo::commit::{outbox_envelope, outbox_version};
use crate::versioning::object_version_id::TreeId;

/// A legal mark of a whole EHR that keeps its events from every reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mark {
    /// The restriction of processing.
    Restriction,
    /// The research objection no ground overrides.
    ResearchObjection,
}

/// One version as an event names it.
#[derive(sqlx::FromRow)]
struct VersionRow {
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

impl VersionRow {
    /// The version as the event of its commit names it.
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

/// Writes the commits of `ehr_id` again for each reader that caught up while
/// `mark` stood, inside the transaction that lifts it and before the lift;
/// nothing when the EHR does not carry it.
///
/// A reader that has not finished catching up counts as one that did. While
/// the other mark stands too, a reader that caught up under both is left to
/// the lift of that one, so each is told once. An event the feed still holds
/// for the reader, or has recorded as withheld from it, is not written.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn write_missed(
    tx: &mut PgConnection,
    ehr_id: EhrId,
    mark: Mark,
) -> Result<(), StorageError> {
    let readers: Vec<(String, i64)> = sqlx::query_as(
        "WITH marks AS MATERIALIZED ( \
             SELECT restricted_at AS restricted, \
                 CASE WHEN research_objection_ground IS NULL THEN research_objected_at END \
                     AS objected \
             FROM ehr WHERE id = $1 FOR UPDATE), \
         mark AS ( \
             SELECT CASE WHEN $2 THEN restricted ELSE objected END AS since, \
                 CASE WHEN $2 THEN objected ELSE restricted END AS other FROM marks) \
         SELECT r.reader, CASE WHEN r.last_seq < h.pruned_through THEN h.pruned_through \
             ELSE r.caught_up_seq END \
         FROM mark m CROSS JOIN event_outbox_horizon h CROSS JOIN event_outbox_reader r \
         WHERE m.since IS NOT NULL AND ( \
             (r.caught_up_at >= m.since AND (m.other IS NULL OR r.caught_up_at < m.other)) \
             OR (m.other IS NULL AND r.active \
                 AND (r.caught_up_at IS NULL OR r.last_seq < h.pruned_through))) \
         ORDER BY r.reader",
    )
    .bind(ehr_id)
    .bind(mark == Mark::Restriction)
    .fetch_all(&mut *tx)
    .await?;
    if readers.is_empty() {
        return Ok(());
    }
    let rows: Vec<VersionRow> = sqlx::query_as(
        "SELECT v.contribution_id, v.committed_at, v.vo_id, v.kind, v.sys_version, \
             v.trunk_version, v.branch_number, v.branch_version, a.change_type, v.template_id \
         FROM version v JOIN commit_audit_facts a ON a.id = v.commit_audit_id \
         WHERE v.ehr_id = $1 ORDER BY v.vo_id, v.sys_version",
    )
    .bind(ehr_id)
    .fetch_all(&mut *tx)
    .await?;
    let mut commits: BTreeMap<(jiff::Timestamp, Uuid), Vec<Value>> = BTreeMap::new();
    for row in rows {
        commits
            .entry((row.committed_at.to_jiff(), row.contribution_id))
            .or_default()
            .push(row.entry());
    }
    let (ids, envelopes): (Vec<Uuid>, Vec<Json<Value>>) = commits
        .into_iter()
        .map(|((committed_at, id), versions)| {
            let envelope = outbox_envelope(id, Some(ehr_id), committed_at, &versions);
            (id, Json(envelope))
        })
        .unzip();
    let (names, from): (Vec<String>, Vec<i64>) = readers.into_iter().unzip();
    let written = sqlx::query(
        "WITH gate AS (SELECT pg_advisory_xact_lock_shared( \
             hashtext(current_schema() || '.event_outbox'), 0)) \
         INSERT INTO event_outbox (contribution_id, ehr_id, envelope, committed_at, reader) \
         SELECT c.id, $1, c.envelope, now(), r.reader \
         FROM gate CROSS JOIN unnest($2::uuid[], $3::jsonb[]) WITH ORDINALITY c (id, envelope, n) \
             CROSS JOIN unnest($4::text[], $5::bigint[]) r (reader, seq) \
         WHERE NOT EXISTS (SELECT 1 FROM event_outbox o \
                 WHERE o.ehr_id = $1 AND o.contribution_id = c.id AND o.seq > r.seq \
                   AND (o.reader IS NULL OR o.reader = r.reader)) \
           AND NOT EXISTS (SELECT 1 FROM event_outbox_withheld w \
                 WHERE w.ehr_id = $1 AND w.contribution_id = c.id AND w.reader = r.reader) \
         ORDER BY r.reader, c.n",
    )
    .bind(ehr_id)
    .bind(&ids)
    .bind(&envelopes)
    .bind(&names)
    .bind(&from)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    tracing::info!(
        written,
        readers = names.len(),
        "the commits of an EHR whose mark is lifted are written again for the readers that \
         caught up while it stood"
    );
    Ok(())
}

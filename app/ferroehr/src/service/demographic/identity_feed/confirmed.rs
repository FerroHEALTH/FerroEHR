// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The confirmation of merges that stand although no administrator was asked (#8869).
//!
//! It moves nothing and asks the Registry nothing: a `PERSON` of a confirmed merge can be given
//! a sign-in or a representative again. One merge is confirmed as it was shown, or every one
//! applied until a moment, which a hospital does that checked them in its own index. No
//! specification governs it: our own design (PMIR 1.6.0 §2:3.93.4.1.3).

use serde::Serialize;
use sqlx::PgConnection;
use uuid::Uuid;

use super::apply::APPLY_LOCK;
use super::body::SubjectRef;
use super::merged::Standing;
use super::operator::operator;
use super::shown::{DIGEST, written};
use super::undone::reasoned;
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;
use crate::system_log::event::EventActionCode;

/// Which merges a confirmation is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    /// The one of this id.
    One(Uuid),
    /// Every one nobody confirmed that was applied until then.
    Until(jiff::Timestamp),
}

/// What a confirmation would be of: ids, and never a number, a pseudonym or a name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToConfirm {
    /// How many merges nobody confirmed.
    pub merges: usize,
    /// What one merge joined, as the list shows it; not filled for every merge until a moment.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub standing: Vec<Standing>,
    /// What a confirmation does.
    pub after_approval: &'static str,
    /// The digest over them, which the confirmation gives back.
    pub digest: String,
}

/// What became of a confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// It holds.
    Confirmed(Confirmed),
    /// Nothing is confirmed: the merges are no longer those that were shown.
    Changed(ToConfirm),
}

/// What a confirmation did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Confirmed {
    /// How many merges it confirmed.
    pub confirmed: usize,
    /// Who confirmed them.
    pub approved_by: String,
}

/// The operation of a confirmation.
const CONFIRM: &str = "admin_pmir_merge_confirm";

/// What a confirmation does, for whoever reads it before.
const AFTER: &str = "Nothing is moved. Whoever reaches a survivor's PERSON reads the records of \
                     both patients, as since the merge, and the PERSON can be given a sign-in or \
                     a representative again. Approve only what was checked.";

/// A merge nobody confirmed, with all of it that the digest is over.
#[derive(Serialize, sqlx::FromRow)]
struct Row {
    id: Uuid,
    seal: Uuid,
    merged_pix: String,
    survivor_pix: String,
    merged_person: Option<Uuid>,
    survivor_person: Option<Uuid>,
    subjects: sqlx::types::Json<Vec<SubjectRef>>,
}

/// The merges of `which` that stand and nobody confirmed, by id.
async fn rows(conn: &mut PgConnection, which: Which) -> Result<Vec<Row>, StorageError> {
    let (one, until) = match which {
        Which::One(id) => (Some(id), None),
        Which::Until(moment) => (None, Some(jiff_sqlx::Timestamp::from(moment))),
    };
    Ok(sqlx::query_as(
        "SELECT id, seal, merged_pix, survivor_pix, merged_person, survivor_person, subjects \
           FROM pmir_merge WHERE reverted_by IS NULL AND confirmed_by IS NULL \
            AND ($1::uuid IS NULL OR id = $1) \
            AND ($2::timestamptz IS NULL OR applied_at <= $2) ORDER BY id",
    )
    .bind(one)
    .bind(until)
    .fetch_all(&mut *conn)
    .await?)
}

/// The digest over `rows`, keyed with the seal of each; that of one merge is also over whoever
/// reaches the two `PERSON`s.
async fn digest(
    conn: &mut PgConnection,
    which: Which,
    rows: &[Row],
) -> Result<String, ServiceError> {
    let reached = match which {
        Which::One(_) => {
            let persons: Vec<Uuid> = rows
                .iter()
                .flat_map(|row| [row.merged_person, row.survivor_person])
                .flatten()
                .collect();
            written(conn, &persons).await?
        }
        Which::Until(_) => Vec::new(),
    };
    let content = serde_json::to_string(&(rows, reached))
        .map_err(|error| ServiceError::internal("writing the merges to confirm", error))?;
    Ok(crate::digest::sha256_hex(&content)
        .chars()
        .take(DIGEST)
        .collect())
}

impl FerroEhrService {
    /// The merges of `which` nobody confirmed, for the administrator who looks at them.
    ///
    /// # Errors
    /// [`ServiceError::NotFound`] when no merge stands as the id, [`ServiceError::Conflict`]
    /// naming who confirmed it, and [`ServiceError`] when a store or the audit trail refuses.
    pub async fn pmir_to_confirm(&self, which: Which) -> Result<ToConfirm, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        let found = rows(&mut conn, which).await?;
        if let (Which::One(id), []) = (which, found.as_slice()) {
            return Err(self.pmir_not_open(&mut conn, id).await?);
        }
        let digest = digest(&mut conn, which, &found).await?;
        drop(conn);
        let standing = match which {
            Which::One(id) => self.pmir_standing_merges(Some(id)).await?,
            Which::Until(_) => Vec::new(),
        };
        Ok(ToConfirm {
            merges: found.len(),
            standing,
            after_approval: AFTER,
            digest,
        })
    }

    /// Why the merge `id` cannot be confirmed: another administrator did, or none stands so.
    async fn pmir_not_open(
        &self,
        conn: &mut PgConnection,
        id: Uuid,
    ) -> Result<ServiceError, ServiceError> {
        let confirmed: Option<(String, jiff_sqlx::Timestamp)> = sqlx::query_as(
            "SELECT confirmed_by, confirmed_at FROM pmir_merge \
             WHERE id = $1 AND reverted_by IS NULL AND confirmed_by IS NOT NULL",
        )
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(StorageError::from)?;
        Ok(match confirmed {
            Some((by, at)) => ServiceError::conflict(format!(
                "the merge {id} is confirmed already, by {by} at {}",
                at.to_jiff()
            )),
            None => ServiceError::not_found(
                Missing::VersionedObject,
                format!(
                    "nothing of the patient identity feed waits as {id}, and no merge stands so"
                ),
            ),
        })
    }

    /// Confirms the merges of `which` in the name of the request's operator, as they were shown
    /// with `digest`, each with who, when and `reason` and an access record of its own, in one
    /// transaction.
    ///
    /// # Errors
    /// Those of [`Self::pmir_to_confirm`], and [`ServiceError::BadRequest`] for a reason that is
    /// none and outside a request naming its operator.
    pub async fn pmir_confirm(
        &self,
        which: Which,
        digest_shown: &str,
        reason: &str,
    ) -> Result<Outcome, ServiceError> {
        let operator = operator()?;
        let reason = reasoned(reason)?;
        let mut conn = self.recorded_conn(&self.demographic_pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(APPLY_LOCK)
            .execute(&mut *tx)
            .await
            .map_err(StorageError::from)?;
        let found = rows(&mut tx, which).await?;
        if let (Which::One(id), []) = (which, found.as_slice()) {
            return Err(self.pmir_not_open(&mut tx, id).await?);
        }
        if digest(&mut tx, which, &found).await? != digest_shown {
            tx.rollback().await.map_err(StorageError::from)?;
            drop(conn);
            return Ok(Outcome::Changed(self.pmir_to_confirm(which).await?));
        }
        let ids: Vec<Uuid> = found.iter().map(|row| row.id).collect();
        sqlx::query(
            "UPDATE pmir_merge SET confirmed_by = $2, confirmed_at = now(), confirm_reason = $3 \
             WHERE id = ANY ($1) AND reverted_by IS NULL AND confirmed_by IS NULL",
        )
        .bind(&ids)
        .bind(&operator)
        .bind(reason)
        .execute(&mut *tx)
        .await
        .map_err(StorageError::from)?;
        let records = ids
            .iter()
            .map(|id| {
                self.party_record(
                    EventActionCode::Update,
                    format!("{}:{id}", super::merged::MERGE),
                    Some(CONFIRM),
                )
            })
            .collect();
        self.commit_act_recorded(tx, records).await?;
        drop(conn);
        tracing::info!(
            merges = ids.len(),
            operator,
            "merges of the patient identity feed are confirmed"
        );
        self.pmir_waiting_count().await?;
        Ok(Outcome::Confirmed(Confirmed {
            confirmed: ids.len(),
            approved_by: operator,
        }))
    }
}

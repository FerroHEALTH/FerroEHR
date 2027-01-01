// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What persons decided on a record two patients can be of, and who they are (#8847).
//!
//! An answer and the end of a doubt are rows of the party store, which are only ever added.
//! A move and its way back are the rows of the move itself, in the clinical store and in its
//! transaction. No openEHR spec governs it: our own design.

use serde::Serialize;
use sqlx::PgConnection;
use uuid::Uuid;

use super::super::operator::operator;
use super::super::undone::{VERSIONS, reasoned};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;
use crate::storage::record_doubt::{Sorted, moves_of};

/// The most characters the name and role of whoever decided can have.
const DECIDER_LIMIT: usize = 200;

/// What was decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    /// A document went to the patient it is about.
    Move,
    /// A moved document came back.
    Back,
    /// The record is of the patient named.
    Answer,
    /// Nobody can tell whose the record is.
    Nobody,
    /// The answer given here before does not hold.
    Withdraw,
    /// No document stands in the record any more.
    Empty,
    /// A document that came back with a restore belongs there.
    Dismiss,
}

impl Decision {
    /// The word it is stored with.
    const fn code(self) -> &'static str {
        match self {
            Self::Move => "move",
            Self::Back => "back",
            Self::Answer => "answer",
            Self::Nobody => "nobody",
            Self::Withdraw => "withdraw",
            Self::Empty => "empty",
            Self::Dismiss => "dismiss",
        }
    }

    fn read(code: &str) -> Result<Self, ServiceError> {
        match code {
            "answer" => Ok(Self::Answer),
            "nobody" => Ok(Self::Nobody),
            "withdraw" => Ok(Self::Withdraw),
            "empty" => Ok(Self::Empty),
            _ => Err(ServiceError::exception(
                "a decision on a record in doubt has a word this release does not know".to_owned(),
            )),
        }
    }
}

/// A decision on a record two patients can be of.
///
/// An erasure of a patient takes the reason out of it and whatever names them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Taken {
    /// What was decided.
    pub decision: Decision,
    /// Who decided it, by name and role.
    pub decided_by: String,
    /// Why.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    /// The operator who carried it out.
    pub operator: String,
    /// When.
    pub at: jiff::Timestamp,
    /// The Registry's `Patient.id` an answer names.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patient: Option<String>,
    /// The document moved, or the one it came back as.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object_id: Option<String>,
    /// The record it went to or came from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other_ehr_id: Option<EhrId>,
}

impl From<Sorted> for Taken {
    fn from(sorted: Sorted) -> Self {
        Self {
            decision: if sorted.back {
                Decision::Back
            } else {
                Decision::Move
            },
            decided_by: sorted.said_by,
            reason: sorted.reason,
            operator: sorted.operator,
            at: sorted.at.to_jiff(),
            patient: None,
            object_id: sorted.object,
            other_ehr_id: sorted.other,
        }
    }
}

/// Who decides something, and why.
pub(super) struct Said {
    /// The operator who carries it out.
    pub(super) operator: String,
    /// Who decided it, by name and role.
    pub(super) decided_by: String,
    pub(super) reason: String,
}

impl Said {
    /// What the running operator carries out because `decided_by` said so for `reason`.
    ///
    /// # Errors
    /// [`ServiceError::BadRequest`] when either is empty or too long, or outside a request
    /// naming its operator.
    pub(super) fn by((decided_by, reason): (&str, &str)) -> Result<Self, ServiceError> {
        let operator = operator()?;
        let reason = reasoned(reason)?;
        let decided_by = decided_by.trim();
        if decided_by.is_empty() || decided_by.chars().count() > DECIDER_LIMIT {
            return Err(ServiceError::precondition(format!(
                "name in `decided_by` who said whose the documents are, by name and role, in 1 to \
                 {DECIDER_LIMIT} characters"
            )));
        }
        Ok(Self {
            operator,
            decided_by: decided_by.to_owned(),
            reason: reason.to_owned(),
        })
    }

    /// What the audit of a move says of it.
    pub(super) fn audited(&self) -> String {
        format!("Decided by {}. {}", self.decided_by, self.reason)
    }

    /// Keeps on `tx` that `decision` was taken on `question`, for an answer with the
    /// `patient` it names.
    ///
    /// # Errors
    /// [`StorageError::Database`] on a driver failure.
    pub(super) async fn keep(
        &self,
        tx: &mut PgConnection,
        question: Uuid,
        (decision, patient): (Decision, Option<&str>),
    ) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO pmir_question_decision \
               (id, question, decision, patient, decided_by, reason, operator) \
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(Uuid::now_v7())
        .bind(question)
        .bind(decision.code())
        .bind(patient)
        .bind(&self.decided_by)
        .bind(&self.reason)
        .bind(&self.operator)
        .execute(&mut *tx)
        .await?;
        Ok(())
    }
}

/// A row of `pmir_question_decision`: the decision, the patient, who, why, the operator and
/// when.
type Kept = (
    String,
    Option<String>,
    String,
    String,
    String,
    jiff_sqlx::Timestamp,
);

impl FerroEhrService {
    /// What was decided on `question` about the record `ehr_id`, the newest first, and
    /// whether there are more moves than are named.
    ///
    /// # Errors
    /// [`ServiceError`] when a store does not answer.
    pub(super) async fn decisions_on(
        &self,
        question: Uuid,
        ehr_id: EhrId,
    ) -> Result<(Vec<Taken>, bool), ServiceError> {
        let kept: Vec<Kept> = {
            let mut conn = acquire(&self.demographic_pool).await?;
            sqlx::query_as(
                "SELECT decision, patient, decided_by, reason, operator, decided_at \
                   FROM pmir_question_decision WHERE question = $1 ORDER BY id",
            )
            .bind(question)
            .fetch_all(&mut *conn)
            .await
            .map_err(StorageError::from)?
        };
        let mut taken = Vec::with_capacity(kept.len());
        for (decision, patient, decided_by, reason, operator, at) in kept {
            taken.push(Taken {
                decision: Decision::read(&decision)?,
                decided_by,
                reason,
                operator,
                at: at.to_jiff(),
                patient,
                object_id: None,
                other_ehr_id: None,
            });
        }
        let most = usize::try_from(VERSIONS).unwrap_or(usize::MAX);
        let moves = moves_of(&self.pool, (question, ehr_id), VERSIONS.saturating_add(1)).await?;
        let truncated = moves.len() > most;
        taken.extend(moves.into_iter().take(most).map(Taken::from));
        taken.sort_by_key(|one| std::cmp::Reverse(one.at));
        Ok((taken, truncated))
    }
}

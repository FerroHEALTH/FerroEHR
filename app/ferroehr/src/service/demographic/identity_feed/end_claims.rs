// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An operator ends what patients wait for whom the Registry has not in use (#8879).
//!
//! The Registry is asked about each patient the message `unanswered` names at that moment, and
//! a claim ends only when it answers that it has the patient not in use. Each other answer, and
//! none, keeps the claim. What would end is shown first with a digest, and ends only as it was
//! shown. No specification governs it: our own design (PDQm 3.2.0 §2:3.78.4.3.3).

use std::collections::BTreeMap;

use serde::Serialize;
use sqlx::PgConnection;
use uuid::Uuid;

use super::ChangeKind;
use super::apply::APPLY_LOCK;
use super::number::IN_A_ROW;
use super::operator::{Decision, OBJECT, SETTLE, Settled, close, operator, to_settle};
use super::read_back::{RECEIPT_LOCK, ReadBackError, newest_received};
use super::receive::Answer;
use super::shown::DIGEST;
use super::subscribe::Subscription;
use super::undone::reasoned;
use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;
use crate::system_log::event::EventActionCode;

/// Why a claim ends or stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Because {
    /// The Registry answers that it has the patient not in use: the claim ends.
    NotInUse,
    /// It has the patient in use.
    InUse,
    /// It says that the patient is merged into another one.
    Merged,
    /// Its answer does not read.
    AnswerUnreadable,
    /// It did not answer.
    RegistrySilent,
    /// A message about the patient came in, or settled the claim, since they were read back.
    StatedSince,
}

/// One claim of a patient the message names, as an operator reads it: never the number itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NamedClaim {
    /// The Registry's `Patient.id` of the patient.
    pub patient: String,
    /// The domain of the number.
    pub domain: String,
    /// Whether the claim ends.
    pub ends: bool,
    /// Why it does, or stays.
    pub because: Because,
}

/// What `end-claims` would do, as the Registry answered just now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToEnd {
    /// The message that names the patients.
    pub message_id: String,
    /// Each claim of theirs, by patient and domain.
    pub claims: Vec<NamedClaim>,
    /// The digest over them, which the settlement gives back.
    pub digest: String,
}

/// What came of ending the claims as they were shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// The message is closed, and the claims that were to end have ended.
    Settled(Settled),
    /// It is not what was shown: nothing is written, and this is how it stands.
    Changed(ToEnd),
}

/// What the Registry answered about the patients a message names.
struct Heard {
    /// The last message received before it was asked.
    newest: Option<i64>,
    /// Its answer for each patient with a claim.
    answers: BTreeMap<String, Because>,
}

/// The claims as they stand, with the digest over them.
struct Found {
    /// The rows that end.
    ending: Vec<Uuid>,
    /// What is shown of all of them.
    shown: ToEnd,
}

impl FerroEhrService {
    /// What `end-claims` would do for the refused message `message_id`, as `registry` answers
    /// about each patient it names.
    ///
    /// # Errors
    /// [`ServiceError::NotFound`] for no such message, [`ServiceError::Conflict`] for one that
    /// is not refused or does not name who reading back found no answer for, and
    /// [`ServiceError`] when the store or the audit trail refuses.
    pub async fn pmir_to_end(
        &self,
        message_id: &str,
        registry: &Subscription,
    ) -> Result<ToEnd, ServiceError> {
        let heard = self.ask_named(message_id, registry).await?;
        let mut conn = self.recorded_conn(&self.demographic_pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        let found = found(&mut tx, message_id, &heard).await?;
        tx.rollback().await.map_err(StorageError::from)?;
        drop(conn);
        self.record_party_access(
            EventActionCode::Read,
            format!("{OBJECT}:{message_id}"),
            Some(SETTLE),
        )
        .await?;
        Ok(found.shown)
    }

    /// Closes the refused message `message_id` for `reason` in the name of the request's
    /// operator, and ends the claims of whom `registry` answers that it has them not in use,
    /// when that is what was shown with `digest`.
    ///
    /// # Errors
    /// Those of [`Self::pmir_to_end`], and [`ServiceError::BadRequest`] for a reason that is
    /// none and outside a request naming its operator.
    pub async fn pmir_end_claims(
        &self,
        message_id: &str,
        digest: &str,
        reason: &str,
        registry: &Subscription,
    ) -> Result<Ended, ServiceError> {
        let operator = operator()?;
        let reason = reasoned(reason)?;
        let heard = self.ask_named(message_id, registry).await?;
        let mut conn = self.recorded_conn(&self.demographic_pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        for lock in [RECEIPT_LOCK, APPLY_LOCK] {
            sqlx::query("SELECT pg_advisory_xact_lock($1)")
                .bind(lock)
                .execute(&mut *tx)
                .await
                .map_err(StorageError::from)?;
        }
        names_unanswered(&mut tx, message_id).await?;
        let Found { ending, shown } = found(&mut tx, message_id, &heard).await?;
        if shown.digest != digest {
            return Ok(Ended::Changed(shown));
        }
        let claims_ended = sqlx::query("DELETE FROM pmir_number_claim WHERE id = ANY ($1)")
            .bind(&ending)
            .execute(&mut *tx)
            .await
            .map_err(StorageError::from)?
            .rows_affected();
        close(&mut tx, message_id, Decision::EndClaims, &operator, reason).await?;
        let record = self.party_record(
            EventActionCode::Update,
            format!("{OBJECT}:{message_id}"),
            Some(SETTLE),
        );
        self.commit_act_recorded(tx, vec![record]).await?;
        tracing::info!(
            message_id,
            operator,
            claims_ended,
            kept = shown.claims.len() - ending.len(),
            "the claims of patients the Registry has not in use are ended"
        );
        if claims_ended > 0 {
            self.settle_doubt_after().await;
        }
        Ok(Ended::Settled(Settled {
            message_id: message_id.to_owned(),
            decision: Decision::EndClaims,
            lifted: 0,
            claims_ended,
            claims: shown.claims,
        }))
    }

    /// Asks `registry` about each patient with a claim the message `message_id` names, and holds
    /// no lock meanwhile. After [`IN_A_ROW`] without an answer the others count as not answered.
    async fn ask_named(
        &self,
        message_id: &str,
        registry: &Subscription,
    ) -> Result<Heard, ServiceError> {
        let (newest, patients) = {
            let mut conn = self.recorded_conn(&self.demographic_pool).await?;
            let mut tx = conn.begin().await.map_err(StorageError::from)?;
            // The lock of the receipt comes before the row, as where the claims are ended.
            let newest = newest_received(&mut tx).await?;
            names_unanswered(&mut tx, message_id).await?;
            let patients: Vec<String> = sqlx::query_scalar(
                "SELECT DISTINCT c.pix_id FROM pmir_number_claim c \
                   JOIN pmir_message n ON c.pix_id = ANY (n.identities) \
                  WHERE n.message_id = $1 ORDER BY c.pix_id",
            )
            .bind(message_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(StorageError::from)?;
            tx.rollback().await.map_err(StorageError::from)?;
            (newest, patients)
        };
        let (mut answers, mut silent) = (BTreeMap::new(), 0);
        for patient in patients {
            let because = if silent == IN_A_ROW {
                Because::RegistrySilent
            } else {
                self.in_use(registry, &patient).await?
            };
            if because != Because::RegistrySilent {
                silent = 0;
            } else if silent < IN_A_ROW {
                silent += 1;
            }
            answers.insert(patient, because);
        }
        Ok(Heard { newest, answers })
    }

    /// What `registry` answers about `patient`.
    async fn in_use(
        &self,
        registry: &Subscription,
        patient: &str,
    ) -> Result<Because, ServiceError> {
        Ok(match self.read_patient(registry, patient).await {
            Ok(Answer::NotInUse) => Because::NotInUse,
            Ok(Answer::Stands(own)) if own.kind == ChangeKind::Merge => Because::Merged,
            Ok(Answer::Stands(_)) => Because::InUse,
            Ok(Answer::Unreadable) => Because::AnswerUnreadable,
            Err(ReadBackError::Registry(error)) => {
                tracing::warn!(
                    error = %crate::error::ErrorChain::new(&error),
                    "the Registry did not answer about a patient whose claim an operator would end"
                );
                Because::RegistrySilent
            }
            Err(ReadBackError::Service(error)) => return Err(error),
        })
    }
}

/// Holds that the message `message_id` is refused and names who reading back found no answer
/// for, and holds its row.
///
/// # Errors
/// [`ServiceError::NotFound`] and [`ServiceError::Conflict`] when it is not such a one.
async fn names_unanswered(tx: &mut PgConnection, message_id: &str) -> Result<(), ServiceError> {
    to_settle(tx, message_id, Decision::EndClaims).await?;
    let names: bool = sqlx::query_scalar(
        "SELECT COALESCE(events @> '[{\"kind\": \"unanswered\"}]', false) \
           FROM pmir_message WHERE message_id = $1",
    )
    .bind(message_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(StorageError::from)?;
    if names {
        return Ok(());
    }
    Err(ServiceError::conflict(format!(
        "the message {message_id} does not name the patients reading back found no answer for: \
         only such a one ends what they wait for"
    )))
}

/// The claims of the patients the message `message_id` names, held against what was `heard`.
async fn found(
    tx: &mut PgConnection,
    message_id: &str,
    heard: &Heard,
) -> Result<Found, ServiceError> {
    let rows: Vec<(Uuid, String, String, bool)> = sqlx::query_as(
        "SELECT c.id, c.pix_id, c.issuer, \
                c.reason IS NULL OR EXISTS (SELECT FROM pmir_message m \
                     WHERE m.identities && ARRAY[c.pix_id] \
                       AND (m.state = 'received' OR m.sequence > COALESCE($2, 0))) \
           FROM pmir_number_claim c JOIN pmir_message n ON c.pix_id = ANY (n.identities) \
          WHERE n.message_id = $1 ORDER BY c.pix_id, c.issuer, c.id",
    )
    .bind(message_id)
    .bind(heard.newest)
    .fetch_all(&mut *tx)
    .await
    .map_err(StorageError::from)?;
    let ids: Vec<Uuid> = rows.iter().map(|(id, ..)| *id).collect();
    let claims: Vec<NamedClaim> = rows
        .into_iter()
        .map(|(_, patient, domain, stated_since)| {
            let because = match heard.answers.get(&patient) {
                Some(answer) if !stated_since => *answer,
                _ => Because::StatedSince,
            };
            NamedClaim {
                patient,
                domain,
                ends: because == Because::NotInUse,
                because,
            }
        })
        .collect();
    let content = serde_json::to_string(&(message_id, &ids, &claims))
        .map_err(|error| ServiceError::internal("writing the claims to end", error))?;
    let digest = crate::digest::sha256_hex(&content)
        .chars()
        .take(DIGEST)
        .collect();
    Ok(Found {
        ending: ids
            .into_iter()
            .zip(&claims)
            .filter_map(|(id, claim)| claim.ends.then_some(id))
            .collect(),
        shown: ToEnd {
            message_id: message_id.to_owned(),
            claims,
            digest,
        },
    })
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The end of a claim on a number the Registry states for its patient no more (#8879).
//!
//! A message about the patient ends it ([`super::number`]). When that one is lost, the
//! reading back does: a claim keeps the notice on the record of whoever has the number. It
//! ends only when the Registry answers, has the patient in use and knows the domain, and
//! states the number for them neither itself nor in a search by it. Otherwise it stays with
//! its reason, and the Registry is asked again ever less often. What an operator confirms of
//! a patient the Registry does not have ends it too. No specification governs it: our own
//! design (PMIR 1.6.0 §2:3.93.4.1.3).

use sqlx::PgConnection;

use super::apply::APPLY_LOCK;
use super::number::{self, Held, IN_A_ROW};
use super::plan::Row;
use super::read_back::{OneRead, RECEIPT_LOCK, ReadBackError, newest_received};
use super::receive::Answer;
use super::subscribe::Subscription;
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;

/// What the Registry said of one claim.
enum Said {
    /// It states the number for the patient no more.
    Ended,
    /// It states it for them still.
    Stated,
    /// It did not settle it.
    Open(Held),
}

/// What the Registry said of the claims of one patient.
#[derive(Default)]
pub(super) struct Heard {
    /// The last message received before it was asked.
    newest: Option<i64>,
    /// Each claim, by the domain and the value of its number.
    claims: Vec<(String, String, Said)>,
}

impl FerroEhrService {
    /// Asks `registry` about each claim of `patient`, and holds no lock meanwhile. One it does
    /// not answer for stays open, and the others are asked about.
    ///
    /// # Errors
    /// A [`ReadBackError`] when the store does not answer.
    pub(super) async fn ask_claims(
        &self,
        tx: &mut PgConnection,
        registry: &Subscription,
        patient: &str,
    ) -> Result<Heard, ReadBackError> {
        let numbers: Vec<(String, String)> = sqlx::query_as(
            "SELECT issuer, value FROM pmir_number_claim WHERE pix_id = $1 ORDER BY id",
        )
        .bind(patient)
        .fetch_all(&mut *tx)
        .await?;
        if numbers.is_empty() {
            return Ok(Heard::default());
        }
        let newest = newest_received(tx).await?;
        let own = match self.read_patient(registry, patient).await {
            Ok(Answer::Stands(own)) if own.stands_alone() => Ok(own),
            Ok(Answer::Stands(_) | Answer::NotInUse) => Err(Held::PatientUnknown),
            Ok(Answer::Unreadable) => Err(Held::RegistrySilent),
            Err(ReadBackError::Registry(error)) => {
                silent(&error);
                Err(Held::RegistrySilent)
            }
            Err(error) => return Err(error),
        };
        let mut claims = Vec::with_capacity(numbers.len());
        for (issuer, value) in numbers {
            let row = Row {
                issuer,
                value,
                identifier_type: String::new(),
            };
            let said = match &own {
                Err(held) => Said::Open(*held),
                Ok(own)
                    if own
                        .identifiers
                        .iter()
                        .any(|number| number.system == row.issuer && number.value == row.value) =>
                {
                    Said::Stated
                }
                Ok(_) => self.said_of(registry, &row, patient).await?,
            };
            claims.push((row.issuer, row.value, said));
        }
        Ok(Heard { newest, claims })
    }

    /// What a search at `registry` by the number of `row` says of the claim of `patient` on it.
    async fn said_of(
        &self,
        registry: &Subscription,
        row: &Row,
        patient: &str,
    ) -> Result<Said, ReadBackError> {
        Ok(match self.patients_with(registry, row).await {
            Ok(Some(holding)) if holding.patients.contains(patient) => Said::Stated,
            Ok(Some(holding)) if holding.domain_known => Said::Ended,
            Ok(Some(_)) => Said::Open(Held::DomainUnknown),
            Ok(None) => Said::Open(Held::RegistrySilent),
            Err(ReadBackError::Registry(error)) => {
                silent(&error);
                Said::Open(Held::RegistrySilent)
            }
            Err(error) => return Err(error),
        })
    }

    /// Reads `patient`, who has no more here than a claim, back from `registry`. One it does
    /// not answer for keeps the claim, and is asked about again later.
    ///
    /// # Errors
    /// A [`ReadBackError`] when the store does not answer.
    pub(super) async fn read_claimant(
        &self,
        tx: &mut PgConnection,
        registry: &Subscription,
        patient: &str,
    ) -> Result<Option<OneRead>, ReadBackError> {
        match self.read_one(tx, registry, patient).await {
            Err(ReadBackError::Registry(error)) => {
                silent(&error);
                number::later(tx, patient, None, Held::RegistrySilent).await?;
                Ok(Some(OneRead {
                    open: Some(Held::RegistrySilent),
                    ended: false,
                }))
            }
            read => read,
        }
    }

    /// The applier's look at who still waits: a store that does not answer is logged, and the
    /// next look asks again.
    pub(super) async fn look_into_open_claims(&self, registry: &Subscription) {
        if let Err(error) = self.pmir_ask_open_claims(registry).await {
            tracing::warn!(
                error = %crate::error::ErrorChain::new(&error),
                "who waits for another patient's number could not be looked into; it is tried again"
            );
        }
    }

    /// Asks `registry` again about each patient with a claim it did not settle, once they are
    /// due; how many it asked about. Three in a row without an answer end the look.
    ///
    /// # Errors
    /// A [`ReadBackError`] when the store does not answer.
    pub async fn pmir_ask_open_claims(
        &self,
        registry: &Subscription,
    ) -> Result<usize, ReadBackError> {
        let due: Vec<String> = {
            let mut conn = acquire(&self.demographic_pool)
                .await
                .map_err(ServiceError::from)?;
            sqlx::query_scalar(
                "SELECT c.pix_id FROM pmir_number_claim c \
                  WHERE c.reason IS NOT NULL AND c.ask_at <= now() \
                    AND NOT EXISTS (SELECT FROM pmir_message m \
                         WHERE m.state = 'received' AND m.identities && ARRAY[c.pix_id]) \
                  GROUP BY c.pix_id ORDER BY min(c.ask_at), c.pix_id",
            )
            .fetch_all(&mut *conn)
            .await?
        };
        let (mut asked, mut unanswered, mut ended) = (0, 0, false);
        for patient in &due {
            let mut conn = self
                .recorded_conn(&self.demographic_pool)
                .await
                .map_err(ServiceError::from)?;
            let mut tx = conn.begin().await?;
            let Some(read) = self.read_claimant(&mut tx, registry, patient).await? else {
                tx.rollback().await?;
                continue;
            };
            self.commit_act_recorded(tx, Vec::new()).await?;
            asked += 1;
            ended |= read.ended;
            unanswered = if read.open == Some(Held::RegistrySilent) {
                unanswered + 1
            } else {
                0
            };
            if unanswered == IN_A_ROW {
                break;
            }
        }
        if ended {
            self.settle_doubt_after().await;
        }
        Ok(asked)
    }
}

/// Logs that the Registry did not answer about a patient who waits for a number, for `error`.
fn silent(error: &(dyn std::error::Error + 'static)) {
    tracing::warn!(
        error = %crate::error::ErrorChain::new(error),
        "the Registry did not answer about a patient who waits for another one's number: they \
         wait on, and it is asked again later"
    );
}

/// Ends the claims of `patient` that `heard` says ended, and keeps the reason of each that
/// stays open. A message about them that was received since, or is still to be applied, says
/// it itself.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn settle(
    tx: &mut PgConnection,
    patient: &str,
    heard: Heard,
) -> Result<OneRead, StorageError> {
    let mut read = OneRead::default();
    if heard.claims.is_empty() {
        return Ok(read);
    }
    for lock in [RECEIPT_LOCK, APPLY_LOCK] {
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(lock)
            .execute(&mut *tx)
            .await?;
    }
    for (issuer, value, said) in heard.claims {
        let number = (issuer.as_str(), value.as_str());
        match said {
            Said::Open(held) => {
                number::later(tx, patient, Some(number), held).await?;
                read.open = Some(held);
            }
            Said::Stated => number::settled(tx, patient, number).await?,
            Said::Ended => {
                let ended = sqlx::query(
                    "DELETE FROM pmir_number_claim c \
                      WHERE c.pix_id = $1 AND c.issuer = $2 AND c.value = $3 \
                        AND NOT EXISTS (SELECT FROM pmir_message m \
                             WHERE m.identities && ARRAY[$1] \
                               AND (m.state = 'received' OR m.sequence > COALESCE($4, 0)))",
                )
                .bind(patient)
                .bind(number.0)
                .bind(number.1)
                .bind(heard.newest)
                .execute(&mut *tx)
                .await?;
                read.ended |= ended.rows_affected() > 0;
            }
        }
    }
    if read.ended {
        tracing::info!(
            "the Registry states a number for a patient no more: they wait for it no longer"
        );
    }
    Ok(read)
}

/// Ends the claims of the patients the message `message_id` names whom the Registry does not
/// have in use, as an operator confirms; how many. One it did not answer about keeps theirs.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn end_confirmed(
    tx: &mut PgConnection,
    message_id: &str,
) -> Result<u64, StorageError> {
    let ended = sqlx::query(
        "DELETE FROM pmir_number_claim c USING pmir_message n \
          WHERE n.message_id = $1 AND c.pix_id = ANY (n.identities) AND c.reason = $2 \
            AND NOT EXISTS (SELECT FROM pmir_message m \
                 WHERE m.state = 'received' AND m.identities && ARRAY[c.pix_id])",
    )
    .bind(message_id)
    .bind(Held::PatientUnknown.code())
    .execute(&mut *tx)
    .await?;
    Ok(ended.rows_affected())
}

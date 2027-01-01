// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The end of a claim on a number the Registry states for its patient no more (#8879).
//!
//! A message about the patient ends it ([`super::number`]). When that one is lost, the
//! reading back does: a claim keeps the notice on the record of whoever has the number. It
//! ends only when the Registry answers, has the patient in use and knows the domain, and
//! states the number for them neither itself nor in a search by it. No answer, a patient it
//! does not know and a merged one prove nothing, and the claim stays. No specification
//! governs it: our own design (PMIR 1.6.0 §2:3.93.4.1.3).

use sqlx::PgConnection;

use super::apply::APPLY_LOCK;
use super::plan::Row;
use super::read_back::{RECEIPT_LOCK, ReadBackError};
use super::receive::Answer;
use super::subscribe::Subscription;
use crate::service::FerroEhrService;

impl FerroEhrService {
    /// Ends each claim of `patient` on a number `registry` states for them no more; whether
    /// it ended one. A message about them that is received meanwhile, or still to be applied,
    /// says it itself.
    ///
    /// # Errors
    /// A [`ReadBackError`] when the Registry or the store does not answer.
    pub(super) async fn end_claims(
        &self,
        tx: &mut PgConnection,
        registry: &Subscription,
        patient: &str,
    ) -> Result<bool, ReadBackError> {
        let claims: Vec<(String, String)> = sqlx::query_as(
            "SELECT issuer, value FROM pmir_number_claim WHERE pix_id = $1 ORDER BY id",
        )
        .bind(patient)
        .fetch_all(&mut *tx)
        .await?;
        if claims.is_empty() {
            return Ok(false);
        }
        let newest: Option<i64> = sqlx::query_scalar("SELECT max(sequence) FROM pmir_message")
            .fetch_one(&mut *tx)
            .await?;
        let Answer::Stands(own) = self.read_patient(registry, patient).await? else {
            return Ok(false);
        };
        if !own.stands_alone() {
            return Ok(false);
        }
        let (mut issuers, mut values) = (Vec::new(), Vec::new());
        for (issuer, value) in claims {
            let mut stated = own.identifiers.iter();
            if stated.any(|number| number.system == issuer && number.value == value) {
                continue;
            }
            let row = Row {
                issuer,
                value,
                identifier_type: String::new(),
            };
            let Some(holding) = self.patients_with(registry, &row).await? else {
                continue;
            };
            if holding.domain_known && !holding.patients.contains(patient) {
                issuers.push(row.issuer);
                values.push(row.value);
            }
        }
        if issuers.is_empty() {
            return Ok(false);
        }
        for lock in [RECEIPT_LOCK, APPLY_LOCK] {
            sqlx::query("SELECT pg_advisory_xact_lock($1)")
                .bind(lock)
                .execute(&mut *tx)
                .await?;
        }
        let ended = sqlx::query(
            "DELETE FROM pmir_number_claim c \
              USING unnest($2::text[], $3::text[]) AS n (issuer, value) \
              WHERE c.pix_id = $1 AND c.issuer = n.issuer AND c.value = n.value \
                AND NOT EXISTS (SELECT FROM pmir_message m WHERE m.identities && ARRAY[$1] \
                     AND (m.state = 'received' OR m.sequence > COALESCE($4, 0)))",
        )
        .bind(patient)
        .bind(&issuers)
        .bind(&values)
        .bind(newest)
        .execute(&mut *tx)
        .await?;
        if ended.rows_affected() > 0 {
            tracing::info!(
                claims = ended.rows_affected(),
                "the Registry states a number for a patient no more: they wait for it no longer"
            );
        }
        Ok(ended.rows_affected() > 0)
    }
}

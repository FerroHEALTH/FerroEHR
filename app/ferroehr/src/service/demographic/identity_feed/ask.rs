// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who else the Registry states the numbers of a patient for (#8863).
//!
//! The Registry can have stated a number for a patient without a `PERSON` before another
//! one's `PERSON` got it. The store kept nothing of the first, since a row for each would
//! hold the numbers of everybody without a record here. So each patient whose `PERSON` got
//! a number is marked, and the Registry is asked who has it (ITI-78, PDQm 3.2.0
//! §2:3.78.4.1). Only another patient's claim on it is kept ([`super::number`]). A task of
//! its own asks, the oldest first and one at a time, so no message waits for an answer. No
//! specification governs this: our own design.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sqlx::PgConnection;
use uuid::Uuid;

use super::apply::{APPLY_LOCK, IDLE};
use super::holders::Holding;
use super::number::{self, Claim};
use super::plan;
use super::read_back::ReadBackError;
use super::subscribe::Subscription;
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;

/// The advisory lock key the asking replica holds ("pmie" in ASCII).
const LOCK: i64 = 0x706d_6965;

/// How long nobody is asked about after the Registry had no answer.
const PAUSE: Duration = Duration::from_secs(60);

/// How many patients in a row without an answer end a round: the Registry is down then, and
/// not only without an answer for one of them.
const IN_A_ROW: usize = 3;

/// How often a round counts who is still to ask about.
const COUNTED: Duration = Duration::from_secs(60);

/// A patient still to ask about, and since when.
type Marked = (String, Uuid, jiff_sqlx::Timestamp);

/// How far the asking has come through the marked patients.
#[derive(Debug, Default)]
pub struct Round {
    /// The last one asked about.
    after: Option<(jiff_sqlx::Timestamp, String)>,
    /// Whether one of this round stayed without an answer.
    unanswered: bool,
}

/// What one step of the asking did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    /// One patient was asked about.
    One,
    /// Every marked patient has an answer.
    All,
    /// The round is over and a patient of it has no answer.
    Unanswered,
    /// Another replica asks.
    Busy,
}

/// What came of asking about one patient.
enum Step {
    /// The Registry answered, and `told` that another patient has a number of theirs.
    Answered { told: bool },
    /// Nothing to keep.
    Left(Asked),
}

/// What an answer of the Registry comes to.
enum Whose {
    /// These claims of other patients, none when nobody else has a number.
    Answered(BTreeSet<Claim>),
    /// It does not read.
    Unreadable,
}

impl FerroEhrService {
    /// Asks `registry` who else has the numbers of the next marked patient of `round`.
    ///
    /// # Errors
    /// A [`ReadBackError`] when the Registry or the store does not answer; the patient
    /// stays marked, and the next step goes on after them.
    pub async fn pmir_ask_next(
        &self,
        registry: &Subscription,
        round: &mut Round,
    ) -> Result<Asked, ReadBackError> {
        let mut conn = self
            .recorded_conn(&self.demographic_pool)
            .await
            .map_err(ServiceError::from)?;
        let mut tx = conn.begin().await?;
        // NOTE: sqlx Transaction, one that is dropped is rolled back when its connection is used next,
        // so the lock of this step would keep the next one out until then.
        let step = match self.ask_one(&mut tx, registry, round).await {
            Ok(step) => step,
            Err(error) => {
                tx.rollback().await?;
                return Err(error);
            }
        };
        let told = match step {
            Step::Answered { told } => told,
            Step::Left(asked) => {
                tx.rollback().await?;
                return Ok(asked);
            }
        };
        self.commit_act_recorded(tx, Vec::new()).await?;
        drop(conn);
        if told {
            self.settle_doubt_after().await;
        }
        Ok(Asked::One)
    }

    /// Asks `registry` about each marked patient of `round` until it ends, and counts who is
    /// still to ask about meanwhile. One without an answer is asked about in the next round.
    ///
    /// # Errors
    /// The last [`ReadBackError`] of three patients in a row; the next call goes on after them.
    pub async fn pmir_ask_round(
        &self,
        registry: &Subscription,
        round: &mut Round,
    ) -> Result<Asked, ReadBackError> {
        let mut counted: Option<Instant> = None;
        let mut failed = 0;
        loop {
            if counted.is_none_or(|at| at.elapsed() >= COUNTED) {
                self.pmir_to_ask_count().await?;
                counted = Some(Instant::now());
            }
            match Box::pin(self.pmir_ask_next(registry, round)).await {
                Ok(Asked::One) => failed = 0,
                Ok(ended) => return Ok(ended),
                Err(error) => {
                    failed += 1;
                    if failed == IN_A_ROW {
                        return Err(error);
                    }
                    if !round.unanswered {
                        tracing::warn!(
                            error = %crate::error::ErrorChain::new(&error),
                            "the Registry could not be asked who else has a patient's number; the \
                             next patient is asked about"
                        );
                    }
                    round.unanswered = true;
                }
            }
        }
    }

    /// Asks about the next marked patient of `round` in `tx`.
    ///
    /// # Errors
    /// A [`ReadBackError`] when the Registry or the store does not answer.
    async fn ask_one(
        &self,
        tx: &mut PgConnection,
        registry: &Subscription,
        round: &mut Round,
    ) -> Result<Step, ReadBackError> {
        let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1)")
            .bind(LOCK)
            .fetch_one(&mut *tx)
            .await?;
        if !locked {
            return Ok(Step::Left(Asked::Busy));
        }
        let (since, after) = round.after.clone().unzip();
        let next: Option<Marked> = sqlx::query_as(
            "SELECT pix_id, person_id, numbers_to_ask_since FROM pmir_identity \
              WHERE numbers_to_ask_since IS NOT NULL AND person_id IS NOT NULL \
                AND merged_into IS NULL \
                AND ($1::timestamptz IS NULL OR (numbers_to_ask_since, pix_id) > ($1, $2)) \
              ORDER BY numbers_to_ask_since, pix_id LIMIT 1",
        )
        .bind(since)
        .bind(after)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((pix, person, since)) = next else {
            let unanswered = std::mem::take(round).unanswered;
            return Ok(Step::Left(if unanswered {
                Asked::Unanswered
            } else {
                Asked::All
            }));
        };
        round.after = Some((since, pix.clone()));
        let newest: Option<i64> = sqlx::query_scalar("SELECT max(sequence) FROM pmir_message")
            .fetch_one(&mut *tx)
            .await?;
        let rows = plan::unannounced(tx, person, &[]).await?;
        let claims = match self.others_with(registry, &pix, &rows).await? {
            Whose::Answered(claims) => claims,
            Whose::Unreadable => {
                round.unanswered = true;
                return Ok(Step::Left(Asked::One));
            }
        };
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(APPLY_LOCK)
            .execute(&mut *tx)
            .await?;
        // NOTE: our own design (#8863), a message received before the asking can have added a number
        // since, which the question did not name.
        if plan::unannounced(tx, person, &[]).await? != rows {
            return Ok(Step::Left(Asked::One));
        }
        // NOTE: our own design (#8863), a message about one of them that came in or was applied since
        // can say otherwise than this answer, so the patient is asked about again.
        let mut concerned: Vec<&str> = claims.iter().map(|claim| claim.pix.as_str()).collect();
        concerned.push(&pix);
        let answered: bool = sqlx::query_scalar(
            "UPDATE pmir_identity SET numbers_to_ask_since = NULL \
              WHERE pix_id = $1 AND person_id = $2 AND numbers_to_ask_since = $3 \
                AND NOT EXISTS (SELECT FROM pmir_message m WHERE m.identities && $4 \
                     AND (m.state = 'received' OR m.sequence > COALESCE($5, 0))) \
             RETURNING true",
        )
        .bind(&pix)
        .bind(person)
        .bind(since)
        .bind(&concerned)
        .bind(newest)
        .fetch_optional(&mut *tx)
        .await?
        .unwrap_or_default();
        if !answered {
            return Ok(Step::Left(Asked::One));
        }
        number::add(tx, &claims).await?;
        Ok(Step::Answered {
            told: !claims.is_empty(),
        })
    }

    /// The claims of the patients other than `pix` the Registry gives the numbers of
    /// `rows`, each as the one who stands for them there. A number it does not give `pix`
    /// has none: the message that takes it off their `PERSON` is under way.
    ///
    /// # Errors
    /// A [`ReadBackError`] when the Registry does not answer.
    async fn others_with(
        &self,
        registry: &Subscription,
        pix: &str,
        rows: &[plan::Row],
    ) -> Result<Whose, ReadBackError> {
        let mut claims = BTreeSet::new();
        for row in rows {
            let Some(Holding { mut patients, .. }) = self.patients_with(registry, row).await?
            else {
                return Ok(Whose::Unreadable);
            };
            if !patients.remove(pix) {
                continue;
            }
            claims.extend(patients.into_iter().map(|patient| Claim {
                issuer: row.issuer.clone(),
                value: row.value.clone(),
                pix: patient,
                identifier_type: row.identifier_type.clone(),
            }));
        }
        Ok(Whose::Answered(claims))
    }

    /// Counts the patients still to ask about, one with a left out number (#8878) among them,
    /// and for how long the first one waits.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer.
    pub async fn pmir_to_ask_count(&self) -> Result<(), ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        let (waiting, seconds): (i64, i64) = sqlx::query_as(
            "SELECT count(DISTINCT person_id), \
                    COALESCE(EXTRACT(EPOCH FROM now() - min(since)), 0)::bigint \
               FROM (SELECT person_id, numbers_to_ask_since AS since FROM pmir_identity \
                      WHERE numbers_to_ask_since IS NOT NULL \
                        AND person_id IS NOT NULL AND merged_into IS NULL \
                     UNION ALL SELECT w.person_id, n.since FROM pmir_left_out_number n \
                       JOIN pmir_waiting w ON w.id = n.waiting_id \
                       JOIN binding_patient_identifier b ON b.holder_id = w.person_id \
                        AND b.issuer = n.issuer AND b.value = n.value \
                        AND b.sign_in IS NOT TRUE) still",
        )
        .fetch_one(&mut *conn)
        .await
        .map_err(StorageError::from)?;
        let metrics = crate::telemetry::metrics::metrics();
        metrics
            .pmir_numbers_to_ask
            .record(u64::try_from(waiting).unwrap_or_default(), &[]);
        metrics
            .pmir_numbers_to_ask_age
            .record(u64::try_from(seconds).unwrap_or_default(), &[]);
        Ok(())
    }
}

/// The asking of one replica, woken by a stored message and at least every [`IDLE`].
#[expect(
    clippy::infinite_loop,
    reason = "a detached background task with no shutdown channel; it ends when the runtime \
              drops it, and `-> !` cannot be spawned on stable"
)]
pub(super) async fn asker(service: Arc<FerroEhrService>, registry: Subscription) {
    let listened = Arc::clone(service.pmir_listened());
    let mut round = Round::default();
    loop {
        let seen = listened.notifications();
        let asked = service.pmir_ask_round(&registry, &mut round).await;
        if let Err(error) = service.pmir_to_ask_count().await {
            tracing::warn!(
                error = %crate::error::ErrorChain::new(&error),
                "the patients still to ask the Registry about could not be counted"
            );
        }
        match asked {
            Ok(Asked::Unanswered) => {
                tracing::warn!(
                    "the Registry has no answer that reads to who else has a patient's number; it \
                     is asked again"
                );
                tokio::time::sleep(PAUSE).await;
            }
            Err(error) => {
                tracing::warn!(
                    error = %crate::error::ErrorChain::new(&error),
                    "the Registry could not be asked who else has a patient's number; it is asked \
                     again"
                );
                tokio::time::sleep(PAUSE).await;
            }
            Ok(_) => {
                let _woken = listened.notified_after(seen, IDLE).await;
            }
        }
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A number of a patient whose merge waits that the Registry states the survivor without
//! (#8878).
//!
//! A Registry may leave out the numbers of the merged patient (PMIR 1.6.0
//! §2:3.93.4.1.2.4), and it may withdraw one: the survivor is stated without it either way.
//! So the Registry is asked who has the number (ITI-78, PDQm 3.2.0 §2:3.78.4.1), and until
//! it answers the number finds nobody. One it gives to the patient or the survivor stays.
//! One it gives to nobody or to somebody else comes off the `PERSON` by the one apply
//! path. What else reaches the record stays, and so does the wait. A task of its own asks,
//! ever less often without an answer, so no message waits for it. No specification governs
//! this: our own design.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use sqlx::PgConnection;
use uuid::Uuid;

use super::apply::{APPLY_LOCK, IDLE};
use super::plan::{self, Row};
use super::read_back::{RECEIPT_LOCK, ReadBackError};
use super::receive::Answer;
use super::subscribe::Subscription;
use super::{FeedEvent, waiting};
use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;

/// The advisory lock key the asking replica holds ("pmil" in ASCII).
const LOCK: i64 = 0x706d_696c;

/// How many numbers the Registry is asked about at the same time.
const AT_ONCE: i64 = 8;

/// Closes each number of a patient who waits to be merged into one of `events` that this
/// one is stated without, until the Registry says whose it is.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn put_in_question(
    conn: &mut PgConnection,
    events: &[FeedEvent],
) -> Result<(), StorageError> {
    for event in events.iter().filter(|event| event.stands_alone()) {
        for person in waiting::waiting_into(conn, &event.id).await? {
            for row in plan::unannounced(conn, person, &event.identifiers).await? {
                sqlx::query(
                    "INSERT INTO pmir_left_out_number (person_id, issuer, value) \
                     VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
                )
                .bind(person)
                .bind(&row.issuer)
                .bind(&row.value)
                .execute(&mut *conn)
                .await?;
            }
        }
    }
    Ok(())
}

/// Takes the withdrawn numbers of the patients who wait to be merged into the one `event`
/// states out of the question: what is to come off each `PERSON`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn take_withdrawn(
    conn: &mut PgConnection,
    event: &FeedEvent,
) -> Result<Vec<(Uuid, Row)>, StorageError> {
    let mut taken = Vec::new();
    for person in waiting::waiting_into(conn, &event.id).await? {
        for row in plan::unannounced(conn, person, &event.identifiers).await? {
            let withdrawn = sqlx::query(
                "DELETE FROM pmir_left_out_number \
                 WHERE person_id = $1 AND issuer = $2 AND value = $3 AND withdrawn",
            )
            .bind(person)
            .bind(&row.issuer)
            .bind(&row.value)
            .execute(&mut *conn)
            .await?
            .rows_affected();
            if withdrawn > 0 {
                taken.push((person, row));
            }
        }
    }
    Ok(taken)
}

/// A number to ask about, and the merge that waits.
#[derive(sqlx::FromRow)]
struct Due {
    person_id: Uuid,
    issuer: String,
    value: String,
    pix_id: String,
    survivor_pix: String,
}

/// What the Registry says of a number.
enum Said {
    /// The patient or the survivor has it.
    Theirs,
    /// Neither has it, and this is what the survivor is stated as.
    Withdrawn(Box<FeedEvent>),
    /// Nothing that settles it.
    Nothing,
}

impl FerroEhrService {
    /// Asks `registry` who has the next left out numbers, a few at the same time; how many
    /// it was asked about. One without an answer stays closed and is asked about later.
    ///
    /// # Errors
    /// A [`ReadBackError`] when the store does not answer.
    pub async fn pmir_ask_left_out_next(
        &self,
        registry: &Subscription,
    ) -> Result<usize, ReadBackError> {
        let mut conn = self
            .recorded_conn(&self.demographic_pool)
            .await
            .map_err(ServiceError::from)?;
        let mut tx = conn.begin().await?;
        let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1)")
            .bind(LOCK)
            .fetch_one(&mut *tx)
            .await?;
        if !locked {
            tx.rollback().await?;
            return Ok(0);
        }
        let newest: Option<i64> = sqlx::query_scalar("SELECT max(sequence) FROM pmir_message")
            .fetch_one(&mut *tx)
            .await?;
        let due: Vec<Due> = sqlx::query_as(
            "SELECT n.person_id, n.issuer, n.value, w.pix_id, w.survivor_pix \
               FROM pmir_left_out_number n \
               JOIN pmir_waiting w ON w.person_id = n.person_id AND w.survivor_pix IS NOT NULL \
              WHERE n.ask_at <= now() ORDER BY n.ask_at, n.person_id, n.issuer, n.value LIMIT $1",
        )
        .bind(AT_ONCE)
        .fetch_all(&mut *tx)
        .await?;
        if due.is_empty() {
            tx.rollback().await?;
            return Ok(0);
        }
        let mut survivors = Vec::with_capacity(due.len());
        for one in &due {
            survivors.push(plan::stands_for(&mut tx, &one.survivor_pix).await?);
        }
        let said = futures::future::join_all(
            due.iter()
                .zip(&survivors)
                .map(|(one, survivor)| self.whose_left_out(registry, one, survivor)),
        )
        .await;
        for (lock, statement) in [
            (RECEIPT_LOCK, "SELECT pg_advisory_xact_lock($1)"),
            (APPLY_LOCK, "SELECT pg_advisory_xact_lock($1)"),
        ] {
            sqlx::query(statement).bind(lock).execute(&mut *tx).await?;
        }
        let mut stated = BTreeMap::new();
        for ((one, survivor), said) in due.iter().zip(&survivors).zip(said) {
            // NOTE: our own design (#8878), the answer can be older than a message received since,
            // which the next question is asked after.
            let overtaken: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM pmir_message \
                 WHERE sequence > COALESCE($1, 0) AND identities && $2)",
            )
            .bind(newest)
            .bind([&one.pix_id, &one.survivor_pix, survivor].map(String::as_str))
            .fetch_one(&mut *tx)
            .await?;
            if overtaken {
                continue;
            }
            match said? {
                Said::Theirs => settle(&mut tx, one).await?,
                Said::Withdrawn(event) => {
                    ask_later(&mut tx, one, true).await?;
                    stated.insert(survivor, *event);
                }
                Said::Nothing => ask_later(&mut tx, one, false).await?,
            }
        }
        for event in stated.into_values() {
            self.store_read(&mut tx, registry, &[event]).await?;
        }
        self.commit_act_recorded(tx, Vec::new()).await?;
        Ok(due.len())
    }

    /// Who has the number of `one` at `registry`, whose survivor the store holds as
    /// `survivor`. A Registry that does not answer says nothing.
    async fn whose_left_out(
        &self,
        registry: &Subscription,
        one: &Due,
        survivor: &str,
    ) -> Result<Said, ReadBackError> {
        match self.stated_holder(registry, one, survivor).await {
            Err(ReadBackError::Registry(error)) => {
                tracing::warn!(
                    error = %crate::error::ErrorChain::new(&error),
                    "the Registry did not answer who has a number of a patient whose merge waits; \
                     it finds nobody until then"
                );
                Ok(Said::Nothing)
            }
            said => said,
        }
    }

    /// What `whose_left_out` answers, or the failure of the Registry.
    async fn stated_holder(
        &self,
        registry: &Subscription,
        one: &Due,
        survivor: &str,
    ) -> Result<Said, ReadBackError> {
        let row = Row {
            issuer: one.issuer.clone(),
            value: one.value.clone(),
            identifier_type: String::new(),
        };
        let Some(holders) = self.patients_with(registry, &row).await? else {
            return Ok(Said::Nothing);
        };
        let mut theirs = BTreeSet::new();
        for patient in [&one.pix_id, &one.survivor_pix] {
            let mut line = Vec::new();
            if self.follow(registry, patient.clone(), &mut line).await? {
                theirs.extend(line.pop().map(|last| last.id));
            }
        }
        if theirs.is_empty() {
            return Ok(Said::Nothing);
        }
        theirs.insert(one.pix_id.clone());
        if !holders.is_disjoint(&theirs) {
            return Ok(Said::Theirs);
        }
        // Without the survivor nothing tells an absent patient from a withdrawn number.
        Ok(match self.read_patient(registry, survivor).await? {
            Answer::Stands(event) if event.stands_alone() => Said::Withdrawn(Box::new(event)),
            Answer::Stands(_) | Answer::NotInUse | Answer::Unreadable => Said::Nothing,
        })
    }
}

/// Opens the number of `one` again.
async fn settle(tx: &mut PgConnection, one: &Due) -> Result<(), StorageError> {
    sqlx::query(
        "DELETE FROM pmir_left_out_number WHERE person_id = $1 AND issuer = $2 AND value = $3",
    )
    .bind(one.person_id)
    .bind(&one.issuer)
    .bind(&one.value)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Leaves the number of `one` closed and asks again after a minute, each time twice as long
/// up to an hour.
async fn ask_later(tx: &mut PgConnection, one: &Due, withdrawn: bool) -> Result<(), StorageError> {
    sqlx::query(
        "UPDATE pmir_left_out_number SET withdrawn = $4, asked = asked + 1, \
                ask_at = now() + least(interval '1 hour', \
                                       interval '1 minute' * power(2, least(asked, 6))) \
          WHERE person_id = $1 AND issuer = $2 AND value = $3",
    )
    .bind(one.person_id)
    .bind(&one.issuer)
    .bind(&one.value)
    .bind(withdrawn)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// The asking of one replica, while a number is due.
#[expect(
    clippy::infinite_loop,
    reason = "a detached background task with no shutdown channel; it ends when the runtime \
              drops it, and `-> !` cannot be spawned on stable"
)]
pub(super) async fn asker(service: Arc<FerroEhrService>, registry: Subscription) {
    loop {
        match Box::pin(service.pmir_ask_left_out_next(&registry)).await {
            Ok(0) => tokio::time::sleep(IDLE).await,
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(
                    error = %crate::error::ErrorChain::new(&error),
                    "the left out numbers could not be asked about; they are asked about again"
                );
                tokio::time::sleep(IDLE).await;
            }
        }
    }
}

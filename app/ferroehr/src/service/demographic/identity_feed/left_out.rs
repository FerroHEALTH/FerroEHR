// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A number of a patient whose merge waits that the Registry states the survivor without
//! (#8878).
//!
//! PMIR 1.6.0 §2:3.93.4.1.2.4 and its Merged Patient Profile say nothing of the numbers of
//! either patient of a merge. A Registry may leave out those of the merged one, and it may
//! withdraw one: the survivor is stated without it either way. So the Registry is asked who
//! has the number (ITI-78, PDQm 3.2.0 §2:3.78.4.1), and until it answers the number finds
//! nobody. One it gives to the patient or the survivor stays. One it gives to nobody or to
//! somebody else comes off the `PERSON` by the one apply path, unless the Registry still
//! states it for one of the two or does not know its domain. What else reaches the record
//! stays, and so does the wait. A number that came off and is stated again before the merge
//! is decided goes back to the patient, never to the survivor.
//!
//! A task of its own asks, ever less often without an answer, so no message waits for it. No
//! specification governs this: our own design.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use sqlx::PgConnection;
use uuid::Uuid;

use super::apply::{APPLY_LOCK, IDLE};
use super::plan::{self, Row};
use super::read_back::{RECEIPT_LOCK, ReadBackError};
use super::receive::Answer;
use super::subscribe::Subscription;
use super::{FeedEvent, Identifier, waiting};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;

/// The advisory lock key the asking replica holds ("pmil" in ASCII).
const LOCK: i64 = 0x706d_696c;

/// How many numbers the Registry is asked about at the same time.
const AT_ONCE: i64 = 8;

/// How long nobody is asked about after the Registry was silent.
const PAUSE: Duration = Duration::from_secs(60);

/// Closes each number of a patient who waits to be merged into one of `events` that this
/// one is stated without, until the Registry says whose it is.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn put_in_question(
    conn: &mut PgConnection,
    events: &[FeedEvent],
) -> Result<(), StorageError> {
    for event in events {
        ask_marked_anew(conn, event).await?;
        if !event.stands_alone() {
            continue;
        }
        for (waiting, person) in waiting::waiting_into(conn, &event.id).await? {
            for row in plan::unannounced(conn, person, &event.identifiers).await? {
                // The lock has an erasure or a decision under way go first: without the merge
                // nothing is written.
                sqlx::query(
                    "INSERT INTO pmir_left_out_number (waiting_id, issuer, value, identifier_type) \
                     SELECT w.id, $2, $3, $4 FROM pmir_waiting w WHERE w.id = $1 FOR KEY SHARE \
                     ON CONFLICT DO NOTHING",
                )
                .bind(waiting)
                .bind(&row.issuer)
                .bind(&row.value)
                .bind(&row.identifier_type)
                .execute(&mut *conn)
                .await?;
            }
        }
    }
    Ok(())
}

/// Has the Registry asked anew about each number it took back that stays closed on a policy
/// party and that `event` states again, for either patient of the merge.
async fn ask_marked_anew(conn: &mut PgConnection, event: &FeedEvent) -> Result<(), StorageError> {
    if event.identifiers.is_empty() {
        return Ok(());
    }
    let into: Vec<Uuid> = waiting::waiting_into(conn, &event.id)
        .await?
        .into_iter()
        .map(|(waiting, _)| waiting)
        .collect();
    let (issuers, values): (Vec<&str>, Vec<&str>) = event
        .identifiers
        .iter()
        .map(|own| (own.system.as_str(), own.value.as_str()))
        .unzip();
    sqlx::query(
        "UPDATE pmir_left_out_number n SET withdrawn = false, asked = 0, ask_at = now() \
           FROM pmir_waiting w JOIN vo_head h ON h.vo_id = w.person_id \
          WHERE w.id = n.waiting_id AND n.withdrawn AND h.policy_party_at IS NOT NULL \
            AND (w.id = ANY ($1) OR w.pix_id = $2 AND w.survivor_pix IS NOT NULL) \
            AND (n.issuer, n.value) IN (SELECT * FROM unnest($3::text[], $4::text[]))",
    )
    .bind(&into)
    .bind(&event.id)
    .bind(&issuers)
    .bind(&values)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Whether [`put_in_question`] has a number to close for `event`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn leaves_out(
    conn: &mut PgConnection,
    event: &FeedEvent,
) -> Result<bool, StorageError> {
    if !event.stands_alone() {
        return Ok(false);
    }
    for (_, person) in waiting::waiting_into(conn, &event.id).await? {
        if !plan::unannounced(conn, person, &event.identifiers)
            .await?
            .is_empty()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The withdrawn numbers of the patients who wait to be merged into the one `event` states:
/// what is to come off each `PERSON`. Each keeps its row until the merge is decided. One on a
/// policy party cannot come off, so it stays withdrawn, and nobody is asked about it again.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn take_withdrawn(
    conn: &mut PgConnection,
    event: &FeedEvent,
) -> Result<Vec<(Uuid, Row)>, StorageError> {
    let mut taken = Vec::new();
    for (waiting, person) in waiting::waiting_into(conn, &event.id).await? {
        for row in plan::unannounced(conn, person, &event.identifiers).await? {
            let withdrawn = sqlx::query(
                "UPDATE pmir_left_out_number SET asked = 0, ask_at = now(), \
                        withdrawn = EXISTS (SELECT FROM vo_head h WHERE h.vo_id = $4 \
                                               AND h.policy_party_at IS NOT NULL) \
                 WHERE waiting_id = $1 AND issuer = $2 AND value = $3 AND withdrawn",
            )
            .bind(waiting)
            .bind(&row.issuer)
            .bind(&row.value)
            .bind(person)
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

/// Whose a number is that the merge of its patient leaves out.
#[derive(sqlx::FromRow)]
pub(super) struct Kept {
    /// The `PERSON` of the patient who waits.
    pub(super) person_id: Uuid,
    /// The `DV_IDENTIFIER` type it has there.
    pub(super) identifier_type: String,
}

/// The patient who waits to be merged into `pix`, or `pix` as the one who waits, whose
/// number `identifier` the merge leaves out.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn kept(
    conn: &mut PgConnection,
    pix: &str,
    identifier: &Identifier,
) -> Result<Option<Kept>, StorageError> {
    let into: Vec<Uuid> = waiting::waiting_into(conn, pix)
        .await?
        .into_iter()
        .map(|(waiting, _)| waiting)
        .collect();
    Ok(sqlx::query_as(
        "SELECT w.person_id, n.identifier_type FROM pmir_left_out_number n \
           JOIN pmir_waiting w ON w.id = n.waiting_id \
          WHERE n.issuer = $1 AND n.value = $2 AND (w.id = ANY ($3) OR w.pix_id = $4) \
          ORDER BY n.since, w.id LIMIT 1",
    )
    .bind(&identifier.system)
    .bind(&identifier.value)
    .bind(&into)
    .bind(pix)
    .fetch_optional(&mut *conn)
    .await?)
}

/// Whether `stated`, the merge that waits, has a number of its patient that came off their
/// `PERSON` and that nobody has here.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn comes_back(
    conn: &mut PgConnection,
    stated: &FeedEvent,
) -> Result<bool, StorageError> {
    for identifier in &stated.identifiers {
        if kept(conn, &stated.id, identifier).await?.is_some()
            && plan::carried(conn, identifier).await?.is_empty()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Forgets that the merge leaves out the number `value` of `issuer`, which `person` has again.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn given_back(
    conn: &mut PgConnection,
    person: Uuid,
    (issuer, value): (&str, &str),
) -> Result<(), StorageError> {
    sqlx::query(
        "DELETE FROM pmir_left_out_number n USING pmir_waiting w \
          WHERE w.id = n.waiting_id AND w.person_id = $1 AND n.issuer = $2 AND n.value = $3",
    )
    .bind(person)
    .bind(issuer)
    .bind(value)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Has the Registry asked anew about each number of `waiting`, a merge into another survivor
/// by now.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn ask_anew(conn: &mut PgConnection, waiting: Uuid) -> Result<(), StorageError> {
    sqlx::query(
        "UPDATE pmir_left_out_number SET withdrawn = false, asked = 0, ask_at = now() \
          WHERE waiting_id = $1",
    )
    .bind(waiting)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Has each number the Registry was silent about be due now.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn ask_silent(conn: &mut PgConnection) -> Result<(), StorageError> {
    sqlx::query(
        "UPDATE pmir_left_out_number SET silent = false, asked = 0, ask_at = now() WHERE silent",
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// What one asking came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AskedNext {
    /// How many numbers the Registry was asked about.
    pub asked: usize,
    /// Whether it answered about any.
    pub answered: bool,
}

/// A number to ask about, and the merge that waits.
#[derive(sqlx::FromRow)]
struct Due {
    waiting_id: Uuid,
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
    /// Nothing at all: the Registry did not answer.
    Silent,
}

impl FerroEhrService {
    /// Asks `registry` who has the next left out numbers, a few at the same time. One without an answer stays closed and is asked about later.
    ///
    /// # Errors
    /// A [`ReadBackError`] when the store does not answer.
    pub async fn pmir_ask_left_out_next(
        &self,
        registry: &Subscription,
    ) -> Result<AskedNext, ReadBackError> {
        let nobody = AskedNext {
            asked: 0,
            answered: true,
        };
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
            return Ok(nobody);
        }
        let newest: Option<i64> = sqlx::query_scalar("SELECT max(sequence) FROM pmir_message")
            .fetch_one(&mut *tx)
            .await?;
        let due: Vec<Due> = sqlx::query_as(
            "SELECT n.waiting_id, n.issuer, n.value, w.pix_id, w.survivor_pix \
               FROM pmir_left_out_number n JOIN pmir_waiting w ON w.id = n.waiting_id \
              WHERE n.ask_at <= now() AND EXISTS ( \
                SELECT FROM binding_patient_identifier b WHERE b.holder_id = w.person_id \
                   AND b.issuer = n.issuer AND b.value = n.value AND b.sign_in IS NOT TRUE) \
                AND NOT (n.withdrawn AND EXISTS (SELECT FROM vo_head h \
                          WHERE h.vo_id = w.person_id AND h.policy_party_at IS NOT NULL)) \
              ORDER BY n.ask_at, n.waiting_id, n.issuer, n.value LIMIT $1",
        )
        .bind(AT_ONCE)
        .fetch_all(&mut *tx)
        .await?;
        if due.is_empty() {
            tx.rollback().await?;
            return Ok(nobody);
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
        let answered = !said.iter().all(|said| matches!(said, Ok(Said::Silent)));
        if answered {
            ask_silent(&mut tx).await?;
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
                    ask_later(&mut tx, one, (true, false)).await?;
                    stated.insert(survivor, *event);
                }
                Said::Nothing => ask_later(&mut tx, one, (false, false)).await?,
                Said::Silent => ask_later(&mut tx, one, (false, true)).await?,
            }
        }
        for event in stated.into_values() {
            self.store_read(&mut tx, registry, &[event]).await?;
        }
        self.commit_act_recorded(tx, Vec::new()).await?;
        Ok(AskedNext {
            asked: due.len(),
            answered,
        })
    }

    /// Who has the number of `one` at `registry`, whose survivor the store holds as
    /// `survivor`. A Registry that does not answer is silent.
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
                Ok(Said::Silent)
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
        let Some(holding) = self.patients_with(registry, &row).await? else {
            return Ok(Said::Nothing);
        };
        let mut theirs = BTreeSet::new();
        let mut states = false;
        for patient in [&one.pix_id, &one.survivor_pix] {
            let mut line = match self.read_patient(registry, patient).await? {
                Answer::Stands(own) => vec![own],
                Answer::NotInUse => continue,
                Answer::Unreadable => return Ok(Said::Nothing),
            };
            let survivor = line.iter().find_map(|own| own.replaced_by.clone());
            let whole = match survivor {
                Some(survivor) => self.follow(registry, survivor, &mut line).await?,
                None => true,
            };
            states |= line.iter().any(|event| {
                let mut numbers = event.identifiers.iter();
                numbers.any(|own| own.system == one.issuer && own.value == one.value)
            });
            if whole {
                theirs.extend(line.pop().map(|last| last.id));
            }
        }
        if theirs.is_empty() {
            return Ok(Said::Nothing);
        }
        theirs.insert(one.pix_id.clone());
        if !holding.patients.is_disjoint(&theirs) {
            return Ok(Said::Theirs);
        }
        // NOTE: PMIR 1.6.0 §2:3.93.4.1.3.1, a search may leave out a merged Patient, so one that
        // names neither says nothing against what their own Patients state.
        if states || !holding.domain_known {
            return Ok(Said::Nothing);
        }
        // Without the survivor nothing tells an absent patient from a withdrawn number.
        Ok(match self.read_patient(registry, survivor).await? {
            Answer::Stands(event) if event.stands_alone() => Said::Withdrawn(Box::new(event)),
            Answer::Stands(_) | Answer::NotInUse | Answer::Unreadable => Said::Nothing,
        })
    }

    /// How many patients whose merge waits are not found by a number it leaves out.
    ///
    /// # Errors
    /// [`StorageError::Database`] when the store does not answer.
    pub async fn pmir_left_out_count(&self) -> Result<i64, StorageError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        Ok(sqlx::query_scalar(
            "SELECT count(DISTINCT w.id) FROM pmir_left_out_number n \
               JOIN pmir_waiting w ON w.id = n.waiting_id \
               JOIN binding_patient_identifier b ON b.holder_id = w.person_id \
                AND b.issuer = n.issuer AND b.value = n.value AND b.sign_in IS NOT TRUE",
        )
        .fetch_one(&mut *conn)
        .await?)
    }
}

/// Opens the number of `one` again, which the `PERSON` still carries. One that came off
/// while the Registry was asked keeps its row, for when it is stated again.
async fn settle(tx: &mut PgConnection, one: &Due) -> Result<(), StorageError> {
    sqlx::query(
        "DELETE FROM pmir_left_out_number n USING pmir_waiting w \
          WHERE w.id = n.waiting_id AND n.waiting_id = $1 AND n.issuer = $2 AND n.value = $3 \
            AND EXISTS (SELECT FROM binding_patient_identifier b WHERE b.holder_id = w.person_id \
                   AND b.issuer = n.issuer AND b.value = n.value AND b.sign_in IS NOT TRUE)",
    )
    .bind(one.waiting_id)
    .bind(&one.issuer)
    .bind(&one.value)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Leaves the number of `one` closed and asks again after a minute, each time twice as long
/// up to an hour; whether it is withdrawn, and whether the Registry was silent about it.
async fn ask_later(
    tx: &mut PgConnection,
    one: &Due,
    (withdrawn, silent): (bool, bool),
) -> Result<(), StorageError> {
    sqlx::query(
        "UPDATE pmir_left_out_number SET withdrawn = $4, silent = $5, asked = asked + 1, \
                ask_at = now() + least(interval '1 hour', \
                                       interval '1 minute' * power(2, least(asked, 6))) \
          WHERE waiting_id = $1 AND issuer = $2 AND value = $3",
    )
    .bind(one.waiting_id)
    .bind(&one.issuer)
    .bind(&one.value)
    .bind(withdrawn)
    .bind(silent)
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
            Ok(next) if next.asked == 0 => tokio::time::sleep(IDLE).await,
            Ok(next) if !next.answered => tokio::time::sleep(PAUSE).await,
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

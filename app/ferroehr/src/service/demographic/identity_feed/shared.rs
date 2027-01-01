// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The closing of a `PERSON` two patients of the Registry are bound to, as a release
//! before the rule of one patient (`super::owner`) could leave them.
//!
//! Nothing in the store says whose such a `PERSON` is, so an identifier it carries may
//! open the other patient's record. Each replica closes it to every one of them, at its
//! start and every few minutes after, until an operator has decided: a replica of the
//! earlier release beside it can tie a pair or change the identifiers of one meanwhile.
//! It does so with a message that is stored as refused and never waits to be applied,
//! so that replica has nothing to work in, and honors the splits as those of any
//! message. The operator lists, retries and settles it as every other one
//! ([`super::operator`]): a retry reads the patients still bound at the Registry.
//!
//! The `PERSON`s are looked for without a lock, and one that is closed takes none. Each
//! other is closed in a transaction of its own, so a receipt waits for a few statements
//! about one `PERSON` and never for the search, and a look that stops half-way goes on
//! at the next. No specification governs it: our own design (PMIR 1.6.0 §2:3.93.4.1.3).

use std::time::{Duration, Instant};

use sqlx::PgConnection;
use uuid::Uuid;

use super::apply::APPLY_LOCK;
use super::plan;
use super::receive::Origin;
use super::subscribe::Subscription;
use super::{ChangeKind, FeedEvent, Refusal};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;

/// How long after a look the next one is due: each reads the index of the identities by
/// their `PERSON` once.
const EVERY: Duration = Duration::from_secs(300);

/// How long after a look that failed.
const AGAIN: Duration = Duration::from_secs(10);

/// When a replica looks next for a `PERSON` of two patients; at once for one that
/// starts.
#[derive(Debug, Default)]
pub struct Look(Option<Instant>);

/// The `PERSON`s bound to identities of more than one patient. One with a single
/// identity has one patient, so only the others are followed.
const SHARED: &str = "WITH RECURSIVE several AS ( \
       SELECT person_id FROM pmir_identity WHERE person_id IS NOT NULL \
       GROUP BY person_id HAVING count(*) > 1), \
     line (person_id, pix_id, merged_into) AS ( \
       SELECT i.person_id, i.pix_id, i.merged_into \
       FROM several s JOIN pmir_identity i ON i.person_id = s.person_id \
       UNION \
       SELECT line.person_id, i.pix_id, i.merged_into \
       FROM line JOIN pmir_identity i ON i.pix_id = line.merged_into) \
     SELECT person_id FROM line WHERE merged_into IS NULL \
     GROUP BY person_id HAVING count(*) > 1 ORDER BY person_id";

/// The identities bound to the `PERSON` `$1` with those they stand merged into, and
/// whether each is a patient by itself.
const TIED: &str = "WITH RECURSIVE line (pix_id, merged_into) AS ( \
       SELECT pix_id, merged_into FROM pmir_identity WHERE person_id = $1 \
       UNION \
       SELECT i.pix_id, i.merged_into \
       FROM line JOIN pmir_identity i ON i.pix_id = line.merged_into) \
     SELECT pix_id, merged_into IS NULL FROM line ORDER BY pix_id";

/// Whether the `PERSON` `$1` carries an identifier that no message refused or
/// discarded for `$2` keeps split.
const OPEN: &str = "SELECT EXISTS (SELECT 1 FROM binding_patient_identifier b \
     WHERE b.holder_id = $1 AND b.sign_in IS NOT TRUE AND NOT EXISTS (SELECT 1 FROM pmir_suppression s \
       JOIN pmir_message m ON m.message_id = s.message_id \
       WHERE s.holder_id = b.holder_id AND s.kind = 'identifier' \
         AND s.namespace = b.issuer AND s.value = b.value \
         AND m.state IN ('refused', 'settled') AND m.reason = $2))";

/// Whether an identifier `person` carries is kept split by no closing of it.
async fn is_open(conn: &mut PgConnection, person: Uuid) -> Result<bool, StorageError> {
    Ok(sqlx::query_scalar(OPEN)
        .bind(person)
        .bind(Refusal::Ambiguous.code())
        .fetch_one(&mut *conn)
        .await?)
}

/// The change that has a retry read the patient `pix` at the Registry.
fn asked(pix: &str) -> FeedEvent {
    FeedEvent {
        kind: ChangeKind::Update,
        active: Some(true),
        ..FeedEvent::unanswered(pix.to_owned())
    }
}

impl FerroEhrService {
    /// The `PERSON`s two or more patients of the Registry are bound to.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer.
    pub async fn pmir_shared_persons(&self) -> Result<Vec<Uuid>, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        Ok(sqlx::query_scalar(SHARED)
            .fetch_all(&mut *conn)
            .await
            .map_err(StorageError::from)?)
    }

    /// Closes each `PERSON` two patients of `registry` are bound to, to every
    /// identifier it carries, when `look` is due at `now`; how many this call closed.
    /// One that is closed already stays as it is.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer; what was closed before stays
    /// closed.
    pub async fn pmir_close_shared(
        &self,
        look: &mut Look,
        now: Instant,
        registry: &Subscription,
    ) -> Result<usize, ServiceError> {
        if look.0.is_some_and(|due| now < due) {
            return Ok(0);
        }
        look.0 = now.checked_add(AGAIN);
        let persons = self.pmir_shared_persons().await?;
        let mut closed: usize = 0;
        for person in &persons {
            let mut conn = acquire(&self.demographic_pool).await?;
            let open = is_open(&mut conn, *person).await?;
            drop(conn);
            if open && self.close_shared(*person, registry).await? {
                closed = closed.saturating_add(1);
            }
        }
        look.0 = now.checked_add(EVERY);
        if closed > 0 {
            tracing::error!(
                persons = persons.len(),
                closed,
                "two patients of the Patient Identity Registry are bound to one PERSON: it \
                 is closed to every identifier it carries until an operator has unbound the one it \
                 is not of"
            );
        }
        Ok(closed)
    }

    /// Closes `person` when it is still of two patients and an identifier of it is
    /// open; whether it did.
    async fn close_shared(
        &self,
        person: Uuid,
        registry: &Subscription,
    ) -> Result<bool, ServiceError> {
        let mut conn = self.recorded_conn(&self.demographic_pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(APPLY_LOCK)
            .execute(&mut *tx)
            .await
            .map_err(StorageError::from)?;
        let tied: Vec<(String, bool)> = sqlx::query_as(TIED)
            .bind(person)
            .fetch_all(&mut *tx)
            .await
            .map_err(StorageError::from)?;
        let events: Vec<FeedEvent> = tied
            .iter()
            .filter(|(_, patient)| *patient)
            .map(|(pix, _)| asked(pix))
            .collect();
        if events.len() < 2 || !is_open(&mut tx, person).await? {
            return Ok(false);
        }
        let message_id = format!("shared-person-{}", Uuid::now_v7());
        let identities: Vec<String> = tied.into_iter().map(|(pix, _)| pix).collect();
        let sender = registry.sender();
        sqlx::query(
            "INSERT INTO pmir_message (message_id, issuer, client_id, events, identities, origin, \
               state, reason, refused_at) \
             VALUES ($1, $2, $3, $4, $5, $6, 'refused', $7, now())",
        )
        .bind(&message_id)
        .bind(&sender.issuer)
        .bind(&sender.client_id)
        .bind(sqlx::types::Json(events))
        .bind(identities)
        .bind(Origin::ReadBack.code())
        .bind(Refusal::Ambiguous.code())
        .execute(&mut *tx)
        .await
        .map_err(StorageError::from)?;
        for row in plan::unannounced(&mut tx, person, &[]).await? {
            sqlx::query(
                "INSERT INTO pmir_suppression (message_id, holder_id, kind, namespace, value) \
                 VALUES ($1, $2, 'identifier', $3, $4) ON CONFLICT DO NOTHING",
            )
            .bind(&message_id)
            .bind(person)
            .bind(row.issuer)
            .bind(row.value)
            .execute(&mut *tx)
            .await
            .map_err(StorageError::from)?;
        }
        crate::party_binding::grants::caller::store::finish(&mut tx, vec![person]).await?;
        self.commit_act_recorded(tx, Vec::new()).await?;
        tracing::error!(
            message_id,
            "a PERSON of two patients is closed to every identifier until the message is settled"
        );
        Ok(true)
    }
}

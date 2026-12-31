// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A refused message taken apart, so a patient `FerroEHR` cannot follow the Registry
//! on holds back nobody else (#8865).
//!
//! A message of a load names up to fifty patients. It is applied whole, and only once
//! it is refused are its changes parted by what ties their patients: a merge or its
//! undoing, a number or a pseudonym both are stated with, a question about one, or one
//! `PERSON`. Each part is a message of its own at the same place in the arrival order,
//! applied or refused by itself, listed and retried by itself. The first keeps the
//! `MessageHeader.id`, which a redelivery repeats. What the message splits is parted in
//! the same transaction and never opens meanwhile. PMIR 1.6.0 §2:3.93.4.1.3 leaves the
//! Consumer's handling to its capabilities: our own design.

use std::collections::BTreeSet;

use sqlx::PgConnection;
use uuid::Uuid;

use super::super::receive::identities;
use super::super::{FeedEvent, Identifier, plan};
use super::{APPLY_LOCK, Claimed};
use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;

/// What two changes have in common when their patients are applied together.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Tie {
    Patient(String),
    Person(Uuid),
    Number(String, String),
    Pseudonym(String, String),
}

/// One split a message keeps: the `PERSON`, the kind, the namespace and the value.
type Kept = (Uuid, String, String, String);

/// Adds the pseudonym `one` and who declares it to `ties`.
async fn pseudonym(
    conn: &mut PgConnection,
    one: &Identifier,
    ties: &mut BTreeSet<Tie>,
) -> Result<(), StorageError> {
    let declarers = plan::declarers(conn, one).await?;
    ties.extend(declarers.into_iter().map(Tie::Person));
    let value = one.value.to_ascii_lowercase();
    ties.insert(Tie::Pseudonym(one.system.clone(), value));
    Ok(())
}

/// What ties the patient of `event` to another one, by the change and by the store.
async fn ties(conn: &mut PgConnection, event: &FeedEvent) -> Result<BTreeSet<Tie>, StorageError> {
    let mut ties = BTreeSet::new();
    let mut line: Vec<String> = std::iter::once(event.id.clone())
        .chain(event.replaced_by.clone())
        .collect();
    while let Some(pix) = line.pop() {
        if !ties.insert(Tie::Patient(pix.clone())) {
            continue;
        }
        if let Some(known) = plan::identity(conn, &pix).await? {
            ties.extend(known.person.map(Tie::Person));
            line.extend(known.merged_into);
        }
    }
    let asked: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT p.pix FROM pmir_question q, unnest(q.patients) p (pix) \
         WHERE q.patients && ARRAY[$1::text] ORDER BY p.pix",
    )
    .bind(&event.id)
    .fetch_all(&mut *conn)
    .await?;
    ties.extend(asked.into_iter().map(Tie::Patient));
    for number in &event.identifiers {
        let rows = plan::carried(conn, number).await?;
        ties.extend(rows.into_iter().map(|row| Tie::Person(row.holder)));
        ties.insert(Tie::Number(number.system.clone(), number.value.clone()));
    }
    for one in &event.pseudonyms {
        pseudonym(conn, one, &mut ties).await?;
    }
    for question in &event.questions {
        pseudonym(conn, &question.pseudonym, &mut ties).await?;
    }
    Ok(ties)
}

/// The places of the changes in `tied` by what ties them, each part in message order
/// and the parts by their first change.
fn parted(tied: Vec<BTreeSet<Tie>>) -> Vec<Vec<usize>> {
    let mut parts: Vec<(BTreeSet<Tie>, Vec<usize>)> = Vec::new();
    for (at, ties) in tied.into_iter().enumerate() {
        let (joined, apart): (Vec<_>, Vec<_>) = parts
            .into_iter()
            .partition(|(theirs, _)| !theirs.is_disjoint(&ties));
        let mut part = (ties, vec![at]);
        for (theirs, places) in joined {
            part.0.extend(theirs);
            part.1.extend(places);
        }
        part.1.sort_unstable();
        parts = apart;
        parts.push(part);
    }
    let mut places: Vec<Vec<usize>> = parts.into_iter().map(|(_, places)| places).collect();
    places.sort_unstable();
    places
}

impl FerroEhrService {
    /// Takes the refused `message` apart; `false` when what it says is of patients that
    /// are tied, so it is refused as it is.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer.
    pub(super) async fn take_apart(&self, message: &Claimed) -> Result<bool, ServiceError> {
        if message.events.len() < 2 {
            return Ok(false);
        }
        let mut conn = self.recorded_conn(&self.demographic_pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(APPLY_LOCK)
            .execute(&mut *tx)
            .await
            .map_err(StorageError::from)?;
        // NOTE: our own design, an erasure takes a patient out of the stored changes, so they are
        // read again under the lock.
        let stored: Option<sqlx::types::Json<Vec<FeedEvent>>> = sqlx::query_scalar(
            "SELECT events FROM pmir_message WHERE message_id = $1 AND state = 'received' FOR UPDATE",
        )
        .bind(&message.message_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(StorageError::from)?;
        let Some(sqlx::types::Json(events)) = stored else {
            return Ok(false);
        };
        let mut tied = Vec::with_capacity(events.len());
        for event in &events {
            tied.push(ties(&mut tx, event).await?);
        }
        let parts: Vec<Vec<FeedEvent>> = parted(tied)
            .into_iter()
            .map(|places| {
                let own = places.into_iter().filter_map(|at| events.get(at));
                own.cloned().collect()
            })
            .collect();
        if parts.len() < 2 {
            return Ok(false);
        }
        let kept: Vec<Kept> = sqlx::query_as(
            "DELETE FROM pmir_suppression WHERE message_id = $1 \
             RETURNING holder_id, kind, namespace, value",
        )
        .bind(&message.message_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(StorageError::from)?;
        let mut ids = Vec::with_capacity(parts.len());
        for part in &parts {
            let id = Self::store_part(&mut tx, &message.message_id, ids.is_empty(), part).await?;
            Self::withhold_splits(&mut tx, &id, part).await?;
            ids.push(id);
        }
        Self::keep_unexplained(&mut tx, &ids, &kept).await?;
        self.commit_act_recorded(tx, Vec::new()).await?;
        tracing::warn!(
            message_id = message.message_id,
            parts = parts.len(),
            "an ITI-93 message is refused whole: what nothing ties is worked in by itself"
        );
        Ok(true)
    }

    /// Stores `part` of the message `message_id`: in its own row when it is the `first`,
    /// else in a new one at the same place in the arrival order. Returns the row's id.
    async fn store_part(
        tx: &mut PgConnection,
        message_id: &str,
        first: bool,
        part: &[FeedEvent],
    ) -> Result<String, StorageError> {
        let events = sqlx::types::Json(part);
        if first {
            sqlx::query(
                "UPDATE pmir_message SET events = $2, identities = $3, stopped = 0, leased_by = NULL, \
                 leased_until = NULL WHERE message_id = $1",
            )
            .bind(message_id)
            .bind(events)
            .bind(identities(part))
            .execute(&mut *tx)
            .await?;
            return Ok(message_id.to_owned());
        }
        // NOTE: FHIR R4 §2.24.0.1, an id holds letters, digits, "-" and "." alone, so no
        // MessageHeader.id is that of a part.
        Ok(sqlx::query_scalar(
            "INSERT INTO pmir_message (message_id, sequence, part, received_at, issuer, client_id, \
               state, reason, events, identities, attempts, origin) OVERRIDING SYSTEM VALUE \
             SELECT m.message_id || ':' || n.part, m.sequence, n.part, m.received_at, m.issuer, \
               m.client_id, m.state, m.reason, $2, $3, m.attempts, m.origin \
             FROM pmir_message m, LATERAL (SELECT max(p.part) + 1 AS part FROM pmir_message p \
               WHERE p.sequence = m.sequence) n \
             WHERE m.message_id = $1 RETURNING message_id",
        )
        .bind(message_id)
        .bind(events)
        .bind(identities(part))
        .fetch_one(&mut *tx)
        .await?)
    }

    /// Keeps each split of `kept` that no message of `ids` makes by itself with every one
    /// of them, so it stays closed until all are settled.
    async fn keep_unexplained(
        tx: &mut PgConnection,
        ids: &[String],
        kept: &[Kept],
    ) -> Result<(), StorageError> {
        for (holder, kind, namespace, value) in kept {
            sqlx::query(
                "INSERT INTO pmir_suppression (message_id, holder_id, kind, namespace, value) \
                 SELECT i.id, $2, $3, $4, $5 FROM unnest($1::text[]) i (id) \
                 WHERE NOT EXISTS (SELECT FROM pmir_suppression s WHERE s.message_id = ANY ($1) \
                   AND s.holder_id = $2 AND s.kind = $3 AND s.namespace = $4 AND s.value = $5)",
            )
            .bind(ids)
            .bind(holder)
            .bind(kind)
            .bind(namespace)
            .bind(value)
            .execute(&mut *tx)
            .await?;
        }
        let holders = kept.iter().map(|(holder, ..)| *holder).collect();
        crate::party_binding::grants::caller::store::finish(tx, holders).await
    }

    /// Whether a later message about a patient of `message`, which the upgrade put back,
    /// was applied, so it would roll them back.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer.
    pub(super) async fn is_overtaken(&self, message: &Claimed) -> Result<bool, ServiceError> {
        let mut conn = crate::db::acquire::acquire(&self.demographic_pool).await?;
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM pmir_message WHERE state = 'applied' AND sequence > $1 \
               AND identities && $2)",
        )
        .bind(message.sequence)
        .bind(identities(&message.events))
        .fetch_one(&mut *conn)
        .await
        .map_err(StorageError::from)?)
    }
}

#[cfg(test)]
mod tests {
    use super::{Tie, parted};

    fn patients(ids: &[&str]) -> std::collections::BTreeSet<Tie> {
        ids.iter()
            .map(|id| Tie::Patient((*id).to_owned()))
            .collect()
    }

    #[test]
    fn changes_are_parted_by_what_ties_them_through_others_too() {
        let tied = vec![
            patients(&["a"]),
            patients(&["b", "x"]),
            patients(&["c"]),
            patients(&["d", "y"]),
            patients(&["x", "y"]),
        ];
        assert_eq!(parted(tied), [vec![0], vec![1, 3, 4], vec![2]]);
    }
}

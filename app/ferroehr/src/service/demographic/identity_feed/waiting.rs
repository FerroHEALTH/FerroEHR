// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What of the feed waits for an administrator: a merge, or a pseudonym a `PERSON` does
//! not declare yet, where a `PERSON` of it has a sign-in or a representation (#8867).
//!
//! Both open a record to whoever signs in, so nothing of them is written before the
//! approval ([`super::approval`]): the two patients stay apart, each with their own
//! numbers, and what else the Registry says of them is worked in. No specification
//! governs it: our own design (PMIR 1.6.0 §2:3.93.4.1.3).

use sqlx::PgConnection;
use uuid::Uuid;

use super::body::{SubjectRef, named};
use super::{ChangeKind, FeedEvent, left_out};
use crate::storage::access_projection::EhrSubject;
use crate::storage::error::StorageError;

/// One thing that waits.
#[derive(Clone, PartialEq, Eq, sqlx::FromRow)]
pub(super) struct Wait {
    /// Its id.
    pub(super) id: Uuid,
    /// The merged patient, or the one with the pseudonym.
    pub(super) pix_id: String,
    /// Their `PERSON`.
    pub(super) person_id: Uuid,
    /// The patient a merge names as the survivor.
    pub(super) survivor_pix: Option<String>,
    /// The survivor's `PERSON`.
    pub(super) survivor_person: Option<Uuid>,
    /// The domain of a pseudonym.
    pub(super) namespace: Option<String>,
    /// A pseudonym.
    pub(super) value: Option<String>,
    /// What the digest of it is keyed with, which is never printed.
    pub(super) seal: Uuid,
}

impl Wait {
    /// Whether it is the merge of `merged` into `survivor`, each with their `PERSON`.
    pub(super) fn is_merge(&self, merged: (&str, Uuid), survivor: (&str, Uuid)) -> bool {
        (self.pix_id.as_str(), self.person_id) == merged
            && self.survivor_pix.as_deref().zip(self.survivor_person) == Some(survivor)
    }

    /// Whether it is `pseudonym` for `patient`, with their `PERSON`.
    pub(super) fn is_pseudonym(&self, patient: (&str, Uuid), pseudonym: &SubjectRef) -> bool {
        (self.pix_id.as_str(), self.person_id) == patient
            && self.pseudonym().is_some_and(|own| named(&[own], pseudonym))
    }

    /// The pseudonym that waits; `None` for a merge.
    pub(super) fn pseudonym(&self) -> Option<SubjectRef> {
        self.namespace.clone().zip(self.value.clone())
    }
}

/// Whether one of `persons` has a sign-in, or a representation that is live or still to
/// begin, on either side of it.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn is_protected(
    conn: &mut PgConnection,
    persons: &[Uuid],
) -> Result<bool, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM binding_identifier \
                WHERE party_id = ANY ($1) AND retired_at IS NULL) \
             OR EXISTS (SELECT FROM binding_representation \
                WHERE (representative_id = ANY ($1) OR subject_id = ANY ($1)) \
                  AND retired_at IS NULL AND NOT isempty(validity) \
                  AND (upper_inf(validity) OR upper(validity) > CURRENT_DATE))",
    )
    .bind(persons)
    .fetch_one(&mut *conn)
    .await?)
}

/// What waits as `id`; `None` once it no longer does.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn by_id(conn: &mut PgConnection, id: Uuid) -> Result<Option<Wait>, StorageError> {
    Ok(sqlx::query_as(
        "SELECT id, pix_id, person_id, survivor_pix, survivor_person, namespace, value, seal \
         FROM pmir_waiting WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?)
}

/// The patient `pix` waits to be merged into; `None` when no merge of theirs waits.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn survivor_of(
    conn: &mut PgConnection,
    pix: &str,
) -> Result<Option<String>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT survivor_pix FROM pmir_waiting WHERE pix_id = $1 AND survivor_pix IS NOT NULL",
    )
    .bind(pix)
    .fetch_optional(&mut *conn)
    .await?)
}

/// One thing that waits, with the `PERSON`s whose documents it keeps apart.
#[derive(sqlx::FromRow)]
pub(super) struct KeptApart {
    /// Its id.
    pub(super) id: Uuid,
    /// Since when it waits.
    pub(super) since: jiff_sqlx::Timestamp,
    /// The namespace of the pseudonym that waits; `None` for a merge.
    namespace: Option<String>,
    /// Its value.
    value: Option<String>,
    /// The `PERSON`s of the patients. One the survivor is merged into since is among them.
    pub(super) persons: Vec<Uuid>,
}

impl KeptApart {
    /// The pseudonym that waits; `None` for a merge.
    pub(super) fn pseudonym(&self) -> Option<EhrSubject> {
        let (namespace, value) = (self.namespace.as_deref()?, self.value.as_deref()?);
        Some(EhrSubject::new(namespace, value))
    }
}

/// Everything that waits, by id.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn kept_apart(conn: &mut PgConnection) -> Result<Vec<KeptApart>, StorageError> {
    Ok(sqlx::query_as(
        "WITH RECURSIVE line (waits, pix_id) AS ( \
           SELECT id, survivor_pix FROM pmir_waiting WHERE survivor_pix IS NOT NULL \
           UNION SELECT l.waits, i.merged_into FROM line l \
             JOIN pmir_identity i ON i.pix_id = l.pix_id WHERE i.merged_into IS NOT NULL) \
         SELECT w.id, w.since, w.namespace, w.value, ARRAY( \
             SELECT w.person_id \
             UNION SELECT w.survivor_person WHERE w.survivor_person IS NOT NULL \
             UNION SELECT i.person_id FROM line l JOIN pmir_identity i ON i.pix_id = l.pix_id \
               WHERE l.waits = w.id AND i.person_id IS NOT NULL) AS persons \
         FROM pmir_waiting w ORDER BY w.id",
    )
    .fetch_all(&mut *conn)
    .await?)
}

/// Whether `event` states the merge of its patient that waits, which changes nothing.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn is_restated(
    conn: &mut PgConnection,
    event: &FeedEvent,
) -> Result<bool, StorageError> {
    let states = match event.kind {
        ChangeKind::Merge => true,
        ChangeKind::Create | ChangeKind::Update => event.active == Some(false),
        ChangeKind::Delete | ChangeKind::Unanswered | ChangeKind::Approved => false,
    };
    if !states || event.replaced_by.is_none() {
        return Ok(false);
    }
    Ok(survivor_of(conn, &event.id).await? == event.replaced_by)
}

/// Has the merge of `merged` into `survivor`, each with their `PERSON`, wait since the
/// message `message_id`. One that waits already keeps its id and its time, and another
/// merge of the same patient makes way.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn keep_merge(
    conn: &mut PgConnection,
    message_id: &str,
    merged: (&str, Uuid),
    survivor: (&str, Uuid),
) -> Result<(), StorageError> {
    sqlx::query(
        "DELETE FROM pmir_waiting WHERE pix_id = $1 AND survivor_pix IS NOT NULL \
           AND person_id <> $2",
    )
    .bind(merged.0)
    .bind(merged.1)
    .execute(&mut *conn)
    .await?;
    let id = Uuid::now_v7();
    // The numbers left out (#8878) stay those of this patient, whoever they are merged into.
    let other = sqlx::query(
        "UPDATE pmir_waiting SET id = $1, survivor_pix = $3, survivor_person = $4, \
                message_id = $5, since = now(), seal = gen_random_uuid() \
          WHERE pix_id = $2 AND survivor_pix IS NOT NULL \
            AND (survivor_pix, survivor_person) IS DISTINCT FROM ($3, $4)",
    )
    .bind(id)
    .bind(merged.0)
    .bind(survivor.0)
    .bind(survivor.1)
    .bind(message_id)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if other > 0 {
        return left_out::ask_anew(conn, id).await;
    }
    sqlx::query(
        "INSERT INTO pmir_waiting \
           (id, pix_id, person_id, survivor_pix, survivor_person, message_id) \
         VALUES ($1, $2, $3, $4, $5, $6) \
         ON CONFLICT (pix_id) WHERE survivor_pix IS NOT NULL DO NOTHING",
    )
    .bind(id)
    .bind(merged.0)
    .bind(merged.1)
    .bind(survivor.0)
    .bind(survivor.1)
    .bind(message_id)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Has no merge of `pix` wait any more: it is made, or the Registry states another thing.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn end_merge(conn: &mut PgConnection, pix: &str) -> Result<(), StorageError> {
    sqlx::query("DELETE FROM pmir_waiting WHERE pix_id = $1 AND survivor_pix IS NOT NULL")
        .bind(pix)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Makes the pseudonyms that wait for `patient`, with their `PERSON`, those of `waits`,
/// said by the message `message_id`. One that waits already keeps its id and its time.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn keep_pseudonyms(
    conn: &mut PgConnection,
    message_id: &str,
    patient: (&str, Uuid),
    waits: &[SubjectRef],
) -> Result<(), StorageError> {
    let ids: Vec<Uuid> = waits.iter().map(|_| Uuid::now_v7()).collect();
    let (namespaces, values): (Vec<&str>, Vec<&str>) = waits
        .iter()
        .map(|(namespace, value)| (namespace.as_str(), value.as_str()))
        .unzip();
    sqlx::query(
        "DELETE FROM pmir_waiting p WHERE p.pix_id = $1 AND p.value IS NOT NULL \
           AND (p.person_id <> $2 OR NOT EXISTS ( \
             SELECT FROM unnest($3::text[], $4::text[]) AS w (namespace, value) \
              WHERE w.namespace = p.namespace AND lower(w.value) = lower(p.value)))",
    )
    .bind(patient.0)
    .bind(patient.1)
    .bind(&namespaces)
    .bind(&values)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "INSERT INTO pmir_waiting (id, pix_id, person_id, namespace, value, message_id) \
         SELECT w.id, $1, $2, w.namespace, w.value, $6 \
           FROM unnest($3::uuid[], $4::text[], $5::text[]) AS w (id, namespace, value) \
         ON CONFLICT (pix_id, namespace, lower(value)) WHERE value IS NOT NULL DO NOTHING",
    )
    .bind(patient.0)
    .bind(patient.1)
    .bind(&ids)
    .bind(&namespaces)
    .bind(&values)
    .bind(message_id)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// The merges into the patient `pix` that wait, each by its id and the `PERSON` of its merged
/// patient, also when the one they wait for is merged on into that one or waits for them.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn waiting_into(
    conn: &mut PgConnection,
    pix: &str,
) -> Result<Vec<(Uuid, Uuid)>, StorageError> {
    Ok(sqlx::query_as(
        "WITH RECURSIVE step (pix_id, next) AS ( \
           SELECT pix_id, merged_into FROM pmir_identity WHERE merged_into IS NOT NULL \
           UNION ALL SELECT pix_id, survivor_pix FROM pmir_waiting WHERE survivor_pix IS NOT NULL), \
         line (pix_id) AS (SELECT $1::text \
           UNION SELECT s.pix_id FROM line l JOIN step s ON s.next = l.pix_id) \
         SELECT p.id, p.person_id FROM pmir_waiting p JOIN line l ON l.pix_id = p.survivor_pix",
    )
    .bind(pix)
    .fetch_all(&mut *conn)
    .await?)
}

/// `stated` without what of it waits: the numbers and pseudonyms that stay with a patient
/// who waits to be merged into this one, and the pseudonyms this one waits for. `None`
/// when it states the merge that waits.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn without_waiting(
    conn: &mut PgConnection,
    stated: &FeedEvent,
) -> Result<Option<FeedEvent>, StorageError> {
    if is_restated(conn, stated).await? {
        return Ok(None);
    }
    let merges = waiting_into(conn, &stated.id).await?;
    let persons: Vec<Uuid> = merges.into_iter().map(|(_, person)| person).collect();
    let numbers: Vec<SubjectRef> = sqlx::query_as(
        "SELECT issuer, value FROM binding_patient_identifier \
         WHERE holder_id = ANY($1) AND sign_in IS NOT TRUE",
    )
    .bind(&persons)
    .fetch_all(&mut *conn)
    .await?;
    let pseudonyms: Vec<SubjectRef> = sqlx::query_as(
        "SELECT namespace, subject_id FROM binding_record_subject WHERE holder_id = ANY($2) \
         UNION SELECT namespace, value FROM pmir_waiting WHERE pix_id = $1 AND value IS NOT NULL",
    )
    .bind(&stated.id)
    .bind(&persons)
    .fetch_all(&mut *conn)
    .await?;
    let mut stated = stated.clone();
    stated.identifiers.retain(|one| {
        !numbers
            .iter()
            .any(|(issuer, value)| *issuer == one.system && *value == one.value)
    });
    stated
        .pseudonyms
        .retain(|one| !named(&pseudonyms, &(one.system.clone(), one.value.clone())));
    Ok(Some(stated))
}

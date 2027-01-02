// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The EHRs a set of subject references names, and the markings of their
//! settings.
//!
//! A read of a care relationship reads them to decide each subject it reveals
//! by that subject's record (#6076), and its write to judge its writer at
//! the subject's confidentiality (#6141). No openEHR spec governs it: our own
//! design.

use sqlx::types::Json;
use sqlx::{PgPool, Row as _};

use crate::db::acquire::acquire;
use crate::ids::EhrId;
use crate::storage::access_projection::{EhrSubject, Revision};
use crate::storage::error::StorageError;

/// The EHRs whose subject is one of `subjects`, each with the reference that
/// named it, in EHR order, read in one statement on `uq_ehr_subject`. An
/// empty `subjects` makes no round trip.
///
/// # Errors
/// [`StorageError`] when no connection is free or the read fails.
pub async fn ehrs_of_subjects(
    pool: &PgPool,
    subjects: &[EhrSubject],
) -> Result<Vec<(EhrSubject, EhrId)>, StorageError> {
    if subjects.is_empty() {
        return Ok(Vec::new());
    }
    let (namespaces, ids): (Vec<&str>, Vec<&str>) = subjects
        .iter()
        .map(|subject| (subject.namespace.as_str(), subject.id.as_str()))
        .unzip();
    let rows: Vec<(String, String, EhrId)> = sqlx::query_as(
        "SELECT e.subject_namespace, e.subject_id, e.id \
         FROM unnest($1::text[], $2::text[]) AS s(namespace, id) \
         JOIN ehr e ON e.subject_id = s.id AND e.subject_namespace = s.namespace \
         ORDER BY e.id",
    )
    .bind(&namespaces)
    .bind(&ids)
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(namespace, id, ehr)| (EhrSubject::new(namespace, id), ehr))
        .collect())
}

/// The EHRs whose subject is one of `subjects`, in EHR order, each with the
/// revision of its access settings, which names that subject.
///
/// One statement reads them on `uq_ehr_subject`, so a decision on each EHR
/// rests on the settings the store holds; an empty `subjects` makes no round
/// trip.
///
/// # Errors
/// [`StorageError`] when no connection is free or the read fails.
pub async fn revisions_of_subjects(
    pool: &PgPool,
    subjects: &[EhrSubject],
) -> Result<Vec<(EhrId, Revision)>, StorageError> {
    if subjects.is_empty() {
        return Ok(Vec::new());
    }
    let (namespaces, ids): (Vec<&str>, Vec<&str>) = subjects
        .iter()
        .map(|subject| (subject.namespace.as_str(), subject.id.as_str()))
        .unzip();
    let rows = sqlx::query(
        "SELECT e.id, (SELECT ar.revision FROM access_revision_of ar WHERE ar.ehr_id = e.id) \
                AS access_revision \
         FROM unnest($1::text[], $2::text[]) AS s(namespace, id) \
         JOIN ehr e ON e.subject_id = s.id AND e.subject_namespace = s.namespace \
         ORDER BY e.id",
    )
    .bind(&namespaces)
    .bind(&ids)
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    rows.iter()
        .map(|row| Ok((row.try_get("id")?, Revision::read(row)?)))
        .collect()
}

/// The `marking` of the settings of every EHR whose subject is one of
/// `subjects`, as stored JSON text.
///
/// One statement reads them on `uq_ehr_subject` and the settings' primary
/// key; an EHR whose settings carry no marking yields none, and an empty
/// `subjects` makes no round trip.
///
/// # Errors
/// [`StorageError`] when no connection is free or the read fails.
pub async fn markings_of_subjects(
    pool: &PgPool,
    subjects: &[EhrSubject],
) -> Result<Vec<String>, StorageError> {
    if subjects.is_empty() {
        return Ok(Vec::new());
    }
    let (namespaces, ids): (Vec<&str>, Vec<&str>) = subjects
        .iter()
        .map(|subject| (subject.namespace.as_str(), subject.id.as_str()))
        .unzip();
    Ok(sqlx::query_scalar(
        "SELECT (s.settings -> 'marking')::text \
         FROM unnest($1::text[], $2::text[]) AS r(namespace, id) \
         JOIN ehr e ON e.subject_id = r.id AND e.subject_namespace = r.namespace \
         JOIN access_settings s ON s.ehr_id = e.id \
         WHERE s.settings ? 'marking' \
         ORDER BY e.id",
    )
    .bind(&namespaces)
    .bind(&ids)
    .fetch_all(&mut *acquire(pool).await?)
    .await?)
}

/// The statement of [`subjects_naming`].
///
/// It answers the subjects of the EHRs whose settings facts hold one of `$1`
/// as an element, each probe a JSON array of one party, which the GIN index
/// `ix_access_settings_facts` serves (`PostgreSQL` docs, jsonb Containment
/// and Existence).
pub const SUBJECTS_NAMING_SQL: &str = "SELECT DISTINCT e.subject_namespace, e.subject_id \
     FROM access_settings s JOIN ehr e ON e.id = s.ehr_id \
     WHERE e.subject_id IS NOT NULL AND e.subject_namespace IS NOT NULL \
       AND s.facts @> ANY ($1::jsonb[]) \
     ORDER BY 1, 2";

/// The subjects of the EHRs whose `EHR_ACCESS` settings set aside one of
/// `parties` as a fact.
///
/// They are the EHRs a directive or a gate-keeper may admit a caller acting
/// as one of them to, read in one statement on the settings projection by
/// `ix_access_settings_facts` ([`SUBJECTS_NAMING_SQL`]). An empty `parties`
/// makes no round trip.
///
/// # Errors
/// [`StorageError`] when no connection is free or the read fails.
pub async fn subjects_naming(
    pool: &PgPool,
    parties: &[String],
) -> Result<Vec<EhrSubject>, StorageError> {
    if parties.is_empty() {
        return Ok(Vec::new());
    }
    let rows: Vec<(String, String)> = sqlx::query_as(SUBJECTS_NAMING_SQL)
        .bind(naming_probes(parties))
        .fetch_all(&mut *acquire(pool).await?)
        .await?;
    Ok(rows
        .into_iter()
        .map(|(namespace, id)| EhrSubject::new(namespace, id))
        .collect())
}

/// The probes of [`SUBJECTS_NAMING_SQL`] for `parties`.
///
/// Each is a JSON array holding one party alone, which a facts array
/// contains exactly when the party is one of its elements (`PostgreSQL`
/// docs, jsonb Containment and Existence).
#[must_use]
pub fn naming_probes(parties: &[String]) -> Vec<Json<[&str; 1]>> {
    parties.iter().map(|party| Json([party.as_str()])).collect()
}

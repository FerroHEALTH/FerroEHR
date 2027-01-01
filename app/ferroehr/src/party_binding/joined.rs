// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record joined by a merge nobody confirmed opens to nobody new (#8869): a sign-in or a
//! representation newly given on a `PERSON` that holds one is refused until an
//! administrator confirms the merge.
//!
//! One relation, `joined_holds!`, says which merges a `PERSON` holds a record by, for the
//! refusal here, the fill of a key space, and the administrator's list and confirmation.
//! No specification governs it: our own design (PMIR 1.6.0 §2:3.93.4.1.3).

use std::collections::BTreeSet;

use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::error::refusal::{Clash, Refusal};
use crate::party_binding::BindingMapping;
use crate::party_binding::derive::{Facts, Representation};
use crate::party_binding::protect::judged::{Judged, held_before};
use crate::party_binding::protect::{administrator, fed, rekey};
use crate::storage::error::StorageError;
use crate::storage::version_repo::gate::Prior;
use crate::versioning::SigningCtx;

/// The `WITH` entries `moved`, `taken` and `holds`, after an entry `declared (holder_id,
/// namespace, subject_id)`: each merge that stands, by its `id`, with the `PERSON`
/// `holder_id` that holds a record by it. One into a patient without a `PERSON` moved no record subject and
/// names no survivor's: the survivor takes over the merged patient's, which is in `taken`,
/// and that `PERSON`, or the one a later merge moved its records to, holds them.
macro_rules! joined_holds {
    () => {
        "moved AS ( \
           SELECT DISTINCT m.id, d.holder_id, m.merged_person \
             FROM pmir_merge m \
             CROSS JOIN LATERAL jsonb_array_elements(m.subjects) AS e (subject) \
             JOIN declared d ON d.namespace = e.subject ->> 0 \
              AND lower(d.subject_id) = lower(e.subject ->> 1) \
            WHERE m.reverted_by IS NULL AND d.holder_id IS DISTINCT FROM m.merged_person), \
         taken AS ( \
           SELECT id, merged_person AS person_id FROM pmir_merge \
            WHERE reverted_by IS NULL AND subjects = '[]'::jsonb \
              AND merged_person = COALESCE(survivor_person, merged_person)), \
         holds AS ( \
           SELECT id, holder_id FROM moved \
           UNION SELECT t.id, t.person_id FROM taken t JOIN declared d ON d.holder_id = t.person_id \
           UNION SELECT t.id, v.holder_id FROM moved v \
                   JOIN taken t ON t.person_id = v.merged_person)"
    };
}
pub(crate) use joined_holds;

/// Whether a `binding_representation` row `r` is live or still to begin.
macro_rules! stands {
    () => {
        "r.retired_at IS NULL AND NOT isempty(r.validity) \
         AND (upper_inf(r.validity) OR upper(r.validity) > CURRENT_DATE)"
    };
}

/// The merges the `PERSON` `$1` holds a record by, declaring the subjects `$2` and `$3`, that
/// nobody confirmed. Unless a sign-in is there (`$4`), only where somebody represents it.
const OF_PERSON: &str = concat!(
    "WITH declared AS (SELECT $1::uuid AS holder_id, t.namespace, t.subject_id \
       FROM unnest($2::text[], $3::text[]) AS t (namespace, subject_id)), ",
    joined_holds!(),
    " SELECT m.id FROM holds h JOIN pmir_merge m ON m.id = h.id \
      WHERE h.holder_id = $1 AND m.confirmed_by IS NULL \
        AND ($4 OR EXISTS (SELECT FROM binding_representation r WHERE r.subject_id = $1 AND ",
    stands!(),
    ")) ORDER BY m.applied_at, m.id"
);

/// The merges the `PERSON` `$1` holds a record by that nobody confirmed, when the
/// representation by `$2` for the provider `$3`, `$4`, valid as `$5`, has not ended and
/// none of theirs reaches the record as early already. It holds the head of the `PERSON`, and
/// says whether that is the head its own snapshot saw: a merge it waited for moved it on, and
/// then it is asked again (<https://www.postgresql.org/docs/18/transaction-iso.html#XACT-READ-COMMITTED>).
const OF_REPRESENTED: &str = concat!(
    "WITH head AS MATERIALIZED (SELECT head_sys_version FROM vo_head WHERE vo_id = $1 FOR SHARE), \
     given AS (SELECT datemultirange(party.binding_validity($5::jsonb)) AS validity), \
     declared AS (SELECT holder_id, namespace, subject_id FROM binding_record_subject \
                   WHERE holder_id = $1), ",
    joined_holds!(),
    " SELECT (SELECT head_sys_version FROM head) IS NOT DISTINCT FROM \
             (SELECT head_sys_version FROM vo_head WHERE vo_id = $1) AS seen, \
       ARRAY(SELECT m.id FROM holds h JOIN pmir_merge m ON m.id = h.id CROSS JOIN given g \
      WHERE h.holder_id = $1 AND m.confirmed_by IS NULL AND NOT isempty(g.validity) \
        AND (upper_inf(g.validity) OR upper(g.validity) > CURRENT_DATE) \
        AND NOT EXISTS (SELECT FROM binding_representation r \
             WHERE r.subject_id = $1 AND r.representative_id = $2 \
               AND r.provider_issuer = $3 AND r.provider_id = $4 AND ",
    stands!(),
    " AND (lower_inf(r.validity) OR lower(r.validity) <= CURRENT_DATE \
           OR lower(r.validity) <= lower(g.validity))) \
      ORDER BY m.applied_at, m.id) AS merges"
);

/// Every `PERSON` that holds a record by a merge nobody confirmed, with the merge.
const OF_EVERYBODY: &str = concat!(
    "WITH declared AS (SELECT holder_id, namespace, subject_id FROM binding_record_subject), ",
    joined_holds!(),
    " SELECT h.holder_id, m.id FROM holds h JOIN pmir_merge m ON m.id = h.id \
      WHERE m.confirmed_by IS NULL ORDER BY h.holder_id, m.id"
);

/// The merges a refusal waits for, which its caller's text names only to an administrator.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{} merge(s) of the patient identity feed are not confirmed", merges.len())]
pub(crate) struct Unconfirmed {
    /// Each by its id.
    merges: Vec<Uuid>,
}

/// Judges the version `judged` of a `PERSON`, holding `after`: a sign-in the version before
/// it did not have, or a record subject that one did not declare while somebody signs in as
/// it or represents it. The commit holds its head, so no merge moves a record there.
///
/// # Errors
/// The `409` of a merge nobody confirmed, and a storage failure.
pub(crate) async fn check_person(
    tx: &mut PgConnection,
    ctx: &SigningCtx<'_>,
    judged: Judged,
    after: &Facts,
    prior: Option<&Prior>,
) -> Result<(), ServiceError> {
    let person = judged.vo_id.0;
    let subjects = subjects(after);
    // NOTE: our own design (#8361), a replay after a restore repeats what was judged then, a
    // re-key that closed a lost sign-in among it.
    if subjects.is_empty() || fed::feeds() || rekey::restores(person) {
        return Ok(());
    }
    let before = held_before(tx, ctx.binding, judged, after, prior).await?;
    let keys = keys(ctx.binding, after);
    let held = before
        .as_ref()
        .map_or_default(|before| self::keys(ctx.binding, before));
    let signs_in_anew = !keys.is_subset(&held);
    let had = before.as_ref().map_or_default(self::subjects);
    let declared: Vec<&(String, String)> = if signs_in_anew {
        subjects.iter().collect()
    } else {
        let same = |a: &(String, String), b: &(String, String)| {
            a.0 == b.0 && a.1.to_lowercase() == b.1.to_lowercase()
        };
        subjects
            .iter()
            .filter(|subject| !had.iter().any(|one| same(one, subject)))
            .collect()
    };
    if declared.is_empty() {
        return Ok(());
    }
    let (namespaces, ids): (Vec<&str>, Vec<&str>) = declared
        .into_iter()
        .map(|(namespace, id)| (namespace.as_str(), id.as_str()))
        .unzip();
    let merges: Vec<Uuid> = sqlx::query_scalar(OF_PERSON)
        .bind(person)
        .bind(&namespaces)
        .bind(&ids)
        .bind(!keys.is_empty())
        .fetch_all(&mut *tx)
        .await
        .map_err(StorageError::from)?;
    refused(ctx.binding, person, merges)
}

/// Judges the representation `given` by `representative`, which a relationship of its own
/// states, once nobody can merge into the `PERSON` it represents.
///
/// # Errors
/// The `409` of a merge nobody confirmed, and a storage failure.
pub(crate) async fn check_representation(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
    representative: Uuid,
    given: &Representation,
) -> Result<(), ServiceError> {
    let mut answer = of_represented(tx, representative, given).await?;
    if !answer.0 {
        answer = of_represented(tx, representative, given).await?;
    }
    refused(mapping, given.subject, answer.1)
}

/// Asks [`OF_REPRESENTED`] of the representation `given` by `representative`.
async fn of_represented(
    tx: &mut PgConnection,
    representative: Uuid,
    given: &Representation,
) -> Result<(bool, Vec<Uuid>), StorageError> {
    Ok(sqlx::query_as(OF_REPRESENTED)
        .bind(given.subject)
        .bind(representative)
        .bind(&given.provider.issuer)
        .bind(&given.provider.id)
        .bind(given.validity.as_ref())
        .fetch_one(&mut *tx)
        .await?)
}

/// Every `PERSON` that holds a record by a merge nobody confirmed, with the merge.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn everybody(tx: &mut PgConnection) -> Result<Vec<(Uuid, Uuid)>, StorageError> {
    Ok(sqlx::query_as(OF_EVERYBODY).fetch_all(&mut *tx).await?)
}

/// Keeps, for the administrator's list, when the commit `refused` was refused for a merge
/// nobody confirmed, on a connection of its own after the rollback.
///
/// The refusal stands when this cannot be written, which is logged.
pub(crate) async fn note_refused(pool: &PgPool, refused: &ServiceError) {
    let ServiceError::Conflict(refusal) = refused else {
        return;
    };
    let Some(waits) =
        std::error::Error::source(refusal).and_then(|source| source.downcast_ref::<Unconfirmed>())
    else {
        return;
    };
    if let Err(error) = note(pool, &waits.merges).await {
        tracing::warn!(
            error = %crate::error::ErrorChain::new(&error),
            "a refusal for a merge nobody confirmed could not be kept for the list"
        );
    }
}

/// Writes that a commit was refused now for `merges`.
async fn note(pool: &PgPool, merges: &[Uuid]) -> Result<(), StorageError> {
    let mut conn = acquire(pool).await?;
    sqlx::query(
        "UPDATE pmir_merge SET refused_at = now() WHERE id = ANY ($1) AND confirmed_by IS NULL",
    )
    .bind(merges)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// The refusal on `person` for `merges`, when there is one. Only an administrator reads
/// that it is a merge, and which.
fn refused(mapping: &BindingMapping, person: Uuid, merges: Vec<Uuid>) -> Result<(), ServiceError> {
    if merges.is_empty() {
        return Ok(());
    }
    let message = if administrator(mapping) {
        let ids: Vec<String> = merges.iter().map(Uuid::to_string).collect();
        format!(
            "PERSON {person} holds a record joined by a merge nobody confirmed, {}: it gets no \
             sign-in and no representative until then, and nothing was written. Look at it with \
             `ferroehr pmir approve`, which confirms it, or have it undone at the Registry",
            ids.join(" and ")
        )
    } else {
        "the record of this PERSON waits for an administrator; nothing was written".to_owned()
    };
    Err(ServiceError::Conflict(
        Refusal::new(Clash::Unconfirmed, message).with_source(Unconfirmed { merges }),
    ))
}

/// The binding keys of a `PERSON` of a mapped template, each with its issuer.
pub(crate) fn keys(mapping: &BindingMapping, facts: &Facts) -> BTreeSet<(String, String)> {
    if !facts
        .template
        .as_ref()
        .is_some_and(|template| mapping.persons.contains_key(template))
    {
        return BTreeSet::new();
    }
    facts
        .identifiers
        .iter()
        .filter(|(selector, _)| *selector == "key")
        .map(|(_, identifier)| (identifier.issuer.clone(), identifier.canonical()))
        .collect()
}

/// The record subjects `facts` declares.
fn subjects(facts: &Facts) -> Vec<(String, String)> {
    facts
        .grants
        .subjects
        .iter()
        .map(|one| (one.subject.namespace.clone(), one.subject.id.clone()))
        .collect()
}

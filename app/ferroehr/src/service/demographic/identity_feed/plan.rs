// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the store holds about the identities a PMIR message names: the
//! `PERSON` each is bound to, the merge it stands in, and the patient
//! identifiers its `PERSON` carries that the Registry no longer announces.
//!
//! Receipt reads these to decide what stops resolving at once, and the apply
//! reads them to decide what moves. Which `PERSON` an identity is bound to is
//! [`super::owner`]'s.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 1): the stored canonical party body a \
              state read back is held against"
)]

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use super::body::{SubjectRef, named};
use super::question::Placed;
use super::{ChangeKind, FeedEvent, Identifier, Refusal, left_out, number, waiting};
use crate::party_binding::grants::caller::patient::{self, CarriedRow};
use crate::storage::error::StorageError;

/// What the store holds about one identity.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Identity {
    /// The `PERSON` it is bound to.
    pub(super) person: Option<Uuid>,
    /// The identity it is merged into.
    pub(super) merged_into: Option<String>,
    /// Whether the `PERSON` it was bound to was erased, after which the feed makes
    /// none for it (#8686).
    pub(super) erased: bool,
}

/// The identity `pix_id`, read on `conn`; `None` when the feed never named
/// it.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn identity(
    conn: &mut PgConnection,
    pix_id: &str,
) -> Result<Option<Identity>, StorageError> {
    let row: Option<(Option<Uuid>, Option<String>, bool)> = sqlx::query_as(
        "SELECT person_id, merged_into, erased_at IS NOT NULL FROM pmir_identity WHERE pix_id = $1",
    )
    .bind(pix_id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row.map(|(person, merged_into, erased)| Identity {
        person,
        merged_into,
        erased,
    }))
}

/// The identity bound to the `PERSON` `person`, the one not merged first,
/// read on `conn`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn identity_of(
    conn: &mut PgConnection,
    person: Uuid,
) -> Result<Option<String>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT pix_id FROM pmir_identity WHERE person_id = $1 \
             ORDER BY merged_into IS NOT NULL, pix_id LIMIT 1",
    )
    .bind(person)
    .fetch_optional(&mut *conn)
    .await?)
}

/// The rows of every `PERSON` that carries `identifier`, split or not. A sign-in's is no
/// number of a patient, whatever its issuer and value (#8867).
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn carried(
    conn: &mut PgConnection,
    identifier: &Identifier,
) -> Result<Vec<CarriedRow>, StorageError> {
    patient::carried(conn, &identifier.system, &identifier.value).await
}

/// Every `PERSON` that declares `pseudonym` as a record subject, split or not,
/// its id in the case it is written in, in lower and in upper case.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn declarers(
    conn: &mut PgConnection,
    pseudonym: &Identifier,
) -> Result<Vec<Uuid>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT holder_id FROM binding_record_subject \
         WHERE namespace = $1 AND subject_id IN ($2, lower($2), upper($2))",
    )
    .bind(&pseudonym.system)
    .bind(&pseudonym.value)
    .fetch_all(&mut *conn)
    .await?)
}

/// Why a binding could not be read.
#[derive(Debug, thiserror::Error)]
pub(super) enum Resolved {
    /// The store did not answer.
    #[error(transparent)]
    Storage(#[from] StorageError),
    /// The message cannot be applied.
    #[error(transparent)]
    Refused(Refusal),
}

/// One patient identifier row of a `PERSON`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Row {
    /// The issuer.
    pub(super) issuer: String,
    /// The id as stored.
    pub(super) value: String,
    /// The `DV_IDENTIFIER` type, empty when it names none.
    pub(super) identifier_type: String,
}

/// The patient identifier rows of `person` that match none of `announced`
/// by value, without a sign-in's; every such row for an empty `announced`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn unannounced(
    conn: &mut PgConnection,
    person: Uuid,
    announced: &[Identifier],
) -> Result<Vec<Row>, StorageError> {
    let issuers: Vec<&str> = announced.iter().map(|i| i.system.as_str()).collect();
    let values: Vec<&str> = announced.iter().map(|i| i.value.as_str()).collect();
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT b.issuer, b.value, b.identifier_type FROM binding_patient_identifier b \
         WHERE b.holder_id = $1 AND b.sign_in IS NOT TRUE \
           AND NOT EXISTS (SELECT 1 FROM unnest($2::text[], $3::text[]) AS a(issuer, value) \
             WHERE a.issuer = b.issuer AND a.value = b.value) \
         ORDER BY b.ordinal",
    )
    .bind(person)
    .bind(&issuers)
    .bind(&values)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(issuer, value, identifier_type)| Row {
            issuer,
            value,
            identifier_type,
        })
        .collect())
}

/// Whether what `stated` says of an identity is not what the store holds of it
/// as `known`: the merge it stands in, or, for one that stands alone, the
/// identifiers and pseudonyms its `PERSON` carries. A number it waits for while another
/// patient has it (`number`) is no difference, and nothing that waits for an
/// administrator is (`waiting`).
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn differs(
    conn: &mut PgConnection,
    known: &Identity,
    stated: &FeedEvent,
) -> Result<bool, StorageError> {
    let merge = stated.kind == ChangeKind::Merge;
    if !merge && *known == Identity::default() {
        return Ok(false);
    }
    let Some(stated) = &waiting::without_waiting(conn, stated).await? else {
        return left_out::comes_back(conn, stated).await;
    };
    let stated = &number::without_claimed(conn, stated).await?;
    if moves(conn, known, stated).await? {
        return Ok(true);
    }
    let Some(person) = known.person.filter(|_| !merge) else {
        return Ok(false);
    };
    for pseudonym in &stated.pseudonyms {
        if !declarers(conn, pseudonym).await?.contains(&person) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `stated` moves an identity or an identifier the store holds: it merges
/// `known` or takes it out of its merge, or its `PERSON`, or the one it would be
/// bound to, does not carry just the identifiers it states.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn moves(
    conn: &mut PgConnection,
    known: &Identity,
    stated: &FeedEvent,
) -> Result<bool, StorageError> {
    if stated.kind == ChangeKind::Merge {
        return Ok(known.merged_into != stated.replaced_by);
    }
    if known.merged_into.is_some() {
        return Ok(true);
    }
    let Some(person) = known.person else {
        for identifier in &stated.identifiers {
            if !carried(conn, identifier).await?.is_empty() {
                return Ok(true);
            }
        }
        return Ok(false);
    };
    // A delete leaves its PERSON none, whichever its entry names.
    if stated.kind == ChangeKind::Delete {
        return Ok(true);
    }
    if !unannounced(conn, person, &stated.identifiers)
        .await?
        .is_empty()
    {
        return Ok(true);
    }
    for identifier in &stated.identifiers {
        let rows = carried(conn, identifier).await?;
        if !rows.iter().any(|row| row.holder == person) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The other identities whose `PERSON` carries one of `identifiers`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn carriers(
    conn: &mut PgConnection,
    known: &Identity,
    identifiers: &[Identifier],
) -> Result<BTreeSet<String>, StorageError> {
    let mut found = BTreeSet::new();
    for identifier in identifiers {
        for row in carried(conn, identifier).await? {
            if Some(row.holder) != known.person
                && let Some(pix) = identity_of(conn, row.holder).await?
            {
                found.insert(pix);
            }
        }
    }
    Ok(found)
}

/// The identity `pix` stands for now: the last survivor of the merges it is in, or
/// itself.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn stands_for(conn: &mut PgConnection, pix: &str) -> Result<String, StorageError> {
    let mut stands = pix.to_owned();
    while let Some(survivor) = identity(conn, &stands)
        .await?
        .and_then(|identity| identity.merged_into)
    {
        stands = survivor;
    }
    Ok(stands)
}

/// The merge of `merged_pix` that stands unreverted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StandingMerge {
    /// Its id.
    pub(super) id: Uuid,
    /// The identity it merged into.
    pub(super) survivor_pix: String,
    /// The merged identity's `PERSON`.
    pub(super) merged_person: Option<Uuid>,
    /// The survivor's `PERSON`.
    pub(super) survivor_person: Option<Uuid>,
    /// The record subjects it moved.
    pub(super) subjects: Vec<SubjectRef>,
}

/// A `pmir_merge` row as [`standing_merge`] reads it.
type MergeRow = (
    Uuid,
    String,
    Option<Uuid>,
    Option<Uuid>,
    sqlx::types::Json<Vec<SubjectRef>>,
);

/// The merge of `merged_pix` that stands unreverted, read on `conn`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure, or a stored subject list
/// that does not read.
pub(super) async fn standing_merge(
    conn: &mut PgConnection,
    merged_pix: &str,
) -> Result<Option<StandingMerge>, StorageError> {
    let row: Option<MergeRow> = sqlx::query_as(
        "SELECT id, survivor_pix, merged_person, survivor_person, subjects FROM pmir_merge \
             WHERE merged_pix = $1 AND reverted_by IS NULL",
    )
    .bind(merged_pix)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row.map(
        |(id, survivor_pix, merged_person, survivor_person, subjects)| StandingMerge {
            id,
            survivor_pix,
            merged_person,
            survivor_person,
            subjects: subjects.0,
        },
    ))
}

/// Where the record subjects of a standing merge are now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Trail {
    /// The subjects by the `PERSON` that holds them.
    pub(super) homes: BTreeMap<Uuid, Vec<SubjectRef>>,
    /// The later standing merges that moved some of them on, in order.
    pub(super) onward: Vec<StandingMerge>,
}

/// Follows the record subjects `merge` moved to where the merges of its
/// survivor, and of that one's, took them. A merge into an identity without a
/// `PERSON` moved none and left the merged one's `PERSON` with it, so its
/// subjects are followed from the merge that took them off that `PERSON`.
///
/// Only a merge that lists a subject moves it on, so a `PERSON` that declares
/// one otherwise is never named. A merge is applied into an identity that is
/// not merged, so the merges never form a circle and the walk ends.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn trail(
    conn: &mut PgConnection,
    merge: &StandingMerge,
) -> Result<Trail, StorageError> {
    let mut trail = Trail::default();
    let mut held = merge.subjects.clone();
    let mut holder = merge.survivor_person;
    let mut survivor = merge.survivor_pix.clone();
    if let Some(lent) = super::owner::lent(conn, merge).await?
        && let Some(next) = moved_off(conn, lent.person, &survivor).await?
    {
        held.extend(next.subjects.iter().cloned());
        held.retain(|subject| !named(&lent.brought, subject));
        holder = next.survivor_person;
        survivor.clone_from(&next.survivor_pix);
        if !held.is_empty() {
            trail.onward.push(next);
        }
    }
    while let Some(person) = holder
        && !held.is_empty()
    {
        let next = moving_merge(conn, &survivor).await?;
        let (gone, stays): (Vec<SubjectRef>, Vec<SubjectRef>) =
            held.into_iter().partition(|subject| {
                next.as_ref()
                    .is_some_and(|next| named(&next.subjects, subject))
            });
        if !stays.is_empty() {
            trail.homes.entry(person).or_default().extend(stays);
        }
        held = gone;
        let Some(next) = next else { break };
        holder = next.survivor_person;
        survivor.clone_from(&next.survivor_pix);
        if !held.is_empty() {
            trail.onward.push(next);
        }
    }
    Ok(trail)
}

/// The first standing merge, from that of `survivor` on, into an identity with a
/// `PERSON`: one into an identity without moved nothing.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
async fn moving_merge(
    conn: &mut PgConnection,
    survivor: &str,
) -> Result<Option<StandingMerge>, StorageError> {
    let mut next = standing_merge(conn, survivor).await?;
    while let Some(merge) = &next
        && merge.survivor_person.is_none()
    {
        next = standing_merge(conn, &merge.survivor_pix).await?;
    }
    Ok(next)
}

/// The record subjects the merges into `pix` brought and a later merge took on, by
/// the `PERSON` that holds them now.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn passed_on(
    conn: &mut PgConnection,
    pix: &str,
) -> Result<BTreeMap<Uuid, Vec<SubjectRef>>, StorageError> {
    let merged: Vec<String> = sqlx::query_scalar(
        "SELECT merged_pix FROM pmir_merge WHERE survivor_pix = $1 AND reverted_by IS NULL \
         ORDER BY merged_pix",
    )
    .bind(pix)
    .fetch_all(&mut *conn)
    .await?;
    let mut passed: BTreeMap<Uuid, Vec<SubjectRef>> = BTreeMap::new();
    for merged in merged {
        let Some(merge) = standing_merge(conn, &merged).await? else {
            continue;
        };
        for (holder, subjects) in trail(conn, &merge).await?.homes {
            if Some(holder) != merge.survivor_person {
                passed.entry(holder).or_default().extend(subjects);
            }
        }
    }
    Ok(passed)
}

/// The first standing merge, from that of `survivor` on, that took the record
/// subjects of the `PERSON` `lent` to another one.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
async fn moved_off(
    conn: &mut PgConnection,
    lent: Uuid,
    survivor: &str,
) -> Result<Option<StandingMerge>, StorageError> {
    let mut next = standing_merge(conn, survivor).await?;
    while let Some(merge) = next {
        if merge.merged_person != Some(lent) {
            break;
        }
        if merge.survivor_person.is_some_and(|person| person != lent) {
            return Ok(Some(merge));
        }
        next = standing_merge(conn, &merge.survivor_pix).await?;
    }
    Ok(None)
}

/// The record subjects the merges into an identity moved to it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct MovedIn {
    /// Those of the merges that stand.
    pub(super) standing: Vec<SubjectRef>,
    /// Those of the merges that were reverted.
    pub(super) reverted: Vec<SubjectRef>,
}

/// The record subjects the merges into `survivor_pix` moved to it.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn moved_into(
    conn: &mut PgConnection,
    survivor_pix: &str,
) -> Result<MovedIn, StorageError> {
    let rows: Vec<(sqlx::types::Json<Vec<SubjectRef>>, bool)> = sqlx::query_as(
        "SELECT subjects, reverted_by IS NULL FROM pmir_merge WHERE survivor_pix = $1",
    )
    .bind(survivor_pix)
    .fetch_all(&mut *conn)
    .await?;
    let mut moved = MovedIn::default();
    for (subjects, stands) in rows {
        if stands {
            moved.standing.extend(subjects.0);
        } else {
            moved.reverted.extend(subjects.0);
        }
    }
    Ok(moved)
}

/// Those of `declarers`, the `PERSON`s that declare the pseudonym `held`, that do not
/// have it: once its holder is named, or nobody can have it, each one that is not of the
/// holder, and else those of the patients whose own word says so. A patient's `PERSON`s
/// are those of their identity and of the survivors it stands merged into.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn declared_astray(
    conn: &mut PgConnection,
    held: &Placed,
    declarers: &[Uuid],
) -> Result<Vec<Uuid>, StorageError> {
    Ok(sqlx::query_scalar(
        "WITH RECURSIVE line (pix_id, person_id, merged_into, has) AS ( \
           SELECT pix_id, person_id, merged_into, pix_id IS NOT DISTINCT FROM $2 \
             FROM pmir_identity WHERE pix_id = $2 OR pix_id = ANY ($3) \
           UNION SELECT i.pix_id, i.person_id, i.merged_into, l.has FROM pmir_identity i \
             JOIN line l ON i.pix_id = l.merged_into) \
         SELECT d.id FROM unnest($1::uuid[]) d (id) \
         WHERE NOT EXISTS (SELECT FROM line l WHERE l.has AND l.person_id = d.id) \
           AND ($4 OR EXISTS (SELECT FROM line l WHERE NOT l.has AND l.person_id = d.id)) \
         ORDER BY d.id",
    )
    .bind(declarers)
    .bind(&held.holder)
    .bind(&held.without)
    .bind(held.holder.is_some() || held.nobodys)
    .fetch_all(&mut *conn)
    .await?)
}

/// The one `DV_IDENTIFIER.type` the patient `PERSON`s carry identifiers of
/// `issuer` with, so a linked identifier is written as its domain's others
/// are; `None` when they carry none
/// or more than one.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn domain_type(
    conn: &mut PgConnection,
    issuer: &str,
) -> Result<Option<String>, StorageError> {
    let types: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT identifier_type FROM binding_patient_identifier WHERE issuer = $1 \
           AND sign_in IS NOT TRUE ORDER BY 1 LIMIT 2",
    )
    .bind(issuer)
    .fetch_all(&mut *conn)
    .await?;
    Ok(match types.as_slice() {
        [one] => Some(one.clone()),
        _ => None,
    })
}

/// The template and the stored body of the `PERSON` `person` as it stands;
/// `None` when it is deleted or gone.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure, a body that is not JSON
/// included.
pub(super) async fn stored(
    conn: &mut PgConnection,
    person: Uuid,
) -> Result<Option<(String, Value)>, StorageError> {
    let body: Option<sqlx::types::Json<Value>> = sqlx::query_scalar(
        "SELECT v.body::json FROM vo_head h \
         JOIN version v ON v.tier = h.tier AND v.vo_id = h.vo_id \
                       AND v.sys_version = h.trunk_head_sys_version \
         WHERE h.vo_id = $1 AND h.kind = 'PERSON' AND v.body IS NOT NULL",
    )
    .bind(person)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(body.map(|body| {
        let template = body
            .pointer("/archetype_details/template_id/value")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        (template, body.0)
    }))
}

/// Whether the `PERSON` of one of the identities `same`, or of one that stands merged
/// into one of them, was erased here. After a restore the register of erased parties may
/// name one the feed does not know, by its digest (#8696).
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn erased(conn: &mut PgConnection, same: &[&str]) -> Result<bool, StorageError> {
    Ok(sqlx::query_scalar(
        "WITH RECURSIVE line (pix) AS ( \
             SELECT unnest($1::text[]) \
             UNION SELECT i.pix_id FROM pmir_identity i JOIN line l ON i.merged_into = l.pix) \
         SELECT EXISTS (SELECT 1 FROM pmir_identity i JOIN line l ON i.pix_id = l.pix \
                         WHERE i.erased_at IS NOT NULL) \
             OR EXISTS (SELECT 1 FROM line l JOIN party_deletion d \
                           ON d.vo_id = pmir_identity_digest(l.pix) \
                         WHERE NOT EXISTS (SELECT 1 FROM pmir_identity i \
                                            WHERE i.pix_id = l.pix))",
    )
    .bind(same)
    .fetch_one(&mut *conn)
    .await?)
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whose a `PERSON` is: the one patient among the identities bound to it.
//!
//! A merged identity stands for its survivor, so the identities of one line of
//! merges are one patient. A `PERSON` names the records of its patient, so an
//! identity is bound to one that is nobody's or its own and never to another
//! patient's, whatever identifier that one carries. Where two patients are bound
//! to one `PERSON`, as a release before this rule could leave them, no message
//! says whose it is: every use of it is refused, and neither is chosen. No
//! specification governs these rules: our own design (PMIR 1.6.0
//! §2:3.93.4.1.3).

use std::collections::BTreeSet;

use sqlx::PgConnection;
use uuid::Uuid;

use super::body::SubjectRef;
use super::plan::{self, Identity, Resolved, StandingMerge};
use super::{Identifier, Refusal};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;

/// The patients the identities bound to the `PERSON` `$1` stand for, two at the
/// most.
const PATIENTS: &str = "WITH RECURSIVE line (pix_id, merged_into) AS ( \
       SELECT pix_id, merged_into FROM pmir_identity WHERE person_id = $1 \
       UNION \
       SELECT i.pix_id, i.merged_into \
       FROM line JOIN pmir_identity i ON i.pix_id = line.merged_into) \
     SELECT pix_id FROM line WHERE merged_into IS NULL ORDER BY pix_id LIMIT 2";

/// How many `PERSON`s are bound to identities of more than one patient.
const SHARED: &str = "WITH RECURSIVE line (person_id, pix_id, merged_into) AS ( \
       SELECT person_id, pix_id, merged_into FROM pmir_identity WHERE person_id IS NOT NULL \
       UNION \
       SELECT line.person_id, i.pix_id, i.merged_into \
       FROM line JOIN pmir_identity i ON i.pix_id = line.merged_into) \
     SELECT count(*) FROM (SELECT person_id FROM line WHERE merged_into IS NULL \
       GROUP BY person_id HAVING count(*) > 1) shared";

/// The patient `person` is of, as the identity that stands for them; `None` when
/// it is nobody's.
///
/// # Errors
/// [`Refusal::Ambiguous`] when it is of more than one, and a storage failure as
/// [`Resolved::Storage`].
async fn patient(conn: &mut PgConnection, person: Uuid) -> Result<Option<String>, Resolved> {
    let mut patients: Vec<String> = sqlx::query_scalar(PATIENTS)
        .bind(person)
        .fetch_all(&mut *conn)
        .await
        .map_err(StorageError::from)?;
    let one = patients.pop();
    if patients.is_empty() {
        Ok(one)
    } else {
        Err(Resolved::Refused(Refusal::Ambiguous))
    }
}

/// The identity bound to `person`, the one not merged where several of one
/// patient are; `None` when none is.
///
/// # Errors
/// As [`patient`].
pub(super) async fn of(conn: &mut PgConnection, person: Uuid) -> Result<Option<String>, Resolved> {
    if patient(conn, person).await?.is_none() {
        return Ok(None);
    }
    Ok(plan::identity_of(conn, person).await?)
}

/// The `PERSON` of the identity `pix`, which stands unmerged and the store holds
/// as `known`: its binding, or else the one `PERSON` other than `exclude` that
/// carries one of `identifiers` and is nobody's or of an identity merged into
/// `pix`.
///
/// # Errors
/// [`Refusal::Ambiguous`] when more than one is, or when one of them or the
/// binding is of two patients; a storage failure as [`Resolved::Storage`].
pub(super) async fn resolve(
    conn: &mut PgConnection,
    pix: &str,
    known: Option<&Identity>,
    identifiers: &[Identifier],
    exclude: Option<Uuid>,
) -> Result<Option<Uuid>, Resolved> {
    if let Some(person) = known.and_then(|identity| identity.person) {
        patient(conn, person).await?;
        return Ok(Some(person));
    }
    let mut holders = BTreeSet::new();
    for identifier in identifiers {
        for row in plan::carried(conn, identifier).await? {
            if Some(row.holder) != exclude {
                holders.insert(row.holder);
            }
        }
    }
    let mut found = None;
    for holder in holders {
        if patient(conn, holder).await?.is_some_and(|of| of != pix) {
            continue;
        }
        if found.replace(holder).is_some() {
            return Err(Resolved::Refused(Refusal::Ambiguous));
        }
    }
    Ok(found)
}

/// What a merge into an identity without a `PERSON` left with its survivors: the
/// merged identity's own `PERSON`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Lent {
    /// The `PERSON`.
    pub(super) person: Uuid,
    /// The survivors, one after the other, that are bound to it.
    pub(super) to: Vec<String>,
    /// The record subjects other merges brought to them, which are not the
    /// merged identity's.
    pub(super) brought: Vec<SubjectRef>,
}

/// What the standing `merge` lent; `None` when its survivor had a `PERSON` or
/// the merged identity had none.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn lent(
    conn: &mut PgConnection,
    merge: &StandingMerge,
) -> Result<Option<Lent>, StorageError> {
    let (Some(person), None) = (merge.merged_person, merge.survivor_person) else {
        return Ok(None);
    };
    let mut lent = Lent {
        person,
        to: Vec::new(),
        brought: Vec::new(),
    };
    let mut next = Some(merge.survivor_pix.clone());
    while let Some(pix) = next {
        let Some(survivor) = plan::identity(conn, &pix).await? else {
            break;
        };
        if survivor.person == Some(person) {
            lent.brought
                .extend(plan::moved_into(conn, &pix).await?.standing);
            lent.to.push(pix);
        }
        next = survivor.merged_into;
    }
    Ok(Some(lent))
}

/// Whether the `PERSON` `person` the identity `pix` is bound to is that of an
/// identity merged into it, which keeps it when the merge is undone.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn borrowed(
    conn: &mut PgConnection,
    pix: &str,
    person: Uuid,
) -> Result<bool, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM pmir_merge WHERE survivor_pix = $1 AND merged_person = $2 \
           AND survivor_person IS NULL AND reverted_by IS NULL)",
    )
    .bind(pix)
    .bind(person)
    .fetch_one(&mut *conn)
    .await?)
}

impl FerroEhrService {
    /// How many `PERSON`s two or more patients of the Registry are bound to, each
    /// a fault a release before the rule of one patient left for an operator.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer.
    pub async fn pmir_shared_persons(&self) -> Result<i64, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        Ok(sqlx::query_scalar(SHARED)
            .fetch_one(&mut *conn)
            .await
            .map_err(StorageError::from)?)
    }
}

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
use super::holders::Holders;
use super::plan::{self, Identity, Resolved, Row, StandingMerge};
use super::{ChangeKind, FeedEvent, Identifier, Refusal};
use crate::party_binding::grants::caller::patient::CarriedRow;
use crate::storage::error::StorageError;

/// The patients the identities bound to the `PERSON` `$1` stand for, two at the
/// most.
const PATIENTS: &str = "WITH RECURSIVE line (pix_id, merged_into) AS ( \
       SELECT pix_id, merged_into FROM pmir_identity WHERE person_id = $1 \
       UNION \
       SELECT i.pix_id, i.merged_into \
       FROM line JOIN pmir_identity i ON i.pix_id = line.merged_into) \
     SELECT pix_id FROM line WHERE merged_into IS NULL ORDER BY pix_id LIMIT 2";

/// The patient `person` is of, as the identity that stands for them; `None` when
/// it is nobody's.
///
/// # Errors
/// [`Refusal::Ambiguous`] when it is of more than one, and a storage failure as
/// [`Resolved::Storage`].
pub(super) async fn patient(
    conn: &mut PgConnection,
    person: Uuid,
) -> Result<Option<String>, Resolved> {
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

/// An identity as a message announces it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Announced<'a> {
    /// The Registry's `Patient.id`.
    pub(super) pix: &'a str,
    /// The identifiers it is looked for by.
    pub(super) identifiers: &'a [Identifier],
    /// The pseudonyms announced with them.
    pub(super) pseudonyms: &'a [Identifier],
    /// Every change of the message.
    pub(super) events: &'a [FeedEvent],
    /// Whose the Registry says the identifiers are it was asked about.
    pub(super) holders: &'a Holders,
}

impl<'a> Announced<'a> {
    /// The identity `event` is about, as `events` announce it.
    pub(super) fn by(event: &'a FeedEvent, events: &'a [FeedEvent], holders: &'a Holders) -> Self {
        Self {
            pix: &event.id,
            identifiers: &event.identifiers,
            pseudonyms: &event.pseudonyms,
            events,
            holders,
        }
    }

    /// Every identifier the message gives the patient this identity is of: its own,
    /// and those of an identity it merges with this one.
    fn of_patient(&self) -> Vec<Identifier> {
        let own = stands_for(self.events, self.pix);
        self.events
            .iter()
            .filter(|event| stands_for(self.events, &event.id) == own)
            .flat_map(|event| &event.identifiers)
            .chain(self.identifiers)
            .cloned()
            .collect()
    }
}

/// The identity that stands for `pix` once the merges of `events` are made.
pub(super) fn stands_for<'a>(events: &'a [FeedEvent], pix: &'a str) -> &'a str {
    line(events, pix).last().unwrap_or(pix)
}

/// The patients `events` merge `pix` into, one after the other.
pub(super) fn line<'a>(
    events: &'a [FeedEvent],
    pix: &'a str,
) -> impl Iterator<Item = &'a str> + use<'a> {
    let into = move |pix: &str| -> Option<&'a str> {
        events
            .iter()
            .find(|event| event.kind == ChangeKind::Merge && event.id == pix)
            .and_then(|event| event.replaced_by.as_deref())
    };
    std::iter::successors(into(pix), move |next| into(next)).take(events.len())
}

/// The `PERSON`s that carry an identifier of an identity bound to none.
#[derive(Debug, Default)]
struct Carrying {
    /// Those that are nobody's or of an identity merged into it.
    theirs: Vec<Uuid>,
    /// Those that are nobody's and may as well be another patient's.
    doubted: Vec<Uuid>,
    /// Whether one is of two patients.
    shared: bool,
}

/// The `PERSON`s other than `exclude` that carry an identifier of `announced`,
/// without those of another patient.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
async fn carrying(
    conn: &mut PgConnection,
    announced: Announced<'_>,
    exclude: Option<Uuid>,
) -> Result<Carrying, StorageError> {
    let own = stands_for(announced.events, announced.pix);
    let mut carrying = Carrying::default();
    for holder in carriers(conn, announced.identifiers).await? {
        if Some(holder) == exclude {
            continue;
        }
        match patient(conn, holder).await {
            Ok(Some(of)) if of != announced.pix => {}
            Ok(Some(_)) => carrying.theirs.push(holder),
            Ok(None) => {
                let rows = left(conn, announced, holder).await?;
                if rows
                    .iter()
                    .any(|row| announced.holders.may_be_anothers(row, own))
                {
                    carrying.doubted.push(holder);
                } else {
                    carrying.theirs.push(holder);
                }
            }
            Err(Resolved::Refused(_)) => carrying.shared = true,
            Err(Resolved::Storage(error)) => return Err(error),
        }
    }
    Ok(carrying)
}

/// The `PERSON`s that carry one of `identifiers`.
async fn carriers(
    conn: &mut PgConnection,
    identifiers: &[Identifier],
) -> Result<BTreeSet<Uuid>, StorageError> {
    let mut holders = BTreeSet::new();
    for identifier in identifiers {
        let rows = plan::carried(conn, identifier).await?;
        holders.extend(rows.into_iter().map(|row| row.holder));
    }
    Ok(holders)
}

/// The identifiers of `person`, which is nobody's, that the message does not give the
/// patient `announced` is of; none when it declares a pseudonym announced with them,
/// which says whose it is.
async fn left(
    conn: &mut PgConnection,
    announced: Announced<'_>,
    person: Uuid,
) -> Result<Vec<Row>, StorageError> {
    for pseudonym in announced.pseudonyms {
        if plan::declarers(conn, pseudonym).await?.contains(&person) {
            return Ok(Vec::new());
        }
    }
    plan::unannounced(conn, person, &announced.of_patient()).await
}

/// The identifiers the message does not explain, for each `PERSON` of nobody that
/// carries one of `announced` and another besides.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn unexplained(
    conn: &mut PgConnection,
    announced: Announced<'_>,
) -> Result<Vec<Vec<Row>>, StorageError> {
    let mut unexplained = Vec::new();
    for person in carriers(conn, announced.identifiers).await? {
        if plan::identity_of(conn, person).await?.is_none() {
            let rows = left(conn, announced, person).await?;
            if !rows.is_empty() {
                unexplained.push(rows);
            }
        }
    }
    Ok(unexplained)
}

/// The identifiers of `announced` that a `PERSON` of nobody carries and not `own`, the
/// `PERSON` of the patient they are announced for.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn astray(
    conn: &mut PgConnection,
    announced: &[Identifier],
    own: Uuid,
) -> Result<Vec<CarriedRow>, StorageError> {
    let mut astray = Vec::new();
    for identifier in announced {
        let rows = plan::carried(conn, identifier).await?;
        if rows.iter().any(|row| row.holder == own) {
            continue;
        }
        for row in rows {
            if plan::identity_of(conn, row.holder).await?.is_none() {
                astray.push(row);
            }
        }
    }
    Ok(astray)
}

/// The `PERSON`s of nobody that carry an identifier of `announced`, an identity
/// bound to none, and may as well be another patient's.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn doubted(
    conn: &mut PgConnection,
    announced: Announced<'_>,
) -> Result<Vec<Uuid>, StorageError> {
    Ok(carrying(conn, announced, None).await?.doubted)
}

/// The `PERSON` of the identity `announced`, which stands unmerged and the store
/// holds as `known`: its binding, or else the one `PERSON` other than `exclude` that
/// carries one of its identifiers and is nobody's or of an identity merged into it.
///
/// # Errors
/// [`Refusal::Ambiguous`] when more than one is, when one that is nobody's may as
/// well be another patient's, or when one of them or the binding is of two patients;
/// a storage failure as [`Resolved::Storage`].
pub(super) async fn resolve(
    conn: &mut PgConnection,
    announced: Announced<'_>,
    known: Option<&Identity>,
    exclude: Option<Uuid>,
) -> Result<Option<Uuid>, Resolved> {
    if let Some(person) = known.and_then(|identity| identity.person) {
        patient(conn, person).await?;
        return Ok(Some(person));
    }
    let carrying = carrying(conn, announced, exclude).await?;
    let unsure = carrying.shared || !carrying.doubted.is_empty();
    match carrying.theirs.as_slice() {
        [] if !unsure => Ok(None),
        [person] if !unsure => Ok(Some(*person)),
        _ => Err(Resolved::Refused(Refusal::Ambiguous)),
    }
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

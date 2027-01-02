// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an administrator is shown of something that waits, and the digest that ties their
//! approval to it ([`super::approval`], #8867).
//!
//! The digest is over the records, the numbers and whoever reaches the records. The
//! approval gives it back, and the applier computes it once more in its own transaction,
//! so nothing that came after the look moves with it. It is keyed with a value that is never
//! printed, since a number can be guessed from a plain one. No specification governs it: our own
//! design.

use std::collections::BTreeSet;
use std::fmt;

use serde::Serialize;
use sqlx::PgConnection;
use uuid::Uuid;

use super::body::{SubjectRef, named};
use super::waiting::Wait;
use super::{Identifier, plan};
use crate::access_eval::procedure::Policy;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::party_binding::grants::caller::care_of::{CareOf, CarerKind};
use crate::party_binding::grants::caller::store::care_of_subject;
use crate::party_binding::grants::care::care_of;
use crate::service::FerroEhrService;
use crate::storage::access_projection::EhrSubject;
use crate::storage::error::StorageError;
use crate::storage::subject_ehrs::ehrs_of_subjects;

/// Somebody in whose care a patient is, now or from a later day.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Carer {
    /// What they are: a `PERSON`, a `ROLE`, a `GROUP` or an `ORGANISATION`.
    pub kind: &'static str,
    /// Their container.
    pub party: Uuid,
    /// The first day of the care relationship.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<jiff::civil::Date>,
    /// The first day it no longer holds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<jiff::civil::Date>,
}

impl Carer {
    /// The other side of `care`.
    fn of(care: &CareOf) -> Self {
        Self {
            kind: care.carer_kind().map_or("PARTY", CarerKind::rm_type),
            party: care.carer(),
            from: care.from(),
            until: care.until(),
        }
    }
}

impl fmt::Display for Carer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.kind, self.party)
    }
}

/// A patient of something that waits, with who reaches their record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Party {
    /// The Registry's `Patient.id`; absent when the Registry has no patient of this
    /// `PERSON`, as after it deleted them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    /// Their `PERSON`.
    pub person: Uuid,
    /// Whether the `PERSON` has a sign-in.
    pub signs_in: bool,
    /// The `PERSON`s that represent them, now or from a later day.
    pub represented_by: Vec<Uuid>,
    /// The `PERSON`s they represent, now or from a later day.
    pub represents: Vec<Uuid>,
    /// In whose care they are, now or from a later day.
    pub cared_for_by: Vec<Carer>,
}

impl Party {
    /// Whoever reaches the record of this `PERSON` and not that of `other` by a sign-in, a
    /// representation or a care relationship, in words.
    pub(super) fn readers(&self, other: Option<&Self>) -> Vec<String> {
        let person = self.person;
        let own = self
            .signs_in
            .then(|| format!("Whoever signs in as PERSON {person}"));
        let represented = self
            .represented_by
            .iter()
            .filter(|one| !other.is_some_and(|other| other.represented_by.contains(one)))
            .map(|one| format!("PERSON {one}, who represents PERSON {person},"));
        let cared = self
            .cared_for_by
            .iter()
            .filter(|one| !other.is_some_and(|other| other.cared_for_by.contains(one)))
            .map(|one| {
                let until = one.until.map_or_default(|until| format!(" until {until}"));
                format!("Whoever acts for {one}, in whose care PERSON {person} is{until},")
            });
        own.into_iter().chain(represented).chain(cared).collect()
    }
}

/// What is shown of something that waits, as the store holds it at one moment.
pub(super) struct Shown {
    /// The merged patient, or the one the pseudonym is for.
    pub(super) patient: Party,
    /// The patient the merge names as the survivor.
    pub(super) survivor: Option<Party>,
    /// The patient whose `PERSON` declares the pseudonym by now.
    pub(super) declared_by: Option<Party>,
    /// The records the approval moves or opens.
    pub(super) ehr_ids: Vec<EhrId>,
    /// The digest over all of it.
    pub(super) digest: String,
}

impl Shown {
    /// What the approval opens and closes, for whom.
    pub(super) fn after_approval(&self) -> Vec<String> {
        match &self.survivor {
            Some(survivor) => after_merge(&self.patient, survivor),
            None => after_pseudonym(&self.patient, self.declared_by.as_ref()),
        }
    }
}

/// What the approval of the merge of `merged` into `survivor` opens and closes.
fn after_merge(merged: &Party, survivor: &Party) -> Vec<String> {
    let opens = survivor.readers(Some(merged)).into_iter().map(|reader| {
        format!(
            "{reader} reaches the records in ehr_ids as well, beside those of PERSON {}.",
            survivor.person
        )
    });
    let closes = merged
        .readers(Some(survivor))
        .into_iter()
        .map(|reader| format!("{reader} no longer reaches the records in ehr_ids."));
    let numbers = format!(
        "The numbers the Registry states for the survivor and the records in ehr_ids go to PERSON \
         {}, so each number finds the records of both.",
        survivor.person
    );
    opens
        .chain(closes)
        .chain(std::iter::once(numbers))
        .collect()
}

/// What the approval of a pseudonym for `patient`, which `declared_by` declares by now, opens
/// and closes.
fn after_pseudonym(patient: &Party, declared_by: Option<&Party>) -> Vec<String> {
    let opens = patient
        .readers(declared_by)
        .into_iter()
        .map(|reader| format!("{reader} reaches the records in ehr_ids."));
    let closes = declared_by
        .map_or_default(|other| other.readers(Some(patient)))
        .into_iter()
        .map(|reader| format!("{reader} no longer reaches the records in ehr_ids."));
    let numbers = format!(
        "Each number of PERSON {} finds the records in ehr_ids.",
        patient.person
    );
    opens
        .chain(closes)
        .chain(std::iter::once(numbers))
        .collect()
}

/// The record subjects the approval of `wait` moves or opens, sorted.
async fn moved(conn: &mut PgConnection, wait: &Wait) -> Result<Vec<SubjectRef>, StorageError> {
    if let Some(pseudonym) = wait.pseudonym() {
        return Ok(vec![pseudonym]);
    }
    let declared: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT holder_id, namespace, subject_id FROM binding_record_subject \
         WHERE holder_id = $1 OR holder_id = $2",
    )
    .bind(wait.person_id)
    .bind(wait.survivor_person)
    .fetch_all(&mut *conn)
    .await?;
    let (merged, own): (Vec<_>, Vec<_>) = declared
        .into_iter()
        .partition(|(holder, ..)| *holder == wait.person_id);
    let own: Vec<SubjectRef> = own.into_iter().map(|(_, space, id)| (space, id)).collect();
    let mut moved: Vec<SubjectRef> = merged
        .into_iter()
        .map(|(_, space, id)| (space, id))
        .filter(|subject| !named(&own, subject))
        .collect();
    moved.sort();
    Ok(moved)
}

/// The patient other than `wait`'s whose `PERSON` declares its pseudonym, with that `PERSON`.
async fn declarer(
    conn: &mut PgConnection,
    wait: &Wait,
) -> Result<Option<(String, Uuid)>, StorageError> {
    let Some((system, value)) = wait.pseudonym() else {
        return Ok(None);
    };
    let holders: Vec<Uuid> = plan::declarers(conn, &Identifier { system, value })
        .await?
        .into_iter()
        .filter(|holder| *holder != wait.person_id)
        .collect();
    Ok(sqlx::query_as(
        "SELECT pix_id, person_id FROM pmir_identity WHERE person_id = ANY ($1) \
         ORDER BY pix_id LIMIT 1",
    )
    .bind(&holders)
    .fetch_optional(&mut *conn)
    .await?)
}

/// The sign-ins, the numbers and the live representations of `persons` as they are written, sorted: what the
/// digest holds beyond what is printed.
pub(super) async fn written(
    conn: &mut PgConnection,
    persons: &[Uuid],
) -> Result<Vec<Vec<String>>, StorageError> {
    let mut rows: Vec<Vec<String>> = sqlx::query_scalar(
        "SELECT ARRAY['sign-in', party_id::text, selector, issuer, identifier_type, value] \
           FROM binding_identifier WHERE party_id = ANY ($1) AND retired_at IS NULL \
         UNION ALL SELECT ARRAY['number', holder_id::text, issuer, identifier_type, value] \
           FROM binding_patient_identifier WHERE holder_id = ANY ($1) \
         UNION ALL SELECT ARRAY['representation', relationship_id::text, representative_id::text, \
                                subject_id::text, validity::text] \
           FROM binding_representation \
          WHERE (representative_id = ANY ($1) OR subject_id = ANY ($1)) AND retired_at IS NULL",
    )
    .bind(persons)
    .fetch_all(&mut *conn)
    .await?;
    rows.sort();
    Ok(rows)
}

/// The digest of what is shown of `wait`, short enough to type: `content` keyed with the seal
/// of the row.
fn digest(wait: &Wait, content: &impl Serialize) -> Result<String, ServiceError> {
    let content = serde_json::to_string(content)
        .map_err(|error| ServiceError::internal("writing what is shown of what waits", error))?;
    let sealed = format!("{}\n{}\n{content}", wait.seal, wait.id);
    Ok(crate::digest::sha256_hex(&sealed)
        .chars()
        .take(DIGEST)
        .collect())
}

/// The length of a digest, in hexadecimal digits.
pub(super) const DIGEST: usize = 16;

impl FerroEhrService {
    /// What `conn` sees of `wait` by now.
    ///
    /// # Errors
    /// [`ServiceError`] when a store does not answer.
    pub(super) async fn pmir_shown(
        &self,
        conn: &mut PgConnection,
        wait: &Wait,
    ) -> Result<Shown, ServiceError> {
        let moved = moved(conn, wait).await?;
        let patient = self
            .waiting_party(conn, Some(&wait.pix_id), wait.person_id)
            .await?;
        let survivor = match (&wait.survivor_pix, wait.survivor_person) {
            (Some(pix), Some(person)) => Some(self.waiting_party(conn, Some(pix), person).await?),
            _ => None,
        };
        let declared_by = match declarer(conn, wait).await? {
            Some((pix, person)) => Some(self.waiting_party(conn, Some(&pix), person).await?),
            None => None,
        };
        let persons: Vec<Uuid> = std::iter::once(&patient)
            .chain(&survivor)
            .chain(&declared_by)
            .map(|party| party.person)
            .collect();
        let written = written(conn, &persons).await?;
        let ehr_ids = self.ehrs_under(&moved).await?;
        let digest = digest(
            wait,
            &(
                (&patient, &survivor, &declared_by),
                (&moved, &ehr_ids, &written),
            ),
        )?;
        Ok(Shown {
            patient,
            survivor,
            declared_by,
            ehr_ids,
            digest,
        })
    }

    /// The records under `subjects`, each in the case it is written in, in lower and in upper
    /// case.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer.
    pub(super) async fn ehrs_under(
        &self,
        subjects: &[SubjectRef],
    ) -> Result<Vec<EhrId>, ServiceError> {
        let subjects: Vec<EhrSubject> = subjects
            .iter()
            .cloned()
            .flat_map(|(space, id)| [(space.clone(), id.to_lowercase()), (space, id)])
            .flat_map(|(space, id)| [(space.clone(), id.to_uppercase()), (space, id)])
            .collect::<BTreeSet<SubjectRef>>()
            .into_iter()
            .map(|(space, id)| EhrSubject::new(space, id))
            .collect();
        Ok(ehrs_of_subjects(&self.pool, &subjects)
            .await?
            .into_iter()
            .map(|(_, ehr)| ehr)
            .collect::<BTreeSet<EhrId>>()
            .into_iter()
            .collect())
    }

    /// The patient `identity`, if the Registry has one, with the `PERSON` `person`, and who reaches their record.
    pub(super) async fn waiting_party(
        &self,
        conn: &mut PgConnection,
        identity: Option<&str>,
        person: Uuid,
    ) -> Result<Party, ServiceError> {
        let (signs_in, represented_by, represents) = sqlx::query_as(
            "WITH held AS (SELECT representative_id, subject_id FROM binding_representation \
                 WHERE (representative_id = $1 OR subject_id = $1) AND retired_at IS NULL \
                   AND NOT isempty(validity) \
                   AND (upper_inf(validity) OR upper(validity) > CURRENT_DATE)) \
             SELECT EXISTS (SELECT FROM binding_identifier \
                             WHERE party_id = $1 AND retired_at IS NULL), \
                    ARRAY(SELECT DISTINCT representative_id FROM held WHERE subject_id = $1 \
                           ORDER BY 1), \
                    ARRAY(SELECT DISTINCT subject_id FROM held WHERE representative_id = $1 \
                           ORDER BY 1)",
        )
        .bind(person)
        .fetch_one(&mut *conn)
        .await
        .map_err(StorageError::from)?;
        let in_force = self.access_policy.in_force();
        let grace = Policy::of(in_force.policy.as_deref()).grace;
        let today = jiff::Timestamp::now()
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .date();
        let cared_for_by: BTreeSet<Carer> = care_of(&care_of_subject(conn, person).await?)
            .iter()
            .filter(|care| {
                care.live_on(today, grace) || care.from().is_some_and(|from| from > today)
            })
            .map(Carer::of)
            .collect();
        Ok(Party {
            identity: identity.map(str::to_owned),
            person,
            signs_in,
            represented_by,
            represents,
            cared_for_by: cared_for_by.into_iter().collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Carer, Party, after_merge, after_pseudonym};
    use uuid::Uuid;

    fn party(person: u128, signs_in: bool, represented_by: &[u128]) -> Party {
        Party {
            identity: Some(format!("pix-{person}")),
            person: Uuid::from_u128(person),
            signs_in,
            represented_by: represented_by
                .iter()
                .copied()
                .map(Uuid::from_u128)
                .collect(),
            represents: Vec::new(),
            cared_for_by: Vec::new(),
        }
    }

    fn team(party: u128) -> Carer {
        Carer {
            kind: "GROUP",
            party: Uuid::from_u128(party),
            from: None,
            until: Some(jiff::civil::date(2027, 2, 1)),
        }
    }

    #[test]
    fn a_merge_names_whom_it_opens_a_record_for_and_whom_it_closes_one_to() {
        let (merged, survivor) = (party(1, true, &[]), party(2, false, &[3]));
        let told = after_merge(&merged, &survivor);
        assert_eq!(
            told[0],
            format!(
                "PERSON {}, who represents PERSON {}, reaches the records in ehr_ids as well, \
                 beside those of PERSON {}.",
                Uuid::from_u128(3),
                survivor.person,
                survivor.person
            )
        );
        assert_eq!(
            told[1],
            format!(
                "Whoever signs in as PERSON {} no longer reaches the records in ehr_ids.",
                merged.person
            )
        );
        assert_eq!(told.len(), 3);
    }

    #[test]
    fn a_merge_names_the_care_teams_that_gain_and_lose_the_records() {
        let (mut merged, mut survivor) = (party(1, false, &[]), party(2, false, &[]));
        merged.cared_for_by = vec![team(7), team(9)];
        survivor.cared_for_by = vec![team(8), team(9)];
        let told = after_merge(&merged, &survivor);
        let gains = format!(
            "Whoever acts for GROUP {}, in whose care PERSON {} is until 2027-02-01, reaches",
            Uuid::from_u128(8),
            survivor.person
        );
        let loses = format!(
            "Whoever acts for GROUP {}, in whose care PERSON {} is until 2027-02-01, no longer",
            Uuid::from_u128(7),
            merged.person
        );
        assert!(told[0].starts_with(&gains), "{told:?}");
        assert!(told[1].starts_with(&loses), "{told:?}");
        assert_eq!(told.len(), 3, "a team of both neither gains nor loses");
    }

    #[test]
    fn a_pseudonym_names_whom_it_opens_a_record_for_and_whom_it_closes_one_to() {
        let (patient, other) = (party(1, true, &[]), party(2, true, &[]));
        let told = after_pseudonym(&patient, Some(&other));
        assert_eq!(
            told[0],
            format!(
                "Whoever signs in as PERSON {} reaches the records in ehr_ids.",
                patient.person
            )
        );
        assert_eq!(
            told[1],
            format!(
                "Whoever signs in as PERSON {} no longer reaches the records in ehr_ids.",
                other.person
            )
        );
    }
}

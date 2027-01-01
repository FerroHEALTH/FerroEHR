// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What [`LiveGrants`] answers about the subject of an EHR.
//!
//! It answers from the care copy, or with one indexed read on a miss: the
//! `PERSON` an EHR subject reference names, the references that name a
//! `PERSON`, and the care relationships that hang off it. No openEHR spec
//! governs where the subject's party is found: our own design (#5634).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::PoisonError;

use uuid::Uuid;

use super::{GrantsUnavailable, LiveGrants};
use crate::access_eval::care_tie::Tie;
use crate::access_eval::condition::care::CaredSubject;
use crate::db::acquire::acquire;
use crate::party_binding::BindingMapping;
use crate::party_binding::grants::caller::care_of::CareOf;
use crate::party_binding::grants::caller::facts::CallerFacts;
use crate::party_binding::store::lost::{self, MissingNumbers};
use crate::storage::access_projection::EhrSubject;
use crate::storage::error::StorageError;
use crate::versioning::episode::EpisodeKey;

/// The patient `PERSON`s an identifier names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Carriers {
    /// Those that carry it, sorted; none for an identifier of nobody here.
    Persons(Vec<Uuid>),
    /// Whose it is cannot be said now: the store misses rows a refill lost, or a `PERSON`
    /// that carries it is closed until the Patient Identity Registry was asked (#8881).
    Unsure,
}

impl LiveGrants {
    /// The `PERSON` the EHR subject reference `subject` names.
    ///
    /// A reference in this CDR's own namespace whose id is a UUID names the
    /// `PERSON` of that container, with no read; any other names the
    /// `complete` or `incomplete` `PERSON` that declares it by a record
    /// subject element, from the care copy or read on a miss; otherwise
    /// there is none, and a step reading the subject's `PERSON` fails
    /// closed. Both are legal subject references (BASE `OBJECT_REF`, RM
    /// Common IM §`PARTY_SELF`), so the namespace is compared with the id.
    /// The order is our own design (#5634).
    ///
    /// # Errors
    /// [`GrantsUnavailable`] when a miss cannot be read.
    pub async fn person_of(&self, subject: &EhrSubject) -> Result<Option<Uuid>, GrantsUnavailable> {
        let person = if *subject.namespace == *self.namespace() {
            // NOTE: the local source names each party by its container's UUID, so an id
            // in the own namespace that is no UUID names no PERSON of this store.
            subject.id.parse::<Uuid>().ok()
        } else {
            self.care.person_of(&self.pool, subject).await?
        };
        crate::party_binding::request::consulted_all(person);
        Ok(person)
    }

    /// The subject references that name the `PERSON` `person`: its own
    /// reference in this CDR's namespace, then each record subject it
    /// declares while it is `complete` or `incomplete`, read on the party
    /// pool.
    ///
    /// # Errors
    /// [`GrantsUnavailable`] when the read fails.
    pub async fn subjects_of(&self, person: Uuid) -> Result<Vec<EhrSubject>, GrantsUnavailable> {
        crate::party_binding::request::consulted(person);
        let mut conn = acquire(&self.pool).await.map_err(StorageError::from)?;
        let declared =
            crate::party_binding::grants::caller::subject::declared_by(&mut conn, &[person])
                .await?;
        let mut out = vec![EhrSubject::new(&*self.namespace(), person.to_string())];
        out.extend(declared.into_iter().map(|(_, subject)| subject));
        Ok(out)
    }

    /// The record subjects the `PERSON`s `persons` declare while they are
    /// `complete` or `incomplete`, in one read on the party pool.
    ///
    /// # Errors
    /// [`GrantsUnavailable`] when the read fails.
    pub async fn declared_subjects(
        &self,
        persons: &[Uuid],
    ) -> Result<Vec<EhrSubject>, GrantsUnavailable> {
        crate::party_binding::request::consulted_all(persons.iter().copied());
        let mut conn = acquire(&self.pool).await.map_err(StorageError::from)?;
        let declared =
            crate::party_binding::grants::caller::subject::declared_by(&mut conn, persons).await?;
        Ok(declared.into_iter().map(|(_, subject)| subject).collect())
    }

    /// The patient `PERSON`s that carry the identifier `value` under
    /// `issuer` at the patient identifier path while they are `complete` or
    /// `incomplete`, sorted, read on the party pool with one indexed
    /// statement. The issuer is the identifier's domain (RM
    /// Demographic IM §2.1.3); reading it so is our own design (#5648).
    ///
    /// [`Carriers::Unsure`] while the store misses rows, or one of them is
    /// closed until the Patient Identity Registry was asked (#8881): what it holds is then
    /// no answer to whose the number is.
    ///
    /// # Errors
    /// [`GrantsUnavailable`] when the read fails.
    pub async fn patients_carrying(
        &self,
        issuer: &str,
        value: &str,
    ) -> Result<Carriers, GrantsUnavailable> {
        if self.missing_numbers().is_some() {
            return Ok(Carriers::Unsure);
        }
        let mut conn = acquire(&self.pool).await.map_err(StorageError::from)?;
        let carrying =
            crate::party_binding::grants::caller::patient::carrying(&mut conn, issuer, value)
                .await?;
        crate::party_binding::request::consulted_all(carrying.iter().map(|(person, _)| *person));
        if carrying.iter().any(|(_, closed)| *closed) {
            return Ok(Carriers::Unsure);
        }
        Ok(Carriers::Persons(
            carrying.into_iter().map(|(person, _)| person).collect(),
        ))
    }

    /// Why the store missed patient identifiers when this process looked
    /// ([`Self::look_for_missing_numbers`]); `None` when it had them all.
    #[must_use]
    pub fn missing_numbers(&self) -> Option<MissingNumbers> {
        *self
            .missing_numbers
            .read()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Looks once whether a `PERSON` carries a patient identifier at the path of
    /// `mapping` and has no row, and why. Until this process ends each look-up by number is unsure
    /// then, since a commit writes back the rows of its own `PERSON` alone.
    ///
    /// # Errors
    /// [`StorageError`] when the store does not answer or a body does not read.
    pub async fn look_for_missing_numbers(
        &self,
        mapping: &BindingMapping,
    ) -> Result<Option<MissingNumbers>, StorageError> {
        let mut conn = acquire(&self.pool).await?;
        let missing = lost::look(&mut conn, mapping).await?;
        *self
            .missing_numbers
            .write()
            .unwrap_or_else(PoisonError::into_inner) = missing;
        Ok(missing)
    }

    /// The care relationships of the subject `subject`: each
    /// `under_care_of` relationship whose source is its `PERSON`, of a live
    /// head, with the dates it holds, whether or not it holds today, so the
    /// evaluator judges a discharge and the grace after it; from the care
    /// copy, or read on a miss.
    ///
    /// # Errors
    /// [`GrantsUnavailable`] when a miss cannot be read.
    pub async fn under_care_of(&self, subject: Uuid) -> Result<Vec<CareOf>, GrantsUnavailable> {
        crate::party_binding::request::consulted(subject);
        Ok(self.care.of_subject(&self.pool, subject).await?.to_vec())
    }

    /// The episodes the care relationships of the subject `subject` are
    /// scoped to, live or ended, from the care copy or read on a miss.
    ///
    /// # Errors
    /// [`GrantsUnavailable`] when a miss cannot be read.
    pub async fn episodes_of(
        &self,
        subject: Uuid,
    ) -> Result<BTreeSet<EpisodeKey>, GrantsUnavailable> {
        crate::party_binding::request::consulted(subject);
        Ok(self
            .care
            .of_subject(&self.pool, subject)
            .await?
            .iter()
            .filter_map(|care| care.episode().map(|episode| episode.key))
            .collect())
    }

    /// The subject references of the `PERSON`s under the care of any of
    /// `principals` on `day` while the caller with `facts` acts for the
    /// relationship's provider, with the `policy`'s grace after each
    /// relationship ends, on a relationship that admits its writer under the
    /// `policy` ([`CareOf::admits_writer`]): the patients that caller has a
    /// live care relationship to ([`CareOf::live_on`]), each by its own
    /// reference in this CDR's namespace and by every record subject it
    /// declares, sorted and distinct, each with the ties by which the caller
    /// holds it ([`Tie::of`]), without the relationships they rest on; from
    /// the care copy, or read on a miss.
    ///
    /// # Errors
    /// [`GrantsUnavailable`] when a miss cannot be read.
    pub async fn cared_for_by(
        &self,
        facts: &CallerFacts,
        principals: &[Uuid],
        day: jiff::civil::Date,
        policy: &crate::access_eval::procedure::Policy<'_>,
    ) -> Result<Vec<CaredSubject>, GrantsUnavailable> {
        let namespace = self.namespace();
        crate::party_binding::request::consulted_all(principals.iter().copied());
        let mut subjects: BTreeMap<EhrSubject, BTreeSet<Tie>> = BTreeMap::new();
        for principal in principals {
            let census = self.care.of_team(&self.pool, *principal).await?;
            for (person, care) in census.cared.iter().filter(|(_, care)| {
                care.live_on(day, policy.grace)
                    && care.admits_writer(principals, policy.self_declared)
                    && facts.acts_for_provider(care.provider())
            }) {
                let Some(tie) = Tie::of(care, facts, principals, day) else {
                    continue;
                };
                // NOTE: our own design (#6415), a census tie keeps the relationship only for its
                // episode, which a query's coverage reads.
                let grant = tie.grant.filter(|grant| grant.episode.is_some());
                let tie = Tie { grant, ..tie };
                let own = EhrSubject::new(&*namespace, person.to_string());
                let declared = census
                    .declared
                    .get(person)
                    .into_iter()
                    .flat_map(|subjects| subjects.iter())
                    .cloned();
                for subject in std::iter::once(own).chain(declared) {
                    subjects.entry(subject).or_default().insert(tie.clone());
                }
            }
        }
        Ok(subjects
            .into_iter()
            .map(|(subject, ties)| CaredSubject {
                subject,
                ties: ties.into_iter().collect(),
            })
            .collect())
    }
}

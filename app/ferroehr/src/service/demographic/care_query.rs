// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a demographic query serves of the care relationships, decided per
//! subject as a read of the relationship by its uid is (draft access
//! control package, ITS-REST Resources, Care Relationships; #7205), at a cost
//! that follows the caller and the answer, never the care census (#7223).
//!
//! A caller whose policy admits no read of an EHR without care reads only
//! the subjects it cares for, or its own record when it is confined, so those
//! few subjects are judged before the statement and handed to it with the
//! providers it writes for ([`CareRelationships::Bounded`]); the statement
//! runs once. Any other caller reads every subject with an EHR of a class its
//! policy admits, and which subjects have an EHR, and of which class, live in
//! the clinical domain, which a party statement never joins. Such a caller's
//! statement serves every care relationship ([`CareRelationships::Open`]),
//! the subjects of the ones it served are judged, and it runs again only when
//! one was refused, without it. What a statement served is recorded per
//! object it served, a care relationship per subject (`QueryCare::record`).
//! No openEHR spec governs AQL over the demographic repository: our own
//! design over the draft package.

use std::collections::{BTreeMap, BTreeSet};

use uuid::Uuid;

use crate::access_eval::condition::query::OptOuts;
use crate::access_eval::condition::{ConditionGroups, current};
use crate::access_eval::scope::Pred;
use crate::access_log::member::PartyClass;
use crate::aql::ir::{QueryIr, SelectValue};
use crate::aql::sql::reaches_care;
use crate::aql::sql::readers::CareRelationships;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::party_binding::grants::caller::store;
use crate::party_binding::grants::capabilities::Capabilities;
use crate::party_binding::grants::operation::{Operation, PROVIDER};
use crate::service::FerroEhrService;
use crate::service::demographic::care_relationship::Revealed;
use crate::service::demographic::care_visible::{Listed, Records, reveal};
use crate::service::query::request::QueryOutcome;
use crate::storage::access_projection::EhrSubject;

/// What a demographic query may serve of the care relationships: the gate
/// its statement applies, and what the judgements of what it served found.
#[derive(Debug, Clone, Default)]
pub(crate) struct QueryCare {
    /// The gate before the refusals of the judgements.
    gate: CareRelationships,
    /// The containers judged, each once.
    judged: BTreeSet<Uuid>,
    /// The judged containers refused.
    refused: BTreeSet<Uuid>,
    /// The judged care relationships the request may read, by container.
    visible: BTreeMap<Uuid, Listed>,
    /// The EHRs of their subjects.
    records: Records,
}

impl QueryCare {
    /// The gate the statement applies now.
    pub(crate) fn gate(&self) -> CareRelationships {
        let refused: std::sync::Arc<[Uuid]> = self.refused.iter().copied().collect();
        match &self.gate {
            CareRelationships::Hidden => CareRelationships::Hidden,
            CareRelationships::Bounded {
                persons, providers, ..
            } => CareRelationships::Bounded {
                persons: std::sync::Arc::clone(persons),
                providers: std::sync::Arc::clone(providers),
                refused,
            },
            CareRelationships::Open { .. } => CareRelationships::Open { refused },
        }
    }

    /// Adds to `outcome` each demographic object among the containers
    /// `served` by its id, as a read of it by id is recorded, but a care
    /// relationship by the subject it reveals: by its EHRs, or by its
    /// `PERSON` when it has none.
    pub(crate) fn record(&self, outcome: &mut QueryOutcome, served: Option<&[(Uuid, PartyClass)]>) {
        // NOTE: draft access control, ITS-REST Resources, Care Relationships, each subject a
        // served care relationship reveals gets the access record a care resource read writes.
        let mut hit: Vec<Listed> = Vec::new();
        for (holder, class) in served.into_iter().flatten() {
            match self.visible.get(holder) {
                Some(care) => hit.push(care.clone()),
                // NOTE: IHE BALP 1.1.4 §1:52.4.1.6, one record per subject (EHDS Art. 9(1)).
                None => outcome.served_parties.push((*holder, *class)),
            }
        }
        let revealed: Revealed = reveal(&hit, &self.records);
        outcome.served_ehrs.extend(
            revealed
                .ehrs
                .iter()
                .map(|(ehr, count)| (ehr.0.to_string(), *count)),
        );
        outcome.served_parties.extend(
            revealed
                .persons
                .iter()
                .map(|person| (*person, PartyClass::Person)),
        );
    }
}

impl FerroEhrService {
    /// The care relationships a demographic query of `ir` may serve: none
    /// when it binds no `PARTY_RELATIONSHIP` or cannot name the versions it
    /// served (`DISTINCT`, an aggregate); every one outside a request and to
    /// an administrator; those of the subjects a bounded caller may read and
    /// of the providers it writes for; else every one, judged once served.
    ///
    /// # Errors
    /// `503` when a store cannot be read, and the fail-closed fault of EHR
    /// settings that do not read.
    pub(crate) async fn query_care(&self, ir: &QueryIr) -> Result<QueryCare, ServiceError> {
        let names_versions = !ir.distinct
            && !ir
                .select
                .iter()
                .any(|column| matches!(column.value, SelectValue::Aggregate { .. }));
        if !reaches_care(ir) || !names_versions {
            return Ok(QueryCare::default());
        }
        let open = CareRelationships::Open {
            refused: std::sync::Arc::from([]),
        };
        let gate = match current() {
            Some(access) if !crate::party_binding::protect::administrator(&self.binding) => {
                let condition = Box::pin(self.request_access_condition(OptOuts::Lifted)).await?;
                match condition.groups() {
                    Some(groups) => match self.bounded_candidates(groups, &access).await? {
                        Some(candidates) => self.bounded(&candidates).await?,
                        None => open,
                    },
                    None => open,
                }
            }
            _ => open,
        };
        Ok(QueryCare {
            gate,
            ..QueryCare::default()
        })
    }

    /// The subjects a caller of `groups` may read at most, by their
    /// `PERSON`, when they are bounded by the caller: those of its own
    /// records when it is confined; else, when no verdict admits a read of an
    /// EHR whose settings name none of its parties without care, those it
    /// cares for and those of the EHRs whose settings name one of its parties.
    /// `None` when its policy admits a read of some other EHR without care.
    async fn bounded_candidates(
        &self,
        groups: &ConditionGroups,
        access: &crate::access_eval::condition::RequestAccess,
    ) -> Result<Option<Vec<Uuid>>, ServiceError> {
        let mut subjects: Vec<EhrSubject> = Vec::new();
        if let Some(own) = &groups.confined {
            for ehr in own.iter() {
                if let Some((Some(id), Some(namespace))) =
                    crate::storage::ehr_repo::ehr_subject_columns(&self.pool, EhrId(*ehr)).await?
                {
                    subjects.push(EhrSubject::new(namespace, id));
                }
            }
            return Ok(Some(self.persons_of(&subjects).await?));
        }
        let pairs = std::iter::once(&groups.closed)
            .chain(groups.groups.iter().map(|(_, pair)| pair))
            .chain(groups.default.iter());
        // NOTE: GDPR Art 4(5), which subjects have an EHR, and of which class, is clinical data a
        // party statement never joins, so a caller reaching unnamed EHRs is judged once served.
        if groups.default.is_none()
            || pairs
                .into_iter()
                .any(|pair| pair.uncared.reaches().unnamed() != Pred::False)
        {
            return Ok(None);
        }
        let mut keys: Vec<String> = groups.facts.parties.to_vec();
        keys.extend(groups.facts.keeper.clone());
        subjects.extend(crate::storage::subject_ehrs::subjects_naming(&self.pool, &keys).await?);
        subjects.extend(
            access
                .cared_subjects()
                .await?
                .into_iter()
                .map(|cared| cared.subject),
        );
        Ok(Some(self.persons_of(&subjects).await?))
    }

    /// The `PERSON`s `subjects` name, sorted and distinct; a reference that
    /// names none is left out.
    async fn persons_of(&self, subjects: &[EhrSubject]) -> Result<Vec<Uuid>, ServiceError> {
        let mut persons = Vec::new();
        for subject in subjects.iter().collect::<BTreeSet<_>>() {
            persons.extend(self.grants.person_of(subject).await?);
        }
        persons.sort_unstable();
        persons.dedup();
        Ok(persons)
    }

    /// The bounded gate over `candidates`: those of them the request may
    /// read, judged as a read of each of their EHRs, and the providers it
    /// writes care relationships for.
    async fn bounded(&self, candidates: &[Uuid]) -> Result<CareRelationships, ServiceError> {
        let records = self.subject_records(candidates).await?;
        let readable = self.readable_subjects(candidates, &records).await?;
        let providers = Capabilities::current()
            .of(Operation::WriteCareRelationship)
            .flat_map(|grant| grant.credentials().identifiers(PROVIDER))
            .map(|provider| (provider.issuer, provider.id))
            .collect::<BTreeSet<_>>();
        Ok(CareRelationships::Bounded {
            persons: readable.into_iter().collect(),
            providers: providers.into_iter().collect(),
            refused: std::sync::Arc::from([]),
        })
    }

    /// Judges the containers `served` names that `care` has not judged:
    /// whether the statement has to run again, without a care relationship
    /// it served and the request may not read. A container that names the
    /// `under_care_of` code and whose head holds no care relationship (a
    /// deleted one, an earlier version) is refused.
    ///
    /// # Errors
    /// The fault of a statement that may serve care relationships and named
    /// none of the versions it served; as [`Self::care_visible`].
    pub(crate) async fn judge_served(
        &self,
        care: &mut QueryCare,
        served: Option<&[(Uuid, PartyClass)]>,
    ) -> Result<bool, ServiceError> {
        if care.gate == CareRelationships::Hidden {
            return Ok(false);
        }
        let Some(served) = served else {
            return Err(ServiceError::exception(
                "a demographic statement that may serve care relationships named no version it \
                 served"
                    .to_owned(),
            ));
        };
        let unjudged: Vec<Uuid> = served
            .iter()
            .map(|(holder, _)| *holder)
            .filter(|holder| !care.judged.contains(holder))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if unjudged.is_empty() {
            return Ok(false);
        }
        let (facts, named) = {
            let mut conn = crate::db::acquire::acquire(&self.demographic_pool).await?;
            let facts = store::care_of_holders(&mut conn, &unjudged).await?;
            let named = crate::storage::party_heads::naming_care(&mut conn, &unjudged).await?;
            (facts, named)
        };
        let listed: Vec<Listed> = facts
            .iter()
            .flat_map(|(person, rows)| rows.iter().filter_map(|row| Listed::of(*person, row)))
            .collect();
        let held: BTreeSet<Uuid> = listed.iter().map(|listed| listed.holder).collect();
        let mut refused: Vec<Uuid> = named
            .into_iter()
            .filter(|holder| !held.contains(holder))
            .collect();
        let (visible, records) = if listed.is_empty() {
            (Vec::new(), Records::new())
        } else {
            self.care_visible(listed.clone()).await?
        };
        let shown: BTreeSet<Uuid> = visible.iter().map(|listed| listed.holder).collect();
        refused.extend(held.difference(&shown).copied());
        care.visible
            .extend(visible.into_iter().map(|listed| (listed.holder, listed)));
        care.records.extend(records);
        care.judged.extend(unjudged);
        let again = !refused.is_empty();
        care.refused.extend(refused);
        Ok(again)
    }
}

#[cfg(test)]
mod tests {
    use crate::access_eval::scope::{EhrFact, Pred};

    /// A verdict that admits only by a fact naming the caller's party
    /// reaches no EHR whose settings name none, and one that admits by any
    /// other fact still does.
    #[test]
    fn only_a_party_fact_bounds_what_a_verdict_reaches() {
        let named = Pred::any(vec![
            Pred::Ehr(EhrFact::Party(0)),
            Pred::Ehr(EhrFact::Keeper(1)),
        ]);
        assert_eq!(named.unnamed(), Pred::False);
        let unless = Pred::all(vec![Pred::True, Pred::negate(Pred::Ehr(EhrFact::Party(0)))]);
        assert_eq!(
            unless.unnamed(),
            Pred::True,
            "a deny of the caller admits the others"
        );
        let timed = Pred::Ehr(EhrFact::Within {
            from: Some((0, true)),
            until: None,
        });
        assert_ne!(Pred::any(vec![named, timed]).unnamed(), Pred::False);
    }
}

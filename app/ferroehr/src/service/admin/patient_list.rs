// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The patient list: a page of EHRs with each subject's name, date of birth
//! and sex, and a search of them by name and date of birth.
//!
//! The page is read on the clinical pool, newest EHR first. Each EHR's
//! subject is found in the party store two ways, as the cohort query crosses
//! the other way (`crate::service::linkage::cohort`): the `PERSON` whose id
//! `EHR_STATUS.subject.external_ref` names (RM ehr master04 §EHR Status), and
//! the `PERSON` that declares the reference as a record subject. Its card is
//! read at the `[authz.party_binding.patient]` paths, or for a `PERSON` of
//! another template from its identities
//! ([`crate::party_binding::card`]). An EHR whose subject has no such
//! `PERSON`, as under an IHE patient identity source, is listed with no
//! card. A restricted EHR or `PERSON` is not listed.
//!
//! A search runs the other way: the patients whose name holds the given text
//! and whose date of birth is the given date, then their EHRs, then the page
//! of those. It matches at most [`SEARCH_CAP`] patients and refuses a
//! broader one rather than answer a part of it. A subject id narrows the page
//! to the EHR whose status names it, and an EHR id to that EHR. No openEHR
//! spec governs a cross-EHR patient listing: our own design.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::error::refusal::{Malformed, Refusal};
use crate::ids::{EhrId, VoId};
use crate::party_binding::card::PatientCard;
use crate::service::FerroEhrService;
use crate::storage::access_projection::EhrSubject;
use crate::storage::patient_list::{self, EhrRow, PatientFilter, SearchTerms, SubjectTerms};

/// The most patients one search matches.
pub const SEARCH_CAP: usize = 1000;

/// What the caller asks for: a page of the list, or of a search.
#[derive(Clone, PartialEq, Eq)]
pub struct PatientListRequest {
    /// A part of the name the patients' names hold, any case.
    pub name: Option<String>,
    /// The date of birth the patients carry.
    pub birth_date: Option<jiff::civil::Date>,
    /// The subject id the EHR's `EHR_STATUS` names, whole.
    pub subject_id: Option<String>,
    /// The namespace that issued the subject id; `None` for any. It narrows
    /// nothing without a `subject_id`.
    pub subject_namespace: Option<String>,
    /// One EHR, by its id.
    pub ehr_id: Option<EhrId>,
    /// What the page keeps beyond a search.
    pub filter: PatientFilter,
    /// How many EHRs of the list come before the page.
    pub offset: u32,
    /// The most EHRs the page holds.
    pub limit: u16,
}

impl fmt::Debug for PatientListRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PatientListRequest")
            .field("name", &self.name.is_some())
            .field("birth_date", &self.birth_date.is_some())
            .field("subject_id", &self.subject_id.is_some())
            .field("subject_namespace", &self.subject_namespace)
            .field("ehr_id", &self.ehr_id)
            .field("filter", &self.filter)
            .field("offset", &self.offset)
            .field("limit", &self.limit)
            .finish()
    }
}

/// One EHR of a page, with its subject's `PERSON` and card when the party
/// store holds one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatientEntry {
    /// The EHR.
    pub ehr: EhrRow,
    /// The subject's `PERSON`, when the party store holds it.
    pub person: Option<VoId>,
    /// The subject's card; empty without a `PERSON`.
    pub card: PatientCard,
    /// Since when that `PERSON` is archived, when it is.
    pub person_archived_at: Option<jiff::Timestamp>,
}

/// A page of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatientPage {
    /// The EHRs, newest first.
    pub entries: Vec<PatientEntry>,
    /// How many EHRs the whole list holds.
    pub total: u64,
}

/// The subject of a listed EHR: its `PERSON`, its card, and since when that
/// `PERSON` is archived.
pub(in crate::service) type Subject = (Option<VoId>, PatientCard, Option<jiff::Timestamp>);

impl FerroEhrService {
    /// The page `request` asks for.
    ///
    /// # Errors
    /// [`ServiceError::BadRequest`] when a search matches more than
    /// [`SEARCH_CAP`] patients or the mapping has no path for its name or
    /// date of birth, and the store failures.
    pub async fn admin_patient_list(
        &self,
        request: &PatientListRequest,
    ) -> Result<PatientPage, ServiceError> {
        let within = if request.name.is_some() || request.birth_date.is_some() {
            let mut found = self.searched_ehrs(request).await?;
            if let Some(ehr_id) = request.ehr_id {
                found.retain(|id| *id == ehr_id);
            }
            if found.is_empty() {
                return Ok(PatientPage {
                    entries: Vec::new(),
                    total: 0,
                });
            }
            Some(found)
        } else {
            request.ehr_id.map(|ehr_id| vec![ehr_id])
        };
        let within = within.as_deref();
        let subject = request.subject_id.as_deref().map(|id| SubjectTerms {
            id,
            namespace: request.subject_namespace.as_deref(),
        });
        // NOTE: FerroEHR #5879; a request holds one connection of a pool at a time,
        // so the page and its count run one after the other.
        let rows = patient_list::ehr_page(
            &self.pool,
            within,
            subject,
            request.filter,
            i64::from(request.offset),
            i64::from(request.limit),
        )
        .await?;
        let total = patient_list::ehr_count(&self.pool, within, subject, request.filter).await?;
        let subjects: Vec<(EhrId, EhrSubject)> = rows
            .iter()
            .filter_map(|row| {
                Some((
                    row.id,
                    EhrSubject::new(row.subject_namespace.clone()?, row.subject_id.clone()?),
                ))
            })
            .collect();
        let mut persons = self.subject_persons(&subjects).await?;
        let entries = rows
            .into_iter()
            .map(|ehr| {
                let (person, card, person_archived_at) =
                    persons.remove(&ehr.id).unwrap_or_default();
                PatientEntry {
                    ehr,
                    person,
                    card,
                    person_archived_at,
                }
            })
            .collect();
        Ok(PatientPage { entries, total })
    }

    /// The EHRs of the patients a search matches: those whose subject names
    /// the `PERSON`, and those of the record subjects it declares.
    async fn searched_ehrs(
        &self,
        request: &PatientListRequest,
    ) -> Result<Vec<EhrId>, ServiceError> {
        let search = self.binding.patient_search();
        // A name is in the identities of a `PERSON` of any template; a date of birth is where the
        // mapping says, and a name given with it has to be read from the same `PERSON`.
        let answerable = request.birth_date.is_none()
            || search.is_some_and(|search| {
                search.birth_date.is_some() && (request.name.is_none() || search.name.is_some())
            });
        if !answerable {
            return Err(ServiceError::BadRequest(Refusal::new(
                Malformed::SearchUnmapped,
                "this deployment does not say where a patient's date of birth is, or the name \
                 that goes with it, so it cannot search by it: `[authz.party_binding.patient]` \
                 maps `birth_date` and `name`",
            )));
        }
        let name = request
            .name
            .as_deref()
            .map(|name| name.trim().to_lowercase());
        let birth_date = request.birth_date.map(|date| date.to_string());
        let terms = SearchTerms {
            name: name.as_deref(),
            birth_date: birth_date.as_deref(),
            not_archived: request.filter.not_archived,
        };
        let cap = i64::try_from(SEARCH_CAP)
            .unwrap_or(i64::MAX)
            .saturating_add(1);
        let persons = {
            let mut conn = acquire(&self.demographic_pool).await?;
            patient_list::matching_patients(&mut conn, search, terms, cap).await?
        };
        if persons.len() > SEARCH_CAP {
            return Err(ServiceError::BadRequest(Refusal::new(
                Malformed::Precondition,
                format!(
                    "the search matches more than {SEARCH_CAP} patients: give more of the name \
                     or the date of birth"
                ),
            )));
        }
        let ids: Vec<String> = persons.iter().map(Uuid::to_string).collect();
        let mut ehrs: BTreeSet<EhrId> = crate::storage::ehr_repo::ehrs_by_subject_ids(
            &self.pool,
            &ids,
            crate::service::linkage::cohort::PARTY_TYPES,
        )
        .await?
        .into_iter()
        .map(|(_, ehr)| ehr)
        .collect();
        let declared = self.grants.declared_subjects(&persons).await?;
        ehrs.extend(
            crate::storage::subject_ehrs::ehrs_of_subjects(&self.pool, &declared)
                .await?
                .into_iter()
                .map(|(_, ehr)| ehr),
        );
        Ok(ehrs.into_iter().collect())
    }

    /// The `PERSON`, the card and the archive instant of each of `subjects`,
    /// an EHR with the subject its status names, the party store holds, by EHR.
    pub(in crate::service) async fn subject_persons(
        &self,
        subjects: &[(EhrId, EhrSubject)],
    ) -> Result<BTreeMap<EhrId, Subject>, ServiceError> {
        if subjects.is_empty() {
            return Ok(BTreeMap::new());
        }
        let (namespaces, ids): (Vec<&str>, Vec<&str>) = subjects
            .iter()
            .map(|(_, subject)| (subject.namespace.as_str(), subject.id.as_str()))
            .unzip();
        let mut conn = acquire(&self.demographic_pool).await?;
        let holders: BTreeMap<EhrSubject, Uuid> =
            patient_list::record_subject_holders(&mut conn, &namespaces, &ids)
                .await?
                .into_iter()
                .map(|(namespace, id, holder)| (EhrSubject::new(namespace, id), holder))
                .collect();
        // NOTE: RM common master06 §Version Identification, a party is named by its versioned
        // object id before any `::`; a subject id that is not a UUID names no party of this store.
        let candidates: BTreeMap<EhrId, Vec<Uuid>> = subjects
            .iter()
            .map(|(ehr, subject)| {
                let named = subject
                    .id
                    .split("::")
                    .next()
                    .and_then(|id| Uuid::parse_str(id).ok());
                let held = holders.get(subject).copied();
                (*ehr, named.into_iter().chain(held).collect())
            })
            .collect();
        let wanted: Vec<Uuid> = candidates
            .values()
            .flatten()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut cards: BTreeMap<Uuid, (PatientCard, Option<jiff::Timestamp>)> = BTreeMap::new();
        for (vo, body, archived) in patient_list::person_bodies(&mut conn, &wanted).await? {
            let card = self
                .binding
                .patient_card(&body)
                .map_err(|e| ServiceError::internal("read a stored PERSON body", e))?;
            cards.insert(vo, (card, archived));
        }
        Ok(candidates
            .into_iter()
            .filter_map(|(ehr, persons)| {
                let (vo, (card, archived)) = persons
                    .iter()
                    .find_map(|vo| cards.get(vo).map(|held| (*vo, held.clone())))?;
                Some((ehr, (Some(VoId(vo)), card, archived)))
            })
            .collect())
    }
}

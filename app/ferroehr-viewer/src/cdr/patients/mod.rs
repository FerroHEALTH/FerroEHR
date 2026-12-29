// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The patient list's reads: a page of records with whom each is about, the
//! records of given ids or subjects, and one subject id.
//!
//! No openEHR operation lists patients, so a page is the CDR's AQL (ITS-REST
//! 1.1.0 Query API, `POST {api}query/aql`): the records newest first with the
//! subject each `EHR_STATUS` names, and the `PERSON`s those subjects are,
//! rooted at the demographic store, which is FerroEHR's extension of QUERY
//! 1.1. A search by name or date of birth asks the other way: the `PERSON`s
//! first, then their records. The whole subject id of one EHR is read from its
//! `EHR_STATUS` (`GET /ehr/{ehr_id}/ehr_status`).
//!
//! AQL over the population leaves out a record that is archived, restricted
//! or not queryable, so a record asked for by its EHR id that no row names is
//! read by itself ([`Cdr::record`]).
//!
//! No name, date of birth or subject id is in a query's text or a request
//! line, but for the pseudonym a person's other records are looked up by. The CDR
//! writes every read to its access log.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use futures::{StreamExt as _, TryStreamExt as _, stream};
use http::{Method, StatusCode};
use openehr_its::rest::client::Request;
use openehr_rm::v1_2::demographic::party::Party;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::parties::object_id;
use crate::cdr::party::{MOST_NAMED, parties};
use crate::cdr::patients::persons::{Listed, Persons, born_on, declares, references_of, uid};
use crate::cdr::patients::query::{
    Aql, COLUMNS, MOST_FOUND, PatientQuery, Reference, SUBJECT_ID, named_by, one_of,
};
use crate::cdr::query::Scope;
use crate::cdr::record_subject::{OtherRecord, RecordSubject};
use crate::cdr::{Cdr, CdrError, Credential};

pub mod persons;
pub mod query;

/// The namespace the CDR's own parties are named in.
const PARTIES: &str = "demographic";

/// The records read one by one at the same time.
const AT_ONCE: usize = 8;

/// Why no name is shown of a subject whose `PERSON` holds one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NameUnknown {
    /// It holds several names, and not exactly one is marked as the legal one.
    Several,
    /// Its name is in parts, and no text holds the whole.
    Parts,
}

/// The EHRs `links`, the `Link` headers of an answer, name as related ones (RFC
/// 8288 §3).
fn related_ehrs(links: &[String]) -> Result<Vec<Uuid>, CdrError> {
    links
        .iter()
        .filter_map(|link| link.split_once(">; rel=\"related\""))
        .map(|(target, _)| {
            let ehr_id = target.rsplit('/').next().and_then(|id| id.parse().ok());
            ehr_id.ok_or(CdrError::Shape)
        })
        .collect()
}

/// One record of a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Patient {
    /// Whom it is about.
    pub about: RecordSubject,
    /// When the EHR was created, `None` for a record read by itself.
    pub created: Option<String>,
}

/// A page of the list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PatientList {
    /// The records, newest first.
    pub patients: Vec<Patient>,
    /// The records of the whole list.
    pub total: u64,
    /// Whether the search found more persons than the [`MOST_FOUND`] whose
    /// records the list holds.
    pub more: bool,
}

/// The part of an `EHR_STATUS` that names its subject.
#[derive(Deserialize)]
struct EhrStatus {
    subject: PartySelf,
}

/// `PARTY_SELF`, with its reference when it has one.
#[derive(Deserialize)]
pub(in crate::cdr) struct PartySelf {
    external_ref: Option<PartyRef>,
}

impl PartySelf {
    /// The subject the reference names, `None` without one.
    pub(in crate::cdr) fn subject(self) -> Option<Subject> {
        self.external_ref.map(|reference| Subject {
            id: reference.id.value,
            namespace: reference.namespace,
        })
    }
}

/// `PARTY_REF`, its id and namespace.
#[derive(Deserialize)]
struct PartyRef {
    id: ObjectId,
    namespace: String,
}

/// The subject an `EHR_STATUS` names: its whole id and the namespace it is
/// an id in.
#[derive(Clone, PartialEq, Eq)]
pub struct Subject {
    /// `PARTY_REF.id.value`.
    pub id: String,
    /// `PARTY_REF.namespace`.
    pub namespace: String,
}

impl fmt::Debug for Subject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Subject")
            .field("namespace", &self.namespace)
            .finish_non_exhaustive()
    }
}

/// `OBJECT_ID`, its value alone.
#[derive(Deserialize)]
struct ObjectId {
    value: String,
}

impl Cdr {
    /// Reads the page `query` asks for.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a row is not what its query selects,
    /// and the errors of the calls.
    pub async fn patients(
        &self,
        credential: &Credential,
        query: &PatientQuery,
    ) -> Result<PatientList, CdrError> {
        if let Some(ehr_id) = query.alone() {
            let found = self
                .records_of(credential, &BTreeSet::from([ehr_id]))
                .await?;
            return Ok(PatientList {
                total: u64::from(!found.is_empty()),
                more: false,
                patients: found
                    .into_values()
                    .map(|about| Patient {
                        about,
                        created: None,
                    })
                    .collect(),
            });
        }
        let asked = query.persons();
        let searched = if asked.is_empty() {
            None
        } else {
            let found = self.persons_by(credential, asked).await?;
            // Newest first, each person once, whichever query found them.
            let mut found: BTreeMap<_, _> = found
                .into_iter()
                .map(|person| Ok((Reverse(uid(&person).ok_or(CdrError::Shape)?), person)))
                .collect::<Result<_, CdrError>>()?;
            let more = found.len() > MOST_FOUND;
            while found.len() > MOST_FOUND {
                found.pop_last();
            }
            if let Some(born) = &query.birth_date {
                found.retain(|_, person| born_on(person, born));
            }
            Some((Persons(found.into_values().collect()), more))
        };
        let subjects = searched.as_ref().map(|(found, _)| found.references());
        let more = searched.as_ref().is_some_and(|(_, more)| *more);
        if subjects.as_ref().is_some_and(BTreeSet::is_empty) {
            return Ok(PatientList {
                more,
                ..PatientList::default()
            });
        }
        let (page, (count, parameters)) = query.records(subjects.as_ref());
        let (set, total) = futures::future::try_join(
            self.query(credential, Scope::Population, &page, &parameters),
            self.count(credential, Scope::Population, &count, &parameters),
        )
        .await?;
        let listed = Listed::of(&set)?;
        let persons = match searched {
            Some((found, _)) => found,
            None => {
                self.persons_of(
                    credential,
                    listed.iter().filter_map(|one| one.subject.as_ref()),
                )
                .await?
            }
        };
        Ok(PatientList {
            patients: listed
                .iter()
                .map(|one| Patient {
                    about: one.about(&persons),
                    created: Some(one.created.clone()),
                })
                .collect(),
            total,
            more,
        })
    }

    /// Reads whom each record of `ids` is about, by its EHR id. One that AQL
    /// leaves out is read by itself, and one the user may not read is absent.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a row is not what its query selects,
    /// and the errors of the calls.
    pub async fn records_of(
        &self,
        credential: &Credential,
        ids: &BTreeSet<Uuid>,
    ) -> Result<BTreeMap<Uuid, RecordSubject>, CdrError> {
        let all: Vec<Uuid> = ids.iter().copied().collect();
        let listed = self
            .listed(credential, all.chunks(MOST_NAMED), |some, parameters| {
                one_of(
                    "e/ehr_id/value",
                    'e',
                    some.iter().map(Uuid::to_string),
                    parameters,
                )
            })
            .await?;
        let named = listed.iter().filter_map(|one| one.subject.as_ref());
        let persons = self.persons_of(credential, named).await?;
        let mut read: BTreeMap<Uuid, RecordSubject> = listed
            .iter()
            .map(|one| (one.ehr_id, one.about(&persons)))
            .collect();
        let apart: Vec<Uuid> = all
            .into_iter()
            .filter(|id| !read.contains_key(id))
            .collect();
        read.extend(self.records_one_by_one(credential, &apart).await?);
        Ok(read)
    }

    /// Reads whom each record of `ids` is about, each by itself as the head of
    /// its pages is; one the user may not read is absent.
    ///
    /// # Errors
    /// Returns the errors of the calls but a `403`.
    pub async fn records_one_by_one(
        &self,
        credential: &Credential,
        ids: &[Uuid],
    ) -> Result<BTreeMap<Uuid, RecordSubject>, CdrError> {
        let read: Vec<Option<RecordSubject>> = stream::iter(ids.to_vec())
            .map(|id| async move {
                match self.whom(credential, id).await {
                    Err(error) if error.refused() == Some(StatusCode::FORBIDDEN) => {
                        tracing::warn!(read = "a patient a page names", status = ?error.refused(), "the CDR refused a read");
                        Ok(None)
                    }
                    read => Ok(read?.map(|(about, _)| about)),
                }
            })
            .buffered(AT_ONCE)
            .try_collect()
            .await?;
        Ok(read
            .into_iter()
            .flatten()
            .map(|about| (about.ehr_id, about))
            .collect())
    }

    /// Reads whom the record of each of `subjects` is about, by the subject;
    /// a subject no record of the population names is absent.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a row is not what its query selects,
    /// and the errors of the calls.
    pub async fn records_about(
        &self,
        credential: &Credential,
        subjects: &BTreeSet<Reference>,
    ) -> Result<BTreeMap<Reference, RecordSubject>, CdrError> {
        let all: Vec<Reference> = subjects.iter().cloned().collect();
        let named: Vec<Subject> = subjects
            .iter()
            .filter_map(|subject| {
                Some(Subject {
                    id: subject.id.clone(),
                    namespace: subject.namespace.clone()?,
                })
            })
            .collect();
        let (listed, persons) = futures::future::try_join(
            self.listed(credential, all.chunks(MOST_NAMED), |some, parameters| {
                named_by(some, parameters)
            }),
            self.persons_of(credential, named.iter()),
        )
        .await?;
        Ok(listed
            .into_iter()
            .filter_map(|one| {
                let about = one.about(&persons);
                let subject = one.subject?;
                let reference = Reference {
                    namespace: Some(subject.namespace),
                    id: subject.id,
                };
                Some((reference, about))
            })
            .collect())
    }

    /// Whom the record `ehr_id` is about, whose status names `subject` and says by
    /// `flags` whether it is queryable and modifiable, with the `PERSON` that says so.
    /// One the CDR does not show the user leaves the record without a name and keeps
    /// it open.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a row is not one party, and the errors of
    /// the calls but a `403`.
    pub(in crate::cdr) async fn named(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        flags: (bool, bool),
        subject: Option<Subject>,
    ) -> Result<(RecordSubject, Option<(Party, Subject)>), CdrError> {
        let read = match self.persons_of(credential, subject.iter()).await {
            Err(error) if error.refused() == Some(StatusCode::FORBIDDEN) => {
                tracing::warn!(read = "whom a record is about", status = ?error.refused(), "the CDR refused a read");
                Persons::default()
            }
            read => read?,
        };
        let person = subject.as_ref().and_then(|subject| read.of(subject));
        let person = person.cloned();
        let about = read.about(ehr_id, flags, subject.as_ref());
        Ok((about, person.zip(subject)))
    }

    /// Reads the records beside `ehr_id` that are about `person` too, as after a
    /// merge in the patient index, newest first, and whether one that is archived or
    /// not queryable is left out untold. `subject` is what the status of `ehr_id`
    /// names the person by.
    ///
    /// The CDR names every other record the user may read in the answer to a look-up by
    /// subject. That puts the subject id in the request line, so only a pseudonym is
    /// looked up so. Any other is asked for with AQL, which leaves those records out.
    pub(in crate::cdr) async fn others_of(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        person: &Party,
        subject: &Subject,
    ) -> Result<(Vec<OtherRecord>, bool), CdrError> {
        let read = async {
            if declares(person, subject)
                && let Some(told) = self.related(credential, subject).await?
            {
                return Ok::<_, CdrError>((told, false));
            }
            let found = self.others_queried(credential, ehr_id, person).await?;
            Ok((found, true))
        };
        let (mut others, untold) = match read.await {
            Err(error) if error.refused() == Some(StatusCode::FORBIDDEN) => {
                tracing::warn!(read = "the other records of a person", status = ?error.refused(), "the CDR refused a read");
                (Vec::new(), true)
            }
            read => read?,
        };
        others.sort_by(|a, b| (&b.created, b.ehr_id).cmp(&(&a.created, a.ehr_id)));
        others.dedup();
        Ok((others, untold))
    }

    /// Reads the records beside the one `subject` names that the CDR says are of the
    /// same person, `None` when it finds no record by `subject`.
    async fn related(
        &self,
        credential: &Credential,
        subject: &Subject,
    ) -> Result<Option<Vec<OtherRecord>>, CdrError> {
        // NOTE: ITS-REST 1.1.0 EHR API, ehr_get_by_subject: the answer is the one EHR whose status
        // names the reference; its Link to each other one is FerroEHR's own.
        let mut request = Request::new(Method::GET, String::from("/ehr"));
        request.query("subject_id", &subject.id);
        request.query("subject_namespace", &subject.namespace);
        let answer = match self
            .answer(&self.api, request, credential, StatusCode::OK)
            .await
        {
            Err(error) if error.refused() == Some(StatusCode::NOT_FOUND) => return Ok(None),
            answer => answer?,
        };
        let told = related_ehrs(&answer.header_all("link"))?;
        stream::iter(told)
            .map(|ehr_id| async move {
                let ehr = self.ehr(credential, ehr_id).await?;
                Ok(OtherRecord {
                    ehr_id,
                    created: ehr.time_created.value,
                })
            })
            .buffered(AT_ONCE)
            .try_collect()
            .await
            .map(Some)
    }

    /// Reads the records beside `ehr_id` whose status names `person` by a reference
    /// it holds. AQL answers the ones the user may read, and leaves out one that is
    /// archived or not queryable.
    async fn others_queried(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        person: &Party,
    ) -> Result<Vec<OtherRecord>, CdrError> {
        let references: Vec<Reference> = references_of(person).into_iter().collect();
        let mut listed = self
            .listed(credential, references.chunks(MOST_NAMED), named_by)
            .await?;
        listed.retain(|one| one.ehr_id != ehr_id);
        if listed.is_empty() {
            return Ok(Vec::new());
        }
        // An identifier another person carries too tells neither, so each record is told from its
        // own subject before it is called this person's.
        let named = listed.iter().filter_map(|one| one.subject.as_ref());
        let persons = self.persons_of(credential, named).await?;
        let same = |one: &Listed| {
            let about = one.subject.as_ref().and_then(|subject| persons.of(subject));
            about.and_then(uid) == uid(person)
        };
        Ok(listed
            .into_iter()
            .filter(same)
            .map(|one| OtherRecord {
                ehr_id: one.ehr_id,
                created: one.created,
            })
            .collect())
    }

    /// Reads the records each of `chunks` names by the condition `clause`
    /// gives it.
    async fn listed<'a, T: 'a>(
        &self,
        credential: &Credential,
        chunks: impl Iterator<Item = &'a [T]>,
        clause: impl Fn(&'a [T], &mut BTreeMap<String, String>) -> String,
    ) -> Result<Vec<Listed>, CdrError> {
        let reads = chunks.map(|some| {
            let mut parameters = BTreeMap::new();
            let aql = format!("{COLUMNS} WHERE {}", clause(some, &mut parameters));
            async move {
                Listed::of(
                    &self
                        .query(credential, Scope::Population, &aql, &parameters)
                        .await?,
                )
            }
        });
        Ok(futures::future::try_join_all(reads)
            .await?
            .into_iter()
            .flatten()
            .collect())
    }

    /// The `PERSON` that `subject` is: the one of that id, or of another
    /// namespace the only one that carries it as an identifier. `None` for a
    /// subject the user may read none of.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a row is not one party, and the errors
    /// of the calls.
    pub async fn person_of(
        &self,
        credential: &Credential,
        subject: &Subject,
    ) -> Result<Option<Uuid>, CdrError> {
        let id = if subject.namespace == PARTIES {
            Some(object_id(&subject.id).to_owned())
        } else {
            self.persons_of(credential, std::iter::once(subject))
                .await?
                .of(subject)
                .and_then(uid)
        };
        // NOTE: RM common master06 §Version Identification: a party is named by its versioned
        // object id, a UUID here, so any other subject id legitimately names none.
        Ok(id.and_then(|id| id.parse().ok()))
    }

    /// Reads the persons `subjects` name: by id those that can be a party's,
    /// and by identifier those of another namespace, at once.
    async fn persons_of<'a>(
        &self,
        credential: &Credential,
        subjects: impl Iterator<Item = &'a Subject>,
    ) -> Result<Persons, CdrError> {
        let mut ids = BTreeSet::new();
        let mut carried = BTreeSet::new();
        for subject in subjects {
            // NOTE: RM common master06 §Version Identification: a party is named by its versioned
            // object id, a UUID here, so any other subject id legitimately names none by its id.
            if let Ok(id) = object_id(&subject.id).parse::<Uuid>() {
                ids.insert(id.to_string());
            }
            if subject.namespace != PARTIES {
                carried.insert(subject.id.clone());
            }
        }
        let (by_id, carriers) = futures::future::try_join(
            self.parties_of(credential, &ids),
            self.carriers_of(credential, carried.into_iter().collect()),
        )
        .await?;
        Ok(Persons(
            by_id
                .into_values()
                .filter(|party| matches!(party, Party::Person(_)))
                .chain(carriers)
                .collect(),
        ))
    }

    /// Reads the persons that carry one of the identifiers `ids`, whoever
    /// issued it.
    async fn carriers_of(
        &self,
        credential: &Credential,
        ids: Vec<String>,
    ) -> Result<Vec<Party>, CdrError> {
        let searches = ids.chunks(MOST_NAMED).map(|some| {
            let mut parameters = BTreeMap::new();
            let carried = one_of(
                "p/details/items/value/id",
                'i',
                some.iter().cloned(),
                &mut parameters,
            );
            (
                format!("SELECT p FROM PERSON p WHERE {carried}"),
                parameters,
            )
        });
        self.persons_by(credential, searches).await
    }

    /// Reads the persons `searches` find, all at once.
    async fn persons_by(
        &self,
        credential: &Credential,
        searches: impl IntoIterator<Item = Aql>,
    ) -> Result<Vec<Party>, CdrError> {
        let reads = searches.into_iter().map(|(aql, parameters)| async move {
            parties(
                &self
                    .query(credential, Scope::Population, &aql, &parameters)
                    .await?,
            )
        });
        Ok(futures::future::try_join_all(reads)
            .await?
            .into_iter()
            .flatten()
            .collect())
    }

    /// Reads the ids of the records whose subject has the id `subject_id`,
    /// each with the namespace, `most` of them at the most.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a row is not one record, and the
    /// errors of the call.
    pub async fn records_sharing(
        &self,
        credential: &Credential,
        subject_id: &str,
        most: u16,
    ) -> Result<Vec<(Uuid, Option<String>)>, CdrError> {
        let aql = format!("{COLUMNS} WHERE {SUBJECT_ID} = $subject LIMIT {most}");
        let parameters = BTreeMap::from([("subject", subject_id.to_owned())]);
        let set = self
            .query(credential, Scope::Population, &aql, &parameters)
            .await?;
        Ok(Listed::of(&set)?
            .into_iter()
            .map(|one| (one.ehr_id, one.subject.map(|subject| subject.namespace)))
            .collect())
    }

    /// Reads the subject of the EHR `ehr_id` from its `EHR_STATUS`, its whole
    /// id and namespace, or `None` when the status names no subject reference.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn subject(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<Option<Subject>, CdrError> {
        let request = Request::new(Method::GET, format!("/ehr/{ehr_id}/ehr_status"));
        let status: EhrStatus = self.send(request, credential).await?;
        Ok(status.subject.subject())
    }
}

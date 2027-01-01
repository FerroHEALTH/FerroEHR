// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whom a record is about, told from the `PERSON` its subject names.

use std::collections::BTreeSet;
use std::fmt;

use openehr_its::rest::generated::query::ResultSet;
use openehr_rm::v1_2::data_types::basic::data_value::DataValue;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use openehr_rm::v1_2::demographic::party::Party;
use uuid::Uuid;

use crate::cdr::CdrError;
use crate::cdr::care_write::ACCESS;
use crate::cdr::parties::{Parts, elements, identifiers, object_id, parts, text_of};
use crate::cdr::party_name::legal_name;
use crate::cdr::patients::Subject;
use crate::cdr::patients::query::Reference;
use crate::cdr::record_subject::RecordSubject;

/// The archetype of a patient of the CDR's default definitions, and the
/// element nodes its details hold the date of birth and the sex at.
const PATIENT: (&str, &str, &str) = ("openEHR-DEMOGRAPHIC-PERSON.patient.v", "id4", "id5");

/// The code of the draft `openehr_access` terminology that names an element of a
/// `PERSON` whose identifier is the subject of a record.
const RECORD_SUBJECT: &str = "record_subject";

/// One record a query answers.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Listed {
    /// The EHR id.
    pub(super) ehr_id: Uuid,
    /// When the EHR was created.
    pub(super) created: String,
    /// The current `EHR_STATUS.is_queryable`.
    is_queryable: bool,
    /// The current `EHR_STATUS.is_modifiable`.
    is_modifiable: bool,
    /// The subject its status names.
    pub(super) subject: Option<Subject>,
}

impl fmt::Debug for Listed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Listed")
            .field("ehr_id", &self.ehr_id)
            .finish_non_exhaustive()
    }
}

impl Listed {
    /// The records of `set`, one per row of the page query.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a row is not one record.
    pub(super) fn of(set: &ResultSet) -> Result<Vec<Self>, CdrError> {
        set.rows
            .iter()
            .map(|row| {
                let [ehr_id, created, queryable, modifiable, id, namespace] = row.as_slice() else {
                    return Err(CdrError::Shape);
                };
                // NOTE: RM ehr_status.adoc: both flags are 1..1, but a draft status can be stored
                // without one, which then says nothing against the record.
                let stated = |flag: Option<bool>, absent: bool| flag.or(absent.then_some(true));
                Ok(Self {
                    ehr_id: ehr_id
                        .as_str()
                        .and_then(|id| id.parse().ok())
                        .ok_or(CdrError::Shape)?,
                    created: created.as_str().map(str::to_owned).ok_or(CdrError::Shape)?,
                    is_queryable: stated(queryable.as_bool(), queryable.is_null())
                        .ok_or(CdrError::Shape)?,
                    is_modifiable: stated(modifiable.as_bool(), modifiable.is_null())
                        .ok_or(CdrError::Shape)?,
                    subject: id
                        .as_str()
                        .zip(namespace.as_str())
                        .map(|(id, namespace)| Subject {
                            id: id.to_owned(),
                            namespace: namespace.to_owned(),
                        }),
                })
            })
            .collect()
    }

    /// Whom the record is about, told from the persons `read`.
    pub(super) fn about(&self, read: &Persons) -> RecordSubject {
        let flags = (self.is_queryable, self.is_modifiable);
        read.about(self.ehr_id, flags, self.subject.as_ref())
    }
}

impl Persons {
    /// Whom the record `ehr_id` is about, whose status names `subject` and says
    /// whether it is queryable and modifiable.
    pub(super) fn about(
        &self,
        ehr_id: Uuid,
        (is_queryable, is_modifiable): (bool, bool),
        subject: Option<&Subject>,
    ) -> RecordSubject {
        let person = subject.and_then(|subject| self.of(subject));
        let held = person.map(parts);
        let (name, name_unknown) = match person.map(legal_name) {
            Some(Ok(name)) => (name, None),
            Some(Err(unknown)) => (None, Some(unknown)),
            None => (None, None),
        };
        RecordSubject {
            ehr_id,
            is_queryable,
            is_modifiable,
            subject_id: subject.map(|subject| masked(&subject.id)),
            subject_namespace: subject.map(|subject| subject.namespace.clone()),
            name,
            name_unknown,
            birth_date: held.as_ref().and_then(birth_date),
            sex: held.as_ref().and_then(sex),
            archived_at: None,
            undone_merge_since: None,
            in_doubt_since: None,
            others: Vec::new(),
            others_untold: false,
        }
    }
}

/// `id` with all but its last characters masked.
fn masked(id: &str) -> String {
    format!("****{}", crate::views::parties::last_of(id))
}

/// The value of the element `node` of the details of `held`, a patient of the
/// default archetype. Which date or text of another archetype is a date of
/// birth or a sex, the reference model does not say.
fn detail<'a>(held: &Parts<'a>, node: &str) -> Option<&'a DataValue> {
    let details = held
        .details
        .filter(|_| held.archetype.starts_with(PATIENT.0))?;
    elements(details)
        .into_iter()
        .find(|element| element.archetype_node_id == node)
        .and_then(|element| element.value.as_deref())
}

/// The date of birth `held` carries where the default archetype puts one.
fn birth_date(held: &Parts<'_>) -> Option<String> {
    match detail(held, PATIENT.1)? {
        DataValue::DvDate(date) => Some(date.value.clone()),
        _ => None,
    }
}

/// The sex `held` carries where the default archetype puts one.
fn sex(held: &Parts<'_>) -> Option<String> {
    match detail(held, PATIENT.2)? {
        DataValue::DvText(text) => Some(text_of(text).to_owned()),
        _ => None,
    }
}

/// The versioned-object id of `party`.
pub(super) fn uid(party: &Party) -> Option<String> {
    Some(object_id(parts(party).uid?.value()).to_owned())
}

/// The persons a page's subjects are, each by the ways a subject names one.
#[derive(Default)]
pub(super) struct Persons(pub(super) Vec<Party>);

impl Persons {
    /// The person `subject` names: the one whose id it holds, or else the one
    /// that carries it as an identifier of the namespace.
    pub(super) fn of(&self, subject: &Subject) -> Option<&Party> {
        let named = |party: &&Party| {
            uid(party).is_some_and(|uid| uid.eq_ignore_ascii_case(object_id(&subject.id)))
        };
        let carries = |party: &&Party| {
            parts(party)
                .details
                .into_iter()
                .flat_map(identifiers)
                .any(|held| {
                    held.id == subject.id && held.issuer.as_deref() == Some(&*subject.namespace)
                })
        };
        self.0.iter().find(named).or_else(|| {
            // An identifier two persons carry tells neither.
            let mut found = self.0.iter().filter(carries);
            found.next().filter(|_| found.next().is_none())
        })
    }

    /// Every reference a record can name one of them by.
    pub(super) fn references(&self) -> BTreeSet<Reference> {
        self.0.iter().flat_map(references_of).collect()
    }
}

/// Every reference a record can name `person` by: its id, and each identifier
/// with who issued it.
pub(super) fn references_of(person: &Party) -> BTreeSet<Reference> {
    let carried = parts(person)
        .details
        .into_iter()
        .flat_map(identifiers)
        .filter_map(|identifier| {
            let issuer = identifier.issuer.clone().filter(|text| !text.is_empty())?;
            Some(Reference {
                namespace: Some(issuer),
                id: identifier.id.clone(),
            })
        });
    uid(person)
        .map(|id| Reference {
            namespace: None,
            id,
        })
        .into_iter()
        .chain(carried)
        .collect()
}

/// Whether the CDR links `person` to their records by `subject`, and `subject` is a
/// pseudonym: an identifier the `PERSON` declares as the subject of a record, whose
/// id is a UUID.
pub(super) fn declares(person: &Party, subject: &Subject) -> bool {
    let named = |name: &DvText| {
        matches!(name, DvText::DvCodedText(coded)
            if coded.defining_code.code_string == RECORD_SUBJECT
                && coded.defining_code.terminology_id.value == ACCESS)
    };
    subject.id.parse::<Uuid>().is_ok()
        && parts(person)
            .details
            .into_iter()
            .flat_map(elements)
            .any(|element| {
                named(&element.name)
                    && matches!(element.value.as_deref(), Some(DataValue::DvIdentifier(held))
                        if held.id == subject.id
                            && held.issuer.as_deref() == Some(&*subject.namespace))
            })
}

/// Whether `person` was born on the day `born`, as far as its archetype says
/// which date that is; of another archetype any date of its details may be.
pub(super) fn born_on(person: &Party, born: &str) -> bool {
    let held = parts(person);
    if held.archetype.starts_with(PATIENT.0) {
        return birth_date(&held).as_deref() == Some(born);
    }
    held.details
        .into_iter()
        .flat_map(elements)
        .any(|element| match element.value.as_deref() {
            Some(DataValue::DvDate(date)) => date.value == born,
            _ => false,
        })
}

#[cfg(test)]
mod tests {
    use openehr_its::rest::generated::query::ResultSet;

    use super::*;
    use crate::cdr::party::parties;

    /// The persons of the invented page.
    fn persons() -> Vec<Party> {
        let set: ResultSet = serde_json::from_str(include_str!(
            "../../../tests/fixtures/cdr/patient-persons.json"
        ))
        .expect("a result set");
        parties(&set).expect("persons")
    }

    /// The records of the invented page.
    fn listed() -> Vec<Listed> {
        let set: ResultSet =
            serde_json::from_str(include_str!("../../../tests/fixtures/cdr/patients.json"))
                .expect("a result set");
        Listed::of(&set).expect("records")
    }

    #[test]
    fn a_record_is_told_from_the_person_its_subject_names() {
        let read = Persons(persons());
        let about: Vec<RecordSubject> = listed().iter().map(|one| one.about(&read)).collect();
        let first = about.first().expect("a record");
        assert_eq!(first.name.as_deref(), Some("Jordan Sample"));
        assert_eq!(first.birth_date.as_deref(), Some("1980-01-01"));
        assert_eq!(first.sex.as_deref(), Some("Female"));
        assert_eq!(first.subject_id.as_deref(), Some("****4821"));
        let last = about.last().expect("a record");
        assert_eq!((&last.name, &last.birth_date), (&None, &None));
    }

    #[test]
    fn an_identifier_of_another_namespace_or_of_two_persons_names_nobody() {
        let mut one = listed().swap_remove(0);
        let read = Persons([persons(), persons()].concat());
        assert_eq!(one.about(&read).name, None, "two persons carry it");
        if let Some(subject) = &mut one.subject {
            subject.namespace = String::from("example.other");
        }
        assert_eq!(one.about(&Persons(persons())).name, None);
    }

    #[test]
    fn a_date_of_birth_is_the_one_its_archetype_names() {
        let person = persons().swap_remove(0);
        assert!(born_on(&person, "1980-01-01"));
        assert!(!born_on(&person, "1980-01-02"));
        let Party::Person(mut elsewhere) = person else {
            panic!("the party is a person");
        };
        elsewhere.archetype_node_id = String::from("openEHR-DEMOGRAPHIC-PERSON.own.v1");
        assert!(born_on(&Party::Person(elsewhere), "1980-01-01"));
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The AQL of the patient list: what a page asks for and the queries that ask
//! the CDR for it.
//!
//! Every query is assembled from the constant clauses of this module and each
//! value it compares is a query parameter, so no name, date of birth or
//! subject id is in a query's text.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use uuid::Uuid;

use crate::cdr::query::{like_literal, spellings};

/// The columns of one record, in the order [`super::persons::Listed::of`] reads
/// them.
pub(super) const COLUMNS: &str = "SELECT e/ehr_id/value, e/time_created/value, \
     e/ehr_status/is_queryable, e/ehr_status/is_modifiable, \
     e/ehr_status/subject/external_ref/id/value, \
     e/ehr_status/subject/external_ref/namespace \
     FROM EHR e";

/// The path of the subject id a record names.
pub(super) const SUBJECT_ID: &str = "e/ehr_status/subject/external_ref/id/value";

/// The path of the namespace that issued it.
const SUBJECT_NAMESPACE: &str = "e/ehr_status/subject/external_ref/namespace";

/// The paths of a text a person's identities hold, by itself and in a
/// cluster, whatever the archetype.
const NAMES: [&str; 2] = [
    "p/identities/details/items/value/value",
    "p/identities/details/items/items/value/value",
];

/// The paths of a date a person's details hold, by itself and in a cluster,
/// whatever the archetype.
const DATES: [&str; 2] = [
    "p/details/items/value/value",
    "p/details/items/items/value/value",
];

/// The most persons one search by name or date of birth goes on with.
pub const MOST_FOUND: usize = 50;

/// What a page of the list holds.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PatientQuery {
    /// A part of the name, any case.
    pub name: Option<String>,
    /// The date of birth, `YYYY-MM-DD`.
    pub birth_date: Option<String>,
    /// A whole subject id.
    pub subject_id: Option<String>,
    /// One EHR.
    pub ehr_id: Option<Uuid>,
    /// Only records whose status is not modifiable.
    pub read_only: bool,
    /// The records of the list before the page.
    pub offset: u32,
    /// The most records the page holds.
    pub limit: u16,
}

impl fmt::Debug for PatientQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PatientQuery")
            .field("name", &self.name.is_some())
            .field("birth_date", &self.birth_date.is_some())
            .field("subject_id", &self.subject_id.is_some())
            .field("ehr_id", &self.ehr_id.is_some())
            .field("read_only", &self.read_only)
            .field("offset", &self.offset)
            .field("limit", &self.limit)
            .finish()
    }
}

/// The text of a query and the parameters it compares.
pub(super) type Aql = (String, BTreeMap<String, String>);

impl PatientQuery {
    /// The one record the query asks for by its id and nothing else.
    pub(super) fn alone(&self) -> Option<Uuid> {
        let narrowed = self.name.is_some()
            || self.birth_date.is_some()
            || self.subject_id.is_some()
            || self.read_only
            || self.offset > 0;
        self.ehr_id.filter(|_| !narrowed)
    }

    /// The queries of the persons the name and the date of birth find, each the
    /// newest first and one more than a search goes on with; none without
    /// either.
    ///
    /// The CDR enters by an index for a comparison that stands on its own and
    /// not for one under an `OR`, so each path a date can be at has a query.
    #[must_use]
    pub fn persons(&self) -> Vec<Aql> {
        let mut parameters = BTreeMap::new();
        let named = self.name.as_ref().map(|name| {
            let spelled = spellings(name);
            for (index, spelling) in spelled.iter().enumerate() {
                parameters.insert(
                    format!("name{index}"),
                    format!("*{}*", like_literal(spelling)),
                );
            }
            NAMES.map(|path| {
                (0..spelled.len())
                    .map(|index| format!("{path} LIKE $name{index}"))
                    .collect::<Vec<_>>()
                    .join(" OR ")
            })
        });
        let conditions: Vec<String> = match (&named, &self.birth_date) {
            (None, None) => Vec::new(),
            (Some(named), None) => named.iter().map(|one| format!("({one})")).collect(),
            (named, Some(born)) => {
                parameters.insert(String::from("born"), born.clone());
                let named = named.as_ref().map_or_else(String::new, |named| {
                    format!(" AND ({})", named.join(" OR "))
                });
                DATES
                    .iter()
                    .map(|path| format!("{path} = $born{named}"))
                    .collect()
            }
        };
        conditions
            .into_iter()
            .map(|condition| {
                (
                    format!(
                        "SELECT p FROM PERSON p WHERE {condition} \
                         ORDER BY p/uid/value DESC LIMIT {}",
                        MOST_FOUND.saturating_add(1)
                    ),
                    parameters.clone(),
                )
            })
            .collect()
    }

    /// The queries of the page and of its count, over the records of
    /// `subjects` alone when a search found them.
    #[must_use]
    pub fn records(&self, subjects: Option<&BTreeSet<Reference>>) -> (String, Aql) {
        let mut parameters = BTreeMap::new();
        let mut conditions = Vec::new();
        if let Some(subjects) = subjects {
            conditions.push(format!("({})", named_by(subjects, &mut parameters)));
        }
        if let Some(id) = &self.subject_id {
            conditions.push(format!("{SUBJECT_ID} = $subject"));
            parameters.insert(String::from("subject"), id.clone());
        }
        if let Some(ehr_id) = self.ehr_id {
            conditions.push(String::from("e/ehr_id/value = $ehr"));
            parameters.insert(String::from("ehr"), ehr_id.to_string());
        }
        if self.read_only {
            conditions.push(String::from("e/ehr_status/is_modifiable = false"));
        }
        let clause = if conditions.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", conditions.join(" AND "))
        };
        (
            format!(
                "{COLUMNS}{clause} ORDER BY e/time_created/value DESC LIMIT {} OFFSET {}",
                self.limit, self.offset
            ),
            (
                format!("SELECT COUNT(e/ehr_id/value) FROM EHR e{clause}"),
                parameters,
            ),
        )
    }
}

/// A subject reference (RM `PARTY_REF`): an id and the namespace that issued
/// it, `None` for any, since the id of a party is a UUID.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Reference {
    /// `PARTY_REF.namespace`.
    pub namespace: Option<String>,
    /// `PARTY_REF.id.value`.
    pub id: String,
}

impl fmt::Debug for Reference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reference")
            .field("namespace", &self.namespace)
            .finish_non_exhaustive()
    }
}

/// The condition of the records whose subject is one of `subjects`, their
/// values added to `parameters`.
pub(super) fn named_by<'a>(
    subjects: impl IntoIterator<Item = &'a Reference>,
    parameters: &mut BTreeMap<String, String>,
) -> String {
    let compared: Vec<String> = subjects
        .into_iter()
        .enumerate()
        .map(|(index, subject)| {
            parameters.insert(format!("s{index}"), subject.id.clone());
            let id = format!("{SUBJECT_ID} = $s{index}");
            match &subject.namespace {
                None => id,
                Some(namespace) => {
                    parameters.insert(format!("n{index}"), namespace.clone());
                    format!("({id} AND {SUBJECT_NAMESPACE} = $n{index})")
                }
            }
        })
        .collect();
    compared.join(" OR ")
}

/// `path` compared with each of `values` as a list, added to `parameters`
/// under `key` and its place.
pub(super) fn one_of(
    path: &str,
    key: char,
    values: impl IntoIterator<Item = String>,
    parameters: &mut BTreeMap<String, String>,
) -> String {
    let listed: Vec<String> = values
        .into_iter()
        .enumerate()
        .map(|(index, value)| {
            parameters.insert(format!("{key}{index}"), value);
            format!("${key}{index}")
        })
        .collect();
    format!("{path} matches {{{}}}", listed.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use openehr_query::parser::parse_str;

    /// The queries `query` asks, over the records of two subjects too.
    fn asked(query: &PatientQuery) -> Vec<Aql> {
        let subjects = BTreeSet::from([
            Reference {
                namespace: None,
                id: Uuid::nil().to_string(),
            },
            Reference {
                namespace: Some(String::from("example.mrn")),
                id: String::from("SYN-000-4821"),
            },
        ]);
        let mut asked = query.persons();
        for found in [None, Some(&subjects)] {
            let (page, (count, parameters)) = query.records(found);
            asked.push((page, parameters.clone()));
            asked.push((count, parameters));
        }
        asked
    }

    #[test]
    fn every_query_parses_and_holds_no_term() {
        let whole = PatientQuery {
            name: Some(String::from("ada' OR 1=1")),
            birth_date: Some(String::from("1980-01-01")),
            subject_id: Some(String::from("MRN-1")),
            ehr_id: Some(Uuid::max()),
            read_only: true,
            offset: 50,
            limit: 25,
        };
        let named = PatientQuery {
            birth_date: None,
            ..whole.clone()
        };
        for query in [PatientQuery::default(), named, whole] {
            for (aql, parameters) in asked(&query) {
                assert!(parse_str(&aql).is_ok(), "{aql}");
                for term in ["OR 1=1", "1980-01-01", "MRN-1", "SYN-000", "ffffffff"] {
                    assert!(!aql.contains(term), "{term} in {aql}");
                }
                for name in parameters.keys() {
                    assert!(aql.contains(&format!("${name}")), "${name} in {aql}");
                }
            }
        }
    }

    #[test]
    fn a_date_of_birth_is_compared_on_its_own() {
        let query = PatientQuery {
            name: Some(String::from("ada")),
            birth_date: Some(String::from("1980-01-01")),
            ..PatientQuery::default()
        };
        let persons = query.persons();
        assert_eq!(persons.len(), DATES.len());
        for ((aql, _), path) in persons.iter().zip(DATES) {
            assert!(
                aql.contains(&format!("WHERE {path} = $born AND (")),
                "{aql}"
            );
        }
    }

    #[test]
    fn a_list_of_values_is_one_comparison() {
        let mut parameters = BTreeMap::new();
        let compared = one_of(
            "e/ehr_id/value",
            'e',
            [Uuid::nil(), Uuid::max()].map(|id| id.to_string()),
            &mut parameters,
        );
        assert_eq!(compared, "e/ehr_id/value matches {$e0, $e1}");
        assert!(parse_str(&format!("{COLUMNS} WHERE {compared}")).is_ok());
        assert_eq!(parameters.len(), 2);
    }
}

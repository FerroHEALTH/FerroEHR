// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The patient list's props: a page of records with each subject's name, date
//! of birth, sex and masked subject id, and the search that chose them.
//!
//! The search term is parsed here into what a search compares: an EHR id,
//! a date of birth, a subject id or a part of the name.

use std::fmt;

use jiff::civil::Date;
use serde::Serialize;
use uuid::Uuid;

use crate::cdr::patients::query::PatientQuery;
use crate::cdr::patients::{NameUnknown, Patient, PatientList};
use crate::cdr::record_subject::{OtherRecord, RecordSubject};
use crate::views::part::Part;

/// The page sizes the list offers, the first the default.
pub const PAGE_SIZES: [u16; 3] = [25, 50, 100];

/// One EHR of the page, as the page draws it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// Whom the record is about.
    #[serde(flatten)]
    pub head: Head,
    /// When the EHR was created, `None` for a record read by itself.
    pub created: Option<String>,
}

impl fmt::Debug for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Row")
            .field("head", &self.head)
            .finish_non_exhaustive()
    }
}

impl From<Patient> for Row {
    fn from(patient: Patient) -> Self {
        Self {
            created: patient.created,
            head: Head::from(patient.about),
        }
    }
}

/// Whom a record is about, as the head of its pages draws it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Head {
    /// The EHR id.
    pub ehr_id: Uuid,
    /// The subject's name.
    pub name: Option<String>,
    /// Why the CDR names nobody, when its `PERSON` holds a name.
    pub name_unknown: Option<NameUnknown>,
    /// The subject's date of birth, `YYYY-MM-DD`.
    pub birth_date: Option<String>,
    /// The subject's sex.
    pub sex: Option<String>,
    /// The last characters of the subject id, the part left unmasked.
    pub subject_last: Option<String>,
    /// The subject's namespace.
    pub namespace: Option<String>,
    /// The current `EHR_STATUS.is_queryable`.
    pub queryable: bool,
    /// The current `EHR_STATUS.is_modifiable`.
    pub modifiable: bool,
    /// Since when the record is archived, whole or in part. The lists of an
    /// archived record leave its archived content out, whatever they show.
    pub archived_at: Option<String>,
    /// Since when a merge of the patient with another is undone while nobody has
    /// decided whose the documents written meanwhile are.
    pub undone_merge_since: Option<String>,
    /// The day since when nobody knows whether another record is the patient's too.
    pub in_doubt_since: Option<String>,
    /// The other records of the same person the user may read, newest first.
    pub others: Vec<OtherRecord>,
    /// Whether one that is archived or not queryable is not among them.
    pub others_untold: bool,
}

impl fmt::Debug for Head {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Head")
            .field("ehr_id", &self.ehr_id)
            .finish_non_exhaustive()
    }
}

impl From<RecordSubject> for Head {
    fn from(about: RecordSubject) -> Self {
        Self {
            ehr_id: about.ehr_id,
            name: about.name,
            name_unknown: about.name_unknown,
            birth_date: about.birth_date,
            sex: about.sex,
            subject_last: about
                .subject_id
                .map(|masked| masked.trim_start_matches('*').to_owned()),
            namespace: about.subject_namespace,
            queryable: about.is_queryable,
            modifiable: about.is_modifiable,
            archived_at: about.archived_at,
            undone_merge_since: about.undone_merge_since,
            in_doubt_since: about.in_doubt_since,
            others: about.others,
            others_untold: about.others_untold,
        }
    }
}

/// A page of the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    /// The records, newest first.
    pub rows: Vec<Row>,
    /// The records of the whole list.
    pub total: u64,
    /// Whether the search found more persons than those whose records these
    /// are.
    pub more: bool,
    /// The zero-based page.
    pub index: u32,
    /// The page size.
    pub size: u16,
}

impl Listing {
    /// The page `list` answers for page `index` of `size`.
    #[must_use]
    pub fn of(list: PatientList, index: u32, size: u16) -> Self {
        Self {
            rows: list.patients.into_iter().map(Row::from).collect(),
            total: list.total,
            more: list.more,
            index,
            size,
        }
    }
}

/// The patient list page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Patients {
    /// The search the page shows, empty for the whole list.
    pub search: String,
    /// Whether the page keeps only the records that take no change.
    pub read_only: bool,
    /// The page.
    pub listing: Part<Listing>,
}

/// Which page of which size a request asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    /// The zero-based page.
    pub index: u32,
    /// The page size, one of [`PAGE_SIZES`].
    pub size: u16,
}

impl Window {
    /// The window of `index` and `size`; a size the list does not offer is
    /// the default one.
    #[must_use]
    pub fn new(index: Option<u32>, size: Option<u16>) -> Self {
        Self {
            index: index.unwrap_or(0),
            size: size
                .filter(|size| PAGE_SIZES.contains(size))
                .unwrap_or(PAGE_SIZES[0]),
        }
    }

    /// The query of this window over the search `term`.
    #[must_use]
    pub fn query(self, term: &str) -> PatientQuery {
        let mut query = PatientQuery {
            offset: self.index.saturating_mul(u32::from(self.size)),
            limit: self.size,
            ..PatientQuery::default()
        };
        let mut name = Vec::new();
        for word in term.split_whitespace() {
            if let Ok(ehr_id) = word.parse::<Uuid>() {
                query.ehr_id = Some(ehr_id);
            } else if let Some(date) = birth_date(word) {
                query.birth_date = Some(date.to_string());
            } else if word.chars().any(|c| c.is_ascii_digit()) {
                query.subject_id = Some(word.to_owned());
            } else {
                name.push(word);
            }
        }
        if !name.is_empty() {
            query.name = Some(name.join(" "));
        }
        query
    }
}

/// The date `word` writes, as `YYYY-MM-DD` or as day, month and year joined
/// by `-`, `/` or `.`.
// NOTE: no specification governs this: our own design; a word that is no date is a subject id or
// a part of a name, so the parse failure is the answer.
fn birth_date(word: &str) -> Option<Date> {
    if let Ok(date) = word.parse::<Date>() {
        return Some(date);
    }
    let mut parts = word.split(['-', '/', '.']);
    let (day, month, year) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || year.len() != 4 {
        return None;
    }
    Date::new(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?).ok()
}

/// The patient a row of another list names.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Person {
    /// The subject's name.
    pub name: Option<String>,
    /// Why the CDR names nobody, when its `PERSON` holds a name.
    pub name_unknown: Option<NameUnknown>,
    /// The subject's date of birth, `YYYY-MM-DD`.
    pub birth_date: Option<String>,
    /// The subject's sex.
    pub sex: Option<String>,
    /// The last characters of the subject id, the part left unmasked.
    pub subject_last: Option<String>,
}

impl fmt::Debug for Person {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Person")
            .field("card", &self.name.is_some())
            .finish_non_exhaustive()
    }
}

impl From<RecordSubject> for Person {
    fn from(patient: RecordSubject) -> Self {
        Self {
            name: patient.name,
            name_unknown: patient.name_unknown,
            birth_date: patient.birth_date,
            sex: patient.sex,
            subject_last: patient
                .subject_id
                .map(|masked| masked.trim_start_matches('*').to_owned()),
        }
    }
}

/// The characters of a subject id a page shows, as many as the CDR leaves
/// unmasked.
const SHOWN: usize = 4;

/// The last characters of the subject id `id`; `None` for one so short that
/// they would be the whole of it.
#[must_use]
pub fn last_of(id: &str) -> Option<String> {
    let hidden = id
        .chars()
        .count()
        .checked_sub(SHOWN)
        .filter(|&hidden| hidden > 0)?;
    Some(id.chars().skip(hidden).collect())
}

/// Whom a row of another list names as its patient.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum Subject {
    /// The row names no patient.
    None,
    /// A record of the subject is listed.
    Known {
        /// The patient.
        person: Person,
    },
    /// No record of the patient is listed.
    #[serde(rename_all = "camelCase")]
    Unlisted {
        /// The last characters of the subject id the row names, when it does.
        subject_last: Option<String>,
    },
    /// The row names a subject id and not the namespace that issued it.
    #[serde(rename_all = "camelCase")]
    Unplaced {
        /// The last characters of the subject id.
        subject_last: Option<String>,
    },
    /// The patient could not be read.
    Unread,
}

impl fmt::Debug for Subject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::None => "None",
            Self::Known { .. } => "Known",
            Self::Unlisted { .. } => "Unlisted",
            Self::Unplaced { .. } => "Unplaced",
            Self::Unread => "Unread",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_subject_id_shows_its_end_and_never_the_whole() {
        assert_eq!(last_of("SYN-000-4821").as_deref(), Some("4821"));
        assert_eq!(last_of("4821"), None);
        assert_eq!(last_of(""), None);
    }

    #[test]
    fn a_term_is_read_as_what_a_search_compares() {
        let query = Window::new(Some(2), Some(50)).query("  ada  van Voorbeeld 04-03-1971 ");
        assert_eq!(query.name.as_deref(), Some("ada van Voorbeeld"));
        assert_eq!(query.birth_date.as_deref(), Some("1971-03-04"));
        assert_eq!((query.offset, query.limit), (100, 50));
        assert!(query.subject_id.is_none() && query.ehr_id.is_none());
    }

    #[test]
    fn an_id_is_an_ehr_id_or_a_subject_id() {
        let query = Window::new(None, None)
            .query("7d44b88c-4199-4bad-97dc-d78268e01398 MRN-000123 1971-03-04");
        assert_eq!(
            query.ehr_id.map(|id| id.to_string()).as_deref(),
            Some("7d44b88c-4199-4bad-97dc-d78268e01398")
        );
        assert_eq!(query.subject_id.as_deref(), Some("MRN-000123"));
        assert_eq!(query.birth_date.as_deref(), Some("1971-03-04"));
        assert!(query.name.is_none());
    }

    #[test]
    fn an_empty_term_asks_for_the_whole_list() {
        let query = Window::new(None, Some(7)).query("");
        assert_eq!(
            query,
            PatientQuery {
                limit: 25,
                ..PatientQuery::default()
            }
        );
    }

    #[test]
    fn a_word_that_is_no_date_is_not_read_as_one() {
        for word in ["31-02-1971", "4-3-71", "1-2-3-4"] {
            assert_eq!(birth_date(word), None, "{word}");
        }
    }
}

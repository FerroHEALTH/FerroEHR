// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The patient list's props: a page of EHRs with each subject's name, date
//! of birth, sex and masked subject id, and the search that chose them.
//!
//! The search term is parsed here into what the CDR searches by: an EHR id,
//! a date of birth, a subject id or a part of the name.

use std::fmt;

use jiff::civil::Date;
use serde::Serialize;
use uuid::Uuid;

use crate::cdr::patients::{NameUnknown, Patient, PatientList, PatientQuery};
use crate::cdr::record_subject::RecordSubject;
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
    /// The compositions the EHR holds.
    pub compositions: u64,
    /// The last commit to one of them.
    pub last_committed: Option<String>,
    /// Whether the subject's `PERSON` is archived.
    pub person_archived: bool,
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
            compositions: patient.compositions,
            last_committed: patient.last_committed.clone(),
            person_archived: patient.person_archived_at.is_some(),
            head: Head::from(RecordSubject::from(patient)),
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
    /// The last characters of the subject id, the part the CDR leaves unmasked.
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
        }
    }
}

/// A page of the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    /// The EHRs, newest first.
    pub rows: Vec<Row>,
    /// The EHRs of the whole list.
    pub total: u64,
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
    /// The filters the page keeps.
    pub narrowing: Narrowing,
    /// Whether the CDR refused the search because its deployment does not say
    /// where a patient's name or date of birth is.
    pub unsearchable: bool,
    /// The page.
    pub listing: Part<Listing>,
    /// The moment the page was drawn, an RFC 3339 instant, which a last commit
    /// is written against ("Today 10:42") so the server and browser renders agree.
    pub now: String,
}

/// The filters of the list.
///
/// The canvas draws three (`EHR-FindPatient`): a status that needs attention, a
/// commit in the last two days and more than 100 compositions. The fourth
/// leaves archived records out. No specification governs them: our own design.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a filter of its own, on or off in any combination"
)]
pub struct Narrowing {
    /// Only EHRs whose status is not queryable or not modifiable.
    pub attention: bool,
    /// Only EHRs committed to in the last two days.
    pub recent: bool,
    /// Only EHRs holding more than 100 compositions.
    pub large: bool,
    /// Only EHRs, and in a search only patients, that are not archived.
    pub unarchived: bool,
}

impl Narrowing {
    /// `query` kept to these filters, a recent commit counted back from `now`.
    #[must_use]
    pub fn apply(self, mut query: PatientQuery, now: jiff::Timestamp) -> PatientQuery {
        query.needs_attention = self.attention;
        query.committed_since = self
            .recent
            .then(|| (now - jiff::SignedDuration::from_hours(48)).to_string());
        query.compositions_over = self.large.then_some(100);
        query.not_archived = self.unarchived;
        query
    }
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

/// The patient a row of another list names, as the patient list answers it.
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
    /// The last characters of the subject id, the part the CDR leaves unmasked.
    pub subject_last: Option<String>,
}

impl fmt::Debug for Person {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Person")
            .field("card", &self.name.is_some())
            .finish_non_exhaustive()
    }
}

impl From<Patient> for Person {
    fn from(patient: Patient) -> Self {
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

/// The characters of a subject id a page shows, as many as the CDR's patient
/// list leaves unmasked.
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
    /// The patient list holds the subject.
    Known {
        /// The patient.
        person: Person,
    },
    /// The patient list holds no EHR of the patient.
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
    /// The patient list could not be read for the patient.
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
    fn each_filter_sets_what_the_cdr_keeps() {
        let now: jiff::Timestamp = "2026-12-18T10:00:00Z".parse().expect("an instant");
        let query = Narrowing {
            attention: true,
            recent: true,
            large: true,
            unarchived: true,
        }
        .apply(PatientQuery::default(), now);
        assert!(query.needs_attention);
        assert!(query.not_archived);
        assert_eq!(
            query.committed_since.as_deref(),
            Some("2026-12-16T10:00:00Z")
        );
        assert_eq!(query.compositions_over, Some(100));
        let none = Narrowing::default().apply(PatientQuery::default(), now);
        assert_eq!(none, PatientQuery::default());
    }

    #[test]
    fn a_term_is_read_as_what_the_cdr_searches_by() {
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

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The compositions committed against one template, over every record the
//! user may read, a page at a time and narrowed.
//!
//! Each read is AQL over the CDR's Query API (ITS-REST 1.1.0,
//! `POST {api}query/aql`). Every query is assembled from the constant
//! clauses of this module, and every value it compares is a query parameter,
//! so no user input reaches a query's text. The CDR leaves out the records
//! the user may not read and writes each read to its access log.

use std::collections::BTreeMap;

use openehr_its::rest::generated::query::ResultSet;
use openehr_rm::v1_2::common::generic::party_proxy::PartyProxy;
use uuid::Uuid;

use crate::cdr::CdrError;
use crate::cdr::compositions::{BY_THE_PATIENT, COMPOSER, MOST_VALUES, texts};
use crate::cdr::lifecycle::Draft;
use crate::cdr::record::parties;

/// What a page of the list reads from.
const FROM: &str = "FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
     WHERE c/archetype_details/template_id/value = $template";

/// What its count reads from: no version is told.
const COUNTED: &str = "FROM EHR e CONTAINS COMPOSITION c \
     WHERE c/archetype_details/template_id/value = $template";

/// The columns of a page: the record, the version id and its lifecycle state, the
/// name, the composer and the start of the context.
const COLUMNS: &str = "SELECT e/ehr_id/value, c/uid/value, \
     v/lifecycle_state/defining_code/code_string, c/name/value, c/composer, \
     c/context/start_time/value ";

/// The first composers by name, at most [`MOST_COMPOSERS`] of them.
pub const COMPOSERS: &str = "SELECT DISTINCT c/composer/name \
     FROM EHR e CONTAINS COMPOSITION c \
     WHERE c/archetype_details/template_id/value = $template \
     ORDER BY c/composer/name ASC LIMIT 200";

/// The most composers the filter offers, the limit [`COMPOSERS`] carries.
pub const MOST_COMPOSERS: usize = 200;

/// The most patients one search narrows the list to.
pub const MOST_PATIENTS: u16 = 20;

/// What narrows the list; an empty list of patients or composers keeps every
/// one.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Narrowing {
    /// The template.
    pub template: String,
    /// The records a patient search found, at most [`MOST_PATIENTS`].
    pub patients: Vec<Uuid>,
    /// The composer names to keep, at most [`MOST_VALUES`] of them.
    pub composers: Vec<String>,
    /// Whether to keep what the patients composed, beside those names.
    pub patient: bool,
    /// The first instant a context starts at, RFC 3339.
    pub from: Option<String>,
}

impl std::fmt::Debug for Narrowing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Narrowing")
            .field("template", &self.template)
            .field("patients", &self.patients.len())
            .field("composers", &self.composers.len())
            .field("patient", &self.patient)
            .field("from", &self.from)
            .finish()
    }
}

impl Narrowing {
    /// The clause beyond the template and the parameters it compares.
    fn clause(&self) -> (String, BTreeMap<String, String>) {
        let mut text = String::new();
        let mut parameters = BTreeMap::from([(String::from("template"), self.template.clone())]);
        let patients: Vec<String> = self.patients.iter().map(Uuid::to_string).collect();
        for (path, key, values) in [
            ("e/ehr_id/value", "ehr", &patients),
            (COMPOSER, "composer", &self.composers),
        ] {
            let mut compared: Vec<String> = values
                .iter()
                .take(MOST_VALUES)
                .enumerate()
                .map(|(index, value)| {
                    parameters.insert(format!("{key}{index}"), value.clone());
                    format!("{path} = ${key}{index}")
                })
                .collect();
            if key == "composer" && self.patient {
                compared.push(String::from(BY_THE_PATIENT));
            }
            if !compared.is_empty() {
                text.push_str(" AND (");
                text.push_str(&compared.join(" OR "));
                text.push(')');
            }
        }
        if let Some(from) = &self.from {
            text.push_str(" AND c/context/start_time/value >= $from");
            parameters.insert(String::from("from"), from.clone());
        }
        (text, parameters)
    }

    /// The query of the page at `offset` of `limit` rows, newest first, with
    /// its parameters.
    #[must_use]
    pub fn page(&self, offset: u64, limit: u16) -> (String, BTreeMap<String, String>) {
        let (clause, parameters) = self.clause();
        (
            format!(
                "{COLUMNS}{FROM}{clause} ORDER BY c/context/start_time/value DESC \
                 LIMIT {limit} OFFSET {offset}"
            ),
            parameters,
        )
    }

    /// The query of the narrowed list's count, with its parameters.
    #[must_use]
    pub fn count(&self) -> (String, BTreeMap<String, String>) {
        let (clause, parameters) = self.clause();
        (
            format!("SELECT COUNT(c/uid/value) {COUNTED}{clause}"),
            parameters,
        )
    }
}

/// One composition of the page.
#[derive(Clone, PartialEq, Eq)]
pub struct Committed {
    /// The record it is in.
    pub ehr_id: Uuid,
    /// The version id, `{uuid}::{system}::{version}`.
    pub uid: Option<String>,
    /// Whether the version is a draft, `None` for a finished one.
    pub draft: Option<Draft>,
    /// The name.
    pub name: Option<String>,
    /// Who composed it.
    pub composer: PartyProxy,
    /// When its context started.
    pub start: Option<String>,
}

impl std::fmt::Debug for Committed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Committed").finish_non_exhaustive()
    }
}

impl Committed {
    /// The compositions of `set`, one per row of six cells.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a row has another number of cells or
    /// names no record, no lifecycle state or no composer.
    pub fn of(mut set: ResultSet) -> Result<Vec<Self>, CdrError> {
        let composers = parties(&mut set, 4)?;
        texts(set, 5)?
            .into_iter()
            .zip(composers)
            .map(|(row, composer)| {
                let mut cells = row.into_iter();
                let mut next = || cells.next().flatten();
                Ok(Self {
                    ehr_id: next()
                        .and_then(|id| Uuid::parse_str(&id).ok())
                        .ok_or(CdrError::Shape)?,
                    uid: next(),
                    draft: Draft::of(next().as_deref())?,
                    name: next(),
                    composer,
                    start: next(),
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use openehr_query::parser::parse_str;
    use uuid::Uuid;

    use super::{COMPOSERS, MOST_COMPOSERS, Narrowing};

    #[test]
    fn every_query_parses_and_holds_no_value() {
        let narrowed = Narrowing {
            template: String::from("Example vital signs.v1"),
            patients: vec![Uuid::nil(), Uuid::max()],
            composers: vec![String::from("Sam Example")],
            patient: true,
            from: Some(String::from("2026-12-18T00:00:00Z")),
        };
        for narrowing in [Narrowing::default(), narrowed] {
            for (aql, _) in [narrowing.page(50, 25), narrowing.count()] {
                assert!(parse_str(&aql).is_ok(), "{aql}");
                for value in ["Example", "0000", "2026"] {
                    assert!(!aql.contains(value), "{aql}");
                }
            }
        }
        assert!(parse_str(COMPOSERS).is_ok());
        assert!(COMPOSERS.ends_with(&format!("LIMIT {MOST_COMPOSERS}")));
    }

    #[test]
    fn each_filter_is_one_condition_of_its_parameters() {
        let (aql, parameters) = Narrowing {
            template: String::from("t.v1"),
            patients: vec![Uuid::nil(), Uuid::max()],
            composers: vec![String::from("City Lab")],
            patient: false,
            from: Some(String::from("2026-12-18T00:00:00Z")),
        }
        .count();
        assert!(aql.ends_with(
            "= $template AND (e/ehr_id/value = $ehr0 OR e/ehr_id/value = $ehr1) \
             AND (c/composer/name = $composer0) AND c/context/start_time/value >= $from"
        ));
        assert_eq!(parameters.len(), 5);
    }
}

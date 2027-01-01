// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's compositions, a page at a time and narrowed.
//!
//! A page lists them newest first, narrowed by a part of their name, their
//! templates and their composers, with the count of the whole narrowed list
//! and the values each filter offers.
//!
//! Every query is assembled from the constant clauses of this module, and
//! every value it compares is a query parameter (`$ehr_id`, `$name`,
//! `$template0`, `$composer0` and on), so no user input reaches a query's
//! text. The page's window is two whole numbers the viewer computes. Each
//! read names the EHR, so the CDR writes it to its access log.

use std::collections::BTreeMap;

use crate::cdr::CdrError;
use crate::cdr::lifecycle::Draft;
use crate::cdr::query::like_literal;
use crate::cdr::record::parties;
use openehr_its::rest::generated::query::ResultSet;
use openehr_rm::v1_2::common::generic::party_proxy::PartyProxy;

/// What a page of the list reads from.
const FROM: &str = "FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
     WHERE e/ehr_id/value = $ehr_id";

/// What its count reads from: no version is told.
const COUNTED: &str = "FROM EHR e CONTAINS COMPOSITION c WHERE e/ehr_id/value = $ehr_id";

/// The columns of a page: the version id and its lifecycle state, the name, the
/// template, the composer, the start of the context and
/// the time of the commit.
const COLUMNS: &str = "SELECT c/uid/value, v/lifecycle_state/defining_code/code_string, \
     c/name/value, c/archetype_details/template_id/value, c/composer, \
     c/context/start_time/value, v/commit_audit/time_committed/value ";

/// The count of the narrowed list.
const COUNT: &str = "SELECT COUNT(c/uid/value) ";

/// The newest first.
const ORDER: &str = " ORDER BY c/context/start_time/value DESC";

/// The path a template filter compares.
const TEMPLATE: &str = "c/archetype_details/template_id/value";

/// The path a composer filter compares.
pub(crate) const COMPOSER: &str = "c/composer/name";

/// The condition that the patient composed the composition `c`.
// NOTE: RM 1.2.0 `common`, PARTY_SELF and PARTY_IDENTIFIED: AQL names no class of a party, so
// the patient is the composer without a name, an identifier and a relationship, or the one related
// as `0|self|`; a composer known by a reference alone is among them.
pub(crate) const BY_THE_PATIENT: &str = "(NOT EXISTS c/composer/name \
     AND NOT EXISTS c/composer/identifiers AND NOT EXISTS c/composer/relationship) \
     OR (c/composer/relationship/defining_code/terminology_id/value = 'openehr' \
     AND c/composer/relationship/defining_code/code_string = '0')";

/// The templates the record's compositions use.
pub const TEMPLATES: &str = "SELECT DISTINCT c/archetype_details/template_id/value \
     FROM EHR e CONTAINS COMPOSITION c WHERE e/ehr_id/value = $ehr_id";

/// The composers of the record's compositions.
pub const COMPOSERS: &str = "SELECT DISTINCT c/composer/name \
     FROM EHR e CONTAINS COMPOSITION c WHERE e/ehr_id/value = $ehr_id";

/// The most values one filter compares, so a query's text stays bounded.
pub const MOST_VALUES: usize = 20;

/// What narrows the list: a part of the name, and the templates and
/// composers it keeps (each list empty for every one).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Narrowing {
    /// A part of the composition's name.
    pub name: Option<String>,
    /// The template ids to keep.
    pub templates: Vec<String>,
    /// The composer names to keep.
    pub composers: Vec<String>,
    /// Whether to keep what the patient composed, beside those names.
    pub patient: bool,
}

impl std::fmt::Debug for Narrowing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Narrowing")
            .field("name", &self.name.is_some())
            .field("templates", &self.templates.len())
            .field("composers", &self.composers.len())
            .field("patient", &self.patient)
            .finish()
    }
}

impl Narrowing {
    /// The `WHERE` clause beyond the EHR and the parameters it compares.
    fn clause(&self) -> (String, BTreeMap<String, String>) {
        let mut text = String::new();
        let mut parameters = BTreeMap::new();
        if let Some(name) = &self.name {
            text.push_str(" AND c/name/value LIKE $name");
            parameters.insert(String::from("name"), format!("*{}*", like_literal(name)));
        }
        for (path, key, values) in [
            (TEMPLATE, "template", &self.templates),
            (COMPOSER, "composer", &self.composers),
        ] {
            let mut compared: Vec<String> = values
                .iter()
                .take(MOST_VALUES)
                .enumerate()
                .map(|(index, value)| {
                    let parameter = format!("{key}{index}");
                    parameters.insert(parameter.clone(), value.clone());
                    format!("{path} = ${parameter}")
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
        (text, parameters)
    }

    /// The query of the page at `offset` of `limit` rows, with its
    /// parameters.
    #[must_use]
    pub fn page(&self, offset: u64, limit: u16) -> (String, BTreeMap<String, String>) {
        let (clause, parameters) = self.clause();
        (
            format!("{COLUMNS}{FROM}{clause}{ORDER} LIMIT {limit} OFFSET {offset}"),
            parameters,
        )
    }

    /// The query of the narrowed list's count, with its parameters.
    #[must_use]
    pub fn count(&self) -> (String, BTreeMap<String, String>) {
        let (clause, parameters) = self.clause();
        (format!("{COUNT}{COUNTED}{clause}"), parameters)
    }
}

/// One composition of the page.
#[derive(Clone, PartialEq)]
pub struct Listed {
    /// The version id, `{uuid}::{system}::{version}`.
    pub uid: Option<String>,
    /// Whether the version is a draft, `None` for a finished one.
    pub draft: Option<Draft>,
    /// The name.
    pub name: Option<String>,
    /// The template id.
    pub template: Option<String>,
    /// Who composed it.
    pub composer: PartyProxy,
    /// When its context started.
    pub start: Option<String>,
    /// When the version was committed.
    pub committed: Option<String>,
}

impl std::fmt::Debug for Listed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Listed").finish_non_exhaustive()
    }
}

/// The text of each cell of each row of `set`, `None` where a cell is
/// empty or holds no text.
///
/// # Errors
/// Returns [`CdrError::Shape`] when a row has other than `width` cells.
pub(crate) fn texts(set: ResultSet, width: usize) -> Result<Vec<Vec<Option<String>>>, CdrError> {
    set.rows
        .into_iter()
        .map(|row| {
            if row.len() != width {
                return Err(CdrError::Shape);
            }
            // NOTE: no specification governs this: our own design; a cell that holds no
            // text (an absent node is `null`) is drawn empty, never as its JSON.
            Ok(row
                .into_iter()
                .map(|cell| {
                    cell.as_str()
                        .map(str::to_owned)
                        .filter(|text| !text.is_empty())
                })
                .collect())
        })
        .collect()
}

impl Listed {
    /// The compositions of `set`, one per row of seven cells.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a row has another number of cells, no
    /// lifecycle state or no composer (RM 1.2.0 `COMPOSITION.composer` is mandatory).
    pub fn of(mut set: ResultSet) -> Result<Vec<Self>, CdrError> {
        let composers = parties(&mut set, 4)?;
        texts(set, 6)?
            .into_iter()
            .zip(composers)
            .map(|(row, composer)| {
                let mut cells = row.into_iter();
                let mut next = || cells.next().flatten();
                Ok(Self {
                    uid: next(),
                    draft: Draft::of(next().as_deref())?,
                    name: next(),
                    template: next(),
                    composer,
                    start: next(),
                    committed: next(),
                })
            })
            .collect()
    }
}

/// The values of a one-column result set, sorted, with no empty value.
///
/// # Errors
/// Returns [`CdrError::Shape`] when a row has another number of cells.
pub fn values(set: ResultSet) -> Result<Vec<String>, CdrError> {
    let mut values: Vec<String> = texts(set, 1)?.into_iter().flatten().flatten().collect();
    values.sort();
    values.dedup();
    Ok(values)
}

#[cfg(test)]
mod tests {
    use openehr_query::parser::parse_str;

    use super::{BY_THE_PATIENT, COMPOSERS, Narrowing, TEMPLATES};

    #[test]
    fn every_composition_query_parses() {
        let narrowed = Narrowing {
            name: Some(String::from("vital")),
            templates: vec![String::from("a.v1"), String::from("b.v1")],
            composers: vec![String::from("Sam Example")],
            patient: true,
        };
        for narrowing in [Narrowing::default(), narrowed] {
            let (page, _) = narrowing.page(50, 25);
            let (count, _) = narrowing.count();
            for aql in [page, count] {
                assert!(parse_str(&aql).is_ok(), "{aql}");
            }
        }
        for aql in [TEMPLATES, COMPOSERS] {
            assert!(parse_str(aql).is_ok(), "{aql}");
        }
    }

    #[test]
    fn a_narrowing_puts_every_value_in_a_parameter() {
        let narrowing = Narrowing {
            name: Some(String::from("x' OR 1=1")),
            templates: vec![String::from("t.v1")],
            composers: vec![String::from("Lee Sample"), String::from("City Lab")],
            patient: false,
        };
        let (aql, parameters) = narrowing.page(0, 25);
        assert!(!aql.contains("OR 1=1"), "{aql}");
        assert!(!aql.contains("Lee Sample"), "{aql}");
        assert_eq!(
            parameters.get("name").map(String::as_str),
            Some("*x' OR 1=1*")
        );
        assert_eq!(
            parameters.get("composer1").map(String::as_str),
            Some("City Lab")
        );
        assert!(aql.contains("(c/composer/name = $composer0 OR c/composer/name = $composer1)"));
    }

    #[test]
    fn what_the_patient_composed_is_one_more_alternative_of_the_composers() {
        let narrowing = |composers: Vec<String>| {
            let patient = true;
            Narrowing {
                composers,
                patient,
                ..Narrowing::default()
            }
            .count()
        };
        let (alone, parameters) = narrowing(Vec::new());
        assert!(
            alone.ends_with(&format!(" AND ({BY_THE_PATIENT})")),
            "{alone}"
        );
        assert!(parameters.is_empty(), "the condition compares no input");
        let (beside, _) = narrowing(vec![String::from("City Lab")]);
        assert!(
            beside.ends_with(&format!(
                " AND (c/composer/name = $composer0 OR {BY_THE_PATIENT})"
            )),
            "{beside}"
        );
    }

    #[test]
    fn a_filter_compares_at_most_its_bound() {
        let narrowing = Narrowing {
            templates: (0..30).map(|index| format!("t{index}.v1")).collect(),
            ..Narrowing::default()
        };
        let (_, parameters) = narrowing.count();
        assert_eq!(parameters.len(), super::MOST_VALUES);
    }
}

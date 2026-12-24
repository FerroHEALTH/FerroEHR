// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The cohort page's criteria, the count query each step of them writes and
//! the counts the page shows.
//!
//! A problem and a result are AQL over the EHR; an age is the CDR's
//! `age_band` cohort predicate, since an EHR holds no date of birth. Every
//! value a criterion compares is a query parameter, but a SNOMED CT concept
//! a problem expands, which `TERMINOLOGY()` takes as a string literal and the
//! page admits only as digits.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::preferences::Locale;
use crate::views::number::shown;

/// The problem list entry a problem criterion reads.
const PROBLEM: &str = "openEHR-EHR-EVALUATION.problem_diagnosis.v1";

/// The laboratory result a result criterion reads.
const RESULT: &str = "openEHR-EHR-OBSERVATION.laboratory_test_result.v1";

/// The analyte of a laboratory result.
const ANALYTE: &str = "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1";

/// The oldest age an age criterion's band reaches.
const OLDEST: u16 = 150;

/// The count below which the page shows "fewer than" rather than the count.
pub const SMALL: u64 = 10;

/// One criterion of a cohort.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Criterion {
    /// A problem on the problem list, by its SNOMED CT concept.
    Problem {
        /// The concept id, digits only.
        code: String,
        /// Whether a subtype of the concept matches too.
        subtypes: bool,
    },
    /// A laboratory result above a value within the last days.
    Result {
        /// The analyte's name as the result records it.
        analyte: String,
        /// The value the result is above.
        above: String,
        /// The unit of the value.
        unit: String,
        /// How many days back the result may be.
        days: u16,
    },
    /// An age at least this many years.
    Age {
        /// The youngest age, in whole years.
        years: u16,
    },
}

impl Criterion {
    /// The criterion as the page draws it, its number as `locale` writes it.
    #[must_use]
    pub fn shown(self, locale: Locale) -> Self {
        match self {
            Self::Result {
                analyte,
                above,
                unit,
                days,
            } => Self::Result {
                analyte,
                above: shown(&above, locale),
                unit,
                days,
            },
            other => other,
        }
    }
}

/// The count query of the first criteria of a cohort: its AQL, its
/// parameters and the age band it runs over, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counting {
    /// The AQL, which selects one count of distinct EHRs.
    pub aql: String,
    /// The values of its parameters, each a JSON scalar's text.
    pub parameters: BTreeMap<String, Bound>,
    /// The `age_band` predicate value, when an age is among the criteria.
    pub age_band: Option<String>,
}

/// A parameter's value: text or a number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bound {
    /// A text.
    Text(String),
    /// A number, as written.
    Number(String),
}

/// The entry `alias` is about the patient: the record can hold an entry about
/// a foetus, a donor or a family member (RM 1.2.0 `ENTRY.subject`), and
/// `0|self|` is the patient.
fn of_the_patient(alias: &str) -> String {
    format!(
        "(({alias}/subject/relationship/defining_code/code_string = '0' \
         AND {alias}/subject/relationship/defining_code/terminology_id/value = 'openehr') \
         OR (NOT EXISTS {alias}/subject/relationship/defining_code/code_string \
         AND NOT EXISTS {alias}/subject/name \
         AND NOT EXISTS {alias}/subject/identifiers))"
    )
}

/// The count query of `criteria`, with `since` the instant `days` back from
/// now for each result criterion, by its index.
#[must_use]
pub fn counting(criteria: &[Criterion], since: &dyn Fn(u16) -> String) -> Counting {
    let mut contained = Vec::new();
    let mut clauses = Vec::new();
    let mut parameters = BTreeMap::new();
    let mut age_band = None;
    for (index, criterion) in criteria.iter().enumerate() {
        let n = index.saturating_add(1);
        match criterion {
            Criterion::Problem { code, subtypes } => {
                contained.push(format!(
                    "COMPOSITION c{n} CONTAINS EVALUATION p{n}[{PROBLEM}]"
                ));
                clauses.push(of_the_patient(&format!("p{n}")));
                let at = format!("p{n}/data[at0001]/items[at0002]/value/defining_code");
                if *subtypes {
                    // NOTE: AQL 1.1.0 TERMINOLOGY(): the expansion is three string literals, so
                    // the concept is the one value the AQL carries; the page admits digits only.
                    clauses.push(format!(
                        "{at}/code_string matches {{TERMINOLOGY('expand', 'hl7.org/fhir/4.0', \
                         'http://snomed.info/sct?fhir_vs=isa/{code}')}}"
                    ));
                } else {
                    clauses.push(format!("{at}/code_string = $p{n}"));
                    parameters.insert(format!("p{n}"), Bound::Text(code.clone()));
                }
            }
            Criterion::Result {
                analyte,
                above,
                unit,
                days,
            } => {
                contained.push(format!(
                    "COMPOSITION c{n} CONTAINS OBSERVATION r{n}[{RESULT}] \
                     CONTAINS CLUSTER a{n}[{ANALYTE}]"
                ));
                clauses.push(of_the_patient(&format!("r{n}")));
                // NOTE: RM 1.2.0 DV_QUANTIFIED.magnitude_status: "< 150" is not known to lie above
                // 100, and "> 100" is, so a bound decides beside the magnitude.
                clauses.push(format!(
                    "a{n}/items[at0024]/value/value = $r{n}_analyte \
                     AND (a{n}/items[at0001]/value/magnitude > $r{n}_above \
                     AND (NOT EXISTS a{n}/items[at0001]/value/magnitude_status \
                     OR a{n}/items[at0001]/value/magnitude_status matches {{'=', '>', '>=', '~'}}) \
                     OR a{n}/items[at0001]/value/magnitude = $r{n}_above \
                     AND a{n}/items[at0001]/value/magnitude_status = '>') \
                     AND a{n}/items[at0001]/value/units = $r{n}_unit \
                     AND r{n}/data[at0001]/events[at0002]/time/value >= $r{n}_since"
                ));
                parameters.insert(format!("r{n}_analyte"), Bound::Text(analyte.clone()));
                parameters.insert(format!("r{n}_above"), Bound::Number(above.clone()));
                parameters.insert(format!("r{n}_unit"), Bound::Text(unit.clone()));
                parameters.insert(format!("r{n}_since"), Bound::Text(since(*days)));
            }
            Criterion::Age { years } => {
                age_band = Some(format!("{years}-{OLDEST}"));
            }
        }
    }
    let mut parts = vec![String::from(
        "SELECT COUNT(DISTINCT e/ehr_id/value) AS n FROM EHR e",
    )];
    match contained.as_slice() {
        [] => {}
        [one] => parts.push(format!("CONTAINS {one}")),
        many => parts.push(format!("CONTAINS ({})", many.join("\n  AND "))),
    }
    if !clauses.is_empty() {
        parts.push(format!("WHERE {}", clauses.join("\n  AND ")));
    }
    // One clause a line, so the page shows the AQL without a long scroll.
    let aql = parts.join("\n");
    Counting {
        aql,
        parameters,
        age_band,
    }
}

/// What one step of a cohort counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Counted {
    /// This many EHRs.
    Exactly {
        /// The count.
        n: u64,
    },
    /// Fewer EHRs than the page or the CDR shows.
    FewerThan {
        /// The bound.
        n: u64,
    },
}

impl Counted {
    /// The count `n`, shown as "fewer than" below [`SMALL`] or when the CDR
    /// withheld it under its own small-cell threshold.
    #[must_use]
    pub const fn of(n: u64, withheld: bool) -> Self {
        if withheld || (n > 0 && n < SMALL) {
            Self::FewerThan { n: SMALL }
        } else {
            Self::Exactly { n }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Bound, Counted, Criterion, counting};

    /// The instant a result criterion reaches back to, fixed for the tests.
    fn since(_days: u16) -> String {
        String::from("2026-11-21T00:00:00Z")
    }

    #[test]
    fn every_step_writes_aql_the_cdr_reads() {
        let criteria = [
            Criterion::Problem {
                code: String::from("233604007"),
                subtypes: true,
            },
            Criterion::Result {
                analyte: String::from("CRP"),
                above: String::from("100"),
                unit: String::from("mg/L"),
                days: 30,
            },
            Criterion::Age { years: 65 },
        ];
        for end in 1..=criteria.len() {
            let written = counting(criteria.get(..end).expect("a prefix"), &since);
            openehr_query::parser::parse_str(&written.aql)
                .unwrap_or_else(|error| panic!("{}: {error:?}", written.aql));
        }
        let all = counting(&criteria, &since);
        assert_eq!(all.age_band.as_deref(), Some("65-150"));
        assert_eq!(
            all.parameters.get("r2_above"),
            Some(&Bound::Number(String::from("100")))
        );
        assert!(all.aql.contains("CONTAINS (COMPOSITION c1"), "{}", all.aql);
    }

    #[test]
    fn an_exact_problem_binds_its_code_and_an_age_alone_counts_every_ehr() {
        let exact = counting(
            &[Criterion::Problem {
                code: String::from("233604007"),
                subtypes: false,
            }],
            &since,
        );
        assert!(exact.aql.ends_with("code_string = $p1"), "{}", exact.aql);
        let age = counting(&[Criterion::Age { years: 65 }], &since);
        assert_eq!(
            age.aql,
            "SELECT COUNT(DISTINCT e/ehr_id/value) AS n FROM EHR e"
        );
    }

    #[test]
    fn a_small_count_is_shown_as_fewer_than_ten() {
        assert_eq!(Counted::of(4, false), Counted::FewerThan { n: 10 });
        assert_eq!(Counted::of(0, false), Counted::Exactly { n: 0 });
        assert_eq!(Counted::of(142, false), Counted::Exactly { n: 142 });
        assert_eq!(Counted::of(0, true), Counted::FewerThan { n: 10 });
    }
}

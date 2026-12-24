// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The cohort page: `GET /queries/cohort` is the empty form with the EHRs
//! the CDR holds, and `POST /queries/cohort` counts the EHRs after each
//! criterion, without reading any of them.
//!
//! The criteria travel in the request body, never an address, and no value
//! reaches a log.

use std::collections::{BTreeMap, BTreeSet};

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::cdr::dashboard::EHRS;
use crate::cdr::query::Scope;
use crate::cdr::terminology::SNOMED_CT;
use crate::cdr::{Cdr, Credential};
use crate::preferences::Locale;
use crate::views::cohort::{Counted, Criterion, counting};
use crate::views::number::read;
use crate::views::part::Part;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/queries/cohort", show);
    route.post("/queries/cohort", count);
}

/// The longest a result looks back, in days.
const LONGEST: u16 = 3650;

/// The kind of a criterion as the form posts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, Enum)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// A problem by its SNOMED CT concept.
    Problem,
    /// A laboratory result above a value.
    Result,
    /// An age.
    Age,
}

/// One criterion as the form posts it; the fields its kind does not read
/// stay empty.
#[laravel::input]
#[serde(rename_all = "camelCase")]
pub struct CriterionInput {
    /// The kind.
    kind: Kind,
    /// A problem's concept id.
    #[serde(default)]
    code: Option<String>,
    /// Whether a problem's subtypes match.
    #[serde(default)]
    subtypes: bool,
    /// A result's analyte.
    #[serde(default)]
    analyte: Option<String>,
    /// The value a result is above.
    #[serde(default)]
    above: Option<String>,
    /// The unit of that value.
    #[serde(default)]
    unit: Option<String>,
    /// How many days back a result may be.
    #[serde(default)]
    days: Option<u16>,
    /// The youngest age.
    #[serde(default)]
    years: Option<u16>,
}

/// A count as the form posts it.
#[laravel::input]
#[validate(anyone)]
pub struct CountInput {
    /// The criteria, in order.
    #[validate(required.message("count"), max_items(8).message("count"))]
    criteria: Vec<CriterionInput>,
}

impl std::fmt::Debug for CriterionInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CriterionInput")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for CountInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CountInput")
            .field("criteria", &self.criteria.len())
            .finish()
    }
}

/// The text of `value` with its edges trimmed, when any is left.
fn filled(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// A field of a criterion that is refused, with the code of why.
type Refused = (&'static str, &'static str);

/// The criterion `input` posts, its number typed as `locale` writes it.
fn criterion(input: &CriterionInput, locale: Locale) -> Result<Criterion, Refused> {
    let invalid = |field| (field, "invalid");
    match input.kind {
        Kind::Problem => {
            let code = filled(input.code.as_deref()).ok_or(invalid("code"))?;
            // NOTE: SNOMED CT Technical Implementation Guide 6.1: a concept id is 6 to 18 digits.
            let digits =
                code.len() >= 6 && code.len() <= 18 && code.bytes().all(|b| b.is_ascii_digit());
            if !digits {
                return Err(invalid("code"));
            }
            Ok(Criterion::Problem {
                code,
                subtypes: input.subtypes,
            })
        }
        Kind::Result => {
            let analyte = filled(input.analyte.as_deref()).ok_or(invalid("analyte"))?;
            let above = filled(input.above.as_deref()).ok_or(invalid("above"))?;
            let above = read(&above, locale).ok_or(("above", "decimal"))?;
            let unit = filled(input.unit.as_deref()).ok_or(invalid("unit"))?;
            let days = input
                .days
                .filter(|days| (1..=LONGEST).contains(days))
                .ok_or(invalid("days"))?;
            Ok(Criterion::Result {
                analyte,
                above,
                unit,
                days,
            })
        }
        Kind::Age => {
            let years = input
                .years
                .filter(|years| *years <= 130)
                .ok_or(invalid("years"))?;
            Ok(Criterion::Age { years })
        }
    }
}

/// The instant `days` back from now, as the AQL compares it.
#[expect(
    clippy::expect_used,
    reason = "at most LONGEST days back from now lies well inside jiff's range of instants"
)]
fn since(days: u16) -> String {
    jiff::Timestamp::now()
        .checked_sub(jiff::SignedDuration::from_hours(i64::from(days) * 24))
        .expect("ten years back from now should be an instant")
        .to_string()
}

/// The SNOMED CT concepts of the problems among `criteria`.
fn problems(criteria: &[Criterion]) -> BTreeSet<String> {
    criteria
        .iter()
        .filter_map(|criterion| match criterion {
            Criterion::Problem { code, .. } => Some(code.clone()),
            Criterion::Result { .. } | Criterion::Age { .. } => None,
        })
        .collect()
}

/// The cohort page for `criteria`, with the count after each.
async fn page(
    cdr: &Cdr,
    credential: &Credential,
    criteria: Vec<Criterion>,
    locale: Locale,
) -> Page {
    let none = BTreeMap::<&str, String>::new();
    let total = cdr.count(credential, Scope::Population, EHRS, &none);
    let steps = futures::future::join_all((1..=criteria.len()).map(|end| {
        let written = counting(criteria.get(..end).unwrap_or_default(), &since);
        async move { cdr.cohort_count(credential, &written).await }
    }));
    // NOTE: our own design, a name only describes a concept, so one the terminology server does not
    // answer leaves the code to stand alone.
    let problems = cdr.terms(credential, SNOMED_CT, problems(&criteria), None);
    let (total, steps, problems) = futures::join!(total, steps, problems);
    let names: BTreeMap<String, String> = problems
        .into_iter()
        .filter_map(|(code, term)| Some((code, term.text?)))
        .collect();
    let total = Part::of("EHRs", total, std::convert::identity);
    let steps: Vec<Part<Counted>> = steps
        .into_iter()
        .map(|step| Part::of("cohort count", step, std::convert::identity))
        .collect();
    let whole = counting(&criteria, &since);
    let aql = (!criteria.is_empty()).then_some(whole.aql);
    let criteria: Vec<Criterion> = criteria
        .into_iter()
        .map(|criterion| criterion.shown(locale))
        .collect();
    inertia::render(
        "Queries/Cohort",
        props! {
            criteria => criteria,
            steps => steps,
            names => names,
            counted => jiff::Timestamp::now().to_string(),
            total => total,
            aql => aql,
        },
    )
}

/// `GET /queries/cohort`: the empty form and the EHRs the CDR holds.
pub async fn show(cdr: Inject<Cdr>, Signed(credential): Signed, locale: Locale) -> Page {
    page(&cdr, &credential, Vec::new(), locale).await
}

/// `POST /queries/cohort`: counts the EHRs after each posted criterion.
///
/// # Errors
/// Fails validation with `criteria` for none or too many criteria, and with
/// the field a criterion lacks or holds out of range.
pub async fn count(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    locale: Locale,
    Valid(input): Valid<CountInput>,
) -> laravel::Result<Page> {
    let mut criteria = Vec::with_capacity(input.criteria.len());
    for (index, posted) in input.criteria.iter().enumerate() {
        match criterion(posted, locale) {
            Ok(criterion) => criteria.push(criterion),
            Err((field, code)) => invalid!(format!("criteria.{index}.{field}") => code),
        }
    }
    Ok(page(&cdr, &credential, criteria, locale).await)
}

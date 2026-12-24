// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /retention`: the CDR's retention register and the EHRs whose period
//! has run, each patient read from the patient list by its EHR id.
//!
//! The CDR serves both from its own extension and writes every read to its
//! access log. No openEHR specification governs the page: our own design;
//! the register answers GDPR Art. 30(1)(f) and EHDS Annex II 3.4.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::cdr::patients::PatientQuery;
use crate::cdr::retention::{Anchor, DUE_LIMIT, NewPeriod};
use crate::cdr::{Cdr, Credential, FailureKind};
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::part::Part;
use crate::views::patients::{Person, Subject};
use crate::views::retention::{DueList, DueRecord, Retention, Rule};
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/retention", index);
    route.post("/retention/rules", declare);
}

/// `GET /retention`: the register and the due list.
///
/// # Errors
/// A `403`, the no-access page, when the CDR refuses the user the register.
pub async fn index(cdr: Inject<Cdr>, Signed(credential): Signed) -> laravel::Result<Page> {
    let (register, due) = futures::join!(
        cdr.retention_register(&credential),
        cdr.retention_due(&credential)
    );
    // NOTE: the register is the CDR's admin role's; a refusal of it is the no-access page.
    if register
        .as_ref()
        .is_err_and(|error| error.failure().kind == FailureKind::Forbidden)
    {
        laravel::abort!(403);
    }
    let due = match due {
        Ok(due) => Ok(due_list(&cdr, &credential, due.due).await),
        Err(error) => Err(error),
    };
    let retention = Retention {
        rules: Part::of("retention register", register, |register| {
            register.policies.into_iter().map(Rule::from).collect()
        }),
        due: Part::of("retention due", due, |list| list),
    };
    Ok(inertia::render(
        "Retention/Index",
        props! { retention => retention },
    ))
}

/// The due rows with each patient read from the patient list.
async fn due_list(
    cdr: &Cdr,
    credential: &Credential,
    rows: Vec<crate::cdr::retention::DueRow>,
) -> DueList {
    let more = rows.len() >= usize::from(DUE_LIMIT);
    let reads = rows.into_iter().map(|row| async move {
        let query = PatientQuery {
            ehr_id: Some(row.ehr_id),
            limit: 1,
            ..PatientQuery::default()
        };
        let subject = match cdr.patients(credential, &query).await {
            Ok(list) => list
                .patients
                .into_iter()
                .next()
                .map_or(Subject::Unlisted { subject_last: None }, |patient| Subject::Known {
                    person: Person::from(patient),
                }),
            Err(error) => {
                let failure = error.failure();
                tracing::warn!(read = "retention patient", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
                Subject::Unread
            }
        };
        DueRecord::of(row, subject)
    });
    DueList {
        rows: futures::future::join_all(reads).await,
        more,
    }
}

/// A period as Add a rule posts it.
#[laravel::input]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
pub struct RuleInput {
    /// The ISO 3166-1 alpha-2 jurisdiction.
    #[validate(required.message("jurisdiction"), regex(r"\A[A-Z]{2}\z").message("jurisdiction"))]
    jurisdiction: String,
    /// The content kind.
    #[validate(
        required.message("kind"),
        regex(r"\A(EHR|COMPOSITION|EHR_STATUS|FOLDER)\z").message("kind")
    )]
    kind: String,
    /// The EHDS priority category it is keyed on; empty for every object.
    category: Option<String>,
    /// How many years the period keeps a record.
    #[validate(required.message("years"))]
    years: u16,
    /// What the period is counted from: `last_commit`, `death` or `majority`.
    #[validate(required.message("anchor"))]
    anchor: String,
    /// The legal citation the period rests on.
    #[validate(required.message("source"), max_length(500).message("source"))]
    source: String,
}

impl std::fmt::Debug for RuleInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuleInput")
            .field("jurisdiction", &self.jurisdiction)
            .field("kind", &self.kind)
            .field("years", &self.years)
            .finish_non_exhaustive()
    }
}

/// The longest period a rule may declare, in years.
const MOST_YEARS: u16 = 200;

/// `POST /retention/rules`: declares a period and returns to the page.
///
/// # Errors
/// A `422` with the field it names when the input is out of its form, or
/// with `cdr` when the CDR refuses the period.
pub async fn declare(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<RuleInput>,
) -> laravel::Result<Redirect> {
    if input.years == 0 || input.years > MOST_YEARS {
        invalid!(years => "years");
    }
    let anchor = match input.anchor.as_str() {
        "last_commit" => Anchor::LastCommit,
        "death" => Anchor::Death,
        "majority" => Anchor::Majority,
        _ => invalid!(anchor => "anchor"),
    };
    let period = NewPeriod {
        kind: input.kind,
        jurisdiction: input.jurisdiction,
        category: input
            .category
            .map(|category| category.trim().to_owned())
            .filter(|category| !category.is_empty()),
        period: format!("{} years", input.years),
        anchor,
        source: input.source.trim().to_owned(),
    };
    match cdr.declare_retention(&credential, &period).await {
        Ok(()) => Ok(Redirect::to("/retention").with(NOTICE, "retentionDeclared")),
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(write = "declare a retention period", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
            invalid!(cdr => failure.to_string());
        }
    }
}

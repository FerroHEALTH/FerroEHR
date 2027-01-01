// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One record: `GET /patients/{ehr_id}` is its summary, `.../problems`,
//! `.../medication` and `.../results` its full lists, and `DELETE /patients/{ehr_id}` deletes
//! the whole EHR.
//!
//! The path holds the EHR id the CDR minted and nothing else. Every read is
//! the user's own request to the CDR, which writes it to its access log; no
//! clinical value reaches a log line here.

use axum::extract::Path;
use http::StatusCode;
use laravel::inertia::{self, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use uuid::Uuid;

use crate::cdr::compositions::Narrowing;
use crate::cdr::filed::{
    ALLERGIES, ALLERGY_SECTIONS, MEDICATION, MEDICATION_SECTIONS, PROBLEM_SECTIONS, PROBLEMS,
    STATED, STATED_SECTIONS,
};
use crate::cdr::query::Scope;
use crate::cdr::record::{Entries, MOST_RECENT, MOST_RESULTS, MOST_STEPS, RECENT, RESULTS, STEPS};
use crate::cdr::record_subject::{Apart, RecordSubject};
use crate::cdr::{Cdr, CdrError, Credential};
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::composition::Lacking;
use crate::views::part::Part;
use crate::views::patients::Head;
use crate::views::record::order::{Order, Steps};
use crate::views::record::problem::Problem;
use crate::views::record::reading::Reading;
use crate::views::record::result::Analyte;
use crate::views::record::stated::Stated;
use crate::views::record::{Cut, Item, Recent, Summary, Unfinished};
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/patients/{ehr_id}", summary);
    route.delete("/patients/{ehr_id}", delete);
    route.get("/patients/{ehr_id}/problems", problems);
    route.get("/patients/{ehr_id}/medication", medication);
    route.get("/patients/{ehr_id}/results", results);
}

/// `GET /patients/{ehr_id}`: the record's header and its summary.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id`.
pub async fn summary(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
) -> laravel::Result<Response> {
    let (count, count_parameters) = Narrowing::default().count();
    let (head, total, drafts, recent, problems, medication, allergies, stated, vitals, left_out) = futures::join!(
        cdr.record(&credential, ehr_id),
        cdr.count(
            &credential,
            Scope::Record(ehr_id),
            &count,
            &count_parameters
        ),
        cdr.drafts(&credential, ehr_id),
        cdr.entries(&credential, RECENT, ehr_id, MOST_RECENT),
        cdr.filed(&credential, (PROBLEMS, PROBLEM_SECTIONS), ehr_id),
        orders(&cdr, &credential, ehr_id),
        cdr.filed(&credential, (ALLERGIES, ALLERGY_SECTIONS), ehr_id),
        cdr.filed(&credential, (STATED, STATED_SECTIONS), ehr_id),
        cdr.vitals(&credential, ehr_id),
        cdr.left_out(&credential, ehr_id),
    );
    let record = header(head)?;
    let items = |list: Entries| list.rows.into_iter().map(Item::from).collect::<Vec<_>>();
    let problems_of = |list: Entries| list.rows.into_iter().map(Problem::from).collect::<Vec<_>>();
    let (medication, medication_cut, unnamed_steps) = apart(medication);
    let summary = Summary {
        cut: Cut {
            problems: cut(&problems),
            medication: medication_cut,
            allergies: cut(&allergies),
            stated: cut(&stated),
        },
        more_drafts: drafts.as_ref().is_ok_and(|drafts| drafts.more),
        total: Part::of("count of the compositions", total, std::convert::identity),
        drafts: Part::of("drafts over a finished version", drafts, |read| {
            read.rows.into_iter().map(Unfinished::from).collect()
        }),
        recent: Part::of("recent compositions", recent, |list| {
            list.rows.into_iter().map(Recent::from).collect()
        }),
        problems: Part::of("problems", problems, problems_of),
        medication: Part::of("medication", medication, std::convert::identity),
        unnamed_steps,
        allergies: Part::of("allergies", allergies, items),
        stated: Part::of("statements of absence", stated, Stated::from),
        vitals: Part::of("vital signs", vitals, |list| {
            list.into_iter()
                .filter_map(|(vital, entries)| Reading::latest(vital, entries))
                .collect()
        }),
    };
    Ok(inertia::render(
        "Record/Summary",
        props! { ehrId => ehr_id, record => record, summary => summary, leftOut => Part::of("changes left out", left_out, Lacking::from), now => jiff::Timestamp::now().to_string() },
    )
    .into_response())
}

/// `GET /patients/{ehr_id}/problems`: every problem and diagnosis of the
/// record, newest first.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id`.
pub async fn problems(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
) -> laravel::Result<Response> {
    let (head, problems, left_out) = futures::join!(
        cdr.record(&credential, ehr_id),
        cdr.filed(&credential, (PROBLEMS, PROBLEM_SECTIONS), ehr_id),
        cdr.left_out(&credential, ehr_id),
    );
    let record = header(head)?;
    let more = cut(&problems);
    let problems = Part::of("problems", problems, |list| {
        list.rows.into_iter().map(Problem::from).collect::<Vec<_>>()
    });
    Ok(inertia::render(
        "Record/Problems",
        props! { ehrId => ehr_id, record => record, problems => problems, leftOut => Part::of("changes left out", left_out, Lacking::from), cut => more, now => jiff::Timestamp::now().to_string() },
    )
    .into_response())
}

/// `GET /patients/{ehr_id}/medication`: every medication order of the
/// record, newest first.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id`.
pub async fn medication(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
) -> laravel::Result<Response> {
    let (head, orders, left_out) = futures::join!(
        cdr.record(&credential, ehr_id),
        orders(&cdr, &credential, ehr_id),
        cdr.left_out(&credential, ehr_id),
    );
    let record = header(head)?;
    let (orders, more, unnamed) = apart(orders);
    let orders = Part::of("medication", orders, std::convert::identity);
    Ok(inertia::render(
        "Record/Medication",
        props! { ehrId => ehr_id, record => record, orders => orders, leftOut => Part::of("changes left out", left_out, Lacking::from), unnamed => unnamed, cut => more, now => jiff::Timestamp::now().to_string() },
    )
    .into_response())
}

/// `GET /patients/{ehr_id}/results`: every laboratory result of the record,
/// one row per analyte, newest first.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id`.
pub async fn results(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
) -> laravel::Result<Response> {
    let (head, results, left_out) = futures::join!(
        cdr.record(&credential, ehr_id),
        cdr.clinical(&credential, RESULTS, ehr_id, MOST_RESULTS),
        cdr.left_out(&credential, ehr_id),
    );
    let record = header(head)?;
    let more = cut(&results);
    let results = Part::of("results", results, |list| {
        list.rows.into_iter().map(Analyte::from).collect::<Vec<_>>()
    });
    Ok(inertia::render(
        "Record/Results",
        props! { ehrId => ehr_id, record => record, results => results, leftOut => Part::of("changes left out", left_out, Lacking::from), cut => more, now => jiff::Timestamp::now().to_string() },
    )
    .into_response())
}

/// The medication orders of a record, each with the state its steps left it
/// in, whether there are more, and the steps that name no order.
struct Orders {
    rows: Vec<Order>,
    more: bool,
    unnamed: usize,
}

/// Reads the medication orders of the EHR `ehr_id` with the steps that ended or
/// halted them.
///
/// # Errors
/// The errors of either read: an order whose steps are not known is not drawn,
/// since it could be read as a current one.
async fn orders(cdr: &Cdr, credential: &Credential, ehr_id: Uuid) -> Result<Orders, CdrError> {
    let (list, steps) = futures::try_join!(
        cdr.filed(credential, (MEDICATION, MEDICATION_SECTIONS), ehr_id),
        cdr.entries(credential, STEPS, ehr_id, MOST_STEPS),
    )?;
    let mut rows: Vec<Order> = list.rows.into_iter().map(Order::from).collect();
    let steps = Steps::from(steps);
    steps.tell(&mut rows);
    Ok(Orders {
        rows,
        more: list.more,
        unnamed: steps.unnamed,
    })
}

/// The orders `read` answered, whether there are more and the steps that name
/// none; a failed read is drawn as its failure.
fn apart(read: Result<Orders, CdrError>) -> (Result<Vec<Order>, CdrError>, bool, usize) {
    match read {
        Ok(orders) => (Ok(orders.rows), orders.more, orders.unnamed),
        Err(error) => (Err(error), false, 0),
    }
}

/// Whether the record holds more entries than `read` answered; a failed read
/// is drawn as its failure, so it cuts nothing off.
fn cut(read: &Result<Entries, CdrError>) -> bool {
    read.as_ref().is_ok_and(|entries| entries.more)
}

/// The header of a record from the read of whom it is about.
///
/// # Errors
/// Fails with a `404` when the CDR holds no such EHR.
pub fn header(read: Result<Option<RecordSubject>, CdrError>) -> laravel::Result<Part<Head>> {
    let read = match read {
        Ok(None) => laravel::abort!(404),
        Ok(Some(patient)) => Ok(patient),
        Err(error) => Err(error),
    };
    Ok(Part::of("record", read, Head::from))
}

/// The header of a record a page of its administration shows, `None` for one
/// the CDR holds and does not tell the user whom it is about, as a record
/// under a restriction.
///
/// `held` says that the CDR answered the page's own read of the record, which
/// proves that it holds one: a refusal of the header alone is then no failure
/// of the page.
///
/// # Errors
/// Fails with a `404` when the CDR holds no such EHR.
pub fn header_beside(
    read: Result<Apart, CdrError>,
    held: bool,
) -> laravel::Result<Option<Part<Head>>> {
    let read = match read {
        Ok(Apart::Unnamed) => return Ok(None),
        Ok(Apart::Absent) if held => return Ok(None),
        Err(error) if held && error.refused() == Some(StatusCode::FORBIDDEN) => return Ok(None),
        Ok(Apart::Absent) => Ok(None),
        Ok(Apart::Known(about)) => Ok(Some(*about)),
        Err(error) => Err(error),
    };
    header(read).map(Some)
}

/// `DELETE /patients/{ehr_id}`: deletes the EHR and goes to the patient
/// list.
///
/// # Errors
/// Fails validation with `cdr`, the failure's code, when the CDR refuses or
/// fails the delete.
pub async fn delete(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
) -> laravel::Result<Redirect> {
    match cdr.delete_ehr(&credential, ehr_id).await {
        Ok(()) => Ok(Redirect::to("/patients").with(NOTICE, "ehrDeleted")),
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(write = "delete an EHR", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
            invalid!(cdr => failure.to_string());
        }
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One record: `GET /patients/{ehr_id}` is its summary, `.../problems`,
//! `.../medication` and `.../results` its full lists, and `DELETE /patients/{ehr_id}` deletes
//! the whole EHR.
//!
//! The path holds the EHR id the CDR minted and nothing else. Every read is
//! the user's own request to the CDR, which writes it to its access log; no
//! clinical value reaches a log line here. A quantity's unit is drawn by the
//! print symbol the CDR's terminology answers for its UCUM code
//! ([`crate::cdr::units`]), the `units` prop.

use std::collections::BTreeMap;

use axum::extract::Path;
use laravel::inertia::{self, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use uuid::Uuid;

use crate::cdr::patients::Patient;
use crate::cdr::record::{
    ALLERGIES, Entries, MEDICATION, MOST, MOST_RECENT, MOST_RESULTS, PROBLEMS, RECENT, RESULTS,
};
use crate::cdr::{Cdr, CdrError};
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::part::Part;
use crate::views::patients::Row;
use crate::views::record::{Analyte, Cut, Item, Order, Problem, Reading, Recent, Summary};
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
    let (head, recent, problems, medication, allergies, vitals) = futures::join!(
        cdr.record(&credential, ehr_id),
        cdr.entries(&credential, RECENT, ehr_id, MOST_RECENT),
        cdr.entries(&credential, PROBLEMS, ehr_id, MOST),
        cdr.entries(&credential, MEDICATION, ehr_id, MOST),
        cdr.entries(&credential, ALLERGIES, ehr_id, MOST),
        cdr.vitals(&credential, ehr_id),
    );
    let record = header(head)?;
    let items = |list: Entries| list.rows.into_iter().map(Item::from).collect::<Vec<_>>();
    let problems_of = |list: Entries| list.rows.into_iter().map(Problem::from).collect::<Vec<_>>();
    let orders_of = |list: Entries| list.rows.into_iter().map(Order::from).collect::<Vec<_>>();
    let summary = Summary {
        cut: Cut {
            problems: cut(&problems),
            medication: cut(&medication),
            allergies: cut(&allergies),
        },
        recent: Part::of("recent compositions", recent, |list| {
            list.rows.into_iter().map(Recent::from).collect()
        }),
        problems: Part::of("problems", problems, problems_of),
        medication: Part::of("medication", medication, orders_of),
        allergies: Part::of("allergies", allergies, items),
        vitals: Part::of("vital signs", vitals, |list| {
            list.into_iter()
                .map(|(vital, entry)| Reading::of(vital, entry))
                .collect()
        }),
    };
    let units = match &summary.vitals {
        Part::Read { value } => {
            cdr.print_symbols(
                &credential,
                value
                    .iter()
                    .filter_map(|reading| reading.units.clone())
                    .collect(),
            )
            .await
        }
        Part::Failed { .. } => BTreeMap::new(),
    };
    Ok(inertia::render(
        "Record/Summary",
        props! { ehrId => ehr_id, record => record, summary => summary, units => units, now => jiff::Timestamp::now().to_string() },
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
    let (head, problems) = futures::join!(
        cdr.record(&credential, ehr_id),
        cdr.entries(&credential, PROBLEMS, ehr_id, MOST),
    );
    let record = header(head)?;
    let more = cut(&problems);
    let problems = Part::of("problems", problems, |list| {
        list.rows.into_iter().map(Problem::from).collect::<Vec<_>>()
    });
    Ok(inertia::render(
        "Record/Problems",
        props! { ehrId => ehr_id, record => record, problems => problems, cut => more, now => jiff::Timestamp::now().to_string() },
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
    let (head, orders) = futures::join!(
        cdr.record(&credential, ehr_id),
        cdr.entries(&credential, MEDICATION, ehr_id, MOST),
    );
    let record = header(head)?;
    let more = cut(&orders);
    let orders = Part::of("medication", orders, |list| {
        list.rows.into_iter().map(Order::from).collect::<Vec<_>>()
    });
    Ok(inertia::render(
        "Record/Medication",
        props! { ehrId => ehr_id, record => record, orders => orders, cut => more, now => jiff::Timestamp::now().to_string() },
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
    let (head, results) = futures::join!(
        cdr.record(&credential, ehr_id),
        cdr.entries(&credential, RESULTS, ehr_id, MOST_RESULTS),
    );
    let record = header(head)?;
    let more = cut(&results);
    let results = Part::of("results", results, |list| {
        list.rows.into_iter().map(Analyte::from).collect::<Vec<_>>()
    });
    let units = match &results {
        Part::Read { value } => {
            cdr.print_symbols(
                &credential,
                value
                    .iter()
                    .filter_map(|analyte| analyte.units.clone())
                    .collect(),
            )
            .await
        }
        Part::Failed { .. } => BTreeMap::new(),
    };
    Ok(inertia::render(
        "Record/Results",
        props! { ehrId => ehr_id, record => record, results => results, cut => more, units => units, now => jiff::Timestamp::now().to_string() },
    )
    .into_response())
}

/// Whether the record holds more entries than `read` answered; a failed read
/// is drawn as its failure, so it cuts nothing off.
fn cut(read: &Result<Entries, CdrError>) -> bool {
    read.as_ref().is_ok_and(|entries| entries.more)
}

/// The header of a record from the read of its patient-list row.
///
/// # Errors
/// Fails with a `404` when the CDR holds no such EHR.
pub fn header(read: Result<Option<Patient>, CdrError>) -> laravel::Result<Part<Row>> {
    let read = match read {
        Ok(None) => laravel::abort!(404),
        Ok(Some(patient)) => Ok(patient),
        Err(error) => Err(error),
    };
    Ok(Part::of("record", read, Row::from))
}

/// The header of a record a page of its administration shows, `None` for one
/// the patient list leaves out, as it does a record under a restriction of
/// processing (GDPR Art. 18).
///
/// `held` says that the CDR answered the page's own read of the EHR, which it
/// answers an administrator alone.
///
/// # Errors
/// Fails with a `404` when the CDR holds no such EHR.
pub fn header_beside(
    read: Result<Option<Patient>, CdrError>,
    held: bool,
) -> laravel::Result<Option<Part<Row>>> {
    match read {
        Ok(None) if held => Ok(None),
        read => header(read).map(Some),
    }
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

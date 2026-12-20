// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One record: `GET /patients/{ehr_id}` is its summary and
//! `DELETE /patients/{ehr_id}` deletes the whole EHR.
//!
//! The path holds the EHR id the CDR minted and nothing else. Every read is
//! the user's own request to the CDR, which writes it to its access log; no
//! clinical value reaches a log line here.

use axum::extract::Path;
use laravel::inertia::{self, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use uuid::Uuid;

use crate::cdr::Cdr;
use crate::cdr::record::{ALLERGIES, MEDICATION, PROBLEMS, RECENT};
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::part::Part;
use crate::views::patients::Row;
use crate::views::record::{Item, Recent, Summary};
use crate::views::user::Signed;

/// `GET /patients/{ehr_id}`: the record's header and its summary.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id`.
pub async fn summary(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
) -> laravel::Result<Response> {
    let (head, recent, problems, medication, allergies) = futures::join!(
        cdr.record(&credential, ehr_id),
        cdr.entries(&credential, RECENT, ehr_id),
        cdr.entries(&credential, PROBLEMS, ehr_id),
        cdr.entries(&credential, MEDICATION, ehr_id),
        cdr.entries(&credential, ALLERGIES, ehr_id),
    );
    let head = match head {
        Ok(None) => laravel::abort!(404),
        Ok(Some(patient)) => Ok(patient),
        Err(error) => Err(error),
    };
    let record = Part::of("record", head, Row::from);
    let items = |list: Vec<_>| list.into_iter().map(Item::from).collect::<Vec<_>>();
    let summary = Summary {
        recent: Part::of("recent compositions", recent, |list| {
            list.into_iter().map(Recent::from).collect()
        }),
        problems: Part::of("problems", problems, items),
        medication: Part::of("medication", medication, items),
        allergies: Part::of("allergies", allergies, items),
    };
    Ok(inertia::render(
        "Record/Summary",
        props! { ehrId => ehr_id, record => record, summary => summary },
    )
    .into_response())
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

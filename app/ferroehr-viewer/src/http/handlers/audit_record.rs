// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /audit/{id}`: one record of the audit trail, read as the FHIR R4
//! `read` of its `AuditEvent` (`GET {root}fhir/r4/AuditEvent/{id}`).
//!
//! The path holds the id the CDR gave the record and nothing else. The
//! patient is read from the patient list by the subject id, sent in that
//! search's body, as on the trail. The CDR writes both reads to its access
//! log. No openEHR specification governs the page: our own design.

use axum::extract::Path;
use http::StatusCode;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::cdr::audit_record::AuditId;
use crate::cdr::patients::PatientQuery;
use crate::cdr::{Cdr, CdrError, FailureKind};
use crate::http::handlers::audit::person;
use crate::views::audit_record::Shown;
use crate::views::part::Part;
use crate::views::patients::Subject;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/audit/{id}", show);
}

/// `GET /audit/{id}`: one audit record.
///
/// # Errors
/// A `403`, the no-access page, when the CDR refuses the user the record, and
/// a `404` when `id` is no record's.
pub async fn show(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(id): Path<String>,
) -> laravel::Result<Page> {
    let Ok(id) = id.parse::<AuditId>() else {
        laravel::abort!(404);
    };
    let shown = match cdr.audit_event(&credential, &id).await {
        Ok(record) => {
            let (subject, ehr_id) = match &record.subject {
                Some(subject) => {
                    let query = PatientQuery {
                        subject_id: Some(subject.expose().to_owned()),
                        limit: 1,
                        ..PatientQuery::default()
                    };
                    person(&cdr, &credential, &query).await
                }
                None => (Subject::None, None),
            };
            Ok(Shown::of(record, subject, ehr_id))
        }
        Err(CdrError::Status {
            status: StatusCode::NOT_FOUND,
            ..
        }) => laravel::abort!(404),
        // NOTE: the audit records are the CDR's admin role's; a refusal is the no-access page.
        Err(error) if error.failure().kind == FailureKind::Forbidden => laravel::abort!(403),
        Err(error) => Err(error),
    };
    let record = Part::of("audit record", shown, |shown| shown);
    Ok(inertia::render("Audit/Record", props! { record => record }))
}

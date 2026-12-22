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

use crate::cdr::patients::PatientQuery;
use crate::cdr::retention::DUE_LIMIT;
use crate::cdr::{Cdr, Credential, FailureKind};
use crate::views::part::Part;
use crate::views::patients::{Person, Subject};
use crate::views::retention::{DueList, DueRecord, Retention, Rule};
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/retention", index);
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
                .map_or(Subject::Unlisted, |patient| Subject::Known {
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

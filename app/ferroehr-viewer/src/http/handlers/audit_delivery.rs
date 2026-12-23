// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The delivery of the audit records to the Audit Record Repository.
//!
//! `GET /audit/delivery` draws how each sink of the CDR is doing and the
//! records it parked, and `POST /audit/delivery/retry` offers every parked
//! record again. The page names a record by its id in its log and shows
//! nothing it holds. No openEHR specification governs the page: our own
//! design over the CDR's own extension.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::cdr::{Cdr, FailureKind};
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::part::Part;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/audit/delivery", index);
    route.post("/audit/delivery/retry", retry);
}

/// `GET /audit/delivery`: each sink and the parked records.
///
/// # Errors
/// A `403`, the no-access page, when the CDR refuses the user the view.
pub async fn index(cdr: Inject<Cdr>, Signed(credential): Signed) -> laravel::Result<Page> {
    let read = cdr.audit_delivery(&credential).await;
    // NOTE: the view is the CDR's admin role's; a refusal of it is the no-access page.
    if read
        .as_ref()
        .is_err_and(|error| error.failure().kind == FailureKind::Forbidden)
    {
        laravel::abort!(403);
    }
    Ok(inertia::render(
        "Audit/Delivery",
        props! { delivery => Part::of("audit delivery", read, std::convert::identity) },
    ))
}

/// `POST /audit/delivery/retry`: offers every parked record again.
///
/// # Errors
/// Fails validation with `cdr` for any refusal or failure of the CDR.
pub async fn retry(cdr: Inject<Cdr>, Signed(credential): Signed) -> laravel::Result<Redirect> {
    if let Err(error) = cdr.retry_audit_delivery(&credential).await {
        let failure = error.failure();
        tracing::warn!(write = "retry the parked audit records", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
        invalid!(cdr => failure.to_string());
    }
    Ok(Redirect::to("/audit/delivery").with(NOTICE, "auditRetried"))
}

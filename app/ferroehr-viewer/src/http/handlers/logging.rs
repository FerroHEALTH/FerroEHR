// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The logging page.
//!
//! `GET /server/logging` draws the CDR's log filter, `PUT /server/logging`
//! replaces it and `DELETE /server/logging` puts the boot filter back.

use http::StatusCode;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::cdr::{Cdr, CdrError};
use crate::http::handlers::server::off;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::part::Part;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/server/logging", show);
    route.put("/server/logging", update);
    route.delete("/server/logging", reset);
}

/// A filter as the form posts it.
#[derive(Debug)]
#[laravel::input]
#[validate(anyone)]
pub struct FilterInput {
    /// The directives, as `tracing` reads them.
    #[validate(required.message("filter"), max_length(2000).message("filter"))]
    filter: String,
}

/// The logging page.
pub async fn show(cdr: Inject<Cdr>, Signed(credential): Signed) -> Page {
    let loggers = cdr.loggers(&credential).await;
    let loggers = Part::managed("log filter", loggers, std::convert::identity);
    inertia::render(
        "Server/Logging",
        props! { off => off([("loggers", loggers.is_off())]), loggers => loggers },
    )
}

/// `PUT /server/logging`: replaces the log filter.
///
/// # Errors
/// Fails validation with `filter` for directives the CDR cannot parse, and
/// with `cdr` for any other refusal or failure of the CDR.
pub async fn update(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<FilterInput>,
) -> laravel::Result<Redirect> {
    match cdr.set_loggers(&credential, input.filter.trim()).await {
        Ok(()) => Ok(Redirect::to("/server/logging").with(NOTICE, "filterSaved")),
        Err(error) => refused(&error),
    }
}

/// `DELETE /server/logging`: puts the boot filter back.
///
/// # Errors
/// Fails validation with `cdr` for any refusal or failure of the CDR.
pub async fn reset(cdr: Inject<Cdr>, Signed(credential): Signed) -> laravel::Result<Redirect> {
    match cdr.reset_loggers(&credential).await {
        Ok(()) => Ok(Redirect::to("/server/logging").with(NOTICE, "filterReset")),
        Err(error) => refused(&error),
    }
}

/// The form error for a change the CDR refused: a `400` is directives it
/// cannot parse, anything else the failure's code.
fn refused<T>(error: &CdrError) -> laravel::Result<T> {
    let failure = error.failure();
    tracing::warn!(write = "change the log filter", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
    if error.refused() == Some(StatusCode::BAD_REQUEST) {
        invalid!(filter => "invalid");
    }
    invalid!(cdr => failure.to_string());
}

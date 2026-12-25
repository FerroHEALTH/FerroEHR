// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The integrity page.
//!
//! `GET /server/integrity` draws the sweep's scope, and
//! `POST /server/integrity` runs the CDR's sweep over that scope and answers
//! one JSON object a line while it runs ([`crate::http::steps`]). The EHR id
//! travels only in the body.

use laravel::http::Streamed;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use uuid::Uuid;

use crate::cdr::Cdr;
use crate::http::steps::steps;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/server/integrity", show);
    route.post("/server/integrity", verify);
}

/// A sweep as the form posts it.
#[derive(Debug)]
#[laravel::input]
#[validate(anyone)]
pub struct VerifyInput {
    /// The EHR to cover, or empty for every stored version.
    ehr: Option<String>,
}

/// `GET /server/integrity`: the scope, with no sweep run.
pub async fn show(_signed: Signed) -> Page {
    inertia::render("Server/Integrity", props! {})
}

/// `POST /server/integrity`: runs the sweep and answers its steps.
///
/// # Errors
/// Fails validation with `ehr` for an EHR id that is not a UUID.
pub async fn verify(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<VerifyInput>,
) -> laravel::Result<Streamed> {
    let ehr = match input.ehr.as_deref().map_or("", str::trim) {
        "" => None,
        written => {
            let Ok(ehr) = Uuid::parse_str(written) else {
                invalid!(ehr => "uuid");
            };
            Some(ehr)
        }
    };
    Ok(steps(
        "integrity sweep",
        cdr.verify_integrity(&credential, ehr).await,
    ))
}

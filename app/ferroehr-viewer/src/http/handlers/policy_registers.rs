// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The CDR's audit category map and its access delay.
//!
//! `GET /access-policy/{register}` draws a register with every version it
//! had, and `PUT /access-policy/{register}` replaces its document over the
//! version it was drawn from, which the CDR refuses with `412` once another
//! write came first. A refused document comes back with the CDR's own words:
//! a register holds no patient data. No openEHR specification governs the
//! page: our own design over the CDR's own extension.

use axum::extract::Path;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use serde::de::IgnoredAny;

use crate::cdr::Cdr;
use crate::cdr::policy_registers::PolicyRegister;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::http::no_access::admitted;
use crate::views::part::Part;
use crate::views::policy_registers::Version;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/access-policy/{register}", show);
    route.put("/access-policy/{register}", replace);
}

/// `GET /access-policy/{register}`: the register and its versions.
///
/// # Errors
/// A `404` for a name that is no register, and a `403`, the no-access page,
/// when the CDR refuses the user the register.
pub async fn show(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(name): Path<String>,
) -> laravel::Result<Page> {
    let Some(register) = PolicyRegister::named(&name) else {
        laravel::abort!(404);
    };
    let read = cdr.policy_register(&credential, register).await;
    admitted(&read)?;
    Ok(inertia::render(
        "Access/PolicyRegister",
        props! {
            register => register.name(),
            versions => Part::of("a policy register", read, |versions| {
                versions.into_iter().map(Version::from).collect::<Vec<_>>()
            }),
        },
    ))
}

/// A register's next document as the page posts it.
#[laravel::input]
#[derive(Debug)]
#[validate(anyone)]
pub struct RegisterInput {
    /// The version the document was edited from.
    #[validate(required.message("version"))]
    version: Option<u64>,
    /// The whole document, a JSON text.
    #[validate(required.message("json"))]
    document: Option<String>,
}

/// `PUT /access-policy/{register}`: replaces the register's document.
///
/// # Errors
/// A `404` for a name that is no register. Fails validation with `document`
/// for a text that is no JSON, with `refused` or `stale` and the CDR's words
/// for its `400` and `412`, and with `cdr` for any other failure.
pub async fn replace(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(name): Path<String>,
    Valid(input): Valid<RegisterInput>,
) -> laravel::Result<Redirect> {
    let Some(register) = PolicyRegister::named(&name) else {
        laravel::abort!(404);
    };
    let Some(version) = input.version else {
        invalid!(version => "version");
    };
    let Some(document) = input
        .document
        .filter(|text| serde_json::from_str::<IgnoredAny>(text).is_ok())
    else {
        invalid!(document => "json");
    };
    let Err(error) = cdr
        .replace_policy_register(&credential, register, version, document)
        .await
    else {
        return Ok(Redirect::to(format!("/access-policy/{}", register.name()))
            .with(NOTICE, "registerReplaced"));
    };
    let failure = error.failure();
    tracing::warn!(write = "replace a policy register", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
    match (error.refused(), error.words()) {
        (Some(StatusCode::BAD_REQUEST), Some(words)) => {
            invalid!(refused => words.to_owned());
        }
        (Some(StatusCode::PRECONDITION_FAILED), Some(words)) => {
            invalid!(stale => words.to_owned());
        }
        _ => {
            invalid!(cdr => failure.to_string());
        }
    }
}

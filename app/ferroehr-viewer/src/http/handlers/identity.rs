// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The identity feed.
//!
//! `GET /server/identity` lists the patient identity
//! messages the CDR refused, `POST /server/identity/{id}/retry` applies one
//! again and `POST /server/identity/{id}/settle` closes one unapplied.
//!
//! The path holds the message id the master patient index minted and no
//! patient identifier; the reason travels only in the body and reaches no
//! log line.

use axum::extract::Path;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use uuid::Uuid;

use crate::cdr::identity::Decision;
use crate::cdr::{Cdr, CdrError};
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::part::Part;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/server/identity", index);
    route.post("/server/identity/{id}/retry", retry);
    route.post("/server/identity/{id}/settle", settle);
}

/// A settlement as the dialog posts it.
#[laravel::input]
#[validate(anyone)]
pub struct SettleInput {
    /// How it closes.
    decision: Decision,
    /// Why, as the operator writes it.
    #[validate(required.message("reason"), max_length(1000).message("reason"))]
    reason: String,
}

impl std::fmt::Debug for SettleInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettleInput")
            .field("decision", &self.decision)
            .finish_non_exhaustive()
    }
}

/// The identity feed page.
pub async fn index(cdr: Inject<Cdr>, Signed(credential): Signed) -> Page {
    let messages = cdr.refused_messages(&credential).await;
    inertia::render(
        "Server/Identity",
        props! { messages => Part::of("refused identity messages", messages, std::convert::identity) },
    )
}

/// `POST /server/identity/{id}/retry`: applies the refused message again.
///
/// # Errors
/// Fails validation with `cdr` for any refusal or failure of the CDR.
pub async fn retry(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(id): Path<Uuid>,
) -> laravel::Result<Redirect> {
    match cdr.retry_message(&credential, id).await {
        Ok(()) => Ok(Redirect::to("/server/identity").with(NOTICE, "messageRetried")),
        Err(error) => refused(&error),
    }
}

/// `POST /server/identity/{id}/settle`: closes the refused message
/// unapplied, keeping or lifting its splits.
///
/// # Errors
/// Fails validation with `reason` for an empty or too long reason, and with
/// `cdr` for any refusal or failure of the CDR.
pub async fn settle(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(id): Path<Uuid>,
    Valid(input): Valid<SettleInput>,
) -> laravel::Result<Redirect> {
    let reason = input.reason.trim();
    if reason.is_empty() {
        invalid!(reason => "reason");
    }
    match cdr
        .settle_message(&credential, id, input.decision, reason)
        .await
    {
        Ok(()) => Ok(Redirect::to("/server/identity").with(NOTICE, "messageSettled")),
        Err(error) => refused(&error),
    }
}

/// The form error for an action the CDR refused, as the failure's code.
fn refused<T>(error: &CdrError) -> laravel::Result<T> {
    let failure = error.failure();
    tracing::warn!(write = "act on a refused identity message", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
    invalid!(cdr => failure.to_string());
}

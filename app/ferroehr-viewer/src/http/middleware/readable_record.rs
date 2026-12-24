// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The gate in front of a record's pages: the CDR is asked for its status
//! (`EHR_STATUS`) before a page reads anything of it.
//!
//! A page reads the record by query, and a query leaves out what the user
//! may not read without a word. A refused record would then be drawn as one
//! with nothing recorded, no allergy and no medication among it. So every
//! page of a record stands behind this gate, and a refusal is drawn in its
//! place. No specification governs the page: our own design.

use http::{Method, StatusCode};
use laravel::container::Inject;
use laravel::http::{Next, Request, Response, middleware};
use laravel::inertia::{self, props};
use laravel::prelude::*;
use uuid::Uuid;

use crate::cdr::{Cdr, CdrError, Credential};
use crate::views::justification::Offer;

/// The pages of a record the CDR decides by rules of their own, and answers
/// with a status of their own: what they show is no clinical content, and an
/// administrator or the person's own office opens them on a record they may
/// not read. The page of the status draws the very read this gate asks for.
const DECIDED_APART: [&str; 5] = ["access", "access-log", "care", "legal-marks", "status"];

/// The EHR whose record `path` is a page or a write of.
#[must_use]
pub fn ehr_of(path: &str) -> Option<Uuid> {
    let mut parts = path.trim_matches('/').split('/');
    (parts.next() == Some("patients")).then(|| parts.next()?.parse().ok())?
}

/// The EHR whose clinical pages `path` is one of, asked for by `method`.
fn page_of(method: &Method, path: &str) -> Option<Uuid> {
    let ehr_id = ehr_of(path)?;
    let mut parts = path.trim_matches('/').split('/').skip(2);
    let page = parts.next();
    // A composition's document is no page: the browser fetches it by its path, and it carries
    // the CDR's own refusal.
    if parts.clone().nth(1) == Some("document") {
        return None;
    }
    let drawn = match *method {
        Method::GET | Method::HEAD => true,
        // The compositions narrowed by a filter, a page answered to a form.
        Method::POST => page == Some("compositions") && parts.next().is_none(),
        _ => false,
    };
    (drawn && !page.is_some_and(|page| DECIDED_APART.contains(&page))).then_some(ehr_id)
}

/// Lets a request for a page of a record through once the CDR let the user
/// read the EHR, and draws the refusal in place of the page otherwise.
///
/// # Errors
/// Fails with a `404` for an EHR the CDR answers as unknown, and with a
/// `503` when the CDR could not say, so a page is never drawn on a guess.
#[middleware]
pub async fn readable_record(
    cdr: Inject<Cdr>,
    request: Request,
    next: Next,
) -> laravel::Result<Response> {
    let Some(ehr_id) = page_of(request.method(), request.uri().path()) else {
        return Ok(next.run(request).await);
    };
    let Some(credential) = request.extension::<Credential>().cloned() else {
        return Ok(next.run(request).await);
    };
    let Err(error) = cdr.readable(&credential, ehr_id).await else {
        return Ok(next.run(request).await);
    };
    let failure = error.failure();
    tracing::warn!(kind = ?failure.kind, status = ?failure.status, "the CDR did not let the user read a record");
    turned_away(&cdr, &credential, ehr_id, &error).await
}

/// The page in place of the record `ehr_id`, whose read ended in `error`: why
/// the CDR refused it and what the user may answer.
///
/// # Errors
/// Fails with a `404` for a record that reads as absent, and with a `503` for
/// a read that failed otherwise.
async fn turned_away(
    cdr: &Cdr,
    credential: &Credential,
    ehr_id: Uuid,
    error: &CdrError,
) -> laravel::Result<Response> {
    match error.refused() {
        Some(StatusCode::NOT_FOUND) => laravel::abort!(404),
        Some(StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) => {
            let refusal = error.refusal();
            let offer = Offer::of(cdr, credential, refusal.as_deref()).await;
            Ok(inertia::render(
                "Record/Refused",
                props! { ehrId => ehr_id, refusal => refusal, offer => offer },
            )
            .with_status(StatusCode::FORBIDDEN)
            .into_response())
        }
        _ => laravel::abort!(503),
    }
}

/// The page of a refused record, for a user who is no administrator.
///
/// It stands in place of a page an administrator also opens on a record they
/// may not read, when the read of its status, `status`, was refused. `None`
/// draws the page.
///
/// # Errors
/// Fails with a `404` for a record that reads as absent to such a user.
pub async fn turned_from<T: Sync>(
    cdr: &Cdr,
    credential: &Credential,
    ehr_id: Uuid,
    status: &Result<T, CdrError>,
) -> laravel::Result<Option<Response>> {
    let refused = status.as_ref().err().and_then(CdrError::refused);
    if !matches!(
        refused,
        Some(StatusCode::NOT_FOUND | StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)
    ) {
        return Ok(None);
    }
    // An administrator reads the marks and the care of such a record, and so does a user whose
    // reach the CDR did not tell: the parts of the page then say what was refused.
    if cdr
        .known_reach(credential)
        .await
        .is_none_or(|reach| reach.administrator)
    {
        return Ok(None);
    }
    // The first read asked for no code, so the record is asked again with one.
    match cdr.readable(credential, ehr_id).await {
        Ok(()) => Ok(None),
        Err(error) => turned_away(cdr, credential, ehr_id, &error).await.map(Some),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

    #[test]
    fn every_page_of_a_record_is_gated_unless_it_is_decided_apart() {
        for page in ["", "/problems", "/compositions/new", "/a-page-added-later"] {
            let path = format!("/patients/{EHR}{page}");
            assert!(page_of(&Method::GET, &path).is_some(), "{path}");
        }
        for page in [
            "/access",
            "/access/edit",
            "/access-log",
            "/care",
            "/compositions/a::b::1/document",
            "/legal-marks",
            "/status",
        ] {
            let path = format!("/patients/{EHR}{page}");
            assert!(page_of(&Method::GET, &path).is_none(), "{path}");
        }
    }

    #[test]
    fn a_form_that_draws_the_compositions_is_gated_and_a_write_is_not() {
        let at = |page: &str| format!("/patients/{EHR}/{page}");
        assert!(page_of(&Method::POST, &at("compositions")).is_some());
        assert!(page_of(&Method::POST, &at("compositions/new")).is_none());
        assert!(page_of(&Method::PUT, &at("status")).is_none());
    }

    #[test]
    fn a_page_of_no_record_is_not_gated() {
        for path in [
            "/",
            "/patients",
            "/patients/new",
            "/patients/import",
            "/parties",
        ] {
            assert!(page_of(&Method::GET, path).is_none(), "{path}");
        }
    }
}

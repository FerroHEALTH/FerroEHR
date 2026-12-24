// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The patient list, its search and what it tells of one EHR.
//!
//! `GET /patients` pages the whole list and `POST /patients` searches it.
//! `POST /patients/{ehr_id}/subject` reveals one subject id, and
//! `POST /patients/{ehr_id}/size` counts what a delete would remove.
//!
//! A search term travels only in a `POST` body, and the CDR writes every
//! page, search and reveal to its access log under the user's own
//! credential. No term, name or identifier reaches a log line here.
//!
//! The CDR answers the list to administrators alone. For anybody else an EHR
//! id searched for opens that record, and nothing else is searched.

use axum::Json;
use axum::extract::{Path, Query};
use http::StatusCode;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::{Cdr, Credential, Failure, FailureKind};
use crate::views::part::Part;
use crate::views::patients::{Listing, Narrowing, Patients, Window};
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/patients", index);
    route.post("/patients", search);
    route.post("/patients/{ehr_id}/subject", reveal);
    route.post("/patients/{ehr_id}/size", size);
}

/// The page a `GET` asks for: numbers only, never a search.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PageQuery {
    /// The zero-based page.
    pub page: Option<u32>,
    /// The page size.
    pub size: Option<u16>,
}

/// A search of the list.
#[laravel::input]
#[validate(anyone)]
pub struct SearchInput {
    /// A name or part of one, a date of birth, a subject id or an EHR id.
    q: Option<String>,
    /// The zero-based page.
    page: Option<u32>,
    /// The page size.
    size: Option<u16>,
    /// Only EHRs whose status needs attention.
    attention: Option<bool>,
    /// Only EHRs committed to in the last two days.
    recent: Option<bool>,
    /// Only EHRs holding more than 100 compositions.
    large: Option<bool>,
    /// Only EHRs, and in a search only patients, that are not archived.
    unarchived: Option<bool>,
}

impl std::fmt::Debug for SearchInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SearchInput")
            .field("q", &self.q.is_some())
            .field("page", &self.page)
            .field("size", &self.size)
            .field("attention", &self.attention)
            .field("recent", &self.recent)
            .field("large", &self.large)
            .field("unarchived", &self.unarchived)
            .finish()
    }
}

/// A revealed subject id, or how its read failed.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Revealed {
    /// The whole subject id, when the status names one.
    subject: Option<String>,
    /// How the read failed, when it did.
    failure: Option<Failure>,
}

/// `GET /patients`: a page of the whole list.
pub async fn index(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Query(query): Query<PageQuery>,
) -> Page {
    let window = Window::new(query.page, query.size);
    if closed(&cdr, &credential).await {
        return unlisted(String::new());
    }
    let read = cdr.patients(&credential, &window.query("")).await;
    render(String::new(), Narrowing::default(), window, read)
}

/// `POST /patients`: a page of the patients the term finds.
pub async fn search(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<SearchInput>,
) -> Response {
    let window = Window::new(input.page, input.size);
    let term = input.q.unwrap_or_default().trim().to_owned();
    if closed(&cdr, &credential).await {
        // The record's own address asks the CDR, and answers an unknown record and one that reads
        // as absent alike.
        if let Ok(ehr_id) = Uuid::parse_str(&term) {
            return Redirect::to(format!("/patients/{ehr_id}")).into_response();
        }
        return unlisted(term).into_response();
    }
    let narrowing = Narrowing {
        attention: input.attention.unwrap_or(false),
        recent: input.recent.unwrap_or(false),
        large: input.large.unwrap_or(false),
        unarchived: input.unarchived.unwrap_or(false),
    };
    let query = narrowing.apply(window.query(&term), jiff::Timestamp::now());
    let read = cdr.patients(&credential, &query).await;
    render(term, narrowing, window, read).into_response()
}

/// `POST /patients/{ehr_id}/subject`: the whole subject id of one EHR, read
/// from its `EHR_STATUS`, which the CDR logs.
pub async fn reveal(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
) -> Json<Revealed> {
    Json(match cdr.subject(&credential, ehr_id).await {
        Ok(subject) => Revealed {
            subject: subject.map(|subject| subject.id),
            failure: None,
        },
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "subject", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            Revealed {
                subject: None,
                failure: Some(failure),
            }
        }
    })
}

/// How many compositions an EHR holds, `None` when the CDR does not say.
#[derive(Debug, Serialize)]
pub struct Size {
    /// The compositions.
    compositions: Option<u64>,
}

/// `POST /patients/{ehr_id}/size`: how many compositions a delete of the EHR
/// removes, from its row of the patient list, which the CDR answers an
/// administrator alone, as it does the delete.
pub async fn size(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
) -> Json<Size> {
    let compositions = match cdr.listed(&credential, ehr_id).await {
        Ok(row) => row.map(|row| row.compositions),
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "size of an EHR", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            None
        }
    };
    Json(Size { compositions })
}

/// The page of `read` for `term` and `narrowing` in `window`.
fn render(
    term: String,
    narrowing: Narrowing,
    window: Window,
    read: Result<crate::cdr::patients::PatientList, crate::cdr::CdrError>,
) -> Page {
    let patients = Patients {
        search: term,
        narrowing,
        unsearchable: read
            .as_ref()
            .is_err_and(|error| error.is_problem("search-unmapped")),
        listing: Part::of("patients", read, |list| {
            Listing::of(list, window.index, window.size)
        }),
        now: jiff::Timestamp::now().to_string(),
    };
    inertia::render("Patients", props! { patients => patients })
}

/// Whether the CDR keeps the patient list from the user, as it does from
/// everybody but an administrator; `false` when it does not say.
async fn closed(cdr: &Cdr, credential: &Credential) -> bool {
    cdr.known_reach(credential)
        .await
        .is_some_and(|reach| !reach.administrator)
}

/// The page for a user the list is closed to, who typed `term`: the CDR is
/// not asked for a list it refuses them.
fn unlisted(term: String) -> Page {
    let patients = Patients {
        search: term,
        narrowing: Narrowing::default(),
        unsearchable: false,
        listing: Part::Failed {
            failure: Failure {
                kind: FailureKind::Forbidden,
                status: Some(StatusCode::FORBIDDEN.as_u16()),
            },
        },
        now: jiff::Timestamp::now().to_string(),
    };
    inertia::render("Patients", props! { patients => patients })
}

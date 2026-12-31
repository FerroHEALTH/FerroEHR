// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's compositions: `GET /patients/{ehr_id}/compositions` pages the
//! whole list and `POST /patients/{ehr_id}/compositions` narrows it.
//!
//! The path holds the EHR id the CDR minted and nothing else; a part of a
//! name, a template and a composer travel only in a `POST` body. Each read
//! is the user's own AQL query to the CDR (ITS-REST 1.1.0 Query API,
//! `POST {api}query/aql`), which the CDR writes to its access log.

use axum::extract::{Path, Query};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use uuid::Uuid;

use crate::cdr::compositions::{COMPOSERS, Listed, Narrowing, TEMPLATES, values};
use crate::cdr::query::Scope;
use crate::cdr::{Cdr, Credential};
use crate::http::handlers::patients::PageQuery;
use crate::http::handlers::record::header;
use crate::views::composition::Lacking;
use crate::views::compositions::{Compositions, Listing, Options, Row};
use crate::views::part::Part;
use crate::views::patients::Window;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/patients/{ehr_id}/compositions", index);
    route.post("/patients/{ehr_id}/compositions", narrow);
}

/// A narrowing of the list.
#[laravel::input]
#[validate(anyone)]
pub struct NarrowInput {
    /// A part of the composition's name.
    q: Option<String>,
    /// The template ids to keep.
    #[serde(default)]
    template: Vec<String>,
    /// The composer names to keep.
    #[serde(default)]
    composer: Vec<String>,
    /// Whether to keep what the patient composed, beside those names.
    #[serde(default)]
    patient: bool,
    /// The zero-based page.
    page: Option<u32>,
    /// The page size.
    size: Option<u16>,
}

impl std::fmt::Debug for NarrowInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NarrowInput")
            .field("q", &self.q.is_some())
            .field("template", &self.template.len())
            .field("composer", &self.composer.len())
            .field("patient", &self.patient)
            .field("page", &self.page)
            .field("size", &self.size)
            .finish()
    }
}

/// `GET /patients/{ehr_id}/compositions`: a page of the whole list.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id`.
pub async fn index(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
    Query(query): Query<PageQuery>,
) -> laravel::Result<Page> {
    let window = Window::new(query.page, query.size);
    render(&cdr, &credential, ehr_id, Narrowing::default(), window).await
}

/// `POST /patients/{ehr_id}/compositions`: a page of the narrowed list.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id`.
pub async fn narrow(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
    Valid(input): Valid<NarrowInput>,
) -> laravel::Result<Page> {
    let window = Window::new(input.page, input.size);
    let narrowing = Narrowing {
        name: input
            .q
            .map(|q| q.trim().to_owned())
            .filter(|q| !q.is_empty()),
        templates: input.template,
        composers: input.composer,
        patient: input.patient,
    };
    render(&cdr, &credential, ehr_id, narrowing, window).await
}

/// The page of `narrowing` in `window` of the record `ehr_id`.
async fn render(
    cdr: &Cdr,
    credential: &Credential,
    ehr_id: Uuid,
    narrowing: Narrowing,
    window: Window,
) -> laravel::Result<Page> {
    let (page, page_parameters) = narrowing.page(
        u64::from(window.index).saturating_mul(u64::from(window.size)),
        window.size,
    );
    let (count, count_parameters) = narrowing.count();
    let of = Scope::Record(ehr_id);
    let none = std::collections::BTreeMap::<&str, String>::new();
    let (head, rows, total, templates, composers, left_out) = futures::join!(
        cdr.record(credential, ehr_id),
        cdr.query(credential, of, &page, &page_parameters),
        cdr.count(credential, of, &count, &count_parameters),
        cdr.query(credential, of, TEMPLATES, &none),
        cdr.query(credential, of, COMPOSERS, &none),
        cdr.left_out(credential, ehr_id),
    );
    let record = header(head)?;
    let listed = rows.and_then(Listed::of).and_then(|rows| {
        total.map(|total| Listing {
            rows: rows.into_iter().map(Row::from).collect(),
            total,
            index: window.index,
            size: window.size,
        })
    });
    let options = templates.and_then(values).and_then(|templates| {
        composers.and_then(values).map(|composers| Options {
            templates,
            composers,
        })
    });
    let compositions = Compositions {
        search: narrowing.name.unwrap_or_default(),
        templates: narrowing.templates,
        composers: narrowing.composers,
        patient: narrowing.patient,
        listing: Part::of("compositions", listed, std::convert::identity),
        options: Part::of("composition filters", options, std::convert::identity),
    };
    Ok(inertia::render(
        "Record/Compositions",
        props! { ehrId => ehr_id, record => record, compositions => compositions, leftOut => Part::of("changes left out", left_out, Lacking::from), now => jiff::Timestamp::now().to_string() },
    ))
}

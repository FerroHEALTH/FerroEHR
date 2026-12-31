// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Compositions tab of a template: `GET /templates/{template_id}/compositions`
//! pages the compositions committed against it and `POST` narrows them.
//!
//! The path holds the template's id, which is no patient data. A patient
//! search and a composer travel only in the `POST` body, and the CDR writes
//! every read to its access log under the user's own credential.

use axum::extract::{Path, Query};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use uuid::Uuid;

use crate::cdr::compositions::values;
use crate::cdr::query::Scope;
use crate::cdr::template_compositions::{COMPOSERS, Committed, MOST_PATIENTS, Narrowing};
use crate::cdr::{Cdr, CdrError, Credential};
use crate::config::Site;
use crate::http::handlers::aql::named;
use crate::http::handlers::patients::PageQuery;
use crate::http::handlers::template::held;
use crate::http::handlers::templates::counted;
use crate::views::part::Part;
use crate::views::patients::Window;
use crate::views::template_compositions::{Row, TemplateCompositions};
use crate::views::templates::{self, Listing};
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/templates/{template_id}/compositions", index);
    route.post("/templates/{template_id}/compositions", narrow);
}

/// The periods the filter offers, in days back from now.
const PERIODS: [u16; 3] = [7, 30, 365];

/// A narrowing of the list.
#[laravel::input]
#[validate(anyone)]
pub struct NarrowInput {
    /// A patient's name or part of one, a date of birth, a subject id or an
    /// EHR id.
    q: Option<String>,
    /// The days back to keep, one of [`PERIODS`].
    days: Option<u16>,
    /// The composer names to keep.
    #[serde(default)]
    composer: Vec<String>,
    /// Whether to keep what the patients composed, beside those names.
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
            .field("days", &self.days)
            .field("composer", &self.composer.len())
            .field("patient", &self.patient)
            .field("page", &self.page)
            .field("size", &self.size)
            .finish()
    }
}

/// What the user narrows the list by.
#[derive(Default)]
struct Asked {
    /// The patient search, empty for none.
    term: String,
    /// The days back.
    days: Option<u16>,
    /// The composers.
    composers: Vec<String>,
    /// Whether what the patients composed is asked for.
    patient: bool,
}

/// `GET /templates/{template_id}/compositions`: a page of the whole list.
///
/// # Errors
/// Fails with a `404` when the CDR holds no such template.
pub async fn index(
    cdr: Inject<Cdr>,
    site: Inject<Site>,
    Signed(credential): Signed,
    Path(template_id): Path<String>,
    Query(query): Query<PageQuery>,
) -> laravel::Result<Page> {
    let window = Window::new(query.page, query.size);
    render(
        &cdr,
        &site,
        &credential,
        template_id,
        Asked::default(),
        window,
    )
    .await
}

/// `POST /templates/{template_id}/compositions`: a page of the narrowed list.
///
/// # Errors
/// Fails with a `404` when the CDR holds no such template.
pub async fn narrow(
    cdr: Inject<Cdr>,
    site: Inject<Site>,
    Signed(credential): Signed,
    Path(template_id): Path<String>,
    Valid(input): Valid<NarrowInput>,
) -> laravel::Result<Page> {
    let window = Window::new(input.page, input.size);
    let asked = Asked {
        term: input.q.unwrap_or_default().trim().to_owned(),
        days: input.days.filter(|days| PERIODS.contains(days)),
        composers: input.composer,
        patient: input.patient,
    };
    render(&cdr, &site, &credential, template_id, asked, window).await
}

/// The patients a search found.
enum Found {
    /// No search was made.
    Everyone,
    /// The records of the patients it found.
    These(Vec<Uuid>),
    /// It found more than [`MOST_PATIENTS`].
    TooMany,
}

/// The patients `term` finds.
async fn find(cdr: &Cdr, credential: &Credential, term: &str) -> Result<Found, CdrError> {
    if term.is_empty() {
        return Ok(Found::Everyone);
    }
    let mut query = Window::new(None, None).query(term);
    query.limit = MOST_PATIENTS;
    let list = cdr.patients(credential, &query).await?;
    if list.more || list.total > u64::from(MOST_PATIENTS) {
        return Ok(Found::TooMany);
    }
    Ok(Found::These(
        list.patients
            .into_iter()
            .map(|patient| patient.about.ehr_id)
            .collect(),
    ))
}

/// The page of the list `narrowing` keeps in `window`.
async fn listing(
    cdr: &Cdr,
    credential: &Credential,
    narrowing: &Narrowing,
    window: Window,
) -> Result<Listing<Row>, CdrError> {
    let offset = u64::from(window.index).saturating_mul(u64::from(window.size));
    let (page, page_parameters) = narrowing.page(offset, window.size);
    let (count, count_parameters) = narrowing.count();
    let (set, total) = futures::future::try_join(
        cdr.query(credential, Scope::Population, &page, &page_parameters),
        cdr.count(credential, Scope::Population, &count, &count_parameters),
    )
    .await?;
    Ok(Listing {
        rows: Committed::of(set)?.into_iter().map(Row::from).collect(),
        total,
        index: window.index,
        size: window.size,
    })
}

/// The compositions of `template_id` whose context started today in the
/// site's time zone, `None` when the CDR does not count them.
async fn today(cdr: &Cdr, site: &Site, credential: &Credential, template_id: &str) -> Option<u64> {
    let midnight = jiff::Timestamp::now()
        .in_tz(&site.time_zone)
        .and_then(|now| now.start_of_day())
        .inspect_err(|error| tracing::warn!(%error, "the site's time zone names no day"))
        // NOTE: no specification governs this: our own design; a day that cannot be
        // told is left off the page.
        .ok()?;
    let (count, parameters) = Narrowing {
        template: template_id.to_owned(),
        from: Some(midnight.timestamp().to_string()),
        ..Narrowing::default()
    }
    .count();
    match cdr
        .count(credential, Scope::Population, &count, &parameters)
        .await
    {
        Ok(count) => Some(count),
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "today's compositions", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            None
        }
    }
}

/// The tab of `template_id` narrowed by `asked` in `window`.
async fn render(
    cdr: &Cdr,
    site: &Site,
    credential: &Credential,
    template_id: String,
    asked: Asked,
    window: Window,
) -> laravel::Result<Page> {
    let header = async {
        match held(cdr, credential, &template_id).await {
            Ok(None) => None,
            Ok(Some(template)) => Some(Part::Read {
                value: counted(cdr, credential, template).await,
            }),
            Err(error) => Some(Part::of(
                "template lists",
                Err(error),
                |row: templates::Row| row,
            )),
        }
    };
    let whole = asked.term.is_empty()
        && asked.days.is_none()
        && asked.composers.is_empty()
        && !asked.patient;
    let rows = async {
        let mut narrowing = Narrowing {
            template: template_id.clone(),
            composers: asked.composers.clone(),
            patient: asked.patient,
            from: asked.days.map(|days| {
                (jiff::Timestamp::now() - jiff::SignedDuration::from_hours(i64::from(days) * 24))
                    .to_string()
            }),
            ..Narrowing::default()
        };
        let empty = Listing {
            rows: Vec::new(),
            total: 0,
            index: 0,
            size: window.size,
        };
        match find(cdr, credential, &asked.term).await? {
            Found::TooMany => return Ok((empty, true)),
            Found::These(ids) if ids.is_empty() => return Ok((empty, false)),
            Found::These(ids) => narrowing.patients = ids,
            Found::Everyone => {}
        }
        listing(cdr, credential, &narrowing, window)
            .await
            .map(|listing| (listing, false))
    };
    let parameters = std::collections::BTreeMap::from([("template", template_id.clone())]);
    let (header, rows, options, today) = futures::join!(
        header,
        rows,
        cdr.query(credential, Scope::Population, COMPOSERS, &parameters),
        async {
            if whole {
                today(cdr, site, credential, &template_id).await
            } else {
                None
            }
        },
    );
    let Some(header) = header else {
        laravel::abort!(404);
    };
    let too_many = rows.as_ref().is_ok_and(|(_, too_many)| *too_many);
    let mut ids: Vec<Uuid> = rows
        .iter()
        .flat_map(|(listing, _)| listing.rows.iter().map(|row| row.ehr_id))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let page = TemplateCompositions {
        header,
        search: asked.term,
        too_many,
        days: asked.days,
        composers: asked.composers,
        patient: asked.patient,
        patients: named(cdr, credential, ids).await,
        listing: Part::of("template compositions", rows, |(listing, _)| listing),
        options: Part::of(
            "template composers",
            options.and_then(values),
            std::convert::identity,
        ),
        today,
        id: template_id,
    };
    Ok(inertia::render(
        "TemplateCompositions",
        props! { page => page },
    ))
}

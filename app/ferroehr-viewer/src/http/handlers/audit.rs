// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /audit`: the audit trail, the CDR's audit records of a range of days, read
//! through IHE ITI-81 (`GET {root}fhir/r4/AuditEvent`), a page at a time.
//!
//! The days, the filters and the page are numbers and codes in the query; no
//! patient is ever in it. A trail of one patient is asked with `POST /audit`,
//! the patient's record in the body; the viewer reads the identifier and the
//! namespace that record names its patient by and sends them on in a body too.
//! Each patient a page names is read by its subject id and namespace, sent as
//! the parameters of a query, so the page draws the name, date of birth, sex
//! and masked subject id and never the identifier the record holds. The CDR writes every read to its access log.
//! No openEHR specification governs the trail: our own design.

use std::collections::{BTreeMap, BTreeSet};

use axum::extract::Query;
use ferrohealth_secret::secret::Secret;
use jiff::ToSpan as _;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::audit::{
    Action, AuditBundle, AuditEvent, AuditQuery, FHIR_JSON, PatientId, is_system,
};
use crate::cdr::patients::query::{PatientQuery, Reference};
use crate::cdr::{Cdr, CdrError, Credential, Failure};
use crate::config::Site;
use crate::http::no_access::admitted;
use crate::views::audit::{Chosen, Filters, Listing, Naming, Row, Trail};
use crate::views::part::Part;
use crate::views::patients::{PAGE_SIZES, Person, Subject, Window, last_of};
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/audit", index);
    route.post("/audit", narrowed);
    route.post("/audit/patients", offers);
    route.post("/audit/export", export);
}

/// What a page of the trail asks for: a range of days, two filters and a
/// page.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TrailQuery {
    /// The first day, `YYYY-MM-DD`; today in the site's time zone when absent.
    pub from: Option<Date>,
    /// The last day, included; the first day when absent or before it.
    pub to: Option<Date>,
    /// Only the records that did not succeed.
    pub failures: Option<bool>,
    /// Only the records of this action.
    pub action: Option<Action>,
    /// Only the records of this authenticated principal.
    pub principal: Option<String>,
    /// The zero-based page.
    pub page: Option<u32>,
    /// The page size, one of [`PAGE_SIZES`]; the first when absent or another.
    pub size: Option<u16>,
}

/// `GET /audit`: a page of the audit trail of a range of days.
///
/// # Errors
/// A `403`, the no-access page, when the CDR refuses the user the trail.
pub async fn index(
    cdr: Inject<Cdr>,
    site: Inject<Site>,
    Signed(credential): Signed,
    Query(query): Query<TrailQuery>,
) -> laravel::Result<Page> {
    let zone = zone(&site);
    let filters = filters(query, &zone);
    let read = page(&cdr, &credential, &filters, None, &zone).await;
    drawn(filters, None, read.map(Option::unwrap_or_default))
}

/// The patient a trail or its export is narrowed to, by the record.
#[laravel::input]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
pub struct PatientInput {
    /// The patient's record, `None` for the trail of everyone.
    ehr_id: Option<Uuid>,
}

impl std::fmt::Debug for PatientInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PatientInput").finish_non_exhaustive()
    }
}

/// `POST /audit`: a page of the audit trail of the patient the body names.
///
/// # Errors
/// A `403`, the no-access page, when the CDR refuses the user the trail.
pub async fn narrowed(
    cdr: Inject<Cdr>,
    site: Inject<Site>,
    Signed(credential): Signed,
    Query(query): Query<TrailQuery>,
    Valid(input): Valid<PatientInput>,
) -> laravel::Result<Page> {
    let zone = zone(&site);
    let filters = filters(query, &zone);
    let Some(ehr_id) = input.ehr_id else {
        let read = page(&cdr, &credential, &filters, None, &zone).await;
        return drawn(filters, None, read.map(Option::unwrap_or_default));
    };
    let (mut subjects, found) = futures::join!(
        patients_of(&cdr, &credential, BTreeSet::from([ehr_id])),
        sought(&cdr, &credential, ehr_id),
    );
    let (naming, read) = match found {
        Ok(Sought::By(patient)) => {
            match page(&cdr, &credential, &filters, Some(patient), &zone).await {
                Ok(None) => (Naming::Shared, Ok(Listing::default())),
                read => (Naming::Named, read.map(Option::unwrap_or_default)),
            }
        }
        Ok(Sought::Not(naming)) => (naming, Ok(Listing::default())),
        Err(error) => (Naming::Named, Err(error)),
    };
    let patient = Chosen {
        ehr_id,
        subject: subjects.remove(&ehr_id).unwrap_or(Subject::None),
        naming,
    };
    drawn(filters, Some(patient), read)
}

/// The patient a trail is searched by, or why it cannot be.
enum Sought {
    /// The patient the search names.
    By(PatientId),
    /// The record's patient has no trail of their own.
    Not(Naming),
}

/// The most records with one subject id that are looked through for another
/// patient. A record AQL leaves out is told by the trail itself
/// ([`AuditBundle::names_another`]).
const MOST_SHARING: u16 = 100;

/// The patient the record `ehr_id` names, by the subject id and its namespace
/// together, or why no search of the trail finds that patient alone.
async fn sought(cdr: &Cdr, credential: &Credential, ehr_id: Uuid) -> Result<Sought, CdrError> {
    let Some(subject) = cdr.subject(credential, ehr_id).await? else {
        return Ok(Sought::Not(Naming::Nobody));
    };
    if !is_system(&subject.namespace) {
        // NOTE: FHIR R4 search §3.1.1.4.10: a token holds an identifier's system, and an audit
        // record keeps a namespace that is no URI beside it, where no parameter searches.
        let sharing = cdr
            .records_sharing(credential, &subject.id, MOST_SHARING)
            .await?;
        let shared = sharing.iter().any(|(record, namespace)| {
            *record != ehr_id && namespace.as_deref().is_none_or(|name| !is_system(name))
        });
        if shared || sharing.len() >= usize::from(MOST_SHARING) {
            return Ok(Sought::Not(Naming::Shared));
        }
    }
    Ok(Sought::By(PatientId {
        value: Secret::new(subject.id),
        namespace: Some(subject.namespace),
    }))
}

/// The time zone the site draws its days in.
fn zone(site: &Site) -> TimeZone {
    TimeZone::get(&site.time_zone).unwrap_or(TimeZone::UTC)
}

/// The page of the trail `filters` chose, of `patient` alone when one is
/// named, with what was `read` of it.
///
/// # Errors
/// A `403`, the no-access page, when the CDR refused the user the trail.
fn drawn(
    filters: Filters,
    patient: Option<Chosen>,
    read: Result<Listing, CdrError>,
) -> laravel::Result<Page> {
    // NOTE: ITI-81 is the CDR's admin role's; a refusal of it is the no-access page.
    admitted(&read)?;
    let trail = Trail {
        filters,
        patient,
        listing: Part::of("audit", read, |listing| listing),
    };
    Ok(inertia::render("Audit/Trail", props! { trail => trail }))
}

/// The most patients the filter offers for a term.
const MOST_OFFERED: u16 = 8;

/// A search for the patient to narrow the trail to.
#[laravel::input]
#[validate(anyone)]
pub struct TermInput {
    /// A part of a name, a date of birth, a whole identifier or an EHR id.
    #[validate(required.message("term"))]
    term: String,
}

impl std::fmt::Debug for TermInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TermInput").finish_non_exhaustive()
    }
}

/// One patient the filter offers.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Offered {
    /// The patient's record.
    ehr_id: Uuid,
    /// The patient.
    person: Person,
}

/// The patients a term finds, or how the search failed.
#[derive(Debug, Serialize)]
pub struct Offers {
    /// The patients, the newest record first.
    patients: Vec<Offered>,
    /// How the search failed, when it did.
    failure: Option<Failure>,
}

/// `POST /audit/patients`: the patients a term finds, as the patient list
/// does.
pub async fn offers(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<TermInput>,
) -> Json<Offers> {
    let query = PatientQuery {
        limit: MOST_OFFERED,
        ..Window::new(None, None).query(&input.term)
    };
    Json(match cdr.patients(&credential, &query).await {
        Ok(list) => Offers {
            patients: list
                .patients
                .into_iter()
                .map(|patient| Offered {
                    ehr_id: patient.about.ehr_id,
                    person: Person::from(patient.about),
                })
                .collect(),
            failure: None,
        },
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "patients of the audit filter", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            Offers {
                patients: Vec::new(),
                failure: Some(failure),
            }
        }
    })
}

/// `POST /audit/export`: the records the trail's filters and the patient the
/// body names select, as the FHIR R4 searchset Bundle the CDR answers, for any ATNA tool to read.
///
/// # Errors
/// Fails with a `400` for a day the site's time zone cannot place. A refusal
/// or a failure of the CDR is answered under its own status, or a `502` when
/// it gave none, for the page to draw.
pub async fn export(
    cdr: Inject<Cdr>,
    site: Inject<Site>,
    Signed(credential): Signed,
    Query(query): Query<TrailQuery>,
    Valid(input): Valid<PatientInput>,
) -> laravel::Result<Response> {
    let zone = zone(&site);
    let filters = filters(query, &zone);
    // NOTE: a day the site's zone cannot place is no search to send.
    let patient = match input.ehr_id {
        None => None,
        Some(ehr_id) => match sought(&cdr, &credential, ehr_id).await {
            Ok(Sought::By(patient)) => Some(patient),
            // NOTE: a patient no search finds alone has no trail of their own, and the page offers
            // no export of one.
            Ok(Sought::Not(_)) => laravel::abort!(404),
            Err(error) => return Ok(unread(&error)),
        },
    };
    let Ok(mut search) = search(&filters, patient.clone(), &zone) else {
        laravel::abort!(StatusCode::BAD_REQUEST);
    };
    // NOTE: IHE ITI-81 §3.81.4.2, the CDR's Bundle is the download, its masking and access rules with it.
    search.offset = 0;
    // NOTE: the CDR's ITI-81 search pages at most 1000 records; a longer trail carries its `next` link.
    search.count = 1000;
    let bundle = match cdr.audit_export(&credential, &search).await {
        Ok(bundle) => bundle,
        Err(error) => return Ok(unread(&error)),
    };
    if let Some(patient) = &patient {
        match serde_json::from_slice::<AuditBundle>(&bundle) {
            Ok(read) if !read.names_another(patient) => {}
            Ok(_) => laravel::abort!(404),
            Err(_) => return Ok(unread(&CdrError::Shape)),
        }
    }
    let disposition = format!(
        "attachment; filename=\"audit-trail-{}-{}.json\"",
        filters.from, filters.to
    );
    Ok((
        [
            (http::header::CONTENT_TYPE, FHIR_JSON.to_owned()),
            (http::header::CONTENT_DISPOSITION, disposition),
        ],
        bundle,
    )
        .into_response())
}

/// The answer to an export the CDR refused or failed, under its own status.
fn unread(error: &CdrError) -> Response {
    let failure = error.failure();
    tracing::warn!(read = "audit export", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
    (failure.answered(), Json(failure)).into_response()
}

/// What the query asks for, with the default of each missing or invalid
/// part: today in `zone`, one day, no filter, the first page of the first size.
fn filters(query: TrailQuery, zone: &TimeZone) -> Filters {
    let today = laravel::now()
        .timestamp()
        .to_zoned_datetime(zone.clone())
        .date();
    let from = query.from.unwrap_or(today);
    Filters {
        from,
        to: query.to.filter(|to| *to >= from).unwrap_or(from),
        failures: query.failures.unwrap_or(false),
        action: query.action,
        principal: query
            .principal
            .map(|principal| principal.trim().to_owned())
            .filter(|principal| !principal.is_empty()),
        page: query.page.unwrap_or(0),
        size: query
            .size
            .filter(|size| PAGE_SIZES.contains(size))
            .unwrap_or(PAGE_SIZES[0]),
    }
}

/// The ITI-81 search for the page `filters` choose, its days as instants of
/// `zone`, of `patient` alone when one is given.
fn search(
    filters: &Filters,
    patient: Option<PatientId>,
    zone: &TimeZone,
) -> Result<AuditQuery, CdrError> {
    let from = filters
        .from
        .to_zoned_datetime(zone.clone())
        .map_err(|_bound| CdrError::Shape)?;
    let to = filters
        .to
        .saturating_add(1.day())
        .to_zoned_datetime(zone.clone())
        .map_err(|_bound| CdrError::Shape)?;
    Ok(AuditQuery {
        from: from.timestamp(),
        to: to.timestamp(),
        failures: filters.failures,
        action: filters.action,
        principal: filters.principal.clone(),
        patient,
        offset: filters.page.saturating_mul(u32::from(filters.size)),
        count: filters.size,
    })
}

/// The page `filters` choose, with each patient it names; `None` when a
/// record of it is of another patient than `patient`, under the same id.
async fn page(
    cdr: &Cdr,
    credential: &Credential,
    filters: &Filters,
    patient: Option<PatientId>,
    zone: &TimeZone,
) -> Result<Option<Listing>, CdrError> {
    let query = search(filters, patient.clone(), zone)?;
    let bundle = cdr.audit_events(credential, &query).await?;
    if patient.is_some_and(|patient| bundle.names_another(&patient)) {
        return Ok(None);
    }
    let patients: Vec<PatientId> = bundle
        .entry
        .iter()
        .filter_map(|entry| entry.resource.as_ref())
        .filter_map(AuditEvent::patient)
        .collect();
    let people = named(cdr, credential, &patients).await;
    let rows = bundle
        .entry
        .iter()
        .filter_map(|entry| entry.resource.as_ref())
        .map(|event| {
            let subject = event.patient().map_or(Subject::None, |subject| {
                people
                    .get(&key(&subject))
                    .map_or(Subject::Unread, |(named, _)| named.clone())
            });
            Row::of(event, subject)
        })
        .collect::<Vec<_>>();
    let shown = u64::try_from(rows.len()).unwrap_or(u64::MAX);
    Ok(Some(Listing {
        total: bundle.total.unwrap_or(shown),
        rows,
    }))
}

/// The key one patient has among those a page names.
fn key(patient: &PatientId) -> Reference {
    Reference {
        namespace: patient.namespace.clone(),
        id: patient.value.expose().to_owned(),
    }
}

/// Each of `patients`, by its namespace and subject id, with the EHR the CDR
/// holds for it.
///
/// Two namespaces may issue one id, so an id whose EHR is not listed in that
/// namespace, or whose namespace the record does not say, names nobody.
pub(super) async fn named(
    cdr: &Cdr,
    credential: &Credential,
    patients: &[PatientId],
) -> BTreeMap<Reference, (Subject, Option<Uuid>)> {
    let subjects: BTreeSet<Reference> = patients.iter().map(key).collect();
    let placed: BTreeSet<Reference> = subjects
        .iter()
        .filter(|subject| subject.namespace.is_some())
        .cloned()
        .collect();
    let mut read = cdr
        .records_about(credential, &placed)
        .await
        .inspect_err(unnamed)
        // NOTE: no specification governs this: our own design; the failure is logged above, and
        // each patient is then drawn as unread.
        .ok();
    subjects
        .into_iter()
        .map(|subject| {
            let subject_last = last_of(&subject.id);
            let named = if subject.namespace.is_none() {
                (Subject::Unplaced { subject_last }, None)
            } else {
                match read.as_mut().map(|read| read.remove(&subject)) {
                    None => (Subject::Unread, None),
                    Some(None) => (Subject::Unlisted { subject_last }, None),
                    Some(Some(about)) => {
                        let ehr_id = about.ehr_id;
                        let person = Person::from(about);
                        (Subject::Known { person }, Some(ehr_id))
                    }
                }
            };
            (subject, named)
        })
        .collect()
}

/// The patient of each record of `ids`, as a row of another list names it.
pub(super) async fn patients_of(
    cdr: &Cdr,
    credential: &Credential,
    ids: BTreeSet<Uuid>,
) -> BTreeMap<Uuid, Subject> {
    match cdr.records_of(credential, &ids).await {
        Ok(mut read) => {
            ids.into_iter()
                .map(|id| {
                    let subject = read.remove(&id).map_or(
                        Subject::Unlisted { subject_last: None },
                        |about| Subject::Known {
                            person: Person::from(about),
                        },
                    );
                    (id, subject)
                })
                .collect()
        }
        Err(error) => {
            unnamed(&error);
            ids.into_iter().map(|id| (id, Subject::Unread)).collect()
        }
    }
}

/// Logs why the patients of a page are not named.
fn unnamed(error: &CdrError) {
    let failure = error.failure();
    tracing::warn!(read = "patients", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
}

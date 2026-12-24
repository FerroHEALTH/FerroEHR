// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The ADMIN **patient list** wire: a page of EHRs with each subject's name,
//! date of birth and sex, and a search of them by name and date of birth,
//! **our own extension**.
//!
//! The request is a `POST` so that no name or date of birth is ever in a URL.
//! Each EHR a page lists is a member of the call's one access-log entry, and
//! each `PERSON` whose card it shows an access record of its own
//! ([`crate::system_log::served`]); the search's values reach neither. The
//! subject id is masked to its last four characters. No openEHR ITS-REST
//! operation governs this route: the RM's `EHR_STATUS.subject` (RM ehr
//! master04 §EHR Status) and the demographic `PERSON` (RM demographic
//! master02) are what it reads.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the OpenAPI examples are written as JSON"
)]

use std::collections::BTreeMap;

use axum::response::Response;
use ferroehr::ids::EhrId;
use ferroehr::party_binding::card::Untold;
use ferroehr::service::admin::patient_list::{PatientListRequest, PatientPage};
use ferroehr::storage::patient_list::PatientFilter;
use http::StatusCode;
use openehr_its::rest::runtime::ApiError;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::body::AdminRefusal;
use crate::api::refusals::JsonBodyRequired;
use crate::api::{RequestParts, guarded_handler};
use crate::negotiate;
use crate::overview::error::RestError;
use crate::state::AppState;
use crate::system_log::served::{AuditServedEhrs, AuditServedParties};

/// The operation id of the list.
pub(crate) const LIST: &str = "admin_patient_list";

/// The EHRs a page holds when the request names no `limit`.
const DEFAULT_LIMIT: u16 = 25;

/// The most EHRs one page holds.
const MAX_LIMIT: u16 = 100;

/// The characters of a subject id the list shows.
const SHOWN: usize = 4;

/// The patient list route — **no ITS-REST contract** (module docs).
pub(crate) fn patient_list_routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(admin_patient_list))
}

/// The request body.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    /// A part of the name, any case.
    name: Option<String>,
    /// The date of birth, `YYYY-MM-DD`.
    birth_date: Option<String>,
    /// A subject id, whole.
    subject_id: Option<String>,
    /// The namespace that issued the subject id, whole.
    subject_namespace: Option<String>,
    /// An EHR id.
    ehr_id: Option<String>,
    /// Only EHRs whose status is not queryable or not modifiable.
    needs_attention: Option<bool>,
    /// Only EHRs with a composition committed at or after this RFC 3339 instant.
    committed_since: Option<String>,
    /// Only EHRs holding more than this many compositions.
    compositions_over: Option<u64>,
    /// Only EHRs that are not archived, and in a search only patients whose
    /// `PERSON` is not.
    not_archived: Option<bool>,
    /// How many EHRs of the list come before the page.
    offset: Option<u32>,
    /// The most EHRs the page holds.
    limit: Option<u16>,
}

/// The answer.
#[derive(serde::Serialize)]
struct Answer {
    /// The EHRs, newest first.
    patients: Vec<Entry>,
    /// How many EHRs the whole list holds.
    total: u64,
}

/// One EHR of the page.
#[derive(serde::Serialize)]
struct Entry {
    /// The EHR id.
    ehr_id: uuid::Uuid,
    /// When the EHR was created.
    time_created: String,
    /// The current `EHR_STATUS.is_queryable`.
    is_queryable: bool,
    /// The current `EHR_STATUS.is_modifiable`.
    is_modifiable: bool,
    /// The subject's id, all but its last characters masked.
    #[serde(skip_serializing_if = "Option::is_none")]
    subject_id: Option<String>,
    /// The subject's `external_ref.namespace`.
    #[serde(skip_serializing_if = "Option::is_none")]
    subject_namespace: Option<String>,
    /// The subject's name.
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    /// Why the name is absent, when the `PERSON` holds one.
    #[serde(skip_serializing_if = "Option::is_none")]
    name_unknown: Option<Untold>,
    /// The subject's date of birth.
    #[serde(skip_serializing_if = "Option::is_none")]
    birth_date: Option<String>,
    /// The subject's sex.
    #[serde(skip_serializing_if = "Option::is_none")]
    sex: Option<String>,
    /// The compositions the EHR holds.
    compositions: u64,
    /// The last commit to one of them.
    #[serde(skip_serializing_if = "Option::is_none")]
    last_committed: Option<String>,
    /// Since when the EHR is archived, whole or in part.
    #[serde(skip_serializing_if = "Option::is_none")]
    archived_at: Option<String>,
    /// Since when the subject's `PERSON` is archived.
    #[serde(skip_serializing_if = "Option::is_none")]
    person_archived_at: Option<String>,
}

guarded_handler! {
    /// List the EHRs with each subject's name, date of birth and sex, or
    /// search them by name and date of birth (`POST /admin/patient-list`).
    ///
    /// **Our own extension — no ITS-REST operation governs this** (module docs).
    #[utoipa::path(
        post, path = "/admin/patient-list", tag = "admin-patients",
        request_body(content = serde_json::Value,
                     description = "`{ \"name\": …, \"birth_date\": …, \"subject_id\": …, \
                                    \"subject_namespace\": …, \"ehr_id\": …, \
                                    \"needs_attention\": …, \"committed_since\": …, \
                                    \"compositions_over\": …, \"not_archived\": …, \
                                    \"offset\": …, \"limit\": … }`, \
                                    every member optional: \
                                    a part of the name in any case, the date of birth as \
                                    `YYYY-MM-DD`, a whole subject id, the whole \
                                    namespace that issued it, without which the id \
                                    matches in every namespace, an EHR id, \
                                    `true` for only the EHRs whose `EHR_STATUS` is not \
                                    queryable or not modifiable, an RFC 3339 instant for \
                                    only the EHRs with a composition committed since, a \
                                    count for only the EHRs holding more compositions, \
                                    `true` to leave out archived EHRs and, in a \
                                    search, patients whose `PERSON` is archived, \
                                    how many EHRs of the list come before the page, 0 \
                                    when absent, and the most EHRs the page holds, 1 \
                                    to 100, 25 when absent. With \
                                    none of the first five the page lists every \
                                    EHR that is not restricted.",
                     example = json!({ "name": "voorb", "birth_date": "1971-03-04", "limit": 25 })),
        responses(
            (status = 200, description = "`{ \"patients\": [...], \"total\": … }`: the EHRs \
                                          newest first, each with its `ehr_id`, \
                                          `time_created`, `is_queryable` and \
                                          `is_modifiable`, the subject id masked to its \
                                          last four characters with its namespace, and \
                                          the `name`, `birth_date` and `sex` of the \
                                          subject's `PERSON` at the \
                                          `[authz.party_binding.patient]` paths, or the \
                                          `name` alone from the identities of a `PERSON` \
                                          of another template, and \
                                          the count of its `compositions` with the \
                                          `last_committed` instant. An archived EHR \
                                          carries `archived_at`, and keeps it when a \
                                          write brought part of it back: AQL answers \
                                          none of what is archived. `person_archived_at` \
                                          says the same of the subject's `PERSON`. An EHR \
                                          whose subject has no `PERSON` carries \
                                          none of the three; `name_unknown` says why a \
                                          `PERSON` that holds a name shows none: \
                                          `several` names and no single legal one, or a \
                                          name in `parts`. `total` counts the EHRs \
                                          of the whole list.",
             body = serde_json::Value,
             example = json!({ "patients": [
                 { "ehr_id": "7d44b88c-4199-4bad-97dc-d78268e01398",
                   "time_created": "2026-12-01T09:15:00.123456Z",
                   "is_queryable": true, "is_modifiable": true,
                   "subject_id": "****1398", "subject_namespace": "demographic",
                   "name": "Ada Example", "birth_date": "1971-03-04", "sex": "Female",
                   "compositions": 12, "last_committed": "2026-12-18T14:02:11.5Z" }
             ], "total": 1 })),
            (status = 400, description = "The body is not the object above, `birth_date` \
                                          is not a date, `ehr_id` is not a UUID, \
                                          `subject_namespace` comes without a \
                                          `subject_id`, \
                                          `limit` is outside 1 to 100, the search \
                                          matches more than 1,000 patients, or the \
                                          deployment maps no path for the `birth_date` \
                                          searched, or for the `name` beside it \
                                          (`search-unmapped`).",
             body = serde_json::Value),
            AdminRefusal,
            JsonBodyRequired
        )
    )]
    admin_patient_list as LIST => |state, parts| super::body::gated(state, parts, list)
}

/// The `admin_patient_list` operation.
async fn list(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let body: Body = negotiate::decode::typed_json(&parts.headers, &parts.body, "patient list")?;
    let request = request(body)?;
    let page = state.backend().admin_patient_list(&request).await?;
    let ehrs: Vec<(String, u64)> = page
        .entries
        .iter()
        .map(|entry| (entry.ehr.id.0.to_string(), 1))
        .collect();
    let persons: Vec<String> = page
        .entries
        .iter()
        .filter_map(|entry| entry.person.map(|person| person.0.to_string()))
        .collect();
    let mut response = negotiate::body::respond(&parts.headers, StatusCode::OK, &answer(page));
    AuditServedEhrs::add(&mut response, ehrs, BTreeMap::new(), None);
    AuditServedParties::add(&mut response, persons);
    Ok(response)
}

/// The service request `body` asks for.
fn request(body: Body) -> Result<PatientListRequest, RestError> {
    let bad = |message: &str| RestError::from(ApiError::BadRequest(message.to_owned()));
    let limit = body.limit.unwrap_or(DEFAULT_LIMIT);
    if !(1..=MAX_LIMIT).contains(&limit) {
        return Err(bad("`limit` must be 1 to 100"));
    }
    let birth_date = body
        .birth_date
        .map(|date| {
            date.parse::<jiff::civil::Date>()
                .map_err(|_unparsed| bad("`birth_date` must be a date, `YYYY-MM-DD`"))
        })
        .transpose()?;
    let ehr_id = body
        .ehr_id
        .map(|id| {
            id.trim()
                .parse::<uuid::Uuid>()
                .map(EhrId)
                .map_err(|_unparsed| bad("`ehr_id` must be a UUID"))
        })
        .transpose()?;
    let committed_since = body
        .committed_since
        .map(|instant| {
            instant
                .parse::<jiff::Timestamp>()
                .map_err(|_unparsed| bad("`committed_since` must be an RFC 3339 instant"))
        })
        .transpose()?;
    let given = |value: Option<String>| {
        value
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    };
    let subject_id = given(body.subject_id);
    let subject_namespace = given(body.subject_namespace);
    if subject_namespace.is_some() && subject_id.is_none() {
        return Err(bad("`subject_namespace` needs a `subject_id`"));
    }
    Ok(PatientListRequest {
        name: given(body.name),
        birth_date,
        subject_id,
        subject_namespace,
        ehr_id,
        filter: PatientFilter {
            needs_attention: body.needs_attention.unwrap_or(false),
            committed_since,
            compositions_over: body.compositions_over,
            not_archived: body.not_archived.unwrap_or(false),
        },
        offset: body.offset.unwrap_or(0),
        limit,
    })
}

/// The answer of `page`.
fn answer(page: PatientPage) -> Answer {
    Answer {
        patients: page
            .entries
            .into_iter()
            .map(|entry| Entry {
                ehr_id: entry.ehr.id.0,
                time_created: entry.ehr.time_created.to_string(),
                is_queryable: entry.ehr.is_queryable,
                is_modifiable: entry.ehr.is_modifiable,
                subject_id: entry.ehr.subject_id.as_deref().map(masked),
                subject_namespace: entry.ehr.subject_namespace,
                name: entry.card.name,
                name_unknown: entry.card.untold,
                birth_date: entry.card.birth_date,
                sex: entry.card.sex,
                compositions: entry.ehr.compositions,
                last_committed: entry.ehr.last_committed.map(|at| at.to_string()),
                archived_at: entry.ehr.archived_at.map(|at| at.to_string()),
                person_archived_at: entry.person_archived_at.map(|at| at.to_string()),
            })
            .collect(),
        total: page.total,
    }
}

/// `id` with every character but its last [`SHOWN`] replaced by `*`, and
/// wholly masked when it has no more than that.
pub(crate) fn masked(id: &str) -> String {
    let count = id.chars().count();
    if count <= SHOWN {
        return "*".repeat(SHOWN);
    }
    let tail: String = id.chars().skip(count.saturating_sub(SHOWN)).collect();
    format!("{}{tail}", "*".repeat(SHOWN))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(json: &str) -> Body {
        serde_json::from_str(json).expect("a body")
    }

    #[test]
    fn a_subject_id_shows_its_last_four_characters() {
        assert_eq!(masked("7d44b88c-4199-4bad-97dc-d78268e01398"), "****1398");
        assert_eq!(masked("abc"), "****");
        assert_eq!(masked("ab😀cdé"), "****😀cdé");
    }

    #[test]
    fn an_empty_body_asks_for_the_first_page_of_the_list() {
        let request = request(body("{}")).expect("a request");
        assert_eq!(request.limit, DEFAULT_LIMIT);
        assert!(
            request.name.is_none()
                && request.birth_date.is_none()
                && request.subject_id.is_none()
                && request.ehr_id.is_none()
                && request.offset == 0
        );
    }

    #[test]
    fn the_filters_reach_the_request() {
        let request = request(body(
            r#"{ "needs_attention": true, "committed_since": "2026-12-18T00:00:00Z", "compositions_over": 100, "not_archived": true }"#,
        ))
        .expect("a request");
        assert!(request.filter.needs_attention);
        assert_eq!(
            request.filter.committed_since,
            Some("2026-12-18T00:00:00Z".parse().expect("an instant"))
        );
        assert_eq!(request.filter.compositions_over, Some(100));
        assert!(request.filter.not_archived);
        assert_eq!(
            super::request(body("{}")).expect("a request").filter,
            PatientFilter::default()
        );
    }

    #[test]
    fn a_blank_name_searches_nothing() {
        let request = request(body(r#"{ "name": "  " }"#)).expect("a request");
        assert!(request.name.is_none());
    }

    #[test]
    fn a_malformed_member_is_refused_without_its_value() {
        for json in [
            r#"{ "limit": 0 }"#,
            r#"{ "limit": 101 }"#,
            r#"{ "birth_date": "04-03-1971" }"#,
            r#"{ "ehr_id": "not-an-id" }"#,
            r#"{ "committed_since": "yesterday" }"#,
            r#"{ "subject_namespace": "urn:example:a" }"#,
        ] {
            let refusal = request(body(json)).expect_err("a refusal");
            let shown = format!("{refusal:?}");
            assert!(!shown.contains("04-03-1971"), "{shown}");
        }
    }

    #[test]
    fn an_unknown_member_is_refused() {
        assert!(serde_json::from_str::<Body>(r#"{ "bsn": "x" }"#).is_err());
    }
}

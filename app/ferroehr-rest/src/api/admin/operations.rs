// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! HTTP dispatch for the `admin` API group, over the concrete
//! `ferroehr::service::FerroEhrService` admin methods.
//!
//! The ITS-REST Admin API is `DEVELOPMENT` (`specifications/docs/admin/
//! Description.md` §Status) and mounts exactly two operations, both physical EHR
//! delete: `admin_ehr_delete` (`operations/admin_ehr_delete.yaml` — a physical
//! cascade of every owned resource, `204` sync / `202` async / `404` for an
//! unknown id) and
//! `admin_ehr_delete_all` (`operations/admin_ehr_delete_all.yaml` — all EHRs or
//! the `ehr_id` subset, same status set).
//!
//! The group is config-gated (`AppConfig::api.admin`, default false): while
//! disabled every admin route answers `405 Method Not Allowed` with an empty
//! `Allow`, without touching the backend — declared for the bulk delete by
//! `responses/405.yaml`, and for the rest by the cross-cutting SHOULD in
//! `docs/overview/Requests_and_responses.md` §"HTTP Methods".

use axum::response::Response;
use http::StatusCode;

use openehr_its::rest::decode::query_component_octets;
use openehr_its::rest::generated::admin::AdminEhrDeleteParams;
use openehr_its::rest::runtime::ApiError;

use ferroehr::ids::EhrId;

use crate::api::RequestParts;
use crate::overview::error::RestError;
use crate::overview::version_id::parse_ehr_id;

use crate::negotiate;
use crate::state::AppState;

/// The `admin_ehr_delete` operation.
pub(crate) async fn ehr_delete(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let p = parts.decode(
        AdminEhrDeleteParams::from_request,
        AdminEhrDeleteParams::PARAMS,
    )?;
    // Physical EHR delete → 204 No Content; unknown EHR → 404
    // (the service maps `ehr_id_does_not_exist` to NotFound).
    let in_doubt_since = state
        .backend()
        .admin_ehr_delete(parse_ehr_id(&p.ehr_id)?)
        .await?;
    let mut resp = negotiate::body::empty(StatusCode::NO_CONTENT);
    negotiate::notices::set_erasure_notices(&mut resp, in_doubt_since);
    Ok(resp)
}

/// The `admin_ehr_delete_all` operation.
pub(crate) async fn ehr_delete_all(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let q = parts.query.as_deref();
    // The generated `AdminEhrDeleteAllParams.ehr_id: Option<String>`
    // under-models the RFC 6570 `{?ehr_id*}` list, so the full list is
    // read from the raw query.
    let ids = ehr_id_list(q)?;
    state.backend().admin_ehr_delete_all(ids.as_deref()).await?;
    // The only declared success responses are a bodyless `204` (sync)
    // and `202` (async); this server is synchronous.
    Ok(negotiate::body::empty(StatusCode::NO_CONTENT))
}

/// The ADMIN group's config gate, shared by every handler mounted under
/// `/admin/`.
///
/// `Some(refusal)` while `AppConfig::api.admin` is off, `None` when the
/// group serves. One decision in one place, so no route under `/admin/` can
/// drift out of the gate.
///
/// The `405` comes from a matched handler, so axum's allow-header machinery
/// never runs and the `Allow` RFC 9110 §15.5.6 mandates is stated as the
/// empty field value: §10.2.1's case for a resource "temporarily disabled by
/// configuration".
pub(super) fn admin_group_gate(state: &AppState) -> Option<Response> {
    (!state.config().api.admin).then(|| {
        crate::overview::error::method_not_allowed_response(
            "",
            "the admin API is disabled on this server",
        )
    })
}

/// The EHRs a bulk delete names, `None` when its query string is absent or
/// empty, which alone means all of them (`parameters/query/ehr_id_Admin.yaml`:
/// "An optional parameter to perform the operation on a subset of EHRs").
///
/// The repeated and the comma-separated forms both give the full list. A value
/// is split on its literal commas (the RFC 6570 §3.2.8 list delimiter) before
/// each item is percent-decoded (RFC 3986 §2.1).
///
/// # Errors
/// [`ApiError::BadRequest`] for a list with a blank item, for a parameter of
/// another name, and for an id that is no UUID: a list that does not read must
/// never delete what it does not name.
fn ehr_id_list(query: Option<&str>) -> Result<Option<Vec<EhrId>>, RestError> {
    let Some(query) = query.filter(|query| !query.is_empty()) else {
        return Ok(None);
    };
    let mut ids = Vec::new();
    for pair in query.split('&') {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        if query_component_octets(name) != b"ehr_id" {
            return Err(refused(
                "the query string holds something other than `ehr_id`, the one parameter of \
                 this operation",
            ));
        }
        for item in value.split(',') {
            let item = String::from_utf8(query_component_octets(item)).map_err(|_not_text| {
                refused("the query parameter `ehr_id` is not percent-encoded UTF-8")
            })?;
            let item = item.trim();
            if item.is_empty() {
                return Err(refused(
                    "the query parameter `ehr_id` names no EHR; leave it out to delete all",
                ));
            }
            ids.push(parse_ehr_id(item)?);
        }
    }
    Ok(Some(ids))
}

/// The refusal of a bulk delete whose list does not read.
fn refused(why: &str) -> RestError {
    ApiError::BadRequest(format!("{why}: nothing is deleted")).into()
}

#[cfg(test)]
mod tests {
    use super::ehr_id_list;
    use ferroehr::ids::EhrId;

    const A: &str = "7d44b88c-4199-4bad-97dc-d78268e01398";
    const B: &str = "297c3e91-7c17-4497-85dd-01e05aaae44e";

    fn id(text: &str) -> EhrId {
        EhrId(text.parse().expect("a UUID"))
    }

    /// Only an absent parameter means all EHRs.
    #[test]
    fn all_is_an_absent_parameter() {
        for query in [None, Some("")] {
            assert_eq!(ehr_id_list(query).expect("no list"), None, "{query:?}");
        }
    }

    /// The repeated, the comma-separated and the percent-encoded forms.
    #[test]
    fn a_list_gives_the_ids_it_names() {
        for (query, want) in [
            (format!("ehr_id={A}"), vec![id(A)]),
            (format!("%65hr_id={A}"), vec![id(A)]),
            (format!("ehr_id={A},{B}"), vec![id(A), id(B)]),
            (format!("ehr_id={A},%20{B}%20"), vec![id(A), id(B)]),
            (format!("ehr_id={A}&ehr_id={B}"), vec![id(A), id(B)]),
            (format!("ehr_id={}", A.replace('-', "%2D")), vec![id(A)]),
        ] {
            assert_eq!(
                ehr_id_list(Some(&query)).expect(&query),
                Some(want),
                "{query}"
            );
        }
    }

    /// A list that does not read is refused, whatever stands beside it.
    #[test]
    fn a_list_that_does_not_read_is_refused() {
        for query in [
            "ehr_id".to_owned(),
            "ehr_id=".to_owned(),
            "ehr_id=%20".to_owned(),
            "ehr_id=,".to_owned(),
            format!("ehr_id={A},"),
            format!("ehr_id={A}&ehr_id="),
            format!("ehr_id={A}&"),
            "&".to_owned(),
            "=".to_owned(),
            format!("={A}"),
            "ehr_id=not-a-uuid".to_owned(),
            format!("ehr_id={A}%FF"),
            format!("ehr_ids={A}"),
            format!("EHR_ID={A}"),
            format!("ehrId={A}"),
            format!("$ehr_id={A}"),
            format!("ehr_id={A}&other=x"),
            format!("ehr_id%3D{A}"),
        ] {
            assert!(ehr_id_list(Some(&query)).is_err(), "{query}");
        }
    }
}

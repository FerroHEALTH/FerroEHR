// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! End-to-end HTTP tests for the ADMIN API group (physical EHR delete): the
//! config gate (`AppConfig::api.admin`) and the `204`/`404` wire outcomes —
//! driven through the assembled router over a **real** `AdminService` on a real
//! `PostgreSQL`. Per the vendored Admin OAS (`operations/admin_ehr_delete_all.yaml`)
//! the bulk delete declares only bodyless successes (`202`/`204`), and an absent
//! `ehr_id` list means "delete ALL EHRs" (`parameters/query/ehr_id_Admin.yaml`).
//!
//! Spec grounding: ITS-REST `operations/admin_ehr_delete.yaml` and the CNF Robot
//! prior art (`CNF/tests/platform/robot/I_ADMIN_SERVICE/001-EHR.robot`:
//! `DELETE /admin/ehr/{ehr_id}` → `204`).
use axum::Router;
use http::{StatusCode, header};

use crate::common;
use crate::common::BASE;

/// A syntactically valid EHR id that is never created — the "unknown" probe.
const OTHER: &str = "11111111-2222-3333-4444-555555555555";

/// The `Allow` field value of a `405`, which RFC 9110 §15.5.6 makes mandatory:
/// "The origin server MUST generate an Allow header field in a 405 response
/// containing a list of the target resource's currently supported methods."
/// Fails loudly when the header is absent — an empty VALUE is legal, an absent
/// header is not.
fn allow_of(headers: &header::HeaderMap) -> &str {
    headers
        .get(header::ALLOW)
        .expect("a 405 MUST carry an Allow header (RFC 9110 §15.5.6)")
        .to_str()
        .expect("Allow is ASCII")
}

/// Whether an EHR still exists (`GET /ehr/{id}` → 200 vs 404).
async fn ehr_exists(app: &Router, id: &str) -> bool {
    match common::send_status(app, common::get(&format!("{BASE}/ehr/{id}"))).await {
        StatusCode::OK => true,
        StatusCode::NOT_FOUND => false,
        other => panic!("unexpected GET /ehr status {other}"),
    }
}

#[tokio::test]
async fn disabled_admin_is_405_and_never_deletes() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    // Create a real EHR, then attempt the (disabled) admin delete.
    let id = common::create_ehr(&app).await;
    let (status, headers, _) =
        common::send(&app, common::delete(&format!("{BASE}/admin/ehr/{id}"))).await;
    // The gate answers 405 Method Not Allowed — the status the OAS itself
    // declares for a disabled admin operation
    // (`admin_ehr_delete_all.yaml` + `responses/405.yaml`).
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    // This 405 comes from a MATCHED handler, so axum's allow-header machinery
    // never runs and the handler must supply `Allow` itself. The value is the
    // EMPTY field value RFC 9110 §10.2.1 defines for exactly this situation:
    // "An empty Allow field value indicates that the resource allows no
    // methods, which might occur in a 405 response if the resource has been
    // temporarily disabled by configuration."
    assert_eq!(allow_of(&headers), "");
    // RE-TARGET (was a call-counter assertion): the backend was never reached,
    // proven by the EHR still existing.
    assert!(ehr_exists(&app, &id).await, "the EHR must not be deleted");
}

#[tokio::test]
async fn enabled_delete_is_204() {
    let (_pg, app) = common::app(common::api_config(true)).await;
    let id = common::create_ehr(&app).await;
    let (status, body) =
        common::send_body(&app, common::delete(&format!("{BASE}/admin/ehr/{id}"))).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(body.is_empty(), "204 carries no body, got {body:?}");
    // RE-TARGET (was `calls == 1`): the delete took effect — the EHR is gone.
    assert!(!ehr_exists(&app, &id).await, "the EHR must be deleted");
}

#[tokio::test]
async fn enabled_delete_unknown_maps_to_404() {
    let (_pg, app) = common::app(common::api_config(true)).await;
    // The backend's NotFound (ehr_id_does_not_exist) surfaces as HTTP 404.
    let (status, _) =
        common::send_body(&app, common::delete(&format!("{BASE}/admin/ehr/{OTHER}"))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// A malformed EHR id is refused `400` before any deletion runs.
#[tokio::test]
async fn enabled_delete_malformed_id_is_400() {
    let (_pg, app) = common::app(common::api_config(true)).await;
    let (status, body) = common::send_body(
        &app,
        common::delete(&format!("{BASE}/admin/ehr/not-a-uuid")),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.contains("invalid EHR id: not-a-uuid"), "{body}");
}

/// One malformed id in the bulk list refuses the whole request `400`, and
/// the well-formed EHR beside it is not deleted.
#[tokio::test]
async fn enabled_delete_all_with_a_malformed_id_is_400_and_deletes_nothing() {
    let (_pg, app) = common::app(common::api_config(true)).await;
    let kept = common::create_ehr(&app).await;
    let (status, body) = common::send_body(
        &app,
        common::delete(&format!("{BASE}/admin/ehr/all?ehr_id={kept},not-a-uuid")),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.contains("invalid EHR id: not-a-uuid"), "{body}");
    assert!(ehr_exists(&app, &kept).await, "the listed EHR must survive");
}

/// Only an absent `ehr_id` means every EHR (`parameters/query/ehr_id_Admin.yaml`):
/// a list that is blank, that does not read or that goes by another name is
/// refused `400`, and each EHR of the store still stands.
#[tokio::test]
async fn enabled_delete_all_with_a_list_that_does_not_read_deletes_nothing() {
    let (_pg, app) = common::app(common::api_config(true)).await;
    let a = common::create_ehr(&app).await;
    let b = common::create_ehr(&app).await;
    for query in [
        "ehr_id".to_owned(),
        "ehr_id=".to_owned(),
        "ehr_id=%20".to_owned(),
        "ehr_id=,".to_owned(),
        "%65hr_id=".to_owned(),
        "&".to_owned(),
        format!("ehr_id={a},"),
        format!("ehr_id={a}&ehr_id="),
        format!("ehr_id={a}%FF"),
        format!("ehr_ids={a}"),
        format!("EHR_ID={a}"),
        format!("$ehr_id={a}"),
        format!("ehr_id={a}&other=x"),
    ] {
        let (status, body) = common::send_body(
            &app,
            common::delete(&format!("{BASE}/admin/ehr/all?{query}")),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}: {body}");
        assert!(ehr_exists(&app, &a).await, "{query}: the first EHR stands");
        assert!(ehr_exists(&app, &b).await, "{query}: the second EHR stands");
    }
}

/// A percent-encoded name is the same name (RFC 3986 §2.1): the EHR it lists
/// goes, and the other one stands.
#[tokio::test]
async fn enabled_delete_all_reads_a_percent_encoded_name() {
    let (_pg, app) = common::app(common::api_config(true)).await;
    let named = common::create_ehr(&app).await;
    let other = common::create_ehr(&app).await;
    let (status, body) = common::send_body(
        &app,
        common::delete(&format!("{BASE}/admin/ehr/all?%65hr_id={named}")),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert!(!ehr_exists(&app, &named).await, "the listed EHR is gone");
    assert!(ehr_exists(&app, &other).await, "the other one stands");
}

#[tokio::test]
async fn enabled_delete_all_is_204_bodyless() {
    // `admin_ehr_delete_all.yaml:18-26`: the only declared success responses are
    // `202` (async) and `204 No Content` (sync) — both bodyless.
    let (_pg, app) = common::app(common::api_config(true)).await;
    let a = common::create_ehr(&app).await;
    let b = common::create_ehr(&app).await;
    let (status, body) = common::send_body(
        &app,
        common::delete(&format!("{BASE}/admin/ehr/all?ehr_id={a},{b}")),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(body.is_empty(), "204 carries no body, got {body:?}");
    // RE-TARGET (was `calls == 1`): both listed EHRs are gone.
    assert!(!ehr_exists(&app, &a).await, "a deleted");
    assert!(!ehr_exists(&app, &b).await, "b deleted");
}

#[tokio::test]
async fn enabled_delete_all_repeated_param_reaches_backend_with_both_ids() {
    // The repeated `?ehr_id=` form is read from the raw query, so both EHRs
    // being deleted proves the RFC 6570 `{?ehr_id*}` list reached the backend.
    let (_pg, app) = common::app(common::api_config(true)).await;
    let a = common::create_ehr(&app).await;
    let b = common::create_ehr(&app).await;
    let (status, body) = common::send_body(
        &app,
        common::delete(&format!("{BASE}/admin/ehr/all?ehr_id={a}&ehr_id={b}")),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(body.is_empty(), "204 carries no body, got {body:?}");
    assert!(!ehr_exists(&app, &a).await, "first repeated ehr_id deleted");
    assert!(
        !ehr_exists(&app, &b).await,
        "second repeated ehr_id deleted"
    );
}

#[tokio::test]
async fn enabled_delete_all_missing_list_deletes_all() {
    // `parameters/query/ehr_id_Admin.yaml`: `ehr_id` is "an optional parameter
    // to perform the operation on a subset of EHRs" — an absent list means
    // "delete ALL EHRs" (`admin_ehr_delete_all.yaml:5`).
    let (_pg, app) = common::app(common::api_config(true)).await;
    let a = common::create_ehr(&app).await;
    let b = common::create_ehr(&app).await;
    let (status, body) =
        common::send_body(&app, common::delete(&format!("{BASE}/admin/ehr/all"))).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(body.is_empty(), "204 carries no body, got {body:?}");
    // RE-TARGET (was `calls == 1`): the all-EHRs request removed every EHR.
    assert!(!ehr_exists(&app, &a).await, "all EHRs deleted (a)");
    assert!(!ehr_exists(&app, &b).await, "all EHRs deleted (b)");
}

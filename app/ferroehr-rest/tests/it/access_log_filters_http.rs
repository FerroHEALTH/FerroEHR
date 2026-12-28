// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An access log selected by its coded values (#5687): an AQL query compares a
//! term's `defining_code`, an HL7 code and an `openehr_access` code alike, on
//! `action`, `outcome` and the accessor's kind, and pages its selection. Over the
//! assembled router, the audit drain and the local store on a real `PostgreSQL`
//! 18. No openEHR spec governs AQL over the access log: our own design.

use axum::Router;
use http::StatusCode;
use serde_json::{Value, json};

use crate::access_log_reads_http::{
    Fixture, entries, fixture, get, log_of, root, stored, token_with_role,
};
use crate::common::{self, BASE};

/// The entries of `ehr`'s log `condition` selects, read by the administrator.
async fn page(app: &Router, ehr: &str, condition: &str) -> Vec<Value> {
    window(app, ehr, condition, "").await
}

/// [`page`] under the ITS-REST paging parameters `paging`.
async fn window(app: &Router, ehr: &str, condition: &str, paging: &str) -> Vec<Value> {
    let uri = format!("{}{paging}", log_of(ehr, Some(condition)));
    let (status, page) = get(app, &uri, &root()).await;
    assert_eq!(status, StatusCode::OK, "{condition}: {page}");
    entries(&page).into_iter().cloned().collect()
}

/// The condition that the coded value at `path` of an entry is `code` of
/// `terminology`.
fn coded(path: &str, terminology: &str, code: &str) -> String {
    format!(
        "l/{path}/defining_code/terminology_id/value = '{terminology}' \
         AND l/{path}/defining_code/code_string = '{code}'"
    )
}

/// The `(terminology id, code)` of the coded value at `path` of `entry`.
fn code_at<'a>(entry: &'a Value, path: &[&str]) -> (&'a str, &'a str) {
    let coded = path.iter().fold(entry, |value, step| &value[step]);
    let code = &coded["defining_code"];
    (
        code["terminology_id"]["value"].as_str().unwrap_or_default(),
        code["code_string"].as_str().unwrap_or_default(),
    )
}

/// Runs an AQL query scoped to `ehr` as the administrator, so its log holds
/// a `query` action.
async fn query(fx: &Fixture) {
    let (status, body) = common::send_body(
        &fx.app,
        common::req("POST", format!("{BASE}/query/aql"))
            .auth(root())
            .header("openehr-ehr-id", fx.ehr.as_str())
            .json(
                json!({ "q": "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c" }).to_string(),
            )
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    stored(&fx.pool, 1, |entry| {
        entry["ehr_id"]["value"] == json!(fx.ehr)
            && code_at(entry, &["action"]) == ("openehr_access", "query")
    })
    .await;
}

/// `action` selects an HL7 `HL7_AuditEventAction` code and an `openehr_access`
/// code by their coded content, and a code no entry carries selects none.
#[tokio::test]
async fn the_action_filter_selects_by_the_coded_term() {
    let fx = fixture().await;
    query(&fx).await;

    let read = page(
        &fx.app,
        &fx.ehr,
        &coded("action", "HL7_AuditEventAction", "R"),
    )
    .await;
    assert!(!read.is_empty(), "the administrator's read is selected");
    assert!(
        read.iter()
            .all(|entry| code_at(entry, &["action"]) == ("HL7_AuditEventAction", "R")),
        "{read:#?}"
    );

    let queried = page(
        &fx.app,
        &fx.ehr,
        &coded("action", "openehr_access", "query"),
    )
    .await;
    assert!(!queried.is_empty(), "the query is selected");
    assert!(
        queried
            .iter()
            .all(|entry| code_at(entry, &["action"]) == ("openehr_access", "query")),
        "{queried:#?}"
    );

    let deleted = page(
        &fx.app,
        &fx.ehr,
        &coded("action", "HL7_AuditEventAction", "D"),
    )
    .await;
    assert!(deleted.is_empty(), "no entry deleted: {deleted:#?}");
}

/// `outcome` selects a granted and a refused access, and an outcome no entry
/// carries selects none.
#[tokio::test]
async fn the_outcome_filter_selects_by_the_coded_term() {
    let fx = fixture().await;
    let dr = common::basic_credential("dr");
    let (status, body) = get(&fx.app, &log_of(&fx.ehr, None), &dr).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    stored(&fx.pool, 1, |entry| {
        entry["ehr_id"]["value"] == json!(fx.ehr)
            && code_at(entry, &["outcome", "result"]) == ("openehr_access", "refused")
    })
    .await;

    for code in ["granted", "refused"] {
        let outcome = coded("outcome/result", "openehr_access", code);
        let selected = page(&fx.app, &fx.ehr, &outcome).await;
        assert!(!selected.is_empty(), "{code}");
        assert!(
            selected
                .iter()
                .all(|entry| code_at(entry, &["outcome", "result"]) == ("openehr_access", code)),
            "{code}: {selected:#?}"
        );
    }
    let failed = page(
        &fx.app,
        &fx.ehr,
        &coded("outcome/result", "openehr_access", "failed"),
    )
    .await;
    assert!(failed.is_empty(), "no access failed: {failed:#?}");
}

/// The accessor's kind selects the HL7 `HL7_SecurityRoleType` code of the
/// subject of care, whose own reads of their log a condition leaves out,
/// and an `openehr_access` kind; a kind no entry carries selects none.
#[tokio::test]
async fn the_accessor_kind_filter_selects_by_the_coded_term() {
    let fx = fixture().await;
    let patient = token_with_role(None, &fx.ehr);
    let (status, body) = get(&fx.app, &log_of(&fx.ehr, None), &patient).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    stored(&fx.pool, 1, |entry| {
        entry["ehr_id"]["value"] == json!(fx.ehr)
            && code_at(entry, &["accessor", "kind"]) == ("HL7_SecurityRoleType", "datasubject")
    })
    .await;

    let subject = coded("accessor/kind", "HL7_SecurityRoleType", "datasubject");
    let others = format!("{subject} AND NOT l/items/rm_type = 'ACCESS_LOG_RECORD'");
    let hidden = page(&fx.app, &fx.ehr, &others).await;
    assert!(
        hidden.is_empty(),
        "the subject's own log reads: {hidden:#?}"
    );
    let shown = page(&fx.app, &fx.ehr, &subject).await;
    assert!(!shown.is_empty(), "the subject's read is selected");
    assert!(
        shown
            .iter()
            .all(|entry| code_at(entry, &["accessor", "kind"])
                == ("HL7_SecurityRoleType", "datasubject")),
        "{shown:#?}"
    );

    let person = page(
        &fx.app,
        &fx.ehr,
        &coded("accessor/kind", "openehr_access", "person"),
    )
    .await;
    assert!(!person.is_empty(), "the administrator is a person");
    assert!(
        person
            .iter()
            .all(|entry| code_at(entry, &["accessor", "kind"]) == ("openehr_access", "person")),
        "{person:#?}"
    );
    let system = page(
        &fx.app,
        &fx.ehr,
        &coded("accessor/kind", "openehr_access", "system"),
    )
    .await;
    assert!(system.is_empty(), "no system accessed: {system:#?}");
}

/// A coded filter pages: the pages under it partition the entries it
/// selects, newest first, and leave out the entries it does not select.
#[tokio::test]
async fn a_coded_filter_pages() {
    let fx = fixture().await;
    for _ in 0..3 {
        let (status, body) = get(&fx.app, &format!("{BASE}/ehr/{}", fx.ehr), &root()).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    stored(&fx.pool, 4, |entry| {
        entry["ehr_id"]["value"] == json!(fx.ehr)
            && code_at(entry, &["action"]) == ("HL7_AuditEventAction", "R")
    })
    .await;
    query(&fx).await;
    let until = jiff::Timestamp::now();
    let read = coded("action", "HL7_AuditEventAction", "R");
    let bounded = format!("l/time_recorded/value <= '{until}' AND {read}");

    let every = page(&fx.app, &fx.ehr, &bounded).await;
    assert!(every.len() >= 4, "{every:#?}");
    assert!(
        every
            .iter()
            .all(|entry| code_at(entry, &["action"]) == ("HL7_AuditEventAction", "R")),
        "the query is left out: {every:#?}"
    );
    let first = window(&fx.app, &fx.ehr, &bounded, "&fetch=2").await;
    let rest = window(&fx.app, &fx.ehr, &bounded, "&offset=2&fetch=1000").await;
    assert_eq!(first.len(), 2, "{first:#?}");
    let paged: Vec<&Value> = first
        .iter()
        .chain(&rest)
        .map(|entry| &entry["uid"])
        .collect();
    let whole: Vec<&Value> = every.iter().map(|entry| &entry["uid"]).collect();
    assert_eq!(paged, whole, "the pages partition the selection in order");
}

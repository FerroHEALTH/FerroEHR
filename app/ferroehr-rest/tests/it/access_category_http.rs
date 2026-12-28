// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a category of data covers (#8158), over the assembled router: the
//! write of an `EHR_ACCESS` names the directives that cover nothing.
//!
//! A person restricts the access of professionals to "all or parts" of their
//! data (Regulation (EU) 2025/327, EHDS, Art. 8, `docs/law/eu/ehds/text.html`).
//! The cases hold the answer to what the access evaluator then refuses, over
//! the shipped map and over a deployment's own. No openEHR spec governs it: our
//! own design.

use axum::Router;
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::access_restriction_http::{app_mapped, commit, ehr, send};
use crate::common;
use crate::common::{BASE, EXT};

/// The code system of the priority categories of EHDS Art. 14(1).
const PRIORITY: &str = ehds_logging::category::PRIORITY_SYSTEM;
/// The category the shipped map puts the fixture's template in.
const SUMMARIES: &str = "Patient-Summaries";
/// A category the shipped map puts nothing of the fixture in.
const REPORTS: &str = "Laboratory-Reports";

/// The app of the restriction cases, whose service knows the administrator's role,
/// as a server does: the settings are the administrator's to read.
async fn app() -> (testkit::TestDb, PgPool, Router) {
    let mapping = crate::party_binding_http::mapping().with_admin_role("ADMIN");
    app_mapped(mapping).await
}

/// An `ACCESS_DATA_SCOPE` naming the priority category `code`.
pub(crate) fn category(code: &str) -> Value {
    json!({ "categories": [{ "_type": "DV_CODED_TEXT", "value": code,
        "defining_code": { "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": PRIORITY },
            "code_string": code } }] })
}

/// How many compositions of `ehr` a query serves the clinician.
async fn served(app: &Router, ehr: &str) -> usize {
    let q = urlencoding::encode("SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c");
    let uri = format!("{BASE}/query/aql?q={q}&ehr_id={ehr}");
    let (status, body) = send(app, "GET", &uri, "clinician", None, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str::<Value>(&body).expect("a RESULT_SET")["rows"]
        .as_array()
        .map_or(0, Vec::len)
}

/// Writes, as the controller, a restriction on each of `codes` to `ehr`, one
/// directive each, and returns the headers of the answer.
async fn restrict(app: &Router, ehr: &str, codes: &[&str]) -> HeaderMap {
    let uri = format!("{EXT}/ehr/{ehr}/ehr_access");
    let root = common::basic_credential("root");
    let read = common::req("GET", &uri)
        .auth(&root)
        .accept("application/json");
    let (status, _, body) = common::send(app, read.build()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut access: Value = serde_json::from_str(&body).expect("an EHR_ACCESS");
    let current = access["uid"]["value"].as_str().expect("a uid").to_owned();
    if let Some(members) = access.as_object_mut() {
        members.remove("uid");
    }
    let directives: Vec<Value> = codes
        .iter()
        .map(|code| {
            let mut directive = common::access_directive("restriction", &[]);
            directive["data"] = json!([category(code)]);
            directive
        })
        .collect();
    access["settings"] = common::directive_settings(&directives);
    let set = crate::ehr_access_write_http::contribution_of(
        &access,
        &current,
        &crate::ehr_access_gate::committer("root"),
    );
    let write = common::req("POST", format!("{BASE}/ehr/{ehr}/contribution"))
        .auth(&root)
        .json(set.to_string());
    let (status, headers, body) = common::send(app, write.build()).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    headers
}

/// Puts the root archetype of the fixture's compositions in `code`, by a map
/// of the deployment's own.
async fn declare(app: &Router, code: &str) {
    let write = common::req("PUT", format!("{EXT}/admin/registers/audit-categories"))
        .auth(common::basic_credential("root"))
        .if_match("\"0\"")
        .json(
            json!({ "archetypes": { "openEHR-EHR-COMPOSITION.health_summary.v1": [code] } })
                .to_string(),
        );
    let (status, body) = common::send_body(app, write.build()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// Over the shipped map: a restriction on a category refuses the compositions
/// of it, and the write names the directive that covers nothing.
#[tokio::test]
async fn a_directive_that_covers_nothing_is_named() {
    let (_db, _pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    commit(&app, &ehr).await;
    commit(&app, &ehr).await;
    assert_eq!(served(&app, &ehr).await, 2);

    let headers = restrict(&app, &ehr, &[REPORTS]).await;
    assert_eq!(
        headers.get("covers-nothing").and_then(|v| v.to_str().ok()),
        Some("directives[0]"),
        "the write says that it hides nothing"
    );
    assert_eq!(served(&app, &ehr).await, 2, "and it hides nothing");

    let headers = restrict(&app, &ehr, &[SUMMARIES]).await;
    assert!(headers.get("covers-nothing").is_none(), "{headers:?}");
    assert_eq!(served(&app, &ehr).await, 0, "the restriction refuses both");
}

/// Over a map of the deployment's own, which replaces the shipped one whole:
/// the answer of the write and the refusal follow it, by the root archetype of a
/// template the map does not name.
#[tokio::test]
async fn the_answer_follows_the_deployments_own_map() {
    let (_db, _pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    commit(&app, &ehr).await;
    declare(&app, REPORTS).await;
    let headers = restrict(&app, &ehr, &[SUMMARIES, REPORTS]).await;
    assert_eq!(
        headers.get("covers-nothing").and_then(|v| v.to_str().ok()),
        Some("directives[0]"),
        "the map puts the composition in the second category alone"
    );
    assert_eq!(served(&app, &ehr).await, 0, "the restriction refuses it");
}

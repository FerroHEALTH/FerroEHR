// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The query builder over a `wiremock` CDR: the templates are
//! `GET /definition/template/adl1.4`, a template's data points come from the
//! Web Template of its operational template (`application/xml`, the CKM vital
//! signs of the corpus), a run posts the written AQL to `POST /query/aql`
//! (ITS-REST 1.1.0 Definition and Query APIs), and the AQL each shape writes
//! is AQL the CDR's own parser reads.

use std::collections::BTreeMap;

use laravel::testing::MakesHttpRequests as _;
use serde::Serialize;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::compose::vital_signs;
use crate::support::{SESSION_COOKIE, Viewer, fixture};

/// The invented template.
const TEMPLATE: &str = "Example vital signs.v1";

/// The path of its operational template, the space percent-encoded.
const OPERATIONAL: &str =
    "/ferroehr/rest/openehr/v1/definition/template/adl1.4/Example%20vital%20signs.v1";

/// The AQL the builder writes for each shape (`resources/js/lib/build.test.ts`).
const WRITTEN: [&str; 4] = [
    "SELECT\n  c/context/start_time/value AS time,\n  \
     o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude AS systolic,\n  \
     o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude_status AS systolic_bound,\n  \
     c/uid/value AS uid\nFROM EHR e CONTAINS COMPOSITION c[openEHR-EHR-COMPOSITION.encounter.v1]\n  \
     CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v2]\n\
     WHERE c/archetype_details/template_id/value = $template\n  \
     AND o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude >= $v1\n\
     ORDER BY c/context/start_time/value DESC\nLIMIT 100",
    "SELECT\n  COUNT(c/uid/value) AS n\n\
     FROM EHR e CONTAINS COMPOSITION c[openEHR-EHR-COMPOSITION.encounter.v1]\n  \
     CONTAINS (OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v2] AND \
     OBSERVATION o2[openEHR-EHR-OBSERVATION.body_weight.v2])\n\
     WHERE c/archetype_details/template_id/value = $template\n  \
     AND (o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude > $v1 OR \
     (o2/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/magnitude > $v2 AND \
     o2/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/units = $v2_unit))",
    "SELECT\n  DISTINCT e/ehr_id/value AS ehr_id\n\
     FROM EHR e CONTAINS COMPOSITION c[openEHR-EHR-COMPOSITION.encounter.v1]\n\
     WHERE c/archetype_details/template_id/value = $template",
    "SELECT\n  COUNT(c/uid/value) AS n\n\
     FROM EHR e CONTAINS COMPOSITION c[openEHR-EHR-COMPOSITION.encounter.v1]\n  \
     CONTAINS (OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v2] AND \
     OBSERVATION o2[openEHR-EHR-OBSERVATION.body_weight.v2])\n\
     WHERE c/archetype_details/template_id/value = $template\n  \
     AND (o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude >= $v1 AND \
     (o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude < $v2 OR \
     o2/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/magnitude > $v3))",
];

/// A run as the builder posts it.
#[derive(Serialize)]
struct Run<'a> {
    template: &'a str,
    aql: &'a str,
    parameters: BTreeMap<&'a str, &'a str>,
    page: u32,
}

/// Mounts the template list and the operational template.
async fn serve_templates(viewer: &Viewer) {
    Mock::given(method("GET"))
        .and(path("/ferroehr/rest/openehr/v1/definition/template/adl1.4"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("templates-adl1.4.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("GET"))
        .and(path(OPERATIONAL))
        .and(header("accept", "application/xml"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(vital_signs(), "application/xml"))
        .mount(&viewer.cdr)
        .await;
}

#[tokio::test]
async fn the_builder_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/queries/build")
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_builder_lists_the_templates_and_reads_no_web_template_before_one_is_picked() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_templates(&viewer).await;
    Mock::given(method("GET"))
        .and(path(OPERATIONAL))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/queries/build")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Queries/Build")
        .equals("templates.state", "read")
        .equals("templates.value.0.id", "Example laboratory report.v2")
        .equals("built", serde_json::Value::Null);
}

#[tokio::test]
async fn a_picked_template_offers_its_data_points_under_their_roots() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_templates(&viewer).await;
    let page = viewer
        .app
        .get("/queries/build?template=Example%20vital%20signs.v1")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("template", TEMPLATE)
        .equals("built.state", "read")
        .equals(
            "built.value.composition",
            "openEHR-EHR-COMPOSITION.encounter.v1",
        )
        .has_count("built.value.points", 9)
        .equals("built.value.points.0.id", "temperature")
        .equals("built.value.points.1.id", "systolic")
        .equals("built.value.points.5.units.1", "g")
        .equals("built.value.points.8.rmType", "DV_CODED_TEXT");
}

#[tokio::test]
async fn a_template_the_cdr_does_not_hold_is_drawn_as_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(
            "/ferroehr/rest/openehr/v1/definition/template/adl1.4/absent",
        ))
        .respond_with(ResponseTemplate::new(404))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/queries/build?template=absent")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("built.state", "failed")
        .equals("built.failure.status", 404);
}

#[tokio::test]
async fn a_template_list_the_cdr_refuses_is_drawn_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/queries/build")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("templates.state", "failed")
        .equals("templates.failure.kind", "forbidden");
}

#[tokio::test]
async fn the_aql_each_shape_writes_is_aql_the_cdr_reads() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    for aql in WRITTEN {
        let answer = viewer
            .app
            .post("/queries/aql/check")
            .json(BTreeMap::from([("aql", aql)]))
            .cookie(SESSION_COOKIE, &session)
            .await;
        answer.assert_ok();
        answer.assert_json_path("diagnostics", serde_json::json!([]));
    }
}

#[tokio::test]
async fn a_run_posts_the_written_aql_and_keeps_the_template() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_templates(&viewer).await;
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("stored-query-run.json").expect("a fixture"),
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .post("/queries/build")
        .json(Run {
            template: TEMPLATE,
            aql: WRITTEN[0],
            parameters: BTreeMap::from([("template", TEMPLATE), ("v1", "140")]),
            page: 0,
        })
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Queries/Build")
        .equals("template", TEMPLATE)
        .equals("built.state", "read")
        .equals("run.state", "read")
        .has_count("run.value.rows", 6);
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The cohort page over a `wiremock` CDR: a count without an age is an ad
//! hoc AQL count (`POST /query/aql`, ITS-REST 1.1.0 Query API), and a count
//! with one is the CDR's cohort query over its `age_band` predicate
//! (`POST {ext}/query/cohort`, the CDR's own extension).

use laravel::testing::{MakesHttpRequests as _, TestResponse};
use wiremock::matchers::{body_string_contains, method, path, path_regex};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer};

/// The ad hoc query path.
const AQL: &str = "/ferroehr/rest/openehr/v1/query/aql";

/// The cohort query path.
const COHORT: &str = "/ferroehr/rest/extensions/v1/query/cohort";

/// A problem criterion with its subtypes.
const PROBLEM: &str = r#"{"kind":"problem","code":"233604007","subtypes":true}"#;

/// A result set of one count.
fn counted(n: u64) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(
        format!(r#"{{"q":"","columns":[{{"name":"n","path":"n"}}],"rows":[[{n}]]}}"#),
        "application/json",
    )
}

/// A cohort result set the CDR withheld under its small-cell threshold.
fn withheld() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(
        r#"{"meta":{"cohort":{"size":3,"served_ehrs":0,"suppressed":true,"definition":"d"}},
            "q":"","columns":[{"name":"n","path":"n"}],"rows":[]}"#,
        "application/json",
    )
}

/// Posts the criteria `criteria`, a JSON array, as the page's form does.
async fn count(viewer: &Viewer, session: &str, criteria: &str) -> TestResponse {
    viewer
        .app
        .post("/queries/cohort")
        .header("referer", "http://localhost/queries/cohort")
        .header("content-type", "application/json")
        .header("accept", "application/json")
        .body(format!(r#"{{"criteria":{criteria}}}"#))
        .cookie(SESSION_COOKIE, session)
        .await
}

#[tokio::test]
async fn the_cohort_page_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/queries/cohort")
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_empty_page_counts_the_ehrs_the_cdr_holds_and_nothing_else() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(AQL))
        .respond_with(counted(1284))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/queries/cohort")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Queries/Cohort")
        .equals("total.state", "read")
        .equals("total.value", 1284)
        .has_count("steps", 0)
        .equals("aql", serde_json::Value::Null);
}

#[tokio::test]
async fn each_criterion_is_counted_and_a_small_count_is_fewer_than_ten() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(body_string_contains(r#""r2_unit":"mg/L""#))
        .respond_with(counted(4))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path(AQL))
        .respond_with(counted(142))
        .mount(&viewer.cdr)
        .await;
    let page = count(
        &viewer,
        &session,
        &format!(
            r#"[{PROBLEM},{{"kind":"result","analyte":"CRP","above":"100","unit":"mg/L","days":30}}]"#
        ),
    )
    .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Queries/Cohort")
        .has_count("steps", 2)
        .equals("steps.0.value.kind", "exactly")
        .equals("steps.0.value.n", 142)
        .equals("steps.1.value.kind", "fewerThan")
        .equals("steps.1.value.n", 10)
        .equals("criteria.1.kind", "result");
}

#[tokio::test]
async fn an_age_is_counted_through_the_cohort_query_and_a_withheld_count_says_so() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(AQL))
        .respond_with(counted(1284))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path(COHORT))
        .and(body_string_contains(
            r#""cohort":[{"name":"age_band","value":"65-150"}]"#,
        ))
        .respond_with(withheld())
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = count(&viewer, &session, r#"[{"kind":"age","years":65}]"#).await;
    page.assert_ok();
    page.assert_inertia()
        .equals("steps.0.value.kind", "withheld")
        .missing("steps.0.value.n");
}

/// The CDR runs no AQL over a cohort without an EHR and answers no row, which
/// counts nobody and is no failure.
#[tokio::test]
async fn an_age_nobody_has_counts_none() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(AQL))
        .respond_with(counted(1284))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path(COHORT))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r#"{"meta":{"cohort":{"size":0,"served_ehrs":0,"suppressed":false,"definition":"d"}},
                "q":"","rows":[]}"#,
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    let page = count(&viewer, &session, r#"[{"kind":"age","years":130}]"#).await;
    page.assert_ok();
    page.assert_inertia()
        .equals("steps.0.value.kind", "exactly")
        .equals("steps.0.value.n", 0);
}

/// Each step counts every age before it, so the second, lower age changes
/// no count.
#[tokio::test]
async fn a_second_lower_age_does_not_widen_the_cohort() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(AQL))
        .respond_with(counted(1284))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path(COHORT))
        .and(body_string_contains(
            r#""cohort":[{"name":"age_band","value":"65-150"}]"#,
        ))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r#"{"meta":{"cohort":{"size":90,"served_ehrs":84,"suppressed":false,"definition":"d"}},
                "q":"","columns":[{"name":"n","path":"n"}],"rows":[[84]]}"#,
            "application/json",
        ))
        .expect(2)
        .mount(&viewer.cdr)
        .await;
    let page = count(
        &viewer,
        &session,
        r#"[{"kind":"age","years":65},{"kind":"age","years":18}]"#,
    )
    .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("steps.0.value.n", 84)
        .equals("steps.1.value.n", 84);
}

#[tokio::test]
async fn a_cohort_query_the_deployment_does_not_offer_is_drawn_as_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(AQL))
        .respond_with(counted(1284))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path(COHORT))
        .respond_with(ResponseTemplate::new(404))
        .mount(&viewer.cdr)
        .await;
    let page = count(
        &viewer,
        &session,
        &format!(r#"[{PROBLEM},{{"kind":"age","years":65}}]"#),
    )
    .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("steps.0.state", "read")
        .equals("steps.1.state", "failed")
        .equals("steps.1.failure.status", 404);
}

#[tokio::test]
async fn a_criterion_out_of_its_range_is_refused_before_the_cdr_is_asked() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .respond_with(counted(1))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    for (criterion, field) in [
        (
            r#"{"kind":"problem","code":"2336' OR 1=1","subtypes":true}"#,
            "criteria.0.code",
        ),
        (
            r#"{"kind":"result","analyte":"CRP","above":" ","unit":"mg/L","days":30}"#,
            "criteria.0.above",
        ),
        (
            r#"{"kind":"result","analyte":"CRP","above":"100","unit":"mg/L","days":0}"#,
            "criteria.0.days",
        ),
        (r#"{"kind":"age","years":200}"#, "criteria.0.years"),
    ] {
        count(&viewer, &session, &format!("[{criterion}]"))
            .await
            .assert_invalid_messages(&[(field, "invalid")]);
    }
}

/// The value a result is above is typed and shown as the person's language
/// writes it, and the AQL keeps the point.
#[tokio::test]
async fn a_dutch_cohort_reads_and_shows_a_decimal_comma() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(body_string_contains(r#""r1_above":7.5"#))
        .respond_with(counted(42))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path(AQL))
        .respond_with(counted(1284))
        .mount(&viewer.cdr)
        .await;
    let post = async |above: &str| {
        viewer
            .app
            .post("/queries/cohort")
            .header("referer", "http://localhost/queries/cohort")
            .header("accept-language", "nl")
            .header("content-type", "application/json")
            .header("accept", "application/json")
            .body(format!(
                r#"{{"criteria":[{{"kind":"result","analyte":"CRP","above":"{above}","unit":"mg/L","days":30}}]}}"#
            ))
            .cookie(SESSION_COOKIE, &session)
            .await
    };
    let page = post("7,5").await;
    page.assert_ok();
    page.assert_inertia()
        .equals("criteria.0.above", "7,5")
        .equals("steps.0.value.n", 42);
    for above in ["7.5", "1.234,5", "lots"] {
        post(above)
            .await
            .assert_invalid_messages(&[("criteria.0.above", "decimal")]);
    }
}

#[tokio::test]
async fn no_criteria_and_too_many_are_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let nine = format!("[{}]", [PROBLEM; 9].join(","));
    for criteria in ["[]", nine.as_str()] {
        count(&viewer, &session, criteria)
            .await
            .assert_invalid_messages(&[("criteria", "count")]);
    }
}

#[tokio::test]
async fn a_problem_is_named_by_the_terminology_server_and_an_unknown_one_by_its_code() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(AQL))
        .respond_with(counted(142))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("GET"))
        .and(path_regex(
            "^/ferroehr/rest/extensions/v1/terminology/[^/]+/term/233604007$",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r#"{"terms":{"233604007":{"code":"233604007","text":"Pneumonia"}}}"#,
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = count(
        &viewer,
        &session,
        &format!(r#"[{PROBLEM},{{"kind":"problem","code":"100000009","subtypes":false}}]"#),
    )
    .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("names.233604007", "Pneumonia")
        .has_count("names", 1)
        .has("counted");
}

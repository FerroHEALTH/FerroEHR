// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The audit delivery page over a `wiremock` CDR: each sink, the parked
//! records and their retry.

use std::error::Error;

use laravel::testing::{MakesHttpRequests as _, TestResponse};
use wiremock::matchers::{body_json_string, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, fixture, role_refusal};

/// The view's route.
const DELIVERY: &str = "/ferroehr/rest/extensions/v1/admin/audit-delivery";

/// The page of a signed-in user whose CDR answers the view with `answer`.
async fn page(answer: impl wiremock::Respond + 'static) -> Result<TestResponse, Box<dyn Error>> {
    let viewer = Viewer::start().await?;
    let (session, _) = viewer.sign_in().await?;
    Mock::given(method("GET"))
        .and(path(DELIVERY))
        .respond_with(answer)
        .mount(&viewer.cdr)
        .await;
    Ok(viewer
        .app
        .get("/audit/delivery")
        .cookie(SESSION_COOKIE, &session)
        .await)
}

/// The answer to a retry the CDR answers with `status`.
async fn retried(status: u16) -> Result<TestResponse, Box<dyn Error>> {
    let viewer = Viewer::start().await?;
    let (session, _) = viewer.sign_in().await?;
    Mock::given(method("POST"))
        .and(path(format!("{DELIVERY}/retry")))
        .and(body_json_string(r#"{"all":true}"#))
        .respond_with(
            ResponseTemplate::new(status).set_body_raw(r#"{"retried":2}"#, "application/json"),
        )
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    Ok(viewer
        .app
        .post("/audit/delivery/retry")
        .header("referer", "http://localhost/audit/delivery")
        .cookie(SESSION_COOKIE, &session)
        .await)
}

#[tokio::test]
async fn the_delivery_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/audit/delivery")
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_page_shows_each_sink_and_the_parked_records() {
    let body = fixture("audit-delivery.json").expect("a fixture");
    let page = page(ResponseTemplate::new(200).set_body_raw(body, "application/json"))
        .await
        .expect("the user signs in");
    page.assert_ok();
    page.assert_inertia()
        .component("Audit/Delivery")
        .equals(
            "delivery.value.sinks.0.destination.host",
            "arr.acme.example",
        )
        .equals(
            "delivery.value.sinks.0.destination.certificateExpires",
            "2027-09-01T00:00:00Z",
        )
        .equals("delivery.value.sinks.0.deliveredToday", 1830)
        .equals("delivery.value.sinks.0.lastError.class", "timeout")
        .equals("delivery.value.localRetention", "P90D")
        .equals("delivery.value.parked.0.recordId", 47110)
        .equals("delivery.value.parked.1.retry", true);
}

#[tokio::test]
async fn a_view_that_needs_a_role_is_the_no_access_page_that_names_it() {
    let page = page(role_refusal("Beheerder", "[]"))
        .await
        .expect("the user signs in");
    page.assert_forbidden();
    page.assert_inertia()
        .component("Error")
        .equals("needed.role", "Beheerder");
}

#[tokio::test]
async fn a_cdr_without_its_audit_store_is_drawn_as_its_failure() {
    let page = page(ResponseTemplate::new(409))
        .await
        .expect("the user signs in");
    page.assert_ok();
    page.assert_inertia()
        .equals("delivery.state", "failed")
        .equals("delivery.failure.status", 409);
}

#[tokio::test]
async fn a_retry_asks_for_every_parked_record() {
    retried(200)
        .await
        .expect("the user signs in")
        .assert_redirect_to("/audit/delivery");
}

#[tokio::test]
async fn a_retry_the_cdr_refuses_comes_back_with_its_status() {
    retried(403)
        .await
        .expect("the user signs in")
        .assert_invalid_messages(&[("cdr", "forbidden:403")]);
}

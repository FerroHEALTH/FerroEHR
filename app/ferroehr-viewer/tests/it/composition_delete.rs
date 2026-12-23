// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A composition deleted over a `wiremock` CDR.
//!
//! The `DELETE` names the version the page showed and carries the reason in
//! `openehr-audit-details` (ITS-REST 1.1.0 EHR API), and each refusal comes
//! back to the dialog.

use laravel::testing::{MakesHttpRequests as _, TestResponse};
use wiremock::matchers::{header, headers, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The version the page shows.
const VERSION: &str = "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::2";

/// The deleted version the CDR commits after it.
const DELETED: &str = "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::3";

/// The CDR's path of [`VERSION`].
fn composition() -> String {
    format!("/ferroehr/rest/openehr/v1/ehr/{EHR}/composition/{VERSION}")
}

/// Posts the deletion of [`VERSION`] for `reason`.
async fn delete(viewer: &Viewer, session: &str, reason: &str) -> TestResponse {
    let page = format!("/patients/{EHR}/compositions/{VERSION}");
    viewer
        .app
        .delete(&page)
        .header("referer", format!("http://localhost{page}"))
        .form([("reason", reason)])
        .cookie(SESSION_COOKIE, session)
        .await
}

/// Mounts `answer` to the deletion of [`VERSION`], asked `times` times.
async fn answers(viewer: &Viewer, answer: ResponseTemplate, times: u64) {
    Mock::given(method("DELETE"))
        .and(path(composition()))
        .respond_with(answer)
        .expect(times)
        .mount(&viewer.cdr)
        .await;
}

#[tokio::test]
async fn a_deletion_names_the_version_and_the_reason_and_opens_the_deleted_version() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("DELETE"))
        .and(path(composition()))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        // NOTE: wiremock splits a header value at its commas, so the two pairs are matched apart.
        .and(headers(
            "openehr-audit-details",
            vec![
                "change_type.code_string=\"523\"",
                "description.value=\"Written in the wrong record\"",
            ],
        ))
        .respond_with(ResponseTemplate::new(204).insert_header("etag", format!("\"{DELETED}\"")))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    delete(&viewer, &session, " Written in the wrong record ")
        .await
        .assert_redirect_to(format!("/patients/{EHR}/compositions/{DELETED}"));
}

#[tokio::test]
async fn a_deletion_needs_a_reason_a_header_carries() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    answers(&viewer, ResponseTemplate::new(204), 0).await;
    let long = "a".repeat(501);
    for (reason, code) in [
        ("", "reason"),
        ("Verkeerde patiënt", "reasonText"),
        ("A \"quoted\" one", "reasonText"),
        (long.as_str(), "reasonLength"),
    ] {
        delete(&viewer, &session, reason)
            .await
            .assert_invalid_messages(&[("reason", code)]);
    }
}

#[tokio::test]
async fn a_version_that_is_no_longer_the_latest_is_not_deleted() {
    for status in [409, 412] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        let refusal = ResponseTemplate::new(status).insert_header("etag", format!("\"{DELETED}\""));
        answers(&viewer, refusal, 1).await;
        delete(&viewer, &session, "Written in the wrong record")
            .await
            .assert_invalid_messages(&[("version", "stale")]);
    }
}

#[tokio::test]
async fn a_refused_deletion_comes_back_with_its_status() {
    // NOTE: RFC 9110 §9.2.2: `DELETE` is idempotent, so the client sends it again after a `5xx`,
    // three times in all, and never after another refusal.
    for (status, code, times) in [
        (403, "forbidden:403", 1),
        (404, "refused:404", 1),
        (500, "refused:500", 3),
    ] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        answers(&viewer, ResponseTemplate::new(status), times).await;
        delete(&viewer, &session, "Written in the wrong record")
            .await
            .assert_invalid_messages(&[("cdr", code)]);
    }
}

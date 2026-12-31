// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The images of a composition over a `wiremock` CDR: the one a reader opens is read
//! with `expand_multimedia`, and the notices of a version name those it was stored
//! without.

#![expect(
    clippy::disallowed_types,
    reason = "the CDR's answers are built from the canonical JSON fixtures"
)]

use laravel::testing::{MakesHttpRequests as _, TestResponse};
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, fixture};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The invented versioned composition.
const OBJECT: &str = "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f";

/// The address of an image the CDR keeps in its object store.
const IMAGE: &str = "s3://media/9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

/// What the page is answered for the image `uri` of a composition whose expanded read
/// holds one of `media_type` with `data`, which is JSON, and has `notices`.
async fn opened(media_type: &str, data: &str, notices: &str) -> TestResponse {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let version: Value =
        serde_json::from_str(&fixture("composition-version-2.json").expect("the fixture"))
            .expect("JSON");
    let mut composition = version["data"].clone();
    composition["feeder_audit"] = json!({
        "_type": "FEEDER_AUDIT",
        "originating_system_audit": { "_type": "FEEDER_AUDIT_DETAILS", "system_id": "feeder" },
        "original_content": {
            "_type": "DV_MULTIMEDIA",
            "media_type": { "_type": "CODE_PHRASE", "code_string": media_type,
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "IANA_media-types" } },
            "size": 3,
            "uri": { "_type": "DV_URI", "value": IMAGE },
        },
    });
    if !data.is_empty() {
        composition["feeder_audit"]["original_content"]["data"] = json!(data);
    }
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/composition/{OBJECT}::example.cdr::2"
        )))
        .and(query_param("expand_multimedia", "true"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(&composition)
                .insert_header("ferroehr-notices", notices),
        )
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::2/image"
        ))
        .cookie(SESSION_COOKIE, &session)
        .json(json!({ "uri": IMAGE }))
        .await;
    answer.assert_ok();
    answer
}

#[tokio::test]
async fn an_opened_image_is_answered_with_its_bytes() {
    let answer = opened("image/png", "AAEC", "").await;
    answer.assert_json_path("src", "data:image/png;base64,AAEC");
    answer.assert_json_path("lost", false);
}

#[tokio::test]
async fn an_opened_image_the_store_has_lost_is_answered_as_lost() {
    let answer = opened(
        "image/png",
        "",
        "archived=2026-12-18T10:42:00Z, image-missing=1",
    )
    .await;
    answer.assert_json_path("src", Option::<String>::None);
    answer.assert_json_path("lost", true);
    answer.assert_json_path("failure", Option::<String>::None);
}

/// The CDR counts no image of another bucket, so nobody knows that this one is lost.
#[tokio::test]
async fn an_opened_image_the_cdr_does_not_count_is_not_called_lost() {
    let answer = opened("image/png", "", "").await;
    answer.assert_json_path("src", Option::<String>::None);
    answer.assert_json_path("lost", false);
    answer.assert_json_path("failure", Option::<String>::None);
}

/// A document of another kind never reaches the page as an image.
#[tokio::test]
async fn a_file_that_is_no_image_a_page_draws_is_not_answered() {
    let answer = opened("image/svg+xml", "AAEC", "").await;
    answer.assert_json_path("src", Option::<String>::None);
    answer.assert_json_path("lost", false);
}

#[tokio::test]
async fn the_images_a_version_was_stored_without_are_told() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/extensions/v1/ehr/{EHR}/composition/{OBJECT}::example.cdr::2/notices"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "version_uid": format!("{OBJECT}::example.cdr::2"),
            "notices": [
                { "kind": "not-checked", "counted": true, "path": "/content[at0001]" },
                { "kind": "image-missing", "counted": true, "uri": IMAGE },
            ],
        })))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .get(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::2/missing-images"
        ))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    answer.assert_json(json!([IMAGE]));
}

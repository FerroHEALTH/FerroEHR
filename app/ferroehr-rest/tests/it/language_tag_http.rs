// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The case of a language tag in a committed document (#8621).
//!
//! TERM `SupportTerminology`, the `languages` code set: "Tags are
//! case-insensitive; the conventional form uses an uppercase region subtag, e.g.
//! "pt-PT"."

use http::StatusCode;
use serde_json::{Value, json};

use crate::common::{self, BASE, create_ehr, etag_uid, req, send};

/// A persistent COMPOSITION without content, written in `language`.
fn written_in(language: &str) -> Value {
    let code = |terminology: &str, code: &str| {
        json!({ "_type": "CODE_PHRASE", "code_string": code,
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology } })
    };
    let id = "openEHR-EHR-COMPOSITION.form.v1";
    json!({
        "_type": "COMPOSITION",
        "name": { "_type": "DV_TEXT", "value": "Form" },
        "archetype_node_id": id,
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": id },
            "rm_version": "1.1.0" },
        "language": code("ISO_639-1", language),
        "territory": code("ISO_3166-1", "PT"),
        "category": { "_type": "DV_CODED_TEXT", "value": "persistent",
            "defining_code": code("openehr", "431") },
        "composer": { "_type": "PARTY_IDENTIFIED", "name": "Dr Form" }
    })
}

#[tokio::test]
async fn a_language_tag_is_accepted_in_any_case_and_served_as_sent() {
    let (_db, app) = common::test_router().await;
    for tag in ["pt-PT", "pt-pt", "EN"] {
        let ehr = create_ehr(&app).await;
        let compositions = format!("{BASE}/ehr/{ehr}/composition");
        let create = req("POST", &compositions).json(written_in(tag).to_string());
        let (status, headers, said) = send(&app, create.build()).await;
        assert_eq!(status, StatusCode::CREATED, "{tag}: {said}");
        let at = format!("{compositions}/{}", etag_uid(&headers));
        let read = req("GET", &at).accept("application/json".to_owned());
        let (status, _, said) = send(&app, read.build()).await;
        assert_eq!(status, StatusCode::OK, "{tag}: {said}");
        let served: Value = serde_json::from_str(&said).expect("a COMPOSITION");
        assert_eq!(served["language"]["code_string"], json!(tag));
    }
}

#[tokio::test]
async fn a_language_outside_the_code_set_is_422() {
    let (_db, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let create = req("POST", format!("{BASE}/ehr/{ehr}/composition"))
        .prefer_representation()
        .json(written_in("zz-ZZ").to_string());
    let (status, _, said) = send(&app, create.build()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{said}");
    let refusal: Value = serde_json::from_str(&said).expect("a problem document");
    assert_eq!(refusal["errors"][0]["path"], json!("/language"), "{said}");
}

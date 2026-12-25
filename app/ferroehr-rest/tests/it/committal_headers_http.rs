// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A committal or item tag header that says something the server cannot store
//! refuses the write (#8244): "whatever is provided it MUST be merged"
//! (ITS-REST 1.1.0 overview, "openehr-version and openehr-audit-details"), and
//! `UpdateItemTag.yaml` closes a tag's object. Nothing is then written.

use http::StatusCode;

use crate::common::{self, BASE};

/// The number of EHRs the store holds, as AQL counts them.
async fn ehrs(app: &axum::Router) -> String {
    let count = "SELECT%20COUNT(e/ehr_id/value)%20FROM%20EHR%20e";
    let (status, body) =
        common::send_body(app, common::get(&format!("{BASE}/query/aql?q={count}"))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let answer: serde_json::Value = serde_json::from_str(&body).expect("a result set");
    answer["rows"].to_string()
}

#[tokio::test]
async fn a_committal_header_that_cannot_be_merged_creates_no_ehr() {
    let (_db, app) = common::app(common::api_config(false)).await;
    let before = ehrs(&app).await;
    for (header, value, expected) in [
        (
            "openehr-audit-details",
            r#"comitter.name="Jane""#,
            StatusCode::BAD_REQUEST,
        ),
        (
            "openehr-audit-details",
            r#"change_type.value="creation""#,
            StatusCode::BAD_REQUEST,
        ),
        (
            "openehr-audit-details",
            r#"description.value="a" b"#,
            StatusCode::BAD_REQUEST,
        ),
        (
            "openehr-audit-details",
            r#"description.value="""#,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "openehr-audit-details",
            r#"change_type.code_string="creation""#,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "openehr-version",
            r#"lifecycle_state.value="incomplete""#,
            StatusCode::BAD_REQUEST,
        ),
        (
            "openehr-version",
            r#"lifecycle_state.code_string="incomplete""#,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "openEHR-VERSION.lifecycle_state",
            r#"code="553""#,
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let request = common::req("POST", format!("{BASE}/ehr")).header(header, value);
        let (status, body) = common::send_body(&app, request.build()).await;
        assert_eq!(status, expected, "{header}: {value}: {body}");
    }
    assert_eq!(ehrs(&app).await, before, "nothing was created");

    let request = common::req("POST", format!("{BASE}/ehr"))
        .header("openehr-version", r#"lifecycle_state.code_string="553""#)
        .header(
            "openehr-audit-details",
            r#"description.value="Opened at triage",committer.name="Jane""#,
        );
    let (status, body) = common::send_body(&app, request.build()).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
}

#[tokio::test]
async fn an_item_tag_header_with_an_unknown_attribute_writes_no_directory() {
    let (_db, app) = common::app(common::api_config(false)).await;
    let ehr = common::create_ehr(&app).await;
    let folder = serde_json::json!({
        "_type": "FOLDER",
        "archetype_node_id": "openEHR-EHR-FOLDER.generic.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-FOLDER.generic.v1" },
            "rm_version": "1.1.0"
        },
        "name": { "_type": "DV_TEXT", "value": "root" }
    });
    let at = format!("{BASE}/ehr/{ehr}/directory");
    for (header, value) in [
        ("openehr-item-tag", r#"key="a",vale="1""#),
        ("openehr-version-item-tag", r#"key="a",key="b""#),
        ("openehr-item-tag", r#"key="a"; stray"#),
    ] {
        let request = common::req("POST", at.clone())
            .header(header, value)
            .json(folder.to_string());
        let (status, body) = common::send_body(&app, request.build()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{value}: {body}");
    }
    let (status, body) = common::send_body(&app, common::get(&at)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "no directory: {body}");
}

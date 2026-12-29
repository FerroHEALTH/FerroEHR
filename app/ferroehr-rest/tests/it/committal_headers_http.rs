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
            "openehr-audit-details",
            r#"change_type.code_string=" 249 ""#,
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

/// The item tag headers that name an attribute `UpdateItemTag.yaml` does not.
const MALFORMED_TAGS: [(&str, &str); 3] = [
    ("openehr-item-tag", r#"key="a",vale="1""#),
    ("openehr-version-item-tag", r#"key="a",key="b""#),
    ("openehr-item-tag", r#"key="a"; stray"#),
];

#[tokio::test]
async fn an_item_tag_header_with_an_unknown_attribute_writes_no_ehr_status() {
    let (_db, app) = common::app(common::api_config(false)).await;
    let ehr = common::create_ehr(&app).await;
    let at = format!("{BASE}/ehr/{ehr}/ehr_status");
    let (status, headers, stored) = common::send(&app, common::get(&at)).await;
    assert_eq!(status, StatusCode::OK, "{stored}");
    let current = common::etag_uid(&headers);
    let mut sent: serde_json::Value = serde_json::from_str(&stored).expect("an EHR_STATUS");
    sent.as_object_mut().expect("an object").remove("uid");
    let update = || {
        common::req("PUT", at.clone())
            .if_match(format!("\"{current}\""))
            .json(sent.to_string())
    };
    for (header, value) in MALFORMED_TAGS {
        let request = update().header(header, value);
        let (status, body) = common::send_body(&app, request.build()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{value}: {body}");
    }
    let (_, headers, _) = common::send(&app, common::get(&at)).await;
    assert_eq!(
        common::etag_uid(&headers),
        current,
        "no version was written"
    );
    let (status, body) = common::send_body(&app, update().build()).await;
    assert_eq!(
        status,
        StatusCode::NO_CONTENT,
        "the header alone was at fault: {body}"
    );
}

/// The item tag headers do not apply to a directory (ITS-REST 1.1.0 overview,
/// "openehr-item-tag and openehr-version-item-tag"), so what they say, well
/// formed or not, changes nothing of the write (#8485).
#[tokio::test]
async fn a_directory_is_written_whatever_an_item_tag_header_says() {
    let (_db, app) = common::app(common::api_config(false)).await;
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
    for (header, value) in MALFORMED_TAGS {
        let ehr = common::create_ehr(&app).await;
        let request = common::req("POST", format!("{BASE}/ehr/{ehr}/directory"))
            .header(header, value)
            .json(folder.to_string());
        let (status, headers, body) = common::send(&app, request.build()).await;
        assert_eq!(status, StatusCode::CREATED, "{value}: {body}");
        assert!(headers.get(header).is_none(), "{header} is not sent back");
    }
}

/// The `value` beside a code is served as the header states it, in each format
/// and whatever language the reader asks for: RM `data_types` `DV_CODED_TEXT`
/// makes it the rubric in the sender's words, and no text has a server
/// translate it (#8316).
#[tokio::test]
async fn the_text_beside_a_code_is_served_as_the_header_states_it() {
    let (_db, app) = common::app(common::api_config(false)).await;
    let request = common::req("POST", format!("{BASE}/ehr"))
        .header(
            "openehr-version",
            r#"lifecycle_state.code_string="532",lifecycle_state.value="volledig""#,
        )
        .header(
            "openehr-audit-details",
            r#"change_type.code_string="249",change_type.value="aanmaak""#,
        );
    let (status, headers, body) = common::send(&app, request.build()).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let ehr = common::etag_uid(&headers);
    let version = format!("{BASE}/ehr/{ehr}/versioned_ehr_status/version");
    for (format, texts) in [
        (
            "application/json",
            [r#""value":"aanmaak""#, r#""value":"volledig""#],
        ),
        (
            "application/xml",
            ["<value>aanmaak</value>", "<value>volledig</value>"],
        ),
    ] {
        let read = common::req("GET", version.clone())
            .header("accept", format)
            .header("accept-language", "en");
        let (status, body) = common::send_body(&app, read.build()).await;
        assert_eq!(status, StatusCode::OK, "{format}: {body}");
        for text in texts {
            assert!(body.contains(text), "{format} without {text}: {body}");
        }
    }
}

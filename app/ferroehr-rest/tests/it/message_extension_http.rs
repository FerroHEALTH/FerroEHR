// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! End-to-end HTTP tests for the **MESSAGE** extension group — EHR-Extract
//! export and import (`/message/export*`, `/message/import*`) — driven
//! through the assembled router over a real
//! `FerroEhrService` on a real `PostgreSQL`.
//!
//! **No openEHR spec governs these routes**: ITS-REST 1.1.0 publishes seven API
//! groups and no message/extract API at all, so the content follows the RM
//! EHR-Extract IM (`docs/specs/openehr/RM/docs/ehr_extract/`), while
//! the wire shape is our own design/extension. What is asserted here is exactly
//! what the CNF extension bindings drive: the `message-extract` family in
//! Veredictum's `artifacts/vocab/wire_surface.yaml`, over the same corpus
//! fixtures the CNF cases carry.
use std::path::PathBuf;

use axum::body::Body;
use http::{Request, StatusCode, header};
use serde_json::Value;

use crate::common;
use crate::common::{create_ehr, send_body};

/// A syntactically valid id that is never created — the "unknown" probe.
const ABSENT: &str = "00000000-0000-0000-0000-000000000000";

/// The CNF catalogue's own messaging corpus — the same bytes the CNF cases
/// send, so a green case here and a green case there mean the same thing.
fn corpus(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/fixtures/messaging")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn get(path: &str) -> Request<Body> {
    common::req("GET", common::full(path)).build()
}

fn post(path: &str, content_type: &str, body: String) -> Request<Body> {
    common::req("POST", common::full(path))
        .header(header::CONTENT_TYPE, content_type)
        .body(body)
        .build()
}

// ── EHR-Extract export and import ────────────────────────────────────────────

/// `export_ehrs(an_ehr_id)` answers `200` with one `EXTRACT` whose entity
/// chapter, keyed by the EHR id, carries the EHR's versioned objects (an EHR
/// fresh off `POST /ehr` holds its `EHR_STATUS` and `EHR_ACCESS`, RM ehr
/// `master04` §EHR Creation).
#[tokio::test]
async fn export_ehrs_returns_one_extract_for_an_existing_ehr() {
    let (_pg, app) = common::test_router().await;
    let ehr_id = create_ehr(&app).await;

    let (status, extract) =
        common::send_json(&app, get(&format!("/message/export/{ehr_id}"))).await;
    assert_eq!(status, StatusCode::OK, "export: {extract}");
    assert_eq!(extract["_type"], "EXTRACT", "one EXTRACT, never an array");
    assert_eq!(extract["chapters"][0]["_type"], "EXTRACT_ENTITY_CHAPTER");
    assert_eq!(extract["chapters"][0]["extract_id_key"], ehr_id);
    let items = extract["chapters"][0]["items"]
        .as_array()
        .expect("chapter items");
    assert!(
        !items.is_empty(),
        "the openEHR chapter carries the EHR's versioned objects"
    );
}

/// `ehr_id_does_not_exist` → `404`.
#[tokio::test]
async fn export_ehrs_of_an_unknown_ehr_is_not_found() {
    let (_pg, app) = common::test_router().await;
    let (status, _body) = send_body(&app, get(&format!("/message/export/{ABSENT}"))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// `export_ehr_extracts(extract_spec)` answers `200` with one `EXTRACT` holding
/// one entity chapter per manifest entity — the manifest naming the EHR by `ehr_id`
/// (`extract_manifest.adoc` / `extract_entity_manifest.adoc`).
#[tokio::test]
async fn export_ehr_extracts_honours_the_manifest() {
    let (_pg, app) = common::test_router().await;
    let ehr_id = create_ehr(&app).await;

    let spec = serde_json::json!({
        "_type": "EXTRACT_SPEC",
        "extract_type": {
            "_type": "DV_CODED_TEXT",
            "value": "openehr-ehr",
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                "code_string": "openehr-ehr"
            }
        },
        "include_multimedia": false,
        "priority": 0,
        "link_depth": 0,
        "manifest": {
            "_type": "EXTRACT_MANIFEST",
            "entities": [ {
                "_type": "EXTRACT_ENTITY_MANIFEST",
                "extract_id_key": ehr_id,
                "ehr_id": ehr_id
            } ]
        }
    });
    let (status, body) = send_body(
        &app,
        post("/message/export", "application/json", spec.to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "export by spec: {body}");
    let extract: Value = serde_json::from_str(&body).expect("extract json");
    assert_eq!(extract["_type"], "EXTRACT", "one EXTRACT, never an array");
    let chapters = extract["chapters"].as_array().expect("chapters");
    assert_eq!(chapters[0]["_type"], "EXTRACT_ENTITY_CHAPTER");
    assert_eq!(chapters[0]["extract_id_key"], ehr_id);
}

/// An entity naming neither `ehr_id` nor `subject_id` cannot be resolved —
/// `precondition_violation` → `400`.
#[tokio::test]
async fn export_ehr_extracts_with_an_unresolvable_entity_is_bad_request() {
    let (_pg, app) = common::test_router().await;
    let spec = serde_json::json!({
        "_type": "EXTRACT_SPEC",
        "extract_type": {
            "_type": "DV_CODED_TEXT",
            "value": "openehr-ehr",
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                "code_string": "openehr-ehr"
            }
        },
        "include_multimedia": false,
        "priority": 0,
        "link_depth": 0,
        "manifest": {
            "_type": "EXTRACT_MANIFEST",
            "entities": [ { "_type": "EXTRACT_ENTITY_MANIFEST", "extract_id_key": "1" } ]
        }
    });
    let (status, body) = send_body(
        &app,
        post("/message/export", "application/json", spec.to_string()),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "unresolvable entity: {body}"
    );
}

/// `import_ehr` with no `ehr_id` clones the EHR under the SOURCE identifier the
/// extract's `EXTRACT_SPEC` names (RM common `master06` §Copying Case 1), and
/// the response names what it created.
#[tokio::test]
async fn import_ehr_without_an_id_reuses_the_source_identifier() {
    let (_pg, app) = common::test_router().await;

    let (status, body) = send_body(
        &app,
        post(
            "/message/import",
            "application/json",
            corpus("ehr_extract.v1.json"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "import_ehr: {body}");
    let created: Value = serde_json::from_str(&body).expect("identifier json");
    assert_eq!(created["uid"], "9d1e6a7c-2f04-4c1b-9a41-0d5c7f2b8e10");

    // The clone is a real EHR on the released wire.
    let (status, _body) = send_body(&app, get("/ehr/9d1e6a7c-2f04-4c1b-9a41-0d5c7f2b8e10")).await;
    assert_eq!(status, StatusCode::OK, "the cloned EHR is readable");
}

/// `import_ehr` with a fixed `ehr_id` lands the clone under THAT identifier
/// (the same patient in another EHR system).
#[tokio::test]
async fn import_ehr_with_a_fixed_id_lands_under_it() {
    let (_pg, app) = common::test_router().await;
    let target = "7d44b88c-4199-4bad-97dc-d78268e01398";

    let (status, body) = send_body(
        &app,
        post(
            &format!("/message/import?ehr_id={target}"),
            "application/json",
            corpus("ehr_extract.v2.json"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "import_ehr with id: {body}");
    let created: Value = serde_json::from_str(&body).expect("identifier json");
    assert_eq!(created["uid"], target);
}

/// Importing a whole EHR under an id that already exists fails: the target
/// must be empty, so an existing id is `ehr_create_fail_duplicate_id` → `409`.
#[tokio::test]
async fn import_ehr_into_an_existing_id_is_a_conflict() {
    let (_pg, app) = common::test_router().await;
    let existing = create_ehr(&app).await;

    let (status, body) = send_body(
        &app,
        post(
            &format!("/message/import?ehr_id={existing}"),
            "application/json",
            corpus("ehr_extract.v1.json"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "duplicate id: {body}");
}

/// The body the export answers, sent unchanged to the import, lands the EHR
/// in another CDR under the source id: the export writes the one form the
/// import reads (RM `ehr_extract` `master04` §The Manifest, master06 §Copying
/// Case 1).
#[tokio::test]
async fn an_exported_extract_imports_unchanged() {
    let (_source_pg, source) = common::test_router().await;
    let ehr_id = create_ehr(&source).await;
    let (status, exported) = send_body(&source, get(&format!("/message/export/{ehr_id}"))).await;
    assert_eq!(status, StatusCode::OK, "export: {exported}");

    let (_target_pg, target) = common::test_router().await;
    let (status, body) = send_body(
        &target,
        post("/message/import", "application/json", exported),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "import of the export: {body}");
    let created: Value = serde_json::from_str(&body).expect("identifier json");
    assert_eq!(created["uid"], ehr_id.as_str());
    let (status, _body) = send_body(&target, get(&format!("/ehr/{ehr_id}"))).await;
    assert_eq!(status, StatusCode::OK, "the imported EHR is readable");
}

/// RM common master06 §Incomplete Content: an extract that holds a draft is
/// imported as any other (#8559), and one that states a member twice is refused.
#[tokio::test]
async fn an_exported_extract_with_a_draft_imports_unchanged() {
    let (_source_pg, source) = common::test_router().await;
    let ehr_id = create_ehr(&source).await;
    let at = common::full(&format!("/ehr/{ehr_id}/ehr_status"));
    let (_, headers, status) = common::send(&source, common::req("GET", &at).build()).await;
    let mut draft: Value = serde_json::from_str(&status).expect("the status");
    let members = draft.as_object_mut().expect("an object");
    members.remove("subject");
    members.remove("uid");
    let put = common::req("PUT", &at)
        .header("openehr-version", "lifecycle_state.code_string=\"553\"")
        .if_match(format!("\"{}\"", common::etag_uid(&headers)))
        .json(draft.to_string())
        .build();
    let (status, body) = send_body(&source, put).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "the draft: {body}");
    let (_, exported) = send_body(&source, get(&format!("/message/export/{ehr_id}"))).await;

    let (_target_pg, target) = common::test_router().await;
    let twice = exported.replacen('{', "{\"chapters\":[],", 1);
    for (extract, answer) in [
        (twice, StatusCode::BAD_REQUEST),
        (exported, StatusCode::CREATED),
    ] {
        let import = post("/message/import", "application/json", extract);
        let (status, body) = send_body(&target, import).await;
        assert_eq!(status, answer, "{body}");
    }
    let (status, read) = common::send_json(&target, common::req("GET", &at).build()).await;
    assert_eq!(status, StatusCode::OK, "{read}");
    assert!(read.get("subject").is_none(), "nothing is made up: {read}");
}

/// The dry run of an import answers `200` with what the import would find and
/// stores nothing: the exported EHR is still absent from the target (#7791).
#[tokio::test]
async fn an_import_check_reports_the_extract_and_stores_nothing() {
    let (_source_pg, source) = common::test_router().await;
    let ehr_id = create_ehr(&source).await;
    let (status, exported) = send_body(&source, get(&format!("/message/export/{ehr_id}"))).await;
    assert_eq!(status, StatusCode::OK, "export: {exported}");

    let (_target_pg, target) = common::test_router().await;
    let (status, body) = send_body(
        &target,
        post("/message/import-check", "application/json", exported),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "check: {body}");
    let check: Value = serde_json::from_str(&body).expect("check json");
    assert_eq!(check["ehr_id"], ehr_id.as_str());
    assert_eq!(check["refusal"], Value::Null, "{check}");
    assert_eq!(check["compositions"], serde_json::json!([]), "{check}");
    let (status, _body) = send_body(&target, get(&format!("/ehr/{ehr_id}"))).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a check stores nothing");
}

/// A check whose target EHR id the CDR already holds reports the `409` the
/// import would answer, inside its `200` (#7791).
#[tokio::test]
async fn an_import_check_reports_the_refusal_the_import_would_answer() {
    let (_pg, app) = common::test_router().await;
    let ehr_id = create_ehr(&app).await;
    let (status, exported) = send_body(&app, get(&format!("/message/export/{ehr_id}"))).await;
    assert_eq!(status, StatusCode::OK, "export: {exported}");

    let (status, body) = send_body(
        &app,
        post("/message/import-check", "application/json", exported),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "check: {body}");
    let check: Value = serde_json::from_str(&body).expect("check json");
    assert_eq!(check["refusal"]["status"], 409, "{check}");
}

/// A malformed `ehr_id` on a check is the `400` the import answers.
#[tokio::test]
async fn an_import_check_refuses_a_malformed_ehr_id() {
    let (_pg, app) = common::test_router().await;
    let (status, body) = send_body(
        &app,
        post(
            "/message/import-check?ehr_id=not-a-uuid",
            "application/json",
            r#"{"_type":"EXTRACT"}"#.to_owned(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

/// A manifest of two EHRs exports one `EXTRACT` with an entity chapter per
/// EHR, keyed in manifest order; an import lands in one EHR, so that extract
/// is refused `400` and nothing is stored.
#[tokio::test]
async fn an_extract_of_two_entities_exports_as_one_and_is_refused_by_the_import() {
    let (_pg, app) = common::test_router().await;
    let first = create_ehr(&app).await;
    let second = create_ehr(&app).await;
    let entity = |key: &str| {
        serde_json::json!({
            "_type": "EXTRACT_ENTITY_MANIFEST",
            "extract_id_key": key,
            "ehr_id": key
        })
    };
    let spec = serde_json::json!({
        "_type": "EXTRACT_SPEC",
        "extract_type": {
            "_type": "DV_CODED_TEXT",
            "value": "openehr-ehr",
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                "code_string": "openehr-ehr"
            }
        },
        "include_multimedia": false,
        "priority": 0,
        "link_depth": 0,
        "manifest": {
            "_type": "EXTRACT_MANIFEST",
            "entities": [ entity(&first), entity(&second) ]
        }
    });
    let (status, body) = send_body(
        &app,
        post("/message/export", "application/json", spec.to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "export by spec: {body}");
    let extract: Value = serde_json::from_str(&body).expect("extract json");
    assert_eq!(
        common::entity_keys(&extract),
        [first.as_str(), second.as_str()],
        "one chapter per entity"
    );

    let (status, body) = send_body(
        &app,
        post(
            &format!("/message/import?ehr_id={ABSENT}"),
            "application/json",
            body,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "two entities: {body}");
    let (status, _body) = send_body(&app, get(&format!("/ehr/{ABSENT}"))).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "the refused import stored nothing"
    );
}

/// `import_ehr_extract` lands a new versioned object in an EXISTING EHR (RM
/// common `master06` §Copying Case 2) and answers `204`.
#[tokio::test]
async fn import_ehr_extract_lands_content_in_an_existing_ehr() {
    let (_pg, app) = common::test_router().await;
    let ehr_id = create_ehr(&app).await;

    let (status, body) = send_body(
        &app,
        post(
            &format!("/message/import/{ehr_id}"),
            "application/json",
            corpus("ehr_extract.folder.json"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "import extract: {body}");

    // The imported FOLDER hierarchy is readable on the released directory wire.
    let (status, body) = send_body(&app, get(&format!("/ehr/{ehr_id}/directory"))).await;
    assert_eq!(status, StatusCode::OK, "imported directory: {body}");
}

/// `ehr_id_does_not_exist` → `404`.
#[tokio::test]
async fn import_ehr_extract_into_an_unknown_ehr_is_not_found() {
    let (_pg, app) = common::test_router().await;
    let (status, _body) = send_body(
        &app,
        post(
            &format!("/message/import/{ABSENT}"),
            "application/json",
            corpus("ehr_extract.folder.json"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// A payload that is not a well-formed `EXTRACT` at all (none of the mandatory
/// `time_created` / `system_id` / `sequence_nr`) is the ITS-REST `400` branch —
/// "malformed request syntax, syntactically invalid content" — not the `422`
/// well-formed-but-semantically-invalid one.
#[tokio::test]
async fn import_ehr_extract_of_a_malformed_extract_is_bad_request() {
    let (_pg, app) = common::test_router().await;
    let ehr_id = create_ehr(&app).await;

    let (status, body) = send_body(
        &app,
        post(
            &format!("/message/import/{ehr_id}"),
            "application/json",
            corpus("ehr_extract.invalid.json"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "malformed EXTRACT: {body}");
}

/// An imported `ORIGINAL_VERSION.other_input_version_uids` entry that is no
/// `OBJECT_VERSION_ID` (RM common `original_version`:
/// `Other_input_version_uids_valid`; master06 §Version Merging) refuses the
/// whole import with `422`, naming the entry's position in the extract, and
/// stores nothing; the twin carrying only the valid input lands.
#[tokio::test]
async fn import_ehr_with_a_malformed_merge_input_is_refused_and_stores_nothing() {
    let (_pg, app) = common::test_router().await;
    let valid = "5f0c2a1e-7b3d-4e9a-8c21-6d4b2f1a0e77::cnf.source.openehr.org::2";
    let stamped = |inputs: Value| {
        let mut extract: Value =
            serde_json::from_str(&corpus("ehr_extract.v1.json")).expect("extract json");
        extract["chapters"][0]["items"][0]["item"]["versions"][0]["other_input_version_uids"] =
            inputs;
        extract.to_string()
    };

    let refused = "3a9e5c7d-1f2b-4d6e-9a8c-0b1d2e3f4a5b";
    let (status, body) = send_body(
        &app,
        post(
            &format!("/message/import?ehr_id={refused}"),
            "application/json",
            stamped(serde_json::json!([
                { "_type": "OBJECT_VERSION_ID", "value": valid },
                { "_type": "OBJECT_VERSION_ID", "value": "not-a-version-id" }
            ])),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "malformed merge input: {body}"
    );
    assert!(
        body.contains("chapters[0].items[0].item.versions[0].other_input_version_uids[1]"),
        "the refusal names the entry's position in the extract: {body}"
    );
    let (status, _body) = send_body(&app, get(&format!("/ehr/{refused}"))).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a refused import stores nothing"
    );

    let landed = "6b8f4d2c-0e1a-4f3b-8d7c-1a2b3c4d5e6f";
    let (status, body) = send_body(
        &app,
        post(
            &format!("/message/import?ehr_id={landed}"),
            "application/json",
            stamped(serde_json::json!([
                { "_type": "OBJECT_VERSION_ID", "value": valid }
            ])),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "valid merge input: {body}");
}

/// An imported `ORIGINAL_VERSION.uid` whose version tree id does not fit
/// storage is a `400` naming the version, and the import stores nothing.
#[tokio::test]
async fn import_ehr_with_an_unstorable_version_uid_is_bad_request() {
    let (_pg, app) = common::test_router().await;
    let mut extract: Value =
        serde_json::from_str(&corpus("ehr_extract.v1.json")).expect("extract json");
    extract["chapters"][0]["items"][0]["item"]["versions"][0]["uid"]["value"] =
        Value::from("5f0c2a1e-7b3d-4e9a-8c21-6d4b2f1a0e77::cnf.source.openehr.org::99999999999");
    let refused = "4c7d9e1f-2a3b-4c5d-8e9f-0a1b2c3d4e5f";
    let (status, body) = send_body(
        &app,
        post(
            &format!("/message/import?ehr_id={refused}"),
            "application/json",
            extract.to_string(),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "unstorable version uid: {body}"
    );
    let (status, _body) = send_body(&app, get(&format!("/ehr/{refused}"))).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a refused import stores nothing"
    );
}

// ── Removed routes ───────────────────────────────────────────────────────────

/// The Template Data Document import paths are no routes (#4199): `404`, even
/// for an EHR that exists.
#[tokio::test]
async fn the_former_tdd_routes_are_not_found() {
    let (_pg, app) = common::test_router().await;
    let ehr_id = create_ehr(&app).await;
    for path in [
        format!("/message/tdd/{ehr_id}"),
        format!("/message/tdd/{ehr_id}/batch"),
        "/message/tdd".to_owned(),
    ] {
        let (status, body) =
            send_body(&app, post(&path, "application/xml", "<x/>".to_owned())).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "POST {path}: {body}");
    }
}

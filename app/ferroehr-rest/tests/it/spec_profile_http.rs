// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! End-to-end HTTP tests of what `spec_profile` refuses to store and to read, driven
//! through the assembled router over a real `FerroEhrService` on a real
//! `PostgreSQL` 18 (auth disabled).
//!
//! **Our own extension** — no openEHR spec governs runtime
//! specification-generation selection. The status adjudication is HTTP's own:
//! RFC 9110 §15.5.10 assigns `409` to "a conflict with the current state of
//! the target resource" that the response should describe well enough to
//! resolve, which is what a stored body outside the deployment's declared
//! generation set is. The ITS-REST overview
//! (`docs/specs/openehr/ITS-REST/specifications/docs/overview/
//! Requests_and_responses.md` §"HTTP status codes") glosses `409` the same
//! way; its `406` row is proactive content negotiation
//! (RFC 9110 §15.5.7) and no request header changes this outcome.
//!
//! The development-only construct committed here is `GENERIC_ENTRY.data`
//! holding a `CLUSTER`: RM 1.1.0 types that attribute `ITEM_TREE`, and
//! SPECRM-18 retyped it to the abstract `ITEM` (= `CLUSTER` | `ELEMENT`) after
//! that release (`docs/specs/openehr/RM/docs/integration/
//! master00-amendment_record.adoc`, issue 1.0, above the `RM Release 1.1.0`
//! marker), so the two generations disagree about exactly this body.

use http::{StatusCode, header};
use serde_json::{Value, json};

use ferroehr::config::profile::SpecProfile;

use crate::common;
use crate::common::send_body;

const BASE: &str = "/ferroehr/rest/openehr/v1";

/// A COMPOSITION whose one content item is a `GENERIC_ENTRY` carrying a
/// `CLUSTER` — surface only the development generation set defines.
fn development_only_composition() -> Value {
    json!({
        "_type": "COMPOSITION",
        "archetype_node_id": "openEHR-EHR-COMPOSITION.encounter.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                              "value": "openEHR-EHR-COMPOSITION.encounter.v1" },
            "rm_version": "1.2.0"
        },
        "name": { "_type": "DV_TEXT", "value": "development surface" },
        "language": { "_type": "CODE_PHRASE",
                      "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "ISO_639-1" },
                      "code_string": "en" },
        "territory": { "_type": "CODE_PHRASE",
                       "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "ISO_3166-1" },
                       "code_string": "NL" },
        "category": { "_type": "DV_CODED_TEXT", "value": "event",
                      "defining_code": { "_type": "CODE_PHRASE",
                                         "terminology_id": { "_type": "TERMINOLOGY_ID",
                                                             "value": "openehr" },
                                         "code_string": "433" } },
        "composer": { "_type": "PARTY_IDENTIFIED", "name": "conformance tester" },
        "content": [ {
            "_type": "GENERIC_ENTRY",
            "name": { "_type": "DV_TEXT", "value": "entry" },
            "archetype_node_id": "openEHR-EHR-GENERIC_ENTRY.msg.v1",
            "data": {
                "_type": "CLUSTER",
                "name": { "_type": "DV_TEXT", "value": "data" },
                "archetype_node_id": "at0000",
                "items": [ {
                    "_type": "ELEMENT",
                    "name": { "_type": "DV_TEXT", "value": "leaf" },
                    "archetype_node_id": "at0001",
                    "value": { "_type": "DV_TEXT", "value": "x" }
                } ]
            }
        } ]
    })
}

/// A stored version the active profile cannot express is a `409`, not a served
/// body and not a down-conversion; the same object reads normally on the
/// profile that accepted it.
#[tokio::test]
async fn a_development_only_composition_is_a_conflict_under_the_stable_profile() {
    let db = common::test_db().await;
    let development = common::router_for_profile(SpecProfile::Development, &db.pool()).await;

    let (status, body) = send_body(
        &development,
        common::req("POST", format!("{BASE}/ehr"))
            .header(header::CONTENT_TYPE, "application/json")
            .accept("application/json")
            .prefer_representation()
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let ehr_id = serde_json::from_str::<Value>(&body).expect("ehr body")["ehr_id"]["value"]
        .as_str()
        .expect("ehr_id")
        .to_owned();

    let (status, body) = send_body(
        &development,
        common::req("POST", format!("{BASE}/ehr/{ehr_id}/composition"))
            .accept("application/json")
            .prefer_representation()
            .json(development_only_composition().to_string())
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let version_uid =
        serde_json::from_str::<Value>(&body).expect("composition body")["uid"]["value"]
            .as_str()
            .expect("uid.value")
            .to_owned();
    let vo_id = version_uid
        .split("::")
        .next()
        .expect("object id")
        .to_owned();

    // The profile that accepted it still serves it.
    let (status, _) = send_body(
        &development,
        common::req("GET", format!("{BASE}/ehr/{ehr_id}/composition/{vo_id}"))
            .accept("application/json")
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // The stable profile refuses it — loudly, with the remedy in the body.
    let stable = common::router_for_profile(SpecProfile::Stable, &db.pool()).await;
    let (status, body) = send_body(
        &stable,
        common::req("GET", format!("{BASE}/ehr/{ehr_id}/composition/{vo_id}"))
            .accept("application/json")
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body.contains("spec_profile"), "{body}");
    assert!(body.contains(&version_uid), "{body}");
    assert!(body.contains("development"), "{body}");

    // An `Accept` change cannot make the refusal go away — this is not content
    // negotiation (RFC 9110 §15.5.7), which is why it is not a `406`.
    let (status, _) = send_body(
        &stable,
        common::req("GET", format!("{BASE}/ehr/{ehr_id}/composition/{vo_id}"))
            .accept("application/xml")
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

/// An AQL whole-object projection reaches the same stored body the version read
/// reaches, so the query endpoint surfaces the same `409` — while a leaf
/// projection over the identical rows still answers `200` (the honest boundary:
/// it serves data values, not version bodies).
#[tokio::test]
async fn an_aql_whole_object_projection_is_a_conflict_under_the_stable_profile() {
    let db = common::test_db().await;
    let development = common::router_for_profile(SpecProfile::Development, &db.pool()).await;

    let (status, body) = send_body(
        &development,
        common::req("POST", format!("{BASE}/ehr"))
            .header(header::CONTENT_TYPE, "application/json")
            .accept("application/json")
            .prefer_representation()
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let ehr_id = serde_json::from_str::<Value>(&body).expect("ehr body")["ehr_id"]["value"]
        .as_str()
        .expect("ehr_id")
        .to_owned();

    let (status, body) = send_body(
        &development,
        common::req("POST", format!("{BASE}/ehr/{ehr_id}/composition"))
            .accept("application/json")
            .prefer_representation()
            .json(development_only_composition().to_string())
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let version_uid =
        serde_json::from_str::<Value>(&body).expect("composition body")["uid"]["value"]
            .as_str()
            .expect("uid.value")
            .to_owned();

    let query = |aql: &str| {
        format!(
            "{BASE}/query/aql?ehr_id={ehr_id}&q={}",
            urlencoding::encode(aql)
        )
    };
    let whole_object = query("SELECT c FROM EHR e CONTAINS COMPOSITION c");
    let leaf = query("SELECT c/name/value FROM EHR e CONTAINS COMPOSITION c");

    // The profile that accepted the body answers both projections.
    for uri in [&whole_object, &leaf] {
        let (status, body) = send_body(
            &development,
            common::req("GET", uri).accept("application/json").build(),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    }

    let stable = common::router_for_profile(SpecProfile::Stable, &db.pool()).await;
    let (status, body) = send_body(
        &stable,
        common::req("GET", &whole_object)
            .accept("application/json")
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body.contains("spec_profile"), "{body}");
    assert!(body.contains(&version_uid), "{body}");
    assert!(body.contains("development"), "{body}");

    let (status, body) = send_body(
        &stable,
        common::req("GET", &leaf).accept("application/json").build(),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "a leaf projection serves values, not version bodies: {body}"
    );
}

/// The served `OpenAPI` declares the same `409` on every query operation, which
/// is where a whole-object projection can hit it.
#[tokio::test]
async fn the_served_openapi_declares_the_profile_conflict_on_the_query_operations() {
    let (_db, app) = common::test_router().await;
    let (status, body) = send_body(
        &app,
        common::req("GET", "/ferroehr/rest/api-docs/openapi.json").build(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let doc: Value = serde_json::from_str(&body).expect("served openapi json");

    for path in [
        "/query/aql",
        "/query/{qualified_query_name}",
        "/query/{qualified_query_name}/{version}",
    ] {
        for method in ["get", "post"] {
            let full = common::full(path);
            let op = doc["paths"][&full][method]
                .as_object()
                .unwrap_or_else(|| panic!("{method} {full} is served"));
            let description = op["responses"]["409"]["description"]
                .as_str()
                .unwrap_or_else(|| panic!("{method} {full} declares a 409"));
            assert!(
                description.contains("spec_profile"),
                "{method} {full}: the 409 must name the spec_profile cause: {description}"
            );
            assert!(
                description.contains("OUR OWN EXTENSION"),
                "{method} {full}: the 409 must carry the extension flag: {description}"
            );
        }
    }
}

/// The served `OpenAPI` declares the `409` on every version-read operation it
/// can occur on, flagged as our own extension (the served document is the only
/// one we publish — root `CLAUDE.md`).
#[tokio::test]
async fn the_served_openapi_declares_the_profile_conflict_on_version_reads() {
    let (_db, app) = common::test_router().await;
    let (status, body) = send_body(
        &app,
        common::req("GET", "/ferroehr/rest/api-docs/openapi.json").build(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let doc: Value = serde_json::from_str(&body).expect("served openapi json");

    // (path, method) of the version-read operations the gate sits behind.
    let reads = [
        ("/ehr/{ehr_id}/composition/{uid_based_id}", "get"),
        ("/ehr/{ehr_id}/ehr_status/{version_uid}", "get"),
        ("/ehr/{ehr_id}/directory", "get"),
        (
            "/ehr/{ehr_id}/versioned_composition/{versioned_object_uid}/version/{version_uid}",
            "get",
        ),
        (
            "/ehr/{ehr_id}/versioned_ehr_status/version/{version_uid}",
            "get",
        ),
        ("/ehr/{ehr_id}/directory/{version_uid}", "get"),
        ("/demographic/person/{uid_based_id}", "get"),
        (
            "/demographic/versioned_party/{versioned_object_uid}/version/{version_uid}",
            "get",
        ),
    ];
    for (path, method) in reads {
        let full = common::full(path);
        let op = doc["paths"][&full][method]
            .as_object()
            .unwrap_or_else(|| panic!("{method} {full} is served"));
        let description = op["responses"]["409"]["description"]
            .as_str()
            .unwrap_or_else(|| panic!("{method} {full} declares a 409"));
        assert!(
            description.contains("spec_profile"),
            "{method} {full}: the 409 must name the spec_profile cause: {description}"
        );
        assert!(
            description.contains("OUR OWN EXTENSION"),
            "{method} {full}: the 409 must carry the extension flag: {description}"
        );
    }
}

/// RM common master06 §Incomplete Content: a draft may lack mandatory values,
/// which is no surface of another release. The `stable` profile reads one, and
/// a query over a population that holds it answers its rows; a draft that also
/// holds what the released RM does not define stays refused.
#[tokio::test]
async fn a_draft_that_only_lacks_a_value_is_served_under_the_stable_profile() {
    let db = common::test_db().await;
    let development = common::router_for_profile(SpecProfile::Development, &db.pool()).await;
    let stable = common::router_for_profile(SpecProfile::Stable, &db.pool()).await;
    let ehr = common::create_ehr(&development).await;
    let compositions = format!("{BASE}/ehr/{ehr}/composition");
    let read_all = || {
        let query = json!({ "q": "SELECT c FROM EHR e CONTAINS COMPOSITION c" });
        common::req("POST", format!("{BASE}/query/aql"))
            .json(query.to_string())
            .build()
    };

    let mut lacks = development_only_composition();
    let members = lacks.as_object_mut().expect("an object");
    members.remove("composer");
    let mut released = lacks.clone();
    let members = released.as_object_mut().expect("an object");
    members.remove("content");
    for (draft, served) in [(&released, StatusCode::OK), (&lacks, StatusCode::CONFLICT)] {
        let post = common::req("POST", &compositions)
            .header("openehr-version", "lifecycle_state.code_string=\"553\"")
            .json(draft.to_string())
            .build();
        let (status, headers, said) = common::send(&development, post).await;
        assert_eq!(status, StatusCode::CREATED, "{said}");
        let at = format!("{compositions}/{}", common::etag_uid(&headers));
        let (status, said) = send_body(&stable, common::req("GET", at).build()).await;
        assert_eq!(status, served, "{said}");
        let (status, said) = send_body(&stable, read_all()).await;
        assert_eq!(status, served, "{said}");
        if served == StatusCode::OK {
            let answer: Value = serde_json::from_str(&said).expect("a RESULT_SET");
            assert_eq!(answer["rows"].as_array().map(Vec::len), Some(1), "{said}");
        }
    }
}

/// A COMPOSITION with an EVALUATION that states `time_asserted`, an attribute RM
/// 1.2.0 adds (SPECRM-121).
fn evaluation_with_its_time() -> Value {
    let code = |terminology: &str, code: &str| {
        json!({ "_type": "CODE_PHRASE", "code_string": code,
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology } })
    };
    let mut composition = development_only_composition();
    composition["content"] = json!([{
        "_type": "EVALUATION",
        "name": { "_type": "DV_TEXT", "value": "problem" },
        "archetype_node_id": "openEHR-EHR-EVALUATION.problem.v1",
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                              "value": "openEHR-EHR-EVALUATION.problem.v1" },
            "rm_version": "1.2.0" },
        "language": code("ISO_639-1", "en"),
        "encoding": code("IANA_character-sets", "UTF-8"),
        "subject": { "_type": "PARTY_SELF" },
        "time_asserted": { "_type": "DV_DATE_TIME", "value": "2026-12-28T10:00:00Z" },
        "data": { "_type": "ITEM_TREE",
            "name": { "_type": "DV_TEXT", "value": "Tree" },
            "archetype_node_id": "at0001" }
    }]);
    composition
}

/// The CONTRIBUTION that creates `data` in the lifecycle state `state`.
fn contribution(data: &Value, state: &str) -> Value {
    let coded = |code: &str, value: &str| {
        json!({ "_type": "DV_CODED_TEXT", "value": value,
            "defining_code": { "_type": "CODE_PHRASE", "code_string": code,
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" } } })
    };
    let audit = json!({ "change_type": coded("249", "creation"),
        "committer": { "_type": "PARTY_IDENTIFIED", "name": "conformance tester" } });
    json!({ "_type": "CONTRIBUTION", "audit": audit,
        "versions": [{ "_type": "ORIGINAL_VERSION", "commit_audit": audit,
            "lifecycle_state": coded(state, "state"), "data": data }] })
}

/// The `stable` profile refuses to store what RM 1.1.0 does not define, whole or
/// a draft, by each door, with `422` naming it (ITS-REST `responses/422.yaml`).
/// The same content without it is stored, as are the `EHR_STATUS` and
/// `EHR_ACCESS` the server makes itself and a FOLDER.
#[tokio::test]
async fn the_stable_profile_stores_released_content_alone() {
    let db = common::test_db().await;
    let stable = common::router_for_profile(SpecProfile::Stable, &db.pool()).await;
    let ehr = common::create_ehr(&stable).await;
    let compositions = format!("{BASE}/ehr/{ehr}/composition");
    let contributions = format!("{BASE}/ehr/{ehr}/contribution");
    let post = |to: &str, state: &str, body: &Value| {
        let mut request = common::req("POST", to);
        if !to.ends_with("/contribution") {
            let stated = format!("lifecycle_state.code_string=\"{state}\"");
            request = request.header("openehr-version", stated);
        }
        request.json(body.to_string()).build()
    };
    let drafted = |mut body: Value| {
        body.as_object_mut().expect("an object").remove("composer");
        body
    };

    for (later, named) in [
        (development_only_composition(), "data"),
        (evaluation_with_its_time(), "time_asserted"),
    ] {
        for (state, body) in [("532", later.clone()), ("553", drafted(later))] {
            let member = contribution(&body, state);
            for (to, body) in [(&compositions, &body), (&contributions, &member)] {
                let (status, said) = send_body(&stable, post(to, state, body)).await;
                assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{to}: {said}");
                for part in [named, "spec_profile", "RM 1.1.0"] {
                    assert!(said.contains(part), "{part}: {said}");
                }
            }
        }
    }
    let count = common::req("POST", format!("{BASE}/query/aql"))
        .json(json!({ "q": "SELECT c/name/value FROM EHR e CONTAINS COMPOSITION c" }).to_string())
        .build();
    let (status, answer) = common::send_json(&stable, count).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["rows"], json!([]), "nothing refused is stored");

    let mut released = evaluation_with_its_time();
    let entry = released["content"][0].as_object_mut().expect("an object");
    entry.remove("time_asserted");
    let folder = json!({ "_type": "FOLDER", "name": { "_type": "DV_TEXT", "value": "root" },
        "archetype_node_id": "openEHR-EHR-FOLDER.generic.v1",
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-FOLDER.generic.v1" },
            "rm_version": "1.1.0" } });
    let directory = format!("{BASE}/ehr/{ehr}/directory");
    for (to, state, body) in [
        (&compositions, "532", released.clone()),
        (&contributions, "532", contribution(&released, "532")),
        (&compositions, "553", drafted(released)),
        (&directory, "532", folder),
    ] {
        let (status, said) = send_body(&stable, post(to, state, &body)).await;
        assert_eq!(status, StatusCode::CREATED, "{to} {state}: {said}");
    }
}

/// RM common `archetyped.adoc`: `rm_version` is the "version of the openEHR
/// reference model used to create this object". What the server creates, or
/// builds from a template that names no release, states the release of its
/// profile.
#[tokio::test]
async fn what_the_server_creates_states_the_release_of_its_profile() {
    const TEMPLATE: &str = "minimal_evaluation.en.v1";
    let flat = "application/openehr.wt.flat+json";
    for (profile, release) in [
        (SpecProfile::Stable, "1.1.0"),
        (SpecProfile::Development, "1.2.0"),
    ] {
        let db = common::test_db().await;
        let app = common::router_for_profile(profile, &db.pool()).await;
        let ehr = common::create_ehr(&app).await;
        let release_of = |body: &str| {
            let body: Value = serde_json::from_str(body).expect("a JSON document");
            body["archetype_details"]["rm_version"].clone()
        };
        let status_of = common::req("GET", format!("{BASE}/ehr/{ehr}/ehr_status")).build();
        let (status, said) = send_body(&app, status_of).await;
        assert_eq!(status, StatusCode::OK, "{said}");
        assert_eq!(release_of(&said), release, "the EHR_STATUS of a new EHR");
        let member: Vec<u8> = sqlx::query_scalar(
            "SELECT body FROM version WHERE kind = 'EHR_ACCESS' AND ehr_id = $1::uuid",
        )
        .bind(&ehr)
        .fetch_one(&db.pool())
        .await
        .expect("the EHR_ACCESS of the EHR reads");
        let access = ferroehr::storage::gzip::inflate(&member).expect("the body inflates");
        let access = String::from_utf8(access).expect("the body is text");
        assert_eq!(release_of(&access), release, "the EHR_ACCESS of a new EHR");

        let templates = format!("{BASE}/definition/template/adl1.4");
        let upload = common::req("POST", &templates)
            .header(header::CONTENT_TYPE, "application/xml")
            .body(include_str!(
                "../../../../corpus/fixtures/service/knowledge/opt/minimal_evaluation.opt"
            ));
        let (status, said) = send_body(&app, upload.build()).await;
        assert_eq!(status, StatusCode::CREATED, "{said}");
        let example = |media_type: &str| {
            common::req("GET", format!("{templates}/{TEMPLATE}/example"))
                .accept(media_type)
                .build()
        };
        let (status, said) = send_body(&app, example("application/json")).await;
        assert_eq!(status, StatusCode::OK, "{said}");
        assert_eq!(release_of(&said), release, "the example of a template");

        let (status, document) = send_body(&app, example(flat)).await;
        assert_eq!(status, StatusCode::OK, "{document}");
        let post = common::req("POST", format!("{BASE}/ehr/{ehr}/composition"))
            .header(header::CONTENT_TYPE, flat)
            .header("openehr-template-id", TEMPLATE)
            .body(document);
        let (status, headers, said) = common::send(&app, post.build()).await;
        assert_eq!(status, StatusCode::CREATED, "{said}");
        let uid = common::etag_uid(&headers);
        let read = common::req("GET", format!("{BASE}/ehr/{ehr}/composition/{uid}")).build();
        let (status, said) = send_body(&app, read).await;
        assert_eq!(status, StatusCode::OK, "{said}");
        assert_eq!(release_of(&said), release, "a COMPOSITION from FLAT");
    }
}

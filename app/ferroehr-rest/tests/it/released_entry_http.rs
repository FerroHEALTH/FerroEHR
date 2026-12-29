// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GENERIC_ENTRY.data` in the form of RM 1.1.0, over HTTP and a real
//! `PostgreSQL`: written under `stable`, refused under `development`, and read
//! under both.
//!
//! RM 1.1.0 types the attribute `ITEM_TREE`, RM 1.2.0 `ITEM`
//! (`docs/specs/openehr/RM/docs/integration/master00-amendment_record.adoc`,
//! SPECRM-18). No openEHR spec governs the choice of a release at run time: our
//! own design.

use axum::Router;
use ferroehr::config::profile::SpecProfile;
use http::StatusCode;
use openehr_rm::v1_2::ehr_extract::common::extract::Extract;
use serde_json::{Value, json};

use crate::common::{self, BASE, EXT, send_body};

/// The text the one leaf of [`released`] holds.
const LEAF: &str = "synthetic result";

/// A COMPOSITION whose `GENERIC_ENTRY` holds an `ITEM_TREE`.
fn released() -> Value {
    let text = |value: &str| json!({ "_type": "DV_TEXT", "value": value });
    let code = |terminology: &str, code: &str| {
        json!({ "_type": "CODE_PHRASE", "code_string": code,
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology } })
    };
    json!({
        "_type": "COMPOSITION",
        "name": text("released surface"),
        "archetype_node_id": "openEHR-EHR-COMPOSITION.encounter.v1",
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                              "value": "openEHR-EHR-COMPOSITION.encounter.v1" },
            "rm_version": "1.1.0" },
        "language": code("ISO_639-1", "en"),
        "territory": code("ISO_3166-1", "NL"),
        "category": { "_type": "DV_CODED_TEXT", "value": "event",
                      "defining_code": code("openehr", "433") },
        "composer": { "_type": "PARTY_IDENTIFIED", "name": "conformance tester" },
        "content": [{
            "_type": "GENERIC_ENTRY",
            "name": text("entry"),
            "archetype_node_id": "openEHR-EHR-GENERIC_ENTRY.msg.v1",
            "archetype_details": { "_type": "ARCHETYPED",
                "archetype_id": { "_type": "ARCHETYPE_ID",
                                  "value": "openEHR-EHR-GENERIC_ENTRY.msg.v1" },
                "rm_version": "1.1.0" },
            "data": { "_type": "ITEM_TREE", "name": text("tree"),
                "archetype_node_id": "at0000",
                "items": [{ "_type": "ELEMENT", "name": text("leaf"),
                    "archetype_node_id": "at0001", "value": text(LEAF) }] }
        }]
    })
}

/// [`released`] in the form of RM 1.2.0, a `CLUSTER`.
fn later() -> Value {
    let mut body = released();
    body["content"][0]["data"]["_type"] = json!("CLUSTER");
    body
}

/// A CONTRIBUTION that creates `data` whole.
fn contribution(data: &Value) -> Value {
    let coded = |code: &str, value: &str| {
        json!({ "_type": "DV_CODED_TEXT", "value": value,
            "defining_code": { "_type": "CODE_PHRASE", "code_string": code,
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" } } })
    };
    let audit = json!({ "change_type": coded("249", "creation"),
        "committer": { "_type": "PARTY_IDENTIFIED", "name": "conformance tester" } });
    json!({ "_type": "CONTRIBUTION", "audit": audit,
        "versions": [{ "_type": "ORIGINAL_VERSION", "commit_audit": audit,
            "lifecycle_state": coded("532", "complete"), "data": data }] })
}

/// `body` posted to `to` as `media_type`, its lifecycle state `state`.
async fn post(
    app: &Router,
    to: &str,
    (media_type, state): (&str, &str),
    body: String,
) -> (StatusCode, String) {
    let request = common::req("POST", to)
        .header("content-type", media_type)
        .header(
            "openehr-version",
            format!("lifecycle_state.code_string=\"{state}\""),
        )
        .prefer_representation()
        .body(body);
    send_body(app, request.build()).await
}

/// `uri` read as `media_type`.
async fn read(app: &Router, uri: &str, media_type: &str) -> String {
    let (status, said) = send_body(app, common::req("GET", uri).accept(media_type).build()).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {said}");
    said
}

/// The leaves an AQL path through the entry's `data` finds.
async fn leaves(app: &Router) -> Value {
    let q = "SELECT g/data/items[at0001]/value/value FROM EHR e CONTAINS COMPOSITION c \
             CONTAINS GENERIC_ENTRY g";
    let query =
        common::req("POST", format!("{BASE}/query/aql")).json(json!({ "q": q }).to_string());
    let (status, answer) = common::send_json(app, query.build()).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    answer["rows"].clone()
}

/// Under `stable` the form of RM 1.1.0 is stored by each door and read as it was
/// sent; a server that then runs `development` reads it still, and writes none.
#[tokio::test]
async fn the_released_generic_entry_is_written_under_stable_and_read_under_both() {
    let db = common::test_db().await;
    let stable = common::router_for_profile(SpecProfile::Stable, &db.pool()).await;
    let development = common::router_for_profile(SpecProfile::Development, &db.pool()).await;
    let ehr = common::create_ehr(&stable).await;
    let compositions = format!("{BASE}/ehr/{ehr}/composition");
    let contributions = format!("{BASE}/ehr/{ehr}/contribution");
    let (whole, json_type) = (("application/json", "532"), "application/json");

    let (status, said) = post(&stable, &compositions, whole, released().to_string()).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let stored: Value = serde_json::from_str(&said).expect("the COMPOSITION");
    assert_eq!(stored["content"], released()["content"], "stored as sent");
    let uid = stored["uid"]["value"].as_str().expect("a uid");
    let (at, versioned) = (
        format!("{compositions}/{uid}"),
        format!(
            "{BASE}/ehr/{ehr}/versioned_composition/{}/version/{uid}",
            uid.split("::").next().expect("an object id")
        ),
    );
    for app in [&stable, &development] {
        let body: Value =
            serde_json::from_str(&read(app, &at, json_type).await).expect("a document");
        assert_eq!(body["content"], released()["content"]);
        for uri in [&at, &versioned] {
            let xml = read(app, uri, "application/xml").await;
            assert!(xml.contains(LEAF), "{uri}: {xml}");
        }
        assert_eq!(leaves(app).await, json!([[LEAF]]));
    }

    let sent_as_xml = read(&stable, &at, "application/xml").await;
    let mut draft = released();
    draft.as_object_mut().expect("an object").remove("composer");
    let member = contribution(&released()).to_string();
    for (to, how, body) in [
        (&compositions, ("application/xml", "532"), sent_as_xml),
        (
            &compositions,
            ("application/json", "553"),
            draft.to_string(),
        ),
        (&contributions, whole, member.clone()),
    ] {
        let (status, said) = post(&stable, to, how, body).await;
        assert_eq!(status, StatusCode::CREATED, "{to} {how:?}: {said}");
    }
    assert_eq!(
        leaves(&stable).await,
        json!([[LEAF], [LEAF], [LEAF], [LEAF]])
    );

    for (to, state, body) in [
        (&compositions, "532", released().to_string()),
        (&compositions, "553", draft.to_string()),
        (&contributions, "532", member),
    ] {
        let (status, said) = post(&development, to, (json_type, state), body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{to}: {said}");
        for named in ["data", "RM 1.1.0", "`development` (RM 1.2.0)"] {
            assert!(said.contains(named), "{named}: {said}");
        }
    }
    let (status, said) = post(&development, &compositions, whole, later().to_string()).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
}

/// RM common master06 §The Copy Operation: one version is the unit of copying
/// and "is never modified". An extract of both forms is imported whole, and the
/// answer counts the version a commit would have refused.
#[tokio::test]
async fn an_extract_of_both_forms_is_imported_and_the_refused_one_is_told() {
    let db = common::test_db().await;
    let stable = common::router_for_profile(SpecProfile::Stable, &db.pool()).await;
    let source = common::router_for_profile(SpecProfile::Development, &db.pool()).await;
    let ehr = common::create_ehr(&stable).await;
    let compositions = format!("{BASE}/ehr/{ehr}/composition");
    let whole = ("application/json", "532");
    for (app, body) in [(&stable, released()), (&source, later())] {
        let (status, said) = post(app, &compositions, whole, body.to_string()).await;
        assert_eq!(status, StatusCode::CREATED, "{said}");
    }
    let exported = read(
        &source,
        &format!("{EXT}/message/export/{ehr}"),
        "application/json",
    )
    .await;

    // The same two versions in canonical XML: the typed extract writes one form alone,
    // so the class of one is named in the text.
    let typed = openehr_its::json::from_canonical_json::<Extract>(
        &exported.replace("ITEM_TREE", "CLUSTER"),
    )
    .expect("the EXTRACT");
    let xml = openehr_its::xml::runtime::to_xml(
        &typed,
        "extract",
        openehr_its::xml::runtime::Namespace::V2,
    )
    .expect("the XML");
    let [later_class, released_class] =
        ["CLUSTER", "ITEM_TREE"].map(|c| format!("xsi:type=\"{c}\""));
    assert_eq!(xml.matches(&later_class).count(), 2, "{xml}");
    let mixed = xml.replacen(&later_class, &released_class, 1);

    for (media_type, extract) in [("application/json", exported), ("application/xml", mixed)] {
        let (how, other) = ((media_type, "532"), common::test_db().await);
        let target = common::router_for_profile(SpecProfile::Development, &other.pool()).await;
        let check = format!("{EXT}/message/import-check");
        let (status, said) = post(&target, &check, how, extract.clone()).await;
        assert_eq!(status, StatusCode::OK, "{media_type}: {said}");
        assert_eq!(said.matches("\"invalid\"").count(), 1, "{said}");
        assert!(said.contains("RM 1.1.0"), "the release is named: {said}");

        let import = format!("{EXT}/message/import");
        let (status, said) = post(&target, &import, how, extract).await;
        assert_eq!(status, StatusCode::CREATED, "{media_type}: {said}");
        assert_eq!(
            leaves(&target).await,
            json!([[LEAF], [LEAF]]),
            "{media_type}"
        );
    }
}

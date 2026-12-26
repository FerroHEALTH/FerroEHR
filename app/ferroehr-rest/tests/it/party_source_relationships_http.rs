// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! End-to-end HTTP tests of the standalone relationships a party read shows
//! in `PARTY.relationships` (#7190), through the assembled router over a real
//! `FerroEhrService` on a real `PostgreSQL` (auth disabled).
//!
//! RM demographic `master02-demographic_package.adoc` §Party Relationships
//! stores a relationship in the data of its source party, and
//! `PARTY_RELATIONSHIP.Source_valid` asks that the source's `relationships`
//! hold it; a relationship of its own is shown there, as it stands now or as
//! it stood at the commit of the version a read addresses (draft access
//! control package, conformance point AC-8).

use axum::Router;
use http::StatusCode;
use serde_json::{Value, json};

use ferroehr::config::profile::SpecProfile;

use crate::common;
use crate::common::{EXT, send_body};

const BASE: &str = "/ferroehr/rest/openehr/v1";

/// A spec-valid PERSON named `name`.
fn person(name: &str) -> Value {
    json!({
        "_type": "PERSON",
        "archetype_node_id": "openEHR-DEMOGRAPHIC-PERSON.person.v1",
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                              "value": "openEHR-DEMOGRAPHIC-PERSON.person.v1" },
            "rm_version": "1.1.0" },
        "name": { "_type": "DV_TEXT", "value": name },
        "identities": [{
            "_type": "PARTY_IDENTITY",
            "archetype_node_id": "at0001",
            "name": { "_type": "DV_TEXT", "value": "legal name" },
            "details": {
                "_type": "ITEM_TREE",
                "archetype_node_id": "at0002",
                "name": { "_type": "DV_TEXT", "value": "structure" },
                "items": [{
                    "_type": "ELEMENT",
                    "archetype_node_id": "at0003",
                    "name": { "_type": "DV_TEXT", "value": "family" },
                    "value": { "_type": "DV_TEXT", "value": name }
                }]
            }
        }]
    })
}

/// A standalone relationship from the PERSON `source` to the PERSON `target`.
fn relationship(source: &str, target: &str) -> Value {
    json!({
        "_type": "PARTY_RELATIONSHIP",
        "archetype_node_id": "openEHR-DEMOGRAPHIC-PARTY_RELATIONSHIP.relationship.v1",
        "name": { "_type": "DV_TEXT", "value": "parent-of" },
        "source": { "_type": "PARTY_REF", "namespace": "demographic", "type": "PERSON",
                    "id": { "_type": "HIER_OBJECT_ID", "value": source } },
        "target": { "_type": "PARTY_REF", "namespace": "demographic", "type": "PERSON",
                    "id": { "_type": "HIER_OBJECT_ID", "value": target } }
    })
}

/// The versioned-object uuid of an `OBJECT_VERSION_ID`.
fn vo_of(ovid: &str) -> String {
    ovid.split("::").next().expect("vo uuid").to_owned()
}

/// Sends a canonical-JSON write asking for its representation, and returns
/// the `OBJECT_VERSION_ID` the body carries, with the body.
async fn written(app: &Router, request: http::Request<axum::body::Body>) -> (String, Value) {
    let (status, text) = send_body(app, request).await;
    assert!(status.is_success(), "{status}: {text}");
    let body: Value = serde_json::from_str(&text).expect("a JSON body");
    let ovid = body
        .pointer("/uid/value")
        .and_then(Value::as_str)
        .expect("uid.value")
        .to_owned();
    (ovid, body)
}

/// `POST`s `body` to `path`, asking for its representation.
async fn create(app: &Router, path: &str, body: &Value) -> (String, Value) {
    written(
        app,
        common::req("POST", path)
            .accept("application/json")
            .prefer_representation()
            .json(body.to_string())
            .build(),
    )
    .await
}

/// Updates the PERSON `previous` names with `body`, asking for its
/// representation.
async fn update(app: &Router, previous: &str, body: &Value) -> (String, Value) {
    written(
        app,
        common::req(
            "PUT",
            format!("{BASE}/demographic/person/{}", vo_of(previous)),
        )
        .accept("application/json")
        .prefer_representation()
        .if_match(format!("\"{previous}\""))
        .json(body.to_string())
        .build(),
    )
    .await
}

/// A JSON `GET` of `path`, which must answer `200`.
async fn get_json(app: &Router, path: &str) -> Value {
    let (status, text) = send_body(
        app,
        common::req("GET", path).accept("application/json").build(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    serde_json::from_str(&text).expect("a JSON body")
}

/// The `uid` of each relationship `party` shows.
fn shown(party: &Value) -> Vec<String> {
    party
        .get("relationships")
        .and_then(Value::as_array)
        .map_or_default(|list| {
            list.iter()
                .filter_map(|one| one.pointer("/uid/value").and_then(Value::as_str))
                .map(str::to_owned)
                .collect()
        })
}

/// A source PERSON at version 1, then a relationship of its own from it to a
/// target, then the source at version 2: the source's two versions and the
/// relationship's `OBJECT_VERSION_ID`.
async fn related(app: &Router) -> (String, String, String) {
    let (source_v1, _) = create(
        app,
        &format!("{BASE}/demographic/person"),
        &person("Source"),
    )
    .await;
    let (target, _) = create(
        app,
        &format!("{BASE}/demographic/person"),
        &person("Target"),
    )
    .await;
    let (held, _) = create(
        app,
        &format!("{EXT}/demographic/party_relationship"),
        &relationship(&vo_of(&source_v1), &vo_of(&target)),
    )
    .await;
    let (source_v2, written) = update(app, &source_v1, &person("Source")).await;
    assert_eq!(
        shown(&written),
        vec![held.clone()],
        "the update representation is the document its version read serves: {written}"
    );
    (source_v1, source_v2, held)
}

#[tokio::test]
async fn a_party_read_shows_the_relationships_whose_source_it_is() {
    for profile in [SpecProfile::Stable, SpecProfile::Development] {
        let db = common::test_db().await;
        let app = common::router_for_profile(profile, &db.pool()).await;
        let (_, source_v2, held) = related(&app).await;
        let source = vo_of(&source_v2);
        let current = get_json(&app, &format!("{BASE}/demographic/person/{source}")).await;
        assert_eq!(
            shown(&current),
            vec![held.clone()],
            "{profile:?}: {current}"
        );
        assert_eq!(
            current["relationships"][0]["source"]["id"]["value"],
            json!(source),
            "{profile:?}: the source party holds it (Source_valid)"
        );
    }
}

#[tokio::test]
async fn a_version_read_shows_the_relationships_of_its_own_commit() {
    let db = common::test_db().await;
    let app = common::router_for_profile(SpecProfile::Development, &db.pool()).await;
    let (source_v1, source_v2, held) = related(&app).await;
    let at = |ovid: &str| format!("{BASE}/demographic/person/{ovid}");

    let v1 = get_json(&app, &at(&source_v1)).await;
    assert!(
        shown(&v1).is_empty(),
        "committed before the relationship: {v1}"
    );
    let v2 = get_json(&app, &at(&source_v2)).await;
    assert_eq!(shown(&v2), vec![held.clone()], "{v2}");
    let version = get_json(
        &app,
        &format!(
            "{BASE}/demographic/versioned_party/{}/version/{source_v2}",
            vo_of(&source_v2)
        ),
    )
    .await;
    assert_eq!(shown(&version["data"]), vec![held], "{version}");
}

#[tokio::test]
async fn a_deleted_relationship_leaves_the_current_read() {
    let db = common::test_db().await;
    let app = common::router_for_profile(SpecProfile::Development, &db.pool()).await;
    let (_, source_v2, held) = related(&app).await;
    let (status, text) = send_body(
        &app,
        common::req(
            "DELETE",
            format!("{EXT}/demographic/party_relationship/{held}"),
        )
        .build(),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let source = vo_of(&source_v2);
    let current = get_json(&app, &format!("{BASE}/demographic/person/{source}")).await;
    assert!(current.get("relationships").is_none(), "{current}");
    let v2 = get_json(&app, &format!("{BASE}/demographic/person/{source_v2}")).await;
    assert_eq!(shown(&v2), vec![held], "its version still shows it: {v2}");
}

#[tokio::test]
async fn an_xml_read_shows_the_relationships_too() {
    for profile in [SpecProfile::Stable, SpecProfile::Development] {
        let db = common::test_db().await;
        let app = common::router_for_profile(profile, &db.pool()).await;
        let (_, source_v2, held) = related(&app).await;
        let (status, text) = send_body(
            &app,
            common::req(
                "GET",
                format!("{BASE}/demographic/person/{}", vo_of(&source_v2)),
            )
            .accept("application/xml")
            .build(),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{profile:?}: {text}");
        assert!(
            text.contains("relationships") && text.contains(&held),
            "{profile:?}: {text}"
        );
    }
}

/// The rows the AQL query `aql` answers for `parameters`.
async fn rows(app: &Router, aql: &str, parameters: Value) -> Vec<Value> {
    let (status, text) = send_body(
        app,
        common::req("POST", format!("{BASE}/query/aql"))
            .accept("application/json")
            .json(json!({ "q": aql, "query_parameters": parameters }).to_string())
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{aql}: {text}");
    let mut set: Value = serde_json::from_str(&text).expect("a RESULT_SET");
    match set["rows"].take() {
        Value::Array(rows) => rows,
        other => panic!("{aql}: no rows: {other}"),
    }
}

/// A query rooted at `PARTY` reads what the party's version holds, so a
/// relationship of its own is in no such row, in neither direction; one
/// rooted at `PARTY_RELATIONSHIP` finds it from either end (#8114).
#[tokio::test]
async fn a_party_query_leaves_out_what_a_party_read_shows() {
    let db = common::test_db().await;
    let app = common::router_for_profile(SpecProfile::Development, &db.pool()).await;
    let (_, source_v2, held) = related(&app).await;
    let source = vo_of(&source_v2);
    let current = get_json(&app, &format!("{BASE}/demographic/person/{source}")).await;
    assert_eq!(shown(&current), vec![held.clone()], "the read: {current}");
    let target = current["relationships"][0]["target"]["id"]["value"].clone();

    let party = rows(
        &app,
        "SELECT p FROM PARTY p WHERE p/uid/value LIKE $uid",
        json!({ "uid": format!("{source}::*") }),
    )
    .await;
    assert_eq!(party.len(), 1, "{party:?}");
    assert!(shown(&party[0][0]).is_empty(), "the query: {party:?}");
    let holders = rows(
        &app,
        "SELECT p FROM PARTY p WHERE p/relationships/target/id/value = $party",
        json!({ "party": target.clone() }),
    )
    .await;
    assert!(holders.is_empty(), "the reverse query: {holders:?}");

    for (end, party) in [("source", json!(source)), ("target", target)] {
        let found = rows(
            &app,
            &format!(
                "SELECT r/uid/value FROM PARTY_RELATIONSHIP r WHERE r/{end}/id/value = $party"
            ),
            json!({ "party": party }),
        )
        .await;
        assert_eq!(found, vec![json!([held])], "by its {end}");
    }

    let versions = rows(
        &app,
        "SELECT v/uid/value FROM VERSION v[ALL_VERSIONS] CONTAINS PARTY_RELATIONSHIP r \
         WHERE r/source/id/value = $party",
        json!({ "party": source }),
    )
    .await;
    assert_eq!(versions, vec![json!([held])], "every version of it");

    // The viewer pages the relationships stored on their own, and counts them with a DISTINCT.
    let page = |offset: usize| {
        format!(
            "SELECT r FROM PARTY_RELATIONSHIP r \
             WHERE r/source/id/value = $party OR r/target/id/value = $party \
             ORDER BY r/uid/value LIMIT 25 OFFSET {offset}"
        )
    };
    let first = rows(&app, &page(0), json!({ "party": source })).await;
    assert_eq!(first.len(), 1, "{first:?}");
    assert_eq!(first[0][0]["uid"]["value"], json!(held), "{first:?}");
    let next = rows(&app, &page(1), json!({ "party": source })).await;
    assert!(next.is_empty(), "{next:?}");
    let counted = rows(
        &app,
        "SELECT DISTINCT r/uid/value, r/source/id/value FROM PARTY_RELATIONSHIP r \
         WHERE r/source/id/value = $p0 OR r/source/id/value = $p1",
        json!({ "p0": source, "p1": vo_of(&held) }),
    )
    .await;
    assert_eq!(counted, vec![json!([held, source])]);
}

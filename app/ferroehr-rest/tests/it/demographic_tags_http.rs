// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! End-to-end HTTP tests for the demographic `ITEM_TAG` wire (#389): the
//! released dual-form `uid_based_id` addresses DISTINCT tag
//! collections (the `VERSIONED_PARTY` container vs ONE of its VERSIONs — the
//! disjointness law of RM `common.item_tag` `ITEM_TAG.target`), the tags
//! GET/DELETE 404 on a nonexistent / wrong-kind target
//! (`404_unknown_uid_based_id.yaml`; the kind-checked-routes law), both
//! write-wrapper request headers land on their own collections, the RM target
//! shape is the bare `UID_BASED_ID`, and the `owner_id` follows the released
//! examples' `{namespace: local, type: SYSTEM}` shape.
use axum::Router;
use http::{StatusCode, header};
use serde_json::{Value, json};

use crate::common;
use crate::common::EXT;
use crate::common::send;

const BASE: &str = "/ferroehr/rest/openehr/v1";

pub(crate) fn person_body() -> Value {
    json!({
        "_type": "PERSON",
        "name": { "_type": "DV_TEXT", "value": "PERSON" },
        "archetype_node_id": "openEHR-DEMOGRAPHIC-PERSON.person.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                              "value": "openEHR-DEMOGRAPHIC-PERSON.person.v1" },
            "rm_version": "1.1.0"
        },
        "identities": [{
            "_type": "PARTY_IDENTITY",
            "name": { "_type": "DV_TEXT", "value": "legal identity" },
            "archetype_node_id": "at0002",
            "details": {
                "_type": "ITEM_TREE",
                "name": { "_type": "DV_TEXT", "value": "tree" },
                "archetype_node_id": "at0003",
                "items": [{
                    "_type": "ELEMENT",
                    "name": { "_type": "DV_TEXT", "value": "name" },
                    "archetype_node_id": "at0004",
                    "value": { "_type": "DV_TEXT", "value": "Jane Doe" }
                }]
            }
        }]
    })
}

/// Create a person, returning its full `version_uid` (from the create `ETag`).
async fn create_person(app: &Router) -> String {
    let req = common::req("POST", format!("{BASE}/demographic/person"))
        .json(person_body().to_string())
        .build();
    let (status, h, body) = send(app, req).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    h.get(header::ETAG)
        .and_then(|v| v.to_str().ok())
        .expect("ETag")
        .trim_start_matches("W/")
        .trim_matches('"')
        .to_owned()
}

fn vo_of(ovid: &str) -> &str {
    ovid.split("::").next().expect("vo uuid")
}

async fn put_tags(app: &Router, uid: &str, tags: Value) -> (StatusCode, String) {
    let req = common::req("PUT", format!("{BASE}/demographic/person/{uid}/tags"))
        .prefer_representation()
        .json(tags.to_string())
        .build();
    let (status, _h, body) = send(app, req).await;
    (status, body)
}

async fn get_tags(app: &Router, kind: &str, uid: &str) -> (StatusCode, String) {
    let req = common::req("GET", format!("{BASE}/demographic/{kind}/{uid}/tags"))
        .accept("application/json")
        .build();
    let (status, _h, body) = send(app, req).await;
    (status, body)
}

fn keys(body: &str) -> Vec<String> {
    serde_json::from_str::<Vec<Value>>(body)
        .unwrap_or_default()
        .iter()
        .filter_map(|t| t.get("key").and_then(Value::as_str).map(str::to_owned))
        .collect()
}

// ── the dual-form uid addresses DISTINCT collections ─────────────────────────

#[tokio::test]
async fn container_and_version_tag_collections_are_disjoint() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let ovid = create_person(&app).await;
    let vo = vo_of(&ovid).to_owned();

    // Container-addressed PUT and version-addressed PUT write different sets.
    let (status, body) = put_tags(&app, &vo, json!([{ "key": "container-tag" }])).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = put_tags(&app, &ovid, json!([{ "key": "version-tag" }])).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Each addressing form reads back exactly its own collection (the released
    // dual-form sentence: the container form addresses the VERSIONED_PARTY
    // container, the version form that VERSION).
    let (status, body) = get_tags(&app, "person", &vo).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(keys(&body), vec!["container-tag"], "container collection");
    let (status, body) = get_tags(&app, "person", &ovid).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(keys(&body), vec!["version-tag"], "version collection");

    // A version-addressed tag's target is the OBJECT_VERSION_ID; the
    // container's is the HIER_OBJECT_ID (RM item_tag.adoc target shape).
    let tags: Vec<Value> = serde_json::from_str(&body).unwrap();
    assert_eq!(
        tags[0]["target"]["_type"], "OBJECT_VERSION_ID",
        "version-addressed target is an OBJECT_VERSION_ID: {tags:?}"
    );
    // owner_id follows the released examples' shape.
    assert_eq!(tags[0]["owner_id"]["namespace"], "local");
    assert_eq!(tags[0]["owner_id"]["type"], "SYSTEM");

    // Deleting by key on the VERSION leaves the container collection intact.
    let req = common::req(
        "DELETE",
        format!("{BASE}/demographic/person/{ovid}/tags/version-tag"),
    )
    .build();
    let (status, _h, body) = send(&app, req).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (_s, body) = get_tags(&app, "person", &vo).await;
    assert_eq!(keys(&body), vec!["container-tag"], "container survives");
    let (_s, body) = get_tags(&app, "person", &ovid).await;
    assert!(keys(&body).is_empty(), "version collection cleared");
}

/// A party's version is named by all three parts of its id (RM common master06
/// §Distributed Versioning), so a tag on it under another system is refused on
/// every operation, and so is a list with one tag twice.
#[tokio::test]
async fn a_party_tag_needs_a_version_that_exists_and_one_value() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let ovid = create_person(&app).await;
    let foreign = format!("{}::other.example.org::1", vo_of(&ovid));
    let (status, body) = put_tags(&app, &foreign, json!([{ "key": "seen" }])).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, body) = get_tags(&app, "person", &foreign).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let req = common::req(
        "DELETE",
        format!("{BASE}/demographic/person/{foreign}/tags/seen"),
    )
    .build();
    let (status, _h, body) = send(&app, req).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    let (status, body) = put_tags(
        &app,
        &ovid,
        json!([{ "key": "seen", "value": "a" }, { "key": "seen", "value": "b" }]),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (_s, body) = get_tags(&app, "person", &ovid).await;
    assert!(keys(&body).is_empty(), "nothing is stored: {body}");
}

/// The demographic list has the same `ETag` and honours `If-Match` as the EHR
/// one does (ITS-REST overview §"If-Match and accidental overwrites"), and the
/// container's list and the version's have a state each.
#[tokio::test]
async fn a_party_tag_put_over_a_list_that_changed_is_refused() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let ovid = create_person(&app).await;
    let vo = vo_of(&ovid).to_owned();
    let uri = format!("{BASE}/demographic/person/{vo}/tags");
    let (status, h, _body) = send(&app, common::req("GET", uri.clone()).build()).await;
    assert_eq!(status, StatusCode::OK);
    let read = h.get(header::ETAG).expect("the list has an ETag").clone();

    let write = |key: &str| {
        common::req("PUT", uri.clone())
            .header(header::IF_MATCH, read.clone())
            .json(json!([{ "key": key }]).to_string())
            .build()
    };
    let (status, _) = put_tags(&app, &ovid, json!([{ "key": "of-the-version" }])).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _h, body) = send(&app, write("first")).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, _h, body) = send(&app, write("second")).await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED, "{body}");
    let (_status, body) = get_tags(&app, "person", &vo).await;
    assert_eq!(keys(&body), vec!["first"]);
}

// ── the tags GET/DELETE gate the addressed target ────────────────────────────

#[tokio::test]
async fn tags_get_on_unknown_party_is_404() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let (status, body) = get_tags(&app, "person", "00000000-0000-4000-8000-000000000000").await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "404_unknown_uid_based_id: 'returned when the uid_based_id does not \
         exist' — never an empty 200 list: {body}"
    );
}

#[tokio::test]
async fn tags_routes_are_kind_checked() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let ovid = create_person(&app).await;
    let vo = vo_of(&ovid).to_owned();
    // A person's container addressed through the agent tag route → 404
    // (the kind-checked-routes law; five kinds).
    let (status, body) = get_tags(&app, "agent", &vo).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    // DELETE through the wrong kind must not reach the tags either.
    let (status, body) = put_tags(&app, &vo, json!([{ "key": "t" }])).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let req = common::req("DELETE", format!("{BASE}/demographic/agent/{vo}/tags/t")).build();
    let (status, _h, body) = send(&app, req).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (_s, body) = get_tags(&app, "person", &vo).await;
    assert_eq!(keys(&body), vec!["t"], "the tag survived the foreign route");
}

#[tokio::test]
async fn tags_get_on_unknown_version_is_404() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let ovid = create_person(&app).await;
    let vo = vo_of(&ovid);
    let system = ovid.split("::").nth(1).expect("system id");
    let (status, body) = get_tags(&app, "person", &format!("{vo}::{system}::99")).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a version-addressed target must name an existing version: {body}"
    );
}

// ── the write-wrapper headers land on their own collections ─────────────────

#[tokio::test]
async fn wrapper_headers_write_distinct_collections_on_update() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let v1 = create_person(&app).await;
    let vo = vo_of(&v1).to_owned();
    // The released update declares `openehr-version-item-tag`; its prose says
    // "`openehr-item-tag` or `openehr-version-item-tag`" — both are accepted,
    // each addressing its own target.
    let put = common::req("PUT", format!("{BASE}/demographic/person/{vo}"))
        .if_match(format!("\"{v1}\""))
        .header("openehr-item-tag", "key=\"container-side\"")
        .header("openehr-version-item-tag", "key=\"version-side\"")
        .json(person_body().to_string())
        .build();
    let (status, h, body) = send(&app, put).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let v2 = h
        .get(header::ETAG)
        .and_then(|v| v.to_str().ok())
        .expect("ETag")
        .trim_start_matches("W/")
        .trim_matches('"')
        .to_owned();
    // The response echoes each header with its own stored set.
    let item = h
        .get("openehr-item-tag")
        .and_then(|v| v.to_str().ok())
        .expect("openehr-item-tag echoed");
    let version = h
        .get("openehr-version-item-tag")
        .and_then(|v| v.to_str().ok())
        .expect("openehr-version-item-tag echoed");
    assert!(item.contains("container-side"), "{item}");
    assert!(version.contains("version-side"), "{version}");
    // And the dedicated routes see the same split.
    let (_s, body) = get_tags(&app, "person", &vo).await;
    assert_eq!(keys(&body), vec!["container-side"]);
    let (_s, body) = get_tags(&app, "person", &v2).await;
    assert_eq!(keys(&body), vec!["version-side"]);
}

// ── the extension relationship delete echoes the latest version on 409 ──────

#[tokio::test]
async fn relationship_stale_delete_conflict_echoes_latest_etag() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let source = create_person(&app).await;
    let target = create_person(&app).await;
    let rel = json!({
        "_type": "PARTY_RELATIONSHIP",
        "name": { "_type": "DV_TEXT", "value": "PARTY_RELATIONSHIP" },
        "archetype_node_id": "openEHR-DEMOGRAPHIC-PARTY_RELATIONSHIP.relationship.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                "value": "openEHR-DEMOGRAPHIC-PARTY_RELATIONSHIP.relationship.v1" },
            "rm_version": "1.1.0"
        },
        "source": { "_type": "PARTY_REF", "namespace": "demographic", "type": "PERSON",
            "id": { "_type": "HIER_OBJECT_ID", "value": vo_of(&source) } },
        "target": { "_type": "PARTY_REF", "namespace": "demographic", "type": "PERSON",
            "id": { "_type": "HIER_OBJECT_ID", "value": vo_of(&target) } }
    });
    let req = common::req("POST", format!("{EXT}/demographic/party_relationship"))
        .json(rel.to_string())
        .build();
    let (status, h, body) = send(&app, req).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let r1 = h
        .get(header::ETAG)
        .and_then(|v| v.to_str().ok())
        .expect("ETag")
        .trim_start_matches("W/")
        .trim_matches('"')
        .to_owned();
    // Supersede r1.
    let put = common::req(
        "PUT",
        format!("{EXT}/demographic/party_relationship/{}", vo_of(&r1)),
    )
    .if_match(format!("\"{r1}\""))
    .json(rel.to_string())
    .build();
    let (status, h, body) = send(&app, put).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let r2 = h
        .get(header::ETAG)
        .and_then(|v| v.to_str().ok())
        .expect("ETag")
        .trim_start_matches("W/")
        .trim_matches('"')
        .to_owned();
    // Delete at the superseded uid → 409 + the latest version's ETag,
    // matching the party delete this extension mirrors.
    let del = common::req(
        "DELETE",
        format!("{EXT}/demographic/party_relationship/{r1}"),
    )
    .build();
    let (status, h, body) = send(&app, del).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let echoed = h
        .get(header::ETAG)
        .and_then(|v| v.to_str().ok())
        .expect("409 echoes ETag")
        .trim_start_matches("W/")
        .trim_matches('"')
        .to_owned();
    assert_eq!(echoed, r2, "the latest version_uid rides the 409 ETag");
}

// ── the ITEM_TAG identity is the (key, target_path) PAIR ─────────────────────

/// Two same-key tags on different `target_paths` coexist on one party target and
/// the PUT round-trips both — ITS-REST overview `Requests_and_responses.md`
/// §openehr-item-tag and openehr-version-item-tag ("uniquely identified by
/// their `key` and `target_path` pair attributes"); RM common master07-tags.
#[tokio::test]
async fn same_key_tags_on_different_target_paths_coexist() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let ovid = create_person(&app).await;
    let vo = vo_of(&ovid).to_owned();
    let (status, body) = put_tags(
        &app,
        &vo,
        serde_json::json!([
            { "key": "flag", "value": "a" },
            { "key": "flag", "value": "b", "target_path": "/details" }
        ]),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = get_tags(&app, "person", &vo).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let tags: Vec<Value> = serde_json::from_str(&body).unwrap();
    assert_eq!(
        tags.len(),
        2,
        "both (key, target_path) identities persist: {body}"
    );
    assert!(
        tags.iter().all(|t| t["key"] == "flag"),
        "the shared key survives on both: {body}"
    );
    let paths: Vec<Option<&str>> = tags
        .iter()
        .map(|t| t.get("target_path").and_then(Value::as_str))
        .collect();
    assert!(
        paths.contains(&None) && paths.contains(&Some("/details")),
        "the two identities are distinguished by target_path: {body}"
    );
}

/// A party of `kind` (`agent`, `group`, `organisation`, `person`, `role`), the
/// PERSON body retyped; a ROLE also names its performer, the Actor container
/// `performer` (RM demographic `role.adoc` `performer`).
fn party_body(kind: &str, performer: &str) -> Value {
    let rm_type = kind.to_uppercase();
    let archetype = format!("openEHR-DEMOGRAPHIC-{rm_type}.{kind}.v1");
    let mut body = person_body();
    let map = body.as_object_mut().expect("party object");
    map.insert("_type".to_owned(), json!(rm_type));
    map.insert("archetype_node_id".to_owned(), json!(archetype));
    map.insert(
        "archetype_details".to_owned(),
        json!({
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
            "rm_version": "1.1.0"
        }),
    );
    if kind == "role" {
        map.insert(
            "performer".to_owned(),
            json!({
                "_type": "PARTY_REF", "namespace": "demographic", "type": "PERSON",
                "id": { "_type": "HIER_OBJECT_ID", "value": performer }
            }),
        );
    }
    body
}

/// A tag update with `Prefer: return=identifier` answers `200` with the stored
/// tag list on every party kind (owner decision on #4475; the release is silent
/// on a tag collection's identifier and RFC 7240 §4.2 lets the server choose).
#[tokio::test]
async fn a_party_tag_put_preferring_an_identifier_answers_the_stored_list() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let mut performer = String::new();
    for kind in ["agent", "group", "organisation", "person", "role"] {
        let req = common::req("POST", format!("{BASE}/demographic/{kind}"))
            .json(party_body(kind, &performer).to_string())
            .build();
        let (status, h, body) = send(&app, req).await;
        assert_eq!(status, StatusCode::CREATED, "{kind}: {body}");
        let ovid = h
            .get(header::ETAG)
            .and_then(|v| v.to_str().ok())
            .expect("ETag")
            .trim_start_matches("W/")
            .trim_matches('"')
            .to_owned();
        if kind == "person" {
            performer = vo_of(&ovid).to_owned();
        }
        let req = common::req(
            "PUT",
            format!("{BASE}/demographic/{kind}/{}/tags", vo_of(&ovid)),
        )
        .header("Prefer", "return=identifier")
        .json(json!([{ "key": "reviewed" }]).to_string())
        .build();
        let (status, h, body) = send(&app, req).await;
        assert_eq!(status, StatusCode::OK, "{kind}: {body}");
        assert_eq!(
            h.get("preference-applied").and_then(|v| v.to_str().ok()),
            Some("return=identifier"),
            "{kind}"
        );
        assert_eq!(keys(&body), vec!["reviewed".to_owned()], "{kind}: {body}");
    }
}

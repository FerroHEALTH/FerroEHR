// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The scope of what an EHR Extract does: a container of an import into an EHR
//! needs what the route that makes its change alone needs, the parties of an
//! extract need what the DEMOGRAPHIC API asks, and an archetype that replaces
//! another needs an update (master08 §Resource Scopes; the draft names none of
//! these routes, so the rules are our own design).

use http::{StatusCode, header};
use serde_json::{Value, json};

use crate::commit_set_rules_http::{
    FIRST, SECOND, attested, coded, event, folder, modification, next,
};
use crate::common::{self, BASE, EXT, req, send};
use crate::demographic_http::person_body;
use crate::smart_contribution_http::{CREATE, World};

/// The product scope, which opens the DEMOGRAPHIC API.
const PRODUCT: &str = "__ferroehr.platform";

/// The object a version uid names.
fn object(uid: &str) -> &str {
    uid.split("::").next().expect("an object id")
}

/// The received version `uid` of `data`, made at the hour `hour`, or a deletion
/// without `data`.
pub(crate) fn received(uid: &str, hour: u8, data: Option<&Value>) -> Value {
    let (state, change) = match data {
        Some(_) => (coded("532", "complete"), coded("251", "modification")),
        None => (coded("523", "deleted"), coded("523", "deleted")),
    };
    let mut version = json!({
        "_type": "ORIGINAL_VERSION",
        "uid": { "_type": "OBJECT_VERSION_ID", "value": uid },
        "lifecycle_state": state,
        "contribution": { "_type": "OBJECT_REF", "namespace": "local", "type": "CONTRIBUTION",
            "id": { "_type": "HIER_OBJECT_ID", "value": uuid::Uuid::now_v7().to_string() } },
        "commit_audit": {
            "_type": "AUDIT_DETAILS",
            "system_id": "source.example",
            "time_committed": { "_type": "DV_DATE_TIME",
                "value": format!("2026-01-02T{hour:02}:00:00Z") },
            "change_type": change,
            "committer": { "_type": "PARTY_IDENTIFIED", "name": "Source" }
        }
    });
    if let Some(data) = data {
        version["data"] = data.clone();
    }
    version
}

/// The content item of the class `class` that holds `versions` of one object.
pub(crate) fn item(class: &str, versions: &[Value]) -> Value {
    let uid = versions[0]["uid"]["value"].as_str().expect("a version uid");
    json!({
        "_type": "OPENEHR_CONTENT_ITEM",
        "name": { "_type": "DV_TEXT", "value": "item" },
        "archetype_node_id": "OPENEHR_CONTENT_ITEM",
        "is_primary": true,
        "item": {
            "_type": class,
            "uid": { "_type": "HIER_OBJECT_ID", "value": object(uid) },
            "owner_id": { "_type": "OBJECT_REF", "namespace": "local", "type": "SYSTEM",
                "id": { "_type": "HIER_OBJECT_ID", "value": "source.example" } },
            "time_created": { "_type": "DV_DATE_TIME", "value": "2026-01-02T00:00:00Z" },
            "total_version_count": versions.len(),
            "extract_version_count": versions.len(),
            "versions": versions
        }
    })
}

/// The item of one version of a COMPOSITION.
fn composition(uid: &str, data: Option<&Value>) -> Value {
    item("X_VERSIONED_COMPOSITION", &[received(uid, 9, data)])
}

/// The first version of an object no store holds.
pub(crate) fn unheld() -> String {
    format!("{}::source.example::1", uuid::Uuid::now_v7())
}

/// The EXTRACT of `items`.
pub(crate) fn extract(items: &[Value]) -> Value {
    json!({
        "_type": "EXTRACT",
        "name": { "_type": "DV_TEXT", "value": "EHR Extract" },
        "archetype_node_id": "EXTRACT",
        "system_id": { "_type": "HIER_OBJECT_ID", "value": "source.example" },
        "time_created": { "_type": "DV_DATE_TIME", "value": "2026-01-02T12:00:00Z" },
        "sequence_nr": 1,
        "chapters": [{
            "_type": "EXTRACT_CHAPTER",
            "name": { "_type": "DV_TEXT", "value": "openEHR content" },
            "archetype_node_id": "EXTRACT_CHAPTER",
            "items": items
        }]
    })
}

/// Sends `body` to the extension route `path` under `scope`: the status, whether
/// the answer carries the challenge of a scope refusal, and what it says.
async fn sent(
    world: &World,
    path: &str,
    scope: &str,
    (kind, body): (&str, String),
) -> (StatusCode, bool, String) {
    let request = req("POST", format!("{EXT}{path}"))
        .auth(world.bearer(scope))
        .header(header::CONTENT_TYPE, kind)
        .body(body)
        .build();
    let (status, headers, said) = send(&world.app, request).await;
    let challenged = common::header(&headers, header::WWW_AUTHENTICATE)
        .is_some_and(|value| value.contains(r#"error="insufficient_scope""#));
    (status, challenged, said)
}

/// Imports `items` into the EHR of `world` under `scope`.
async fn imported(world: &World, scope: &str, items: &[Value]) -> (StatusCode, bool, String) {
    let path = format!("/message/import/{}", world.ehr);
    let body = ("application/json", extract(items).to_string());
    sent(world, &path, scope, body).await
}

/// Asserts that `scope` is refused the import of `items` as a route refuses a
/// scope, and that nothing of it is stored.
async fn assert_refused(world: &World, scope: &str, items: &[Value], what: &str) {
    let before = world.held().await;
    let (status, challenged, said) = imported(world, scope, items).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{what}: {said}");
    assert!(challenged, "{what}: the scope's refusal: {said}");
    assert_eq!(world.held().await, before, "{what}: nothing is stored");
}

/// Asserts that `scope` imports `items`.
async fn assert_imported(world: &World, scope: &str, items: &[Value], what: &str) {
    let (status, _, said) = imported(world, scope, items).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{what}: {said}");
}

/// The `EHR_STATUS` of the EHR of `world`, without its uid.
async fn status_of(world: &World) -> Value {
    let request = req("GET", format!("{BASE}/ehr/{}/ehr_status", world.ehr))
        .auth(world.bearer("user/composition-*.r"))
        .accept("application/json")
        .build();
    let (status, mut body) = common::send_json(&world.app, request).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body.as_object_mut().expect("an EHR_STATUS").remove("uid");
    body
}

/// Creates a PERSON and returns its object id.
async fn person(world: &World) -> String {
    let request = req("POST", format!("{BASE}/demographic/person"))
        .auth(world.bearer(PRODUCT))
        .json(person_body().to_string())
        .build();
    let (status, headers, said) = send(&world.app, request).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    object(&common::etag_uid(&headers)).to_owned()
}

/// The versions the demographic store holds.
async fn parties(world: &World) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM party.version")
        .fetch_one(&world.db.pool())
        .await
        .expect("the stored parties")
}

/// An import under a grant to create alone changes and deletes nothing the EHR
/// holds, whatever the container is of, alone and beside one it covers.
#[tokio::test]
async fn an_import_changes_and_deletes_nothing_under_a_grant_to_create() {
    let world = World::new().await;
    let status = status_of(&world).await;
    let settings = crate::ehr_access_write_http::ehr_access(&common::access_settings("open", &[]));
    let status_uid = next(&world.version_of("EHR_STATUS").await);
    let settings_uid = next(&world.version_of("EHR_ACCESS").await);
    let (first, directory) = (next(&world.first), next(&world.directory));
    let one = |class: &str, uid: &str, data: Option<&Value>| item(class, &[received(uid, 9, data)]);
    let other = folder("directory", "other");
    let containers = [
        (
            "a COMPOSITION changed",
            composition(&first, Some(&event(FIRST))),
        ),
        ("a COMPOSITION deleted", composition(&first, None)),
        (
            "the EHR_STATUS changed",
            one("X_VERSIONED_EHR_STATUS", &status_uid, Some(&status)),
        ),
        (
            "a second EHR_STATUS",
            one("X_VERSIONED_EHR_STATUS", &unheld(), Some(&status)),
        ),
        (
            "the settings changed",
            one("X_VERSIONED_EHR_ACCESS", &settings_uid, Some(&settings)),
        ),
        (
            "the directory changed",
            one("X_VERSIONED_FOLDER", &directory, Some(&other)),
        ),
        (
            "the directory deleted",
            one("X_VERSIONED_FOLDER", &directory, None),
        ),
    ];
    for (what, container) in &containers {
        assert_refused(&world, CREATE, std::slice::from_ref(container), what).await;
        let among = [
            composition(&unheld(), Some(&event(FIRST))),
            container.clone(),
        ];
        assert_refused(&world, CREATE, &among, what).await;
    }
    for (what, container) in [&containers[1], &containers[6]] {
        let scope = "user/composition-*.cu";
        assert_refused(&world, scope, std::slice::from_ref(container), what).await;
    }
}

/// A grant to change or delete for one template covers no container of another,
/// none that is changed into another, no object of another EHR, and no branch
/// that starts from a version of another.
#[tokio::test]
async fn an_import_under_a_grant_for_one_template_touches_no_other() {
    let world = World::new().await;
    let elsewhere = world.made("ehr", None).await;
    let elsewhere = world
        .made(&format!("ehr/{elsewhere}/composition"), Some(event(FIRST)))
        .await;
    let scope = format!("{CREATE} user/composition-{FIRST}.ud");
    let (first, second) = (next(&world.first), next(&world.second));
    let branch = format!("{}::source.example::1.1.1", object(&world.second));
    for (what, container) in [
        (
            "another changed",
            composition(&second, Some(&event(SECOND))),
        ),
        (
            "another changed into it",
            composition(&second, Some(&event(FIRST))),
        ),
        (
            "it changed into another",
            composition(&first, Some(&event(SECOND))),
        ),
        ("another deleted", composition(&second, None)),
        (
            "another branched",
            composition(&branch, Some(&event(FIRST))),
        ),
        (
            "one of another EHR",
            composition(&next(&elsewhere), Some(&event(FIRST))),
        ),
    ] {
        assert_refused(&world, &scope, &[container], what).await;
    }
    let through = item(
        "X_VERSIONED_COMPOSITION",
        &[
            received(&first, 9, Some(&event(SECOND))),
            received(&next(&first), 10, Some(&event(FIRST))),
        ],
    );
    assert_refused(&world, &scope, &[through], "it by way of another").await;
}

/// What an import does under the scopes that cover it goes on.
#[tokio::test]
async fn an_import_the_scopes_cover_lands() {
    let world = World::new().await;
    let created = [
        composition(&unheld(), Some(&event(FIRST))),
        item("X_VERSIONED_COMPOSITION", &{
            let made = unheld();
            [
                received(&made, 9, Some(&event(SECOND))),
                received(&next(&made), 10, None),
            ]
        }),
    ];
    assert_imported(&world, CREATE, &created, "new objects, one deleted there").await;

    let narrow = format!("{CREATE} user/composition-{FIRST}.ud");
    let first = next(&world.first);
    let changed = [composition(&first, Some(&event(FIRST)))];
    assert_imported(&world, &narrow, &changed, "one template changed").await;
    let deleted = [composition(&next(&first), None)];
    assert_imported(&world, &narrow, &deleted, "one template deleted").await;

    let status = status_of(&world).await;
    let uid = next(&world.version_of("EHR_STATUS").await);
    let every = [
        composition(&next(&world.second), Some(&event(FIRST))),
        item(
            "X_VERSIONED_EHR_STATUS",
            &[received(&uid, 9, Some(&status))],
        ),
    ];
    assert_imported(&world, "user/composition-*.cu", &every, "every kind").await;
}

/// The parties of an extract are written by a credential that opens the
/// DEMOGRAPHIC API alone, on both imports and their dry run.
#[tokio::test]
async fn an_import_writes_no_party_without_the_demographic_permission() {
    let world = World::new().await;
    let status = status_of(&world).await;
    let party = item(
        "X_VERSIONED_PARTY",
        &[received(&unheld(), 9, Some(&person_body()))],
    );
    let into = [composition(&unheld(), Some(&event(FIRST))), party.clone()];
    let whole = [
        item(
            "X_VERSIONED_EHR_STATUS",
            &[received(&unheld(), 9, Some(&status))],
        ),
        party,
    ];
    let every = "user/composition-*.cruds";
    let both = format!("{every} {PRODUCT}");
    let fresh = uuid::Uuid::now_v7();
    let (before, held) = (world.held().await, parties(&world).await);
    let routes = [
        (
            format!("/message/import/{}", world.ehr),
            extract(&into),
            StatusCode::NO_CONTENT,
        ),
        (
            format!("/message/import-check?ehr_id={fresh}"),
            extract(&whole),
            StatusCode::OK,
        ),
        (
            format!("/message/import?ehr_id={fresh}"),
            extract(&whole),
            StatusCode::CREATED,
        ),
    ];
    for (path, body, _) in &routes {
        let body = ("application/json", body.to_string());
        let (status, challenged, said) = sent(&world, path, every, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {said}");
        assert!(challenged, "{path}: {said}");
        assert!(said.contains("demographic parties"), "{path}: {said}");
    }
    assert_eq!(world.held().await, before, "no record is stored");
    assert_eq!(parties(&world).await, held, "no party is stored");
    for (path, body, answer) in &routes {
        let body = ("application/json", body.to_string());
        let (status, _, said) = sent(&world, path, &both, body).await;
        assert_eq!(status, *answer, "{path}: {said}");
    }
    assert_eq!(parties(&world).await, held + 1, "one party, held once");
}

/// An export gives a caller who may not read the DEMOGRAPHIC API a masked item for
/// each party the content refers to, held here or not (RM `ehr_extract`
/// `extract_content_item.adoc`, `is_masked`), and the masked extract imports.
#[tokio::test]
async fn an_export_masks_the_parties_the_caller_may_not_read() {
    let world = World::new().await;
    let held = person(&world).await;
    let unknown = uuid::Uuid::now_v7().to_string();
    for party in [&held, &unknown] {
        let mut data = event(FIRST);
        data["composer"] = json!({ "_type": "PARTY_IDENTIFIED", "name": "A composer",
            "external_ref": { "_type": "PARTY_REF", "namespace": "demographic", "type": "PERSON",
                "id": { "_type": "HIER_OBJECT_ID", "value": party } } });
        world
            .made(&format!("ehr/{}/composition", world.ehr), Some(data))
            .await;
    }
    let read = "user/composition-*.r";
    let manifest = json!({
        "_type": "EXTRACT_SPEC",
        "extract_type": coded("openehr-ehr", "openehr-ehr"),
        "include_multimedia": true, "priority": 0, "link_depth": 0,
        "manifest": { "_type": "EXTRACT_MANIFEST", "entities": [ {
            "_type": "EXTRACT_ENTITY_MANIFEST",
            "extract_id_key": world.ehr, "ehr_id": world.ehr } ] }
    });
    for by_manifest in [false, true] {
        let export = async |scope: &str| {
            let request = if by_manifest {
                req("POST", format!("{EXT}/message/export")).json(manifest.to_string())
            } else {
                req("GET", format!("{EXT}/message/export/{}", world.ehr))
            };
            let request = request.auth(world.bearer(scope)).build();
            let (status, body) = common::send_json(&world.app, request).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body
        };
        let chapter = |extract: &Value| extract["chapters"][1]["items"].clone();

        let masked = export(read).await;
        let items = chapter(&masked);
        let mut named: Vec<&str> = items
            .as_array()
            .expect("a demographics chapter")
            .iter()
            .map(|item| {
                assert_eq!(item["is_masked"], json!(true), "{item}");
                assert!(item.get("item").is_none(), "no content: {item}");
                item["uid"]["value"].as_str().expect("the party's id")
            })
            .collect();
        named.sort_unstable();
        let mut referred = [held.as_str(), unknown.as_str()];
        referred.sort_unstable();
        assert_eq!(named, referred, "one item for each reference");
        assert!(!masked.to_string().contains("Jane Doe"), "nothing of it");

        let whole = chapter(&export(&format!("{read} {PRODUCT}")).await);
        assert_eq!(whole.as_array().map(Vec::len), Some(1), "{whole}");
        assert_eq!(whole[0]["item"]["_type"], json!("X_VERSIONED_PARTY"));

        let fresh = uuid::Uuid::now_v7();
        let path = format!("/message/import-check?ehr_id={fresh}");
        let body = ("application/json", masked.to_string());
        let (status, _, said) = sent(&world, &path, CREATE, body).await;
        assert_eq!(status, StatusCode::OK, "a masked extract is read: {said}");
    }
}

/// Two systems may each hold a branch version of one number (RM common master06
/// §Distributed Versioning), and a scope is judged on the one that is named.
#[tokio::test]
async fn a_scope_is_judged_on_the_branch_of_the_system_that_is_named() {
    let world = World::attesting().await;
    let every = "user/composition-*.cu";
    let source = unheld();
    let copy = [composition(&source, Some(&event(FIRST)))];
    assert_imported(&world, every, &copy, "a copy").await;
    let (status, _, said) = world
        .commit_into(&world.ehr, every, &[modification(&source, &event(SECOND))])
        .await;
    assert_eq!(status, StatusCode::CREATED, "the change made here: {said}");
    let system = world.first.split("::").nth(1).expect("this system");
    let here = format!("{}::{system}::1.1.1", object(&source));
    let there = format!("{}::b.example::1.1.1", object(&source));
    let beside = [composition(&there, Some(&event(FIRST)))];
    assert_imported(&world, every, &beside, "the change made elsewhere").await;

    let grant = |template: &str| format!("{CREATE} user/composition-{template}.ud");
    let member = [attested(&here)];
    let (status, challenged, said) = world.commit_into(&world.ehr, &grant(FIRST), &member).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{said}");
    assert!(challenged, "{said}");
    let (status, _, said) = world.commit_into(&world.ehr, &grant(SECOND), &member).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");

    let update = req(
        "PUT",
        format!("{BASE}/ehr/{}/composition/{}", world.ehr, object(&there)),
    )
    .auth(world.bearer(&format!("user/composition-{SECOND}.cruds")))
    .header(header::IF_MATCH, format!("\"{there}\""))
    .json(world.stated(event(SECOND)).to_string())
    .build();
    let (status, headers, said) = send(&world.app, update).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{said}");
    assert!(
        common::header(&headers, header::WWW_AUTHENTICATE)
            .is_some_and(|value| value.contains(r#"error="insufficient_scope""#)),
        "the scope's refusal: {said}"
    );
}

/// An upload that replaces a stored ADL 1.4 archetype needs the update of the
/// `template-` family beside its creation, and one of a new id does not.
#[tokio::test]
async fn an_archetype_is_replaced_under_a_grant_to_update_alone() {
    let world = World::new().await;
    let path = "/definition/archetype/adl1.4";
    let source = crate::definition_archetype_http::adl14_source();
    let other = format!("{source}\n");
    let stored = async || -> Vec<String> {
        sqlx::query_scalar("SELECT adl FROM clinical.archetype_store")
            .fetch_all(&world.db.pool())
            .await
            .expect("the stored archetypes")
    };
    let create = "user/template-*.c";
    let (status, _, said) = sent(&world, path, create, ("text/plain", source.clone())).await;
    assert_eq!(status, StatusCode::CREATED, "a new archetype: {said}");

    let (status, challenged, said) =
        sent(&world, path, create, ("text/plain", other.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{said}");
    assert!(challenged, "{said}");
    assert_eq!(stored().await, [source], "the stored one stays");

    let (status, _, said) = sent(
        &world,
        path,
        "user/template-*.cu",
        ("text/plain", other.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "a replacement: {said}");
    assert_eq!(stored().await, [other], "it is replaced");
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who writes what the rules of the access policy read of a party, over the
//! assembled router on a real `PostgreSQL` 18: the coded name of a `ROLE`, and
//! the coded type and the identifier an `ORGANISATION` holds already (RM
//! demographic `org.openehr.rm.demographic.party.adoc`, `PARTY.type()` with
//! the invariant `type = name`). An administrator does, in any template and by
//! every route, and every other writer of the demographic store writes the
//! rest. No openEHR spec governs who may write a party: our own design.

use axum::Router;
use http::{StatusCode, header};
use serde_json::{Value, json};

use crate::access_evaluator_http::app_with;
use crate::access_log_reads_http::{BASIC_STAFF, STAFF, fixture, token_with_role};
use crate::basic_person_scopes_http::hold;
use crate::commit_set_rules_http::restoration;
use crate::common::{self, BASE, EXT};
use crate::party_binding_http::{professional_of, vo};
use crate::portal_representatives_http::{PARENT, PORTAL};
use crate::smart_extract_http::{extract, item, received, unheld};

/// The terminology of the role and organisation type codes of these cases.
const ROLES: &str = "urn:example:professions";

fn text(value: &str) -> Value {
    json!({ "_type": "DV_TEXT", "value": value })
}

/// A `DV_CODED_TEXT` of `terminology`.
fn coded(terminology: &str, code: &str) -> Value {
    json!({ "_type": "DV_CODED_TEXT", "value": code,
        "defining_code": { "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology },
            "code_string": code } })
}

/// A name coded in [`ROLES`].
pub(crate) fn profession(code: &str) -> Value {
    coded(ROLES, code)
}

/// A party of the class `class`, of the deployment's own archetype and of no
/// template, named `name`.
fn party(class: &str, name: &Value) -> Value {
    let archetype = format!("openEHR-DEMOGRAPHIC-{class}.own_register.v1");
    json!({
        "_type": class, "archetype_node_id": archetype,
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
            "rm_version": "1.1.0" },
        "name": name,
        "identities": [{ "_type": "PARTY_IDENTITY", "archetype_node_id": "at0001",
            "name": text("name"),
            "details": { "_type": "ITEM_TREE", "archetype_node_id": "at0002",
                "name": text("details"),
                "items": [{ "_type": "ELEMENT", "archetype_node_id": "at0003",
                    "name": text("name"), "value": text("as registered") }] } }]
    })
}

/// A `PERSON` who performs a `ROLE`.
pub(crate) fn performer() -> Value {
    party("PERSON", &text("Performer"))
}

/// A `ROLE` named `name` that the `PERSON` `performer` performs, holding no
/// credentials.
pub(crate) fn role(performer: &str, name: &Value) -> Value {
    let mut role = party("ROLE", name);
    role["performer"] = json!({ "_type": "PARTY_REF", "namespace": "demographic",
        "type": "PERSON",
        "id": { "_type": "HIER_OBJECT_ID", "value": performer } });
    role
}

/// Commits a [`performer`] as an administrator; the container.
async fn performed(app: &Router) -> String {
    let uid = created(app, "root", "person", &performer()).await;
    uid.split("::").next().expect("a container").to_owned()
}

/// An `ORGANISATION` named `name`, holding the identifier `id`.
pub(crate) fn organisation(name: &Value, id: &str) -> Value {
    identified(name, &[id])
}

/// An `ORGANISATION` named `name`, holding the identifiers `ids` in that order.
fn identified(name: &Value, ids: &[&str]) -> Value {
    let number = |id: &&str| {
        json!({ "_type": "ELEMENT", "archetype_node_id": "at0011", "name": text("number"),
            "value": { "_type": "DV_IDENTIFIER", "issuer": "urn:example:providers",
                       "id": id, "type": "provider" } })
    };
    let items: Vec<Value> = ids.iter().map(number).collect();
    let mut organisation = party("ORGANISATION", name);
    organisation["details"] = json!({ "_type": "ITEM_TREE", "archetype_node_id": "at0010",
        "name": text("details"), "items": items });
    organisation
}

/// A demographic CONTRIBUTION creating `party`, committed as the local login
/// `user`.
fn contribution(user: &str, party: &Value) -> Value {
    contribution_by((ferroehr::service::DEFAULT_SYSTEM_ID, user), party)
}

/// A demographic CONTRIBUTION creating `party`, committed as the login `id` of
/// `issuer`.
pub(crate) fn contribution_by((issuer, id): (&str, &str), party: &Value) -> Value {
    let creation = json!({ "_type": "DV_CODED_TEXT", "value": "creation",
        "defining_code": { "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
            "code_string": "249" } });
    let committer = json!({ "_type": "PARTY_IDENTIFIED",
        "identifiers": [{ "_type": "DV_IDENTIFIER",
            "issuer": issuer, "id": id }] });
    json!({
        "_type": "CONTRIBUTION",
        "versions": [{
            "_type": "ORIGINAL_VERSION",
            "commit_audit": { "change_type": creation, "committer": committer },
            "lifecycle_state": coded("openehr", "532"),
            "data": party
        }],
        "audit": { "change_type": creation, "committer": committer }
    })
}

/// `method` of `body` on `uri` under `credential`, over `if_match` when given:
/// the status, the version uid of the `ETag` and the body.
async fn sent(
    app: &Router,
    credential: &str,
    (method, uri): (&str, &str),
    if_match: Option<&str>,
    body: &Value,
) -> (StatusCode, String, String) {
    let mut request = common::req(method, uri)
        .auth(credential)
        .json(body.to_string());
    if let Some(uid) = if_match {
        request = request.if_match(format!("\"{uid}\""));
    }
    let (status, headers, body) = common::send(app, request.build()).await;
    let uid = headers
        .get(header::ETAG)
        .and_then(|etag| etag.to_str().ok())
        .map_or_default(|etag| etag.trim_start_matches("W/").trim_matches('"').to_owned());
    (status, uid, body)
}

/// Commits `body` at the demographic `resource` as `user`, which is served;
/// its version uid.
async fn created(app: &Router, user: &str, resource: &str, body: &Value) -> String {
    let uri = format!("{BASE}/demographic/{resource}");
    let credential = common::basic_credential(user);
    let (status, uid, said) = sent(app, &credential, ("POST", &uri), None, body).await;
    assert_eq!(status, StatusCode::CREATED, "{user}: {resource}: {said}");
    uid
}

/// The status and body of the next version `body` of the party `uid` of
/// `resource` by `user`, or of its deletion without one.
async fn next(
    app: &Router,
    user: &str,
    (resource, uid): (&str, &str),
    body: Option<&Value>,
) -> (StatusCode, String, String) {
    let credential = common::basic_credential(user);
    let container = uid.split("::").next().expect("a container");
    if let Some(body) = body {
        let uri = format!("{BASE}/demographic/{resource}/{container}");
        sent(app, &credential, ("PUT", &uri), Some(uid), body).await
    } else {
        let uri = format!("{BASE}/demographic/{resource}/{uid}");
        sent(app, &credential, ("DELETE", &uri), None, &json!({})).await
    }
}

/// The server of [`app_with`] over the mapping a deployment runs: the policy
/// parties recognised and `ADMIN` the administrator role.
async fn deployed() -> (testkit::TestDb, Router) {
    let mapping = crate::party_binding_http::mapping()
        .with_policy()
        .with_admin_role("ADMIN");
    let (db, _pool, _svc, app) = Box::pin(app_with(mapping)).await;
    (db, app)
}

/// The patient, their representative and a professional whose application
/// holds `composition` scopes write no party by any route, coded name or not.
#[tokio::test]
async fn a_caller_with_composition_scopes_writes_no_party() {
    let fx = Box::pin(fixture()).await;
    let (uid, _) = professional_of(&fx.svc, PORTAL, STAFF, "532").await;
    let professional = vo(&uid);
    hold(&fx, professional, "user/composition-*.cruds", None).await;
    common::scopes::grant_role(&fx.pool, professional.0, "USER").await;
    let callers = [
        ("the patient", token_with_role(None, &fx.ehr)),
        ("the representative", token_with_role(Some(PARENT), &fx.ehr)),
        ("the professional", common::basic_credential(BASIC_STAFF)),
    ];
    let person = professional.0.to_string();
    let named = role(&person, &profession("PHYSICIAN"));
    let hospital = organisation(&profession("HOSPITAL"), "1");
    let one = |party: &Value| {
        extract(&[item(
            "X_VERSIONED_PARTY",
            &[received(&unheld(), 9, Some(party))],
        )])
    };
    let import = format!("{EXT}/message/import/{}", fx.ehr);
    for (caller, credential) in &callers {
        for (uri, body) in [
            (format!("{BASE}/demographic/role"), named.clone()),
            (
                format!("{BASE}/demographic/role"),
                role(&person, &text("Physician")),
            ),
            (format!("{BASE}/demographic/organisation"), hospital.clone()),
            (
                format!("{BASE}/demographic/contribution"),
                contribution("someone", &named),
            ),
            (import.clone(), one(&named)),
        ] {
            let (status, _, said) = sent(&fx.app, credential, ("POST", &uri), None, &body).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{caller}: {uri}: {said}");
        }
        // A CONTRIBUTION of an EHR holds no party, whoever sends it.
        let uri = format!("{BASE}/ehr/{}/contribution", fx.ehr);
        let body = contribution("someone", &named);
        let (status, _, said) = sent(&fx.app, credential, ("POST", &uri), None, &body).await;
        assert!(status.is_client_error(), "{caller}: {status}: {said}");
    }
}

/// An administrator writes a `ROLE` with a coded name, by its own route and in
/// a CONTRIBUTION; a caller with the product scope alone writes one named in
/// text and is refused the coded name, on each route.
#[tokio::test]
async fn the_coded_name_of_a_role_is_written_by_an_administrator() {
    let (_db, app) = deployed().await;
    let person = performed(&app).await;
    let named = role(&person, &profession("PHYSICIAN"));
    created(&app, "root", "role", &named).await;
    created(&app, "nurse", "role", &role(&person, &text("Physician"))).await;
    for (uri, body) in [
        (format!("{BASE}/demographic/role"), named.clone()),
        (
            format!("{BASE}/demographic/contribution"),
            contribution("nurse", &named),
        ),
    ] {
        let credential = common::basic_credential("nurse");
        let (status, _, said) = sent(&app, &credential, ("POST", &uri), None, &body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}: {said}");
    }
    let uri = format!("{BASE}/demographic/contribution");
    let (status, _, said) = sent(
        &app,
        &common::basic_credential("root"),
        ("POST", &uri),
        None,
        &contribution("root", &named),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
}

/// A later version neither gives a `ROLE` a coded name nor changes, removes or
/// deletes one, unless an administrator commits it.
#[tokio::test]
async fn a_later_version_of_a_role_keeps_its_coded_name_an_administrators() {
    let (_db, app) = deployed().await;
    let person = performed(&app).await;
    let named = role(&person, &profession("NURSE"));
    let plain = role(&person, &text("Nurse"));

    let own = created(&app, "nurse", "role", &plain).await;
    let (status, _, said) = next(&app, "nurse", ("role", &own), Some(&named)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a coded name comes: {said}");

    let theirs = created(&app, "root", "role", &named).await;
    let mut other = named.clone();
    other["name"] = profession("PHYSICIAN");
    let taken = role(&performed(&app).await, &profession("NURSE"));
    for (case, body) in [
        ("another code", Some(&other)),
        ("another performer", Some(&taken)),
        ("a name in text", Some(&plain)),
        ("a deletion", None),
    ] {
        let (status, _, said) = next(&app, "nurse", ("role", &theirs), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{case}: {said}");
    }
    let (status, _, said) = next(&app, "root", ("role", &theirs), Some(&other)).await;
    assert!(status.is_success(), "the administrator: {status}: {said}");
}

/// Whoever writes the demographic store registers an `ORGANISATION` with its
/// type and its identifier and keeps the rest of it current; what the type and
/// the identifier say from then on, an administrator changes.
#[tokio::test]
async fn the_type_and_the_identifier_of_an_organisation_are_changed_by_an_administrator() {
    let (_db, app) = deployed().await;
    let clinic = organisation(&profession("CLINIC"), "1");
    let first = created(&app, "nurse", "organisation", &clinic).await;
    let mut moved = clinic.clone();
    moved["identities"][0]["details"]["items"][0]["value"] = text("under another name");
    let (status, head, said) = next(&app, "nurse", ("organisation", &first), Some(&moved)).await;
    assert!(status.is_success(), "the name in text: {status}: {said}");

    let mut hospital = moved.clone();
    hospital["name"] = profession("HOSPITAL");
    let mut another = moved.clone();
    another["details"] = organisation(&text("x"), "2")["details"].clone();
    for (case, body) in [
        ("another type", Some(&hospital)),
        ("another identifier", Some(&another)),
        ("a deletion", None),
    ] {
        let (status, _, said) = next(&app, "nurse", ("organisation", &head), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{case}: {said}");
    }
    let (status, _, said) = next(&app, "root", ("organisation", &head), Some(&hospital)).await;
    assert!(status.is_success(), "the administrator: {status}: {said}");
}

/// Nobody but an administrator registers an `ORGANISATION` under an identifier
/// another one is a provider by, by its route or in a CONTRIBUTION, nor makes
/// such an identifier its first.
#[tokio::test]
async fn an_identifier_another_organisation_holds_is_an_administrators_to_give() {
    let (_db, app) = deployed().await;
    let hospital = organisation(&profession("HOSPITAL"), "1");
    created(&app, "root", "organisation", &hospital).await;
    let second = organisation(&profession("CLINIC"), "1");
    let credential = common::basic_credential("nurse");
    for (uri, body) in [
        (format!("{BASE}/demographic/organisation"), second.clone()),
        (
            format!("{BASE}/demographic/contribution"),
            contribution("nurse", &second),
        ),
    ] {
        let (status, _, said) = sent(&app, &credential, ("POST", &uri), None, &body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}: {said}");
    }
    let clinic = profession("CLINIC");
    let own = created(
        &app,
        "nurse",
        "organisation",
        &identified(&clinic, &["2", "1"]),
    )
    .await;
    let turned = identified(&clinic, &["1", "2"]);
    let (status, _, said) = next(&app, "nurse", ("organisation", &own), Some(&turned)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "made its first: {said}");
    created(&app, "root", "organisation", &second).await;
}

/// The first identifier of an `ORGANISATION` stays its first, and the others are
/// the same ones in any order; one more or one less is a change.
#[tokio::test]
async fn an_organisation_keeps_its_first_identifier_and_the_others_in_any_order() {
    let (_db, app) = deployed().await;
    let clinic = |ids: &[&str]| identified(&profession("CLINIC"), ids);
    let first = created(&app, "nurse", "organisation", &clinic(&["1", "2", "3"])).await;
    let turned = clinic(&["1", "3", "2"]);
    let (status, head, said) = next(&app, "nurse", ("organisation", &first), Some(&turned)).await;
    assert!(status.is_success(), "another order: {status}: {said}");
    for ids in [
        &["3", "1", "2"][..],
        &["2", "1", "3"],
        &["1", "2", "3", "4"],
        &["1", "2"],
        &["4", "2", "3"],
        &[],
    ] {
        let body = clinic(ids);
        let (status, _, said) = next(&app, "nurse", ("organisation", &head), Some(&body)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{ids:?}: {said}");
    }
}

/// The identifier an `ORGANISATION` is found by does not come free by another
/// order of its identifiers: neither step is another writer's, and an
/// administrator takes both.
#[tokio::test]
async fn the_first_identifier_of_an_organisation_does_not_come_free_by_another_order() {
    let (_db, app) = deployed().await;
    let named = |code: &str, ids: &[&str]| identified(&profession(code), ids);
    let stored = named("HOSPITAL", &["1", "2"]);
    let first = created(&app, "root", "organisation", &stored).await;
    let turned = named("HOSPITAL", &["2", "1"]);
    let (status, _, said) = next(&app, "nurse", ("organisation", &first), Some(&turned)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "the order: {said}");
    let uri = format!("{BASE}/demographic/organisation");
    let own = named("CLINIC", &["1"]);
    let nurse = common::basic_credential("nurse");
    let (status, _, said) = sent(&app, &nurse, ("POST", &uri), None, &own).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "the identifier: {said}");
    let (status, _, said) = next(&app, "root", ("organisation", &first), Some(&turned)).await;
    assert!(status.is_success(), "the administrator: {status}: {said}");
}

/// What an administrator deleted comes back by an administrator: another
/// writer commits no version of it that states its type or its identifier.
#[tokio::test]
async fn a_deleted_organisation_is_brought_back_by_an_administrator() {
    let (_db, app) = deployed().await;
    let hospital = organisation(&profession("HOSPITAL"), "1");
    let first = created(&app, "root", "organisation", &hospital).await;
    let (status, _, said) = next(&app, "root", ("organisation", &first), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{said}");
    let deleted = crate::commit_set_rules_http::next(&first);

    let (status, _, said) = next(&app, "nurse", ("organisation", &deleted), Some(&hospital)).await;
    assert!(status.is_client_error(), "by its route: {status}: {said}");
    let uri = format!("{BASE}/demographic/contribution");
    let back = |user: &str| {
        let mut set = contribution(user, &hospital);
        let committer = set["audit"]["committer"].clone();
        let mut version = restoration(&deleted, &hospital);
        version["commit_audit"]["committer"] = committer;
        set["versions"] = json!([version]);
        set
    };
    for (user, expected) in [
        ("nurse", StatusCode::FORBIDDEN),
        ("root", StatusCode::CREATED),
    ] {
        let credential = common::basic_credential(user);
        let (status, _, said) = sent(&app, &credential, ("POST", &uri), None, &back(user)).await;
        assert_eq!(status, expected, "{user}: {said}");
    }
}

/// The query of the upgrade notes answers an administrator each version of an
/// `ORGANISATION`, with its type, its details and who committed it.
#[tokio::test]
async fn an_administrator_finds_who_wrote_the_versions_of_an_organisation() {
    let (_db, app) = deployed().await;
    let clinic = organisation(&profession("CLINIC"), "1");
    let first = created(&app, "nurse", "organisation", &clinic).await;
    let mut hospital = clinic.clone();
    hospital["name"] = profession("HOSPITAL");
    let (status, second, said) =
        next(&app, "root", ("organisation", &first), Some(&hospital)).await;
    assert!(status.is_success(), "{status}: {said}");
    let query = json!({ "q": "SELECT o/uid/value, o/name/value, o/details, \
         v/commit_audit/committer, v/commit_audit/time_committed/value \
         FROM VERSION v[ALL_VERSIONS] CONTAINS ORGANISATION o" });
    let uri = format!("{BASE}/query/aql");
    let root = common::basic_credential("root");
    let (status, _, said) = sent(&app, &root, ("POST", &uri), None, &query).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    let answer: Value = serde_json::from_str(&said).expect("a RESULT_SET");
    let rows = answer["rows"].as_array().expect("rows");
    for (uid, name) in [(&first, "CLINIC"), (&second, "HOSPITAL")] {
        let row = rows.iter().find(|row| row[0] == json!(uid));
        let row = row.unwrap_or_else(|| panic!("{uid}: {said}"));
        assert_eq!(row[1], json!(name), "{said}");
        assert_eq!(row[2]["items"][0]["value"]["id"], json!("1"), "{said}");
        assert!(!row[3].is_null() && !row[4].is_null(), "{row}");
    }
    assert_ne!(rows[0][3], rows[1][3], "each committer: {said}");
}

/// The query of the upgrade notes answers an administrator each version of a
/// `ROLE` with a coded name, with who committed it, and none named in text.
#[tokio::test]
async fn an_administrator_finds_the_roles_with_a_coded_name() {
    let (_db, app) = deployed().await;
    let person = performed(&app).await;
    let coded = role(&person, &profession("NURSE"));
    let named = created(&app, "root", "role", &coded).await;
    let plain = created(&app, "root", "role", &role(&person, &text("Nurse"))).await;
    let query = json!({ "q": "SELECT r/uid/value, r/name/value, r/performer/id/value, \
         v/commit_audit/committer, v/commit_audit/time_committed/value \
         FROM VERSION v[ALL_VERSIONS] CONTAINS ROLE r \
         WHERE EXISTS r/name/defining_code/code_string" });
    let uri = format!("{BASE}/query/aql");
    let root = common::basic_credential("root");
    let (status, _, said) = sent(&app, &root, ("POST", &uri), None, &query).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    let answer: Value = serde_json::from_str(&said).expect("a RESULT_SET");
    let rows = answer["rows"].as_array().expect("rows");
    let row = |uid: &str| rows.iter().find(|row| row[0] == json!(uid));
    let found = row(&named).unwrap_or_else(|| panic!("the coded name: {said}"));
    assert!(
        found
            .as_array()
            .expect("a row")
            .iter()
            .all(|cell| !cell.is_null()),
        "{found}"
    );
    assert!(row(&plain).is_none(), "a name in text: {said}");
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Taking access away from a User is never refused for what the User, its roles or
//! its Groups already hold, while nothing beside it is given: a policy party, a
//! professional `ROLE` that ran out, a `ROLE` with a fault, an inactive Group. No
//! openEHR spec governs SCIM: our own design.

use axum::Router;
use ferroehr::ids::VoId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::precondition::Precondition;
use ferroehr::service::demographic::template::MappedPartyTemplates;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::versioning::object_version_id::parse_uid_based_id;
use http::StatusCode;
use openehr_rm::v1_2::demographic::party::Party;
use serde_json::{Value, json};

use super::care_teams::{ADT, group, id_of, read_person, relationships};
use super::deprovision::{hospital, nurse, set_active};
use super::{CLIENT, OTHER, call, create_body, patch_op};
use crate::policy_fixture::capability;

/// Commits `body` as the next version of the party `id` of `kind` after `version`,
/// in the state `lifecycle`, as the server itself.
pub(super) async fn administered(
    service: &FerroEhrService,
    (kind, id, version): (PartyKind, &str, &str),
    lifecycle: &str,
    body: &Value,
) {
    let mut write: WriteRequest<Party> =
        WriteRequest::new(openehr_its::json::from_canonical_value(body).expect("a party"));
    write.lifecycle_state = Some(lifecycle.to_owned());
    write.preceding = Some(version.parse().expect("an OBJECT_VERSION_ID"));
    Box::pin(service.party_update(
        kind,
        VoId(id.parse().expect("a UUID")),
        Precondition::parse(Some(version), None).expect("a precondition"),
        write,
    ))
    .await
    .expect("the server writes the party");
}

/// The version and the body of the party `id` of `kind`.
pub(super) async fn stored(
    service: &FerroEhrService,
    kind: PartyKind,
    id: &str,
) -> (String, Value) {
    let address = parse_uid_based_id(id).expect("an address");
    let (read, _) = service
        .party_get(kind, address, None)
        .await
        .expect("the party reads");
    let read = read.into_value_response().expect("the body is JSON");
    (read.meta.expect("a version").uid, read.body)
}

/// Has the `PERSON` `user` name an OAuth client, which makes it a policy party.
async fn made_a_policy_party(service: &FerroEhrService, app: &Router, user: &str) {
    let (status, version, mut person) = read_person(app, ADT, user).await;
    assert_eq!(status, StatusCode::OK, "{person}");
    person["details"]["items"]
        .as_array_mut()
        .expect("the identifiers")
        .push(json!({ "_type": "ELEMENT", "archetype_node_id": "id3",
            "name": { "_type": "DV_CODED_TEXT", "value": "client id",
                "defining_code": { "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr_access" },
                    "code_string": "client_id" } },
            "value": { "_type": "DV_IDENTIFIER", "issuer": "https://apps.example",
                "id": format!("app-of-{user}"), "type": "client" } }));
    administered(service, (PartyKind::Person, user, &version), "532", &person).await;
}

/// The answer to the `PATCH` `operations` of `path` by `client`.
async fn patched(app: &Router, client: &str, path: &str, operations: Value) -> (StatusCode, Value) {
    let (status, _, body) =
        call(app, "PATCH", path, client, Some(&patch_op(operations)), &[]).await;
    (status, body)
}

/// The removal of `user` from a Group.
fn without(user: &str) -> Value {
    json!([{ "op": "remove", "path": format!("members[value eq \"{user}\"]") }])
}

/// The client that owns a User takes it out of a Group and deactivates it though its
/// `PERSON` is a policy party, and can do no more: it changes nothing else in it, does
/// not reactivate it, and another client reaches it not at all.
#[tokio::test]
async fn a_policy_party_leaves_and_its_client_does_nothing_else_to_it() {
    let (_db, service, app) = hospital().await;
    let user = nurse(&app, CLIENT, "ida", "ida-login").await;
    let (status, shift) = group(&app, CLIENT, "Late shift", &[&user], false).await;
    assert_eq!(status, StatusCode::CREATED, "{shift}");
    made_a_policy_party(&service, &app, &user).await;
    let path = format!("/Users/{user}");
    let team = format!("/Groups/{}", id_of(&shift));

    let rename = json!([{ "op": "replace", "path": "name.formatted", "value": "I. Newname" }]);
    let (status, body) = patched(&app, CLIENT, &path, rename.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let leave = json!([{ "op": "replace", "path": "active", "value": false }]);
    let (status, body) = patched(&app, OTHER, &path, leave).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, body) = patched(&app, OTHER, &team, without(&user)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    let (status, body) = patched(&app, CLIENT, &team, without(&user)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let mut both = rename;
    both.as_array_mut()
        .expect("the operations")
        .push(json!({ "op": "replace", "path": "active", "value": false }));
    let (status, body) = patched(&app, CLIENT, &path, both).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["active"], json!(false), "{body}");
    assert_ne!(
        body["name"]["formatted"],
        json!("I. Newname"),
        "the name is left out: {body}"
    );
    let (status, body) = set_active(&app, CLIENT, &user, true).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
}

/// A deactivation goes through whatever else its request asks for.
#[tokio::test]
async fn a_role_outside_the_grant_does_not_keep_a_user_active() {
    let (_db, _service, app) = hospital().await;
    let user = nurse(&app, CLIENT, "jan", "jan-login").await;
    let path = format!("/Users/{user}");
    let (_, _, mut leaving) = call(&app, "GET", &path, CLIENT, None, &[]).await;
    leaving["active"] = json!(false);
    leaving["roles"] = json!([{ "value": "DEAN" }]);
    let (status, _, body) = call(&app, "PUT", &path, CLIENT, Some(&leaving), &[]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["active"], json!(false), "{body}");
    assert!(body.get("roles").is_none(), "nothing is given: {body}");
}

/// A leaver renamed in the request that deactivates it gives its `userName` free. Its
/// `externalId` stays its own: the client's name of that User (RFC 7643 §3.1).
#[tokio::test]
async fn a_leaver_renamed_in_the_same_request_frees_its_name() {
    let (_db, _service, app) = hospital().await;
    let user = nurse(&app, CLIENT, "noa", "noa-login").await;
    let both = json!([
        { "op": "replace", "path": "active", "value": false },
        { "op": "replace", "path": "userName", "value": "left.noa" }
    ]);
    let (status, body) = patched(&app, CLIENT, &format!("/Users/{user}"), both).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["active"], json!(false), "{body}");
    assert_eq!(body["userName"], json!("left.noa"), "{body}");
    let successor = create_body("noa", "ext-other-noa", "other-noa-login");
    let (status, _, body) = call(&app, "POST", "/Users", CLIENT, Some(&successor), &[]).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
}

/// Has the `ROLE`s of `user` each grant an operation, which makes them policy
/// parties, and returns their ids.
async fn granted_by_an_administrator(
    service: &FerroEhrService,
    app: &Router,
    user: &str,
) -> Vec<String> {
    let unchecked = service
        .clone()
        .with_mapped_party_templates(MappedPartyTemplates::default());
    let roles = role_ids(app, user).await;
    for role in &roles {
        let (version, mut body) = stored(service, PartyKind::Role, role).await;
        body["capabilities"] = json!([capability("access_demographic", &[])]);
        administered(&unchecked, (PartyKind::Role, role, &version), "532", &body).await;
    }
    roles
}

/// A `ROLE` that is a policy party stays an administrator's to end, and keeps its
/// User neither active nor in the list.
#[tokio::test]
async fn a_policy_role_stays_and_never_keeps_its_user() {
    let (_db, service, app) = hospital().await;
    let leaver = nurse(&app, CLIENT, "ole", "ole-login").await;
    let roles = granted_by_an_administrator(&service, &app, &leaver).await;
    let path = format!("/Users/{leaver}");
    let (_, _, mut leaving) = call(&app, "GET", &path, CLIENT, None, &[]).await;
    leaving["active"] = json!(false);
    leaving.as_object_mut().expect("an object").remove("roles");
    let (status, _, body) = call(&app, "PUT", &path, CLIENT, Some(&leaving), &[]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["active"], json!(false), "{body}");
    for role in &roles {
        stored(&service, PartyKind::Role, role).await;
    }

    let (status, _, body) = call(&app, "DELETE", &path, CLIENT, None, &[]).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, _, _) = call(&app, "GET", &path, CLIENT, None, &[]).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for role in &roles {
        stored(&service, PartyKind::Role, role).await;
    }
}

/// The ids of the `ROLE`s the `PERSON` `user` lists.
async fn role_ids(app: &Router, user: &str) -> Vec<String> {
    let (_, _, person) = read_person(app, ADT, user).await;
    person["roles"]
        .as_array()
        .expect("the roles")
        .iter()
        .map(|role| role["id"]["value"].as_str().expect("an id").to_owned())
        .collect()
}

/// A User whose professional `ROLE`s an administrator let run out is still found and
/// deactivated, and its client gives it nothing back.
#[tokio::test]
async fn a_user_whose_role_ran_out_is_given_nothing_and_can_leave() {
    let (_db, service, app) = hospital().await;
    let user = nurse(&app, CLIENT, "kim", "kim-login").await;
    let path = format!("/Users/{user}");
    let (_, _, sent) = call(&app, "GET", &path, CLIENT, None, &[]).await;
    let day = |value: &str| json!({ "_type": "DV_DATE", "value": value });
    for role in role_ids(&app, &user).await {
        let (version, mut body) = stored(&service, PartyKind::Role, &role).await;
        body["time_validity"] = json!({ "_type": "DV_INTERVAL",
            "lower": day("2024-01-01"), "upper": day("2025-01-01"),
            "lower_unbounded": false, "upper_unbounded": false,
            "lower_included": true, "upper_included": false });
        administered(&service, (PartyKind::Role, &role, &version), "532", &body).await;
    }

    let (status, _, body) = call(&app, "PUT", &path, CLIENT, Some(&sent), &[]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "the nightly sync: {body}");
    let (status, _, body) = call(&app, "GET", &path, CLIENT, None, &[]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.get("roles").is_none(), "no role is made: {body}");
    let (status, body) = set_active(&app, CLIENT, &user, false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = set_active(&app, CLIENT, &user, true).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

/// A role whose `ROLE` its template refuses ends like any other.
#[tokio::test]
async fn a_role_with_a_fault_ends() {
    let (_db, service, app) = hospital().await;
    let user = nurse(&app, CLIENT, "lea", "lea-login").await;
    let unchecked = service
        .as_ref()
        .clone()
        .with_mapped_party_templates(MappedPartyTemplates::default());
    for role in role_ids(&app, &user).await {
        let (version, mut body) = stored(&service, PartyKind::Role, &role).await;
        body["identities"][0]["details"] = json!({ "_type": "ITEM_TREE",
            "archetype_node_id": "id3", "name": { "_type": "DV_TEXT", "value": "Name" },
            "items": [{ "_type": "ELEMENT", "archetype_node_id": "id4",
                "name": { "_type": "DV_TEXT", "value": "Name" },
                "value": { "_type": "DV_COUNT", "magnitude": 1 } }] });
        administered(&unchecked, (PartyKind::Role, &role, &version), "532", &body).await;
    }
    let remove = json!([{ "op": "remove", "path": "roles" }]);
    let (status, body) = patched(&app, CLIENT, &format!("/Users/{user}"), remove).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.get("roles").is_none(), "{body}");
}

/// A Group an administrator set inactive gives its members up and takes nothing else.
#[tokio::test]
async fn an_inactive_group_loses_a_member() {
    let (_db, service, app) = hospital().await;
    let user = nurse(&app, CLIENT, "mia", "mia-login").await;
    let (status, shift) = group(&app, CLIENT, "Early shift", &[&user], false).await;
    assert_eq!(status, StatusCode::CREATED, "{shift}");
    let id = id_of(&shift);
    let (version, body) = stored(&service, PartyKind::Group, &id).await;
    administered(&service, (PartyKind::Group, &id, &version), "800", &body).await;

    let path = format!("/Groups/{id}");
    let rename = json!([{ "op": "replace", "path": "displayName", "value": "Day shift" }]);
    let (status, body) = patched(&app, CLIENT, &path, rename).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = patched(&app, CLIENT, &path, without(&user)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(relationships(&app, &user).await, Vec::<Value>::new());
}

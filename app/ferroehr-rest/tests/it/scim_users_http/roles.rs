// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A SCIM User's `roles` (RFC 7643 §4.1.2) as `ROLE` parties (#5625): each
//! value is one `ROLE` the User's `PERSON` performs, named by the role coded
//! in the terminology the client's `scim_provision` grant names, within the
//! roles that grant admits. A role the client removes is ended and no longer
//! decides the next request. RFC 7643 sets no vocabulary for `roles` and
//! RFC 7644 §2 leaves the authorization model out: our own design.

use ferroehr::ids::VoId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::user_roles::RoleWrite;
use ferroehr::service::demographic::user_write::{Deactivations, UserUpdate};
use http::StatusCode;
use openehr_rm::draft::access_control::terminology::ForeignCode;
use serde_json::{Value, json};

use super::{CLIENT, LOGIN, OTHER, ROLE, ROLES, app_with_service, call, create_body, patch_op};

/// The roles of the caller facts the replica holds for the `PERSON` `id`.
async fn performed(service: &FerroEhrService, id: &str) -> Vec<ForeignCode> {
    service.grants().refresh().await.expect("the copy reads");
    service
        .grants()
        .facts_of(id.parse().expect("a UUID"), jiff::Timestamp::now())
        .roles()
        .to_vec()
}

/// The role `code` of [`ROLES`].
fn role(code: &str) -> ForeignCode {
    ForeignCode {
        terminology: ROLES.to_owned(),
        code: code.to_owned(),
    }
}

/// A create body holding `roles`.
pub(super) fn with_roles(user_name: &str, key: &str, roles: &[&str]) -> Value {
    let mut body = create_body(user_name, user_name, key);
    body["roles"] = json!(
        roles
            .iter()
            .map(|r| json!({ "value": r }))
            .collect::<Vec<_>>()
    );
    body
}

/// A created role is a `ROLE` the User performs, served in its `roles` and
/// held by the caller facts; a PATCH that removes it ends it, so it decides
/// no further request, and a PUT replaces the set.
#[tokio::test]
async fn a_scim_role_is_a_role_the_user_performs_until_it_is_removed() {
    let (_db, service, app) = app_with_service().await;
    let (status, _, body) = call(
        &app,
        "POST",
        "/Users",
        CLIENT,
        Some(&with_roles(
            "nurse.ann",
            "1b6c9a2e-6a3d-4f7e-9a51-1f2b3c4d5e60",
            &["NURSE"],
        )),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["roles"], json!([{ "value": "NURSE" }]), "{body}");
    let id = body["id"].as_str().expect("an id").to_owned();
    assert_eq!(performed(&service, &id).await, vec![role("NURSE")]);

    let path = format!("/Users/{id}");
    let add =
        patch_op(json!([{ "op": "add", "path": "roles", "value": [{ "value": "PHYSICIAN" }] }]));
    let (status, _, body) = call(&app, "PATCH", &path, CLIENT, Some(&add), &[]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["roles"],
        json!([{ "value": "NURSE" }, { "value": "PHYSICIAN" }]),
        "{body}"
    );
    assert_eq!(
        performed(&service, &id).await,
        vec![role("NURSE"), role("PHYSICIAN")]
    );

    let remove = patch_op(json!([{ "op": "remove", "path": "roles[value eq \"NURSE\"]" }]));
    let (status, _, body) = call(&app, "PATCH", &path, CLIENT, Some(&remove), &[]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["roles"], json!([{ "value": "PHYSICIAN" }]), "{body}");
    assert_eq!(
        performed(&service, &id).await,
        vec![role("PHYSICIAN")],
        "the removed role decides the next request no more"
    );

    let (status, _, current) = call(&app, "GET", &path, CLIENT, None, &[]).await;
    assert_eq!(status, StatusCode::OK, "{current}");
    let mut replaced = current.clone();
    replaced.as_object_mut().expect("an object").remove("roles");
    let (status, _, body) = call(&app, "PUT", &path, CLIENT, Some(&replaced), &[]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body.get("roles").is_none(),
        "a PUT without roles ends them: {body}"
    );
    assert_eq!(performed(&service, &id).await, Vec::new());
}

/// A role the client's grant does not admit, and any role of a client whose
/// grant names no role terminology, is refused `403`, and no User is made.
#[tokio::test]
async fn a_role_outside_the_clients_ceiling_is_403() {
    let (_db, _service, app) = app_with_service().await;
    let (status, _, body) = call(
        &app,
        "POST",
        "/Users",
        CLIENT,
        Some(&with_roles(
            "surgeon.sam",
            "2c7d0b3f-7b4e-4a8f-8b62-2a3c4d5e6f70",
            &["SURGEON"],
        )),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, _, body) = call(
        &app,
        "POST",
        "/Users",
        OTHER,
        Some(&with_roles(
            "nurse.oli",
            "3d8e1c4a-8c5f-4b9a-9c73-3b4d5e6f7a80",
            &["NURSE"],
        )),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, _, body) = call(
        &app,
        "GET",
        "/Users?filter=userName%20eq%20%22surgeon.sam%22",
        CLIENT,
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["totalResults"], json!(0), "no User was made: {body}");
}

/// The User `user_name` of [`CLIENT`] holding `NURSE`, which the client gave.
async fn nurse(app: &axum::Router, user_name: &str, key: &str) -> String {
    let body = with_roles(user_name, key, &["NURSE"]);
    let (status, _, body) = call(app, "POST", "/Users", CLIENT, Some(&body), &[]).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    body["id"].as_str().expect("an id").to_owned()
}

/// Has the User `id` gain each of `codes` in `terminology` it does not hold, given
/// by the server and not by the client's request.
async fn given(service: &FerroEhrService, id: &str, terminology: &str, codes: &[&str]) {
    let update = UserUpdate {
        roles: Some(RoleWrite {
            role_template: ROLE.to_owned(),
            namespace: "demographic".to_owned(),
            terminology: terminology.to_owned(),
            add: codes.iter().map(|code| (*code).to_owned()).collect(),
            end: Vec::new(),
        }),
        ..UserUpdate::default()
    };
    let limit = Deactivations {
        max: 100,
        window_minutes: 60,
    };
    let id = VoId(id.parse().expect("a UUID"));
    Box::pin(service.update_user(LOGIN, id, update, limit))
        .await
        .expect("the server gives the roles")
        .expect("the User");
}

/// A role the User holds already never keeps it active, nor keeps another role
/// on it: only a role the request adds is measured against the client's grant.
#[tokio::test]
async fn a_held_role_past_the_ceiling_never_blocks_taking_access_away() {
    let (_db, service, app) = app_with_service().await;
    let id = nurse(&app, "surgeon.kim", "4e9f2d5b-9d60-4cab-8d84-4c5d6e7f8a91").await;
    // As after the client's grant was narrowed, which no longer admits SURGEON.
    given(&service, &id, ROLES, &["NURSE", "SURGEON"]).await;
    let path = format!("/Users/{id}");

    let add = patch_op(json!([{ "op": "add", "path": "roles", "value": [{ "value": "DEAN" }] }]));
    let (status, _, body) = call(&app, "PATCH", &path, CLIENT, Some(&add), &[]).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "an added role: {body}");

    let remove = patch_op(json!([{ "op": "remove", "path": "roles[value eq \"NURSE\"]" }]));
    let (status, _, body) = call(&app, "PATCH", &path, CLIENT, Some(&remove), &[]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["roles"], json!([{ "value": "SURGEON" }]), "{body}");
    assert_eq!(performed(&service, &id).await, vec![role("SURGEON")]);

    let leave = patch_op(json!([{ "op": "replace", "path": "active", "value": false }]));
    let (status, _, body) = call(&app, "PATCH", &path, CLIENT, Some(&leave), &[]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["active"], json!(false), "{body}");
}

/// A `PUT` that deactivates the User and names no roles ends both at once, and a
/// reactivation gives no role back.
#[tokio::test]
async fn a_deactivation_ends_the_roles_it_leaves_out() {
    let (_db, service, app) = app_with_service().await;
    let id = nurse(&app, "nurse.eve", "5fa03e6c-0e71-4dbc-8e95-5d6e7f8a9b02").await;
    let path = format!("/Users/{id}");
    let (_, _, mut leaving) = call(&app, "GET", &path, CLIENT, None, &[]).await;
    leaving["active"] = json!(false);
    leaving.as_object_mut().expect("an object").remove("roles");
    let (status, _, body) = call(&app, "PUT", &path, CLIENT, Some(&leaving), &[]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["active"], json!(false), "{body}");
    assert!(body.get("roles").is_none(), "{body}");

    let back = patch_op(json!([{ "op": "replace", "path": "active", "value": true }]));
    let (status, _, body) = call(&app, "PATCH", &path, CLIENT, Some(&back), &[]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.get("roles").is_none(), "{body}");
    assert_eq!(performed(&service, &id).await, Vec::new());
}

/// A role is taken from an inactive User, which stays inactive.
#[tokio::test]
async fn an_inactive_user_loses_a_role() {
    let (_db, service, app) = app_with_service().await;
    let id = nurse(&app, "nurse.fay", "60b14f7d-1f82-4ecd-8fa6-6e7f8a9b0c13").await;
    let path = format!("/Users/{id}");
    for operation in [
        json!({ "op": "replace", "path": "active", "value": false }),
        json!({ "op": "remove", "path": "roles[value eq \"NURSE\"]" }),
    ] {
        let change = patch_op(json!([operation]));
        let (status, _, body) = call(&app, "PATCH", &path, CLIENT, Some(&change), &[]).await;
        assert_eq!(status, StatusCode::OK, "{operation}: {body}");
        assert_eq!(body["active"], json!(false), "{operation}: {body}");
    }
    let (_, _, body) = call(&app, "GET", &path, CLIENT, None, &[]).await;
    assert!(body.get("roles").is_none(), "{body}");
    assert_eq!(performed(&service, &id).await, Vec::new());
}

/// A role of another terminology is not the client's to end: a request that asks
/// for it is told so, and a deactivation goes through all the same. It is not
/// given in the client's own terminology either.
#[tokio::test]
async fn a_role_the_client_cannot_end_is_said_and_never_blocks_a_deactivation() {
    let (_db, service, app) = app_with_service().await;
    let id = nurse(&app, "nurse.gil", "71c25a8e-2093-4fde-80b7-7f8a9b0c1d24").await;
    given(&service, &id, "urn:example:hospital", &["PHYSICIAN"]).await;
    let path = format!("/Users/{id}");

    let remove = patch_op(json!([{ "op": "remove", "path": "roles[value eq \"PHYSICIAN\"]" }]));
    let (status, _, body) = call(&app, "PATCH", &path, CLIENT, Some(&remove), &[]).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    let rename =
        patch_op(json!([{ "op": "replace", "path": "name.formatted", "value": "G. Newname" }]));
    let (status, _, body) = call(&app, "PATCH", &path, CLIENT, Some(&rename), &[]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        !performed(&service, &id).await.contains(&role("PHYSICIAN")),
        "the client's terminology gains no role from a rename"
    );

    let every = patch_op(json!([{ "op": "remove", "path": "roles" }]));
    let (status, _, body) = call(&app, "PATCH", &path, CLIENT, Some(&every), &[]).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the client's own part is done: {body}"
    );
    assert_eq!(
        body["roles"],
        json!([{ "value": "PHYSICIAN" }]),
        "the answer shows what is left: {body}"
    );

    let leave = patch_op(json!([
        { "op": "remove", "path": "roles" },
        { "op": "replace", "path": "active", "value": false }
    ]));
    let (status, _, body) = call(&app, "PATCH", &path, CLIENT, Some(&leave), &[]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["active"], json!(false), "{body}");
}

/// A role held through two `ROLE`s ends with both.
#[tokio::test]
async fn a_role_held_twice_ends_twice() {
    let (_db, service, app) = app_with_service().await;
    let id = nurse(&app, "nurse.hal", "82d36b9f-31a4-40ef-91c8-8a9b0c1d2e35").await;
    given(&service, &id, ROLES, &["NURSE", "PHYSICIAN", "PHYSICIAN"]).await;
    let path = format!("/Users/{id}");
    let remove = patch_op(json!([{ "op": "remove", "path": "roles[value eq \"PHYSICIAN\"]" }]));
    let (status, _, body) = call(&app, "PATCH", &path, CLIENT, Some(&remove), &[]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["roles"], json!([{ "value": "NURSE" }]), "{body}");
    assert_eq!(performed(&service, &id).await, vec![role("NURSE")]);
}

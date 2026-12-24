// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A write of a User that another write of it overtakes between its read and its
//! commit: what the other write took away is never given back, whether the
//! overtaken request is refused or applied again. RFC 7644 §3.14 leaves a request
//! without `If-Match` to the provider: our own design.
//!
//! The cases queue both commits behind a lock on the head of the `PERSON`, so they
//! show what a client is answered when its commit comes second. They do not reach a
//! write that lands between the read of the body and the read of its version, which
//! the one read of both leaves no room for.

use std::time::Duration;

use http::StatusCode;
use serde_json::{Value, json};

use super::{CLIENT, app, call, created, patch_op};

/// Waits until `sessions` sessions of `db` wait on a lock.
async fn queued(db: &testkit::TestDb, sessions: i64) {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity \
             WHERE datname = current_database() AND wait_event_type = 'Lock'",
        )
        .fetch_one(&db.pool())
        .await
        .expect("the waiting sessions read");
        if waiting >= sessions {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{sessions} writes reach the head of the PERSON and wait on it"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The answer to `method` with the body `request` builds of the active User, whose
/// read comes before a deactivation and whose commit comes after it; and the User
/// as it then stands.
#[expect(
    clippy::disallowed_methods,
    reason = "a test holds a transaction on a raw pool connection, outside any request"
)]
async fn overtaken(
    user_name: &str,
    key: &str,
    method: &'static str,
    request: fn(Value) -> Value,
) -> (StatusCode, Value, Value) {
    let (db, app) = app().await;
    let (id, _) = created(&app, CLIENT, user_name, key).await;
    let path = format!("/Users/{id}");
    let (_, _, active) = call(&app, "GET", &path, CLIENT, None, &[]).await;

    let mut held = db.pool().begin().await.expect("a transaction");
    sqlx::query("SELECT vo_id FROM party.vo_head WHERE vo_id = $1::uuid FOR UPDATE")
        .bind(&id)
        .fetch_one(&mut *held)
        .await
        .expect("the head of the PERSON is held");
    let sent = |method: &'static str, body: Value| {
        let (app, path) = (app.clone(), path.clone());
        tokio::spawn(async move { call(&app, method, &path, CLIENT, Some(&body), &[]).await })
    };
    let leave = patch_op(json!([{ "op": "replace", "path": "active", "value": false }]));
    let deactivation = sent("PATCH", leave);
    queued(&db, 1).await;
    let late = sent(method, request(active));
    queued(&db, 2).await;
    held.rollback().await.expect("the head is given back");

    let (status, _, body) = deactivation.await.expect("the deactivation answers");
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _, answer) = late.await.expect("the late request answers");
    let (_, _, user) = call(&app, "GET", &path, CLIENT, None, &[]).await;
    (status, answer, user)
}

/// A change of a name that a deactivation overtakes is not committed over it: read
/// again, the User is inactive, and an inactive User takes no such change.
#[tokio::test]
async fn an_overtaken_change_does_not_reactivate_the_user() {
    let rename =
        |_| patch_op(json!([{ "op": "replace", "path": "name.formatted", "value": "A. Newname" }]));
    let (status, answer, user) = overtaken(
        "race.name",
        "1f0a2b3c-4d5e-4f60-8a7b-1c2d3e4f5a01",
        "PATCH",
        rename,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(user["active"], json!(false), "{user}");
}

/// A `PUT` of the active User that a deactivation overtakes is a `412`: applied
/// again it would give back what the deactivation took away.
#[tokio::test]
async fn an_overtaken_put_never_gives_access_back() {
    let (status, answer, user) = overtaken(
        "race.put",
        "2f0a2b3c-4d5e-4f60-8a7b-1c2d3e4f5a02",
        "PUT",
        |active| active,
    )
    .await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED, "{answer}");
    assert_eq!(user["active"], json!(false), "{user}");
}

/// A second deactivation is applied again and finds nothing left to do.
#[tokio::test]
async fn an_overtaken_deactivation_is_applied_again() {
    let leave = |_| patch_op(json!([{ "op": "replace", "path": "active", "value": false }]));
    let (status, answer, user) = overtaken(
        "race.leave",
        "3f0a2b3c-4d5e-4f60-8a7b-1c2d3e4f5a03",
        "PATCH",
        leave,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(user["active"], json!(false), "{user}");
}

/// A Group that another change of it overtakes: a rename is applied again, and an
/// added member is not, since the other change may have taken it out.
#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a test holds a transaction on a raw pool connection, outside any request"
)]
async fn an_overtaken_group_change_adds_no_member() {
    let (db, app) = app().await;
    let (user, _) = created(
        &app,
        CLIENT,
        "race.member",
        "4f0a2b3c-4d5e-4f60-8a7b-1c2d3e4f5a04",
    )
    .await;
    let body = json!({ "schemas": ["urn:ietf:params:scim:schemas:core:2.0:Group"],
        "displayName": "Ward 1", "members": [] });
    let (status, _, group) = call(&app, "POST", "/Groups", CLIENT, Some(&body), &[]).await;
    assert_eq!(status, StatusCode::CREATED, "{group}");
    let id = group["id"].as_str().expect("an id").to_owned();
    let path = format!("/Groups/{id}");
    let renamed = |name: &str| json!({ "op": "replace", "path": "displayName", "value": name });
    let added = json!({ "op": "add", "path": "members", "value": [{ "value": user }] });

    for (first, second, expected) in [
        ("Ward 2", json!([renamed("Ward 3")]), StatusCode::NO_CONTENT),
        (
            "Ward 4",
            json!([renamed("Ward 5"), added]),
            StatusCode::PRECONDITION_FAILED,
        ),
    ] {
        let mut held = db.pool().begin().await.expect("a transaction");
        sqlx::query("SELECT vo_id FROM party.vo_head WHERE vo_id = $1::uuid FOR UPDATE")
            .bind(&id)
            .fetch_one(&mut *held)
            .await
            .expect("the head of the GROUP is held");
        let sent = |operations: Value| {
            let (app, path) = (app.clone(), path.clone());
            tokio::spawn(async move {
                let change = patch_op(operations);
                call(&app, "PATCH", &path, CLIENT, Some(&change), &[]).await
            })
        };
        let other = sent(json!([renamed(first)]));
        queued(&db, 1).await;
        let late = sent(second);
        queued(&db, 2).await;
        held.rollback().await.expect("the head is given back");
        let (status, _, body) = other.await.expect("the first change answers");
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
        let (status, _, body) = late.await.expect("the late change answers");
        assert_eq!(status, expected, "after {first}: {body}");
    }
    let (_, _, group) = call(&app, "GET", &path, CLIENT, None, &[]).await;
    assert_eq!(group["displayName"], json!("Ward 4"), "{group}");
    assert!(
        group["members"].as_array().is_none_or(Vec::is_empty),
        "{group}"
    );
}

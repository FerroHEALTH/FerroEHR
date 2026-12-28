// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A SCIM write that is stored is answered as stored, also when its User or
//! Group cannot be read back after the commit: `201` with the `Location`
//! (RFC 7644 §3.3), and `204` for a `PUT` and a `PATCH` (RFC 9110 §9.3.4, RFC
//! 7644 §3.5.2). An error would have the client send the write again and be
//! refused for what it stored itself.

use axum::Router;
use http::{HeaderMap, StatusCode, header};
use serde_json::{Value, json};

use super::roles::with_roles;
use super::{CLIENT, app, call, create_body, created, patch_op};

/// How many versions the party store holds of the party `id`.
async fn versions(db: &testkit::TestDb, id: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM party.version WHERE vo_id = $1::uuid")
        .bind(id)
        .fetch_one(&db.pool())
        .await
        .expect("a count")
}

/// Creates the Group `name`; its id.
async fn group(app: &Router, name: &str) -> String {
    let (status, _, body) = send(app, "POST", "/Groups", &named(name)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    body["id"].as_str().expect("an id").to_owned()
}

/// The representation of a Group named `name` with no members.
fn named(name: &str) -> Value {
    json!({ "schemas": ["urn:ietf:params:scim:schemas:core:2.0:Group"], "displayName": name })
}

/// `method path` of [`CLIENT`] with `body`.
async fn send(
    app: &Router,
    method: &str,
    path: &str,
    body: &Value,
) -> (StatusCode, HeaderMap, Value) {
    call(app, method, path, CLIENT, Some(body), &[]).await
}

/// From here on no version the party store takes can be read back once it is
/// committed.
///
/// The commit itself reads what it stored: a `ROLE` is judged by the `PERSON` of
/// its own CONTRIBUTION. A deferred trigger does its damage after that (PostgreSQL
/// docs, `CREATE TRIGGER`, `INITIALLY DEFERRED`).
async fn unreadable(db: &testkit::TestDb) {
    // `jsonb` takes the number and the reader of a stored body does not.
    sqlx::raw_sql(
        "CREATE FUNCTION party.unreadable() RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER AS \
         $$ BEGIN UPDATE party.version SET body = left(body, -1) || ',\"x\":1e999}' \
         WHERE tier = NEW.tier AND vo_id = NEW.vo_id AND sys_version = NEW.sys_version; \
         RETURN NULL; END $$; \
         CREATE CONSTRAINT TRIGGER unreadable AFTER INSERT ON party.version \
         DEFERRABLE INITIALLY DEFERRED \
         FOR EACH ROW EXECUTE FUNCTION party.unreadable()",
    )
    .execute(&db.pool())
    .await
    .expect("a trigger that stores a body no read decodes");
}

#[tokio::test]
async fn a_create_that_cannot_be_read_back_is_answered_as_stored() {
    let (db, app) = app().await;
    unreadable(&db).await;
    let key = |n: u32| format!("{n:08x}-7f76-453a-919d-413861904646");
    for (path, body, tagged) in [
        ("/Users", create_body("ann", "ann", &key(1)), true),
        ("/Users", with_roles("ben", &key(2), &["NURSE"]), true),
        ("/Groups", named("Ward 1"), false),
    ] {
        let (status, headers, said) = send(&app, "POST", path, &body).await;
        assert_eq!(status, StatusCode::CREATED, "{path}: {said}");
        assert_eq!(said, Value::Null, "{path}: no resource is served");
        // The version of a Group counts its membership changes, which the commit does not tell.
        assert_eq!(headers.contains_key(header::ETAG), tagged, "{path}");
        let location = headers[header::LOCATION].to_str().expect("a location");
        let id = location.rsplit('/').next().expect("an id");
        assert_eq!(versions(&db, id).await, 1, "{path}: stored once");
    }
}

#[tokio::test]
async fn a_change_that_cannot_be_read_back_is_answered_as_stored() {
    let (db, app) = app().await;
    let key = |n: u32| format!("{n:08x}-7f76-453a-919d-413861904646");
    let (put_user, _) = created(&app, CLIENT, "ann", &key(1)).await;
    let (patched_user, _) = created(&app, CLIENT, "ben", &key(2)).await;
    let put_group = group(&app, "Ward 1").await;
    let patched_group = group(&app, "Ward 2").await;
    unreadable(&db).await;

    let mut renamed = create_body("ann", "ann", &key(1));
    renamed["name"]["formatted"] = json!("Ann Example");
    let rename = |path: &str, value: &str| {
        patch_op(json!([{ "op": "replace", "path": path, "value": value }]))
    };
    for (method, kind, id, body, tagged) in [
        ("PUT", "Users", put_user, renamed, true),
        (
            "PATCH",
            "Users",
            patched_user,
            rename("name.formatted", "Ben Example"),
            true,
        ),
        ("PUT", "Groups", put_group, named("Ward 3"), false),
        (
            "PATCH",
            "Groups",
            patched_group,
            rename("displayName", "Ward 4"),
            false,
        ),
    ] {
        let (status, headers, said) = send(&app, method, &format!("/{kind}/{id}"), &body).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{method} {kind}: {said}");
        assert_eq!(versions(&db, &id).await, 2, "{method} {kind}: stored once");
        let tag = headers.get(header::ETAG).map(|tag| tag.to_str());
        assert_eq!(tag.is_some(), tagged, "{method} {kind}");
        if let Some(Ok(tag)) = tag {
            assert!(tag.ends_with("::2\""), "the new version is named: {tag}");
        }
    }
}

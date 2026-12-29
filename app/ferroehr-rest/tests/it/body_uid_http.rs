// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `uid` in the body of an update, and the parts of a commit audit that break
//! their class. A COMPOSITION and a party take only the `uid` of the object the
//! write addresses (ITS-REST `composition_update`, `person_update`: it "must match
//! the `uid_based_id` in the URL"); no operation says it of an `EHR_STATUS` or a
//! FOLDER, whose `uid` the server sets. What is refused writes nothing.

use axum::Router;
use http::StatusCode;
use serde_json::{Value, json};

use crate::commit_set_rules_http::{attested, audit, creation, folder, modification, next};
use crate::common::{self, BASE, etag_uid, send, send_body};
use crate::demographic_http::person_body;

/// Another versioned object than any the cases write.
const OTHER: &str = "8849182c-82ad-4088-a07f-48ead4180515";

/// The latest `EHR_STATUS` of `ehr` and the uid of its version.
async fn status_of(app: &Router, ehr: &str) -> (Value, String) {
    let uri = format!("{BASE}/ehr/{ehr}/ehr_status");
    let (status, headers, body) = send(app, common::get(&uri)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body = serde_json::from_str(&body).expect("an EHR_STATUS");
    (body, etag_uid(&headers))
}

/// `latest` as a version of [`OTHER`].
fn of_other(latest: &str) -> String {
    let own = latest.split("::").next().expect("an object id");
    latest.replace(own, OTHER)
}

/// Writes `body` at `path` with the `uid` of another object, by its own id and by a
/// version of it: the new version carries the `uid` of the object written.
async fn assert_uid_is_set(app: &Router, path: &str, mut body: Value, mut latest: String) {
    for (class, uid) in [
        ("HIER_OBJECT_ID", OTHER.to_owned()),
        ("OBJECT_VERSION_ID", of_other(&latest)),
    ] {
        body["uid"] = json!({ "_type": class, "value": uid });
        let request = common::req("PUT", path)
            .if_match(format!("\"{latest}\""))
            .json(body.to_string())
            .build();
        let (status, headers, said) = send(app, request).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{path} {uid}: {said}");
        latest = next(&latest);
        assert_eq!(etag_uid(&headers), latest, "{path} {uid}");
        let (status, said) = send_body(app, common::get(path)).await;
        assert_eq!(status, StatusCode::OK, "{path}: {said}");
        let read: Value = serde_json::from_str(&said).expect("a JSON body");
        assert_eq!(read["uid"]["value"], json!(latest), "{path} {uid}");
    }
}

#[tokio::test]
async fn an_update_of_a_status_or_a_directory_sets_its_uid() {
    let (_db, app) = common::app(common::api_config(false)).await;
    let ehr = common::create_ehr(&app).await;

    let (body, latest) = status_of(&app, &ehr).await;
    let path = format!("{BASE}/ehr/{ehr}/ehr_status");
    assert_uid_is_set(&app, &path, body, latest).await;

    let path = format!("{BASE}/ehr/{ehr}/directory");
    let root = folder("generic", "root");
    let request = common::req("POST", path.clone())
        .json(root.to_string())
        .build();
    let (status, headers, said) = send(&app, request).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    assert_uid_is_set(&app, &path, root, etag_uid(&headers)).await;
}

/// A PERSON is held to its own `uid` by a `PUT` and as a member of a CONTRIBUTION,
/// alone and beside another.
#[tokio::test]
async fn an_update_of_a_party_takes_only_the_uid_of_its_own_object() {
    let (_db, app) = common::app(common::api_config(false)).await;
    let request = common::req("POST", format!("{BASE}/demographic/person"))
        .json(person_body().to_string())
        .build();
    let (status, headers, said) = send(&app, request).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let mut latest = etag_uid(&headers);
    let object = latest.split("::").next().expect("an object id").to_owned();
    let path = format!("{BASE}/demographic/person/{object}");

    for way in 0..3 {
        for (uid, taken) in [(of_other(&latest), false), (latest.clone(), true)] {
            let mut body = person_body();
            body["uid"] = json!({ "_type": "OBJECT_VERSION_ID", "value": uid });
            let changed = modification(&latest, &body);
            let members = match way {
                1 => json!([changed]),
                _ => json!([changed, creation(&person_body())]),
            };
            let (request, done) = if way == 0 {
                let request = common::req("PUT", path.clone())
                    .if_match(format!("\"{latest}\""))
                    .json(body.to_string());
                (request, StatusCode::NO_CONTENT)
            } else {
                let set = json!({ "_type": "CONTRIBUTION", "versions": members,
                    "audit": audit("251", "modification") });
                let request = common::req("POST", format!("{BASE}/demographic/contribution"))
                    .json(set.to_string());
                (request, StatusCode::CREATED)
            };
            let expected = if taken {
                done
            } else {
                StatusCode::UNPROCESSABLE_ENTITY
            };
            let (status, said) = send_body(&app, request.build()).await;
            assert_eq!(status, expected, "way {way}, {uid}: {said}");
            if taken {
                latest = next(&latest);
            }
            let (_, headers, _) = send(&app, common::get(&path)).await;
            assert_eq!(etag_uid(&headers), latest, "way {way}, {uid}");
        }
    }
}

/// One modification of the `EHR_STATUS` and one attestation of it, each in a
/// CONTRIBUTION sound in itself. Each case then breaks one thing.
#[tokio::test]
async fn a_commit_audit_that_breaks_its_class_is_refused() {
    let (_db, app) = common::app(common::api_config(false)).await;
    let ehr = common::create_ehr(&app).await;
    let (body, latest) = status_of(&app, &ehr).await;
    let set = |member: Value, code: &str, value: &str| json!({ "_type": "CONTRIBUTION", "versions": [member], "audit": audit(code, value) });
    let modified = set(modification(&latest, &body), "251", "modification");
    let witnessed = set(attested(&latest), "666", "attestation");
    let commit = |body: &Value| {
        common::req("POST", format!("{BASE}/ehr/{ehr}/contribution"))
            .json(body.to_string())
            .build()
    };
    let empty = json!({ "_type": "DV_TEXT", "value": "" });
    let link = json!([{ "_type": "DV_EHR_URI", "value": "https://example.org/x" }]);
    let code = "/versions/0/commit_audit/change_type/defining_code";
    let attestation = "/versions/0/attestations/0";
    for (sound, member, attribute, value) in [
        (&modified, "/audit", "description", &empty),
        (&modified, "/versions/0/commit_audit", "description", &empty),
        (&modified, code, "code_string", &json!(" 251 ")),
        (&witnessed, attestation, "reason", &empty),
        (&witnessed, attestation, "description", &empty),
        (&witnessed, attestation, "items", &link),
    ] {
        let mut broken = sound.clone();
        broken.pointer_mut(member).expect("the member")[attribute] = value.clone();
        let (status, said) = send_body(&app, commit(&broken)).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{member}/{attribute}: {said}"
        );
    }
    assert_eq!(status_of(&app, &ehr).await.1, latest, "nothing was written");

    for sound in [&witnessed, &modified] {
        let (status, said) = send_body(&app, commit(sound)).await;
        assert_eq!(status, StatusCode::CREATED, "{said}");
    }
    assert_eq!(status_of(&app, &ehr).await.1, next(&latest));
}

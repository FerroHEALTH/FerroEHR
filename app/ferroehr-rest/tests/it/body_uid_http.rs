// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a write states and a version would be served without is refused, and
//! nothing is written: a body `uid` of another versioned object (ITS-REST
//! `composition_update`: "it must match the `uid_based_id` in the URL"; BASE
//! `OBJECT_VERSION_ID.object_id`), and an attribute of a commit audit that no
//! version keeps or that breaks its class (RM `data_types` `DV_TEXT`).

use axum::Router;
use http::StatusCode;
use serde_json::{Value, json};

use crate::common::{self, BASE, etag_uid, send, send_body};

/// Another versioned object than any the cases write.
const OTHER: &str = "8849182c-82ad-4088-a07f-48ead4180515";

fn folder() -> Value {
    json!({
        "_type": "FOLDER",
        "name": { "_type": "DV_TEXT", "value": "root" },
        "archetype_node_id": "openEHR-EHR-FOLDER.generic.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-FOLDER.generic.v1" },
            "rm_version": "1.1.0"
        }
    })
}

fn openehr_text(code: &str, value: &str) -> Value {
    json!({
        "_type": "DV_CODED_TEXT",
        "value": value,
        "defining_code": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
            "code_string": code
        }
    })
}

/// An audit of a modification.
fn audit() -> Value {
    json!({
        "change_type": openehr_text("251", "modification"),
        "committer": { "_type": "PARTY_IDENTIFIED", "name": "Dr Example" }
    })
}

/// The latest `EHR_STATUS` of `ehr` and the uid of its version.
async fn status_of(app: &Router, ehr: &str) -> (Value, String) {
    let uri = format!("{BASE}/ehr/{ehr}/ehr_status");
    let (status, headers, body) = send(app, common::get(&uri)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body = serde_json::from_str(&body).expect("an EHR_STATUS");
    (body, etag_uid(&headers))
}

/// Writes `body` at `path` three times: naming another object by its own id and
/// by a version of it, which is refused, and naming the version it follows.
async fn assert_only_its_own_uid(app: &Router, path: &str, mut body: Value, latest: &str) {
    let own = latest.split("::").next().expect("an object id");
    for (class, uid, expected) in [
        (
            "HIER_OBJECT_ID",
            OTHER.to_owned(),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "OBJECT_VERSION_ID",
            latest.replace(own, OTHER),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "OBJECT_VERSION_ID",
            latest.to_owned(),
            StatusCode::NO_CONTENT,
        ),
    ] {
        body["uid"] = json!({ "_type": class, "value": uid });
        let request = common::req("PUT", path)
            .if_match(format!("\"{latest}\""))
            .json(body.to_string())
            .build();
        let (status, said) = send_body(app, request).await;
        assert_eq!(status, expected, "{path} {uid}: {said}");
    }
}

#[tokio::test]
async fn an_update_takes_only_the_uid_of_its_own_object() {
    let (_db, app) = common::app(common::api_config(false)).await;
    let ehr = common::create_ehr(&app).await;

    let (body, latest) = status_of(&app, &ehr).await;
    let path = format!("{BASE}/ehr/{ehr}/ehr_status");
    assert_only_its_own_uid(&app, &path, body, &latest).await;

    let path = format!("{BASE}/ehr/{ehr}/directory");
    let request = common::req("POST", path.clone())
        .json(folder().to_string())
        .build();
    let (status, headers, said) = send(&app, request).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    assert_only_its_own_uid(&app, &path, folder(), &etag_uid(&headers)).await;
}

/// One modification of the `EHR_STATUS` in a CONTRIBUTION, sound in itself.
/// Each case then breaks one thing.
#[tokio::test]
async fn a_contribution_that_would_lose_what_it_states_is_refused() {
    let (_db, app) = common::app(common::api_config(false)).await;
    let ehr = common::create_ehr(&app).await;
    let (body, latest) = status_of(&app, &ehr).await;
    let own = latest.split("::").next().expect("an object id");
    let sound = json!({
        "audit": audit(),
        "versions": [{
            "commit_audit": audit(),
            "preceding_version_uid": { "_type": "OBJECT_VERSION_ID", "value": latest },
            "lifecycle_state": openehr_text("532", "complete"),
            "data": body
        }]
    });
    let dutch = json!({
        "_type": "CODE_PHRASE",
        "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "ISO_639-1" },
        "code_string": "nl"
    });
    let empty = json!({ "_type": "DV_TEXT", "value": "" });
    let foreign = json!(latest.replace(own, OTHER));
    let commit = |body: &Value| {
        common::req("POST", format!("{BASE}/ehr/{ehr}/contribution"))
            .json(body.to_string())
            .build()
    };
    for (member, attribute, value) in [
        ("/versions/0/data/uid", "value", &foreign),
        ("/audit/change_type", "language", &dutch),
        ("/versions/0/commit_audit/change_type", "language", &dutch),
        ("/versions/0/lifecycle_state", "language", &dutch),
        ("/audit", "description", &empty),
        ("/versions/0/commit_audit", "description", &empty),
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

    let (status, said) = send_body(&app, commit(&sound)).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    assert_ne!(status_of(&app, &ehr).await.1, latest, "the sound one is");
}

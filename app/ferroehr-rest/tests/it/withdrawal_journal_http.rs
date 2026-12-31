// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a client is answered while the journal of withdrawals cannot be
//! written (`[recovery]`): `503` with a `Retry-After` (RFC 9110 §15.6.4), and
//! nothing of the act is done. No openEHR spec governs the journal: our own
//! design (#8361).

use http::{StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::common::{self, BASE, EXT, create_ehr, send_body};

/// Says in the store whether the journal can be written, as the server that
/// copies does.
async fn refusing(pool: &PgPool, refusing: bool) {
    sqlx::query("UPDATE clinical.withdrawal_head SET kept = true, refusing = $1")
        .bind(refusing)
        .execute(pool)
        .await
        .expect("the store notes it");
}

/// Sends `body` to `path`, or deletes `path` without one.
async fn withdraw(app: &axum::Router, path: &str, body: Option<&Value>) -> (StatusCode, String) {
    let request = match body {
        Some(body) => common::post_json(path, &body.to_string()),
        None => common::req("DELETE", path).build(),
    };
    let (status, headers, answer) = common::send(app, request).await;
    assert_eq!(
        headers.contains_key(header::RETRY_AFTER),
        status == StatusCode::SERVICE_UNAVAILABLE,
        "{path}: {headers:?}"
    );
    (status, answer)
}

#[tokio::test]
async fn an_act_the_journal_cannot_take_is_answered_503_and_not_done() {
    let (db, app) = common::app(common::api_config(true)).await;
    let ehr = create_ehr(&app).await;
    let acts = [
        (
            format!("{EXT}/admin/restriction"),
            Some(json!({ "ehr_id": ehr, "ground": "gdpr-18-1-a" })),
        ),
        (
            format!("{EXT}/admin/research-objection"),
            Some(json!({ "ehr_id": ehr, "objected": true })),
        ),
        (format!("{BASE}/admin/ehr/{ehr}"), None),
    ];
    refusing(&db.pool(), true).await;
    for (path, body) in &acts {
        let (status, answer) = withdraw(&app, path, body.as_ref()).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{path}: {answer}");
        assert!(
            answer.contains("nothing was changed") && !answer.contains(&ehr),
            "{path}: {answer}"
        );
    }
    let register = common::get(&format!("{EXT}/admin/restriction?ehr_id={ehr}"));
    let (status, body) = send_body(&app, register).await;
    assert_eq!(status, StatusCode::OK, "the EHR is not erased: {body}");
    assert!(body.contains("\"restrictions\":[]"), "{body}");
    let objection = common::get(&format!("{EXT}/admin/research-objection?ehr_id={ehr}"));
    let (_, body) = send_body(&app, objection).await;
    let body: Value = serde_json::from_str(&body).expect("JSON");
    assert_eq!(body["objected"], json!(false));

    // The same requests are taken once the journal can be written again, the erasure once the
    // restriction is lifted (GDPR Art. 18).
    refusing(&db.pool(), false).await;
    let [restriction, objection, erasure] = &acts;
    let lift = (
        format!("{EXT}/admin/restriction/lift"),
        Some(json!({ "ehr_id": ehr })),
    );
    for ((path, body), expected) in [
        (restriction, StatusCode::NO_CONTENT),
        (objection, StatusCode::NO_CONTENT),
        (erasure, StatusCode::CONFLICT),
        (&lift, StatusCode::NO_CONTENT),
        (erasure, StatusCode::NO_CONTENT),
    ] {
        let (status, answer) = withdraw(&app, path, body.as_ref()).await;
        assert_eq!(status, expected, "{path}: {answer}");
    }
}

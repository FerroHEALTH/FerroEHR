// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the `204` of a restriction or a hold says of a document that was moved to another
//! record before (#8907): that it was moved, and the copy only to a caller who may read the
//! record it is in. No openEHR spec governs it: our own design.

use ferroehr::ids::EhrId;
use ferroehr::policy_register::Register;
use http::{Request, StatusCode, header};
use serde_json::{Value, json};

use crate::access_justified_http::{Deployment, basic};
use crate::common::{self, BASE, EXT};

/// A document of one record and its copy in another patient's.
struct Moved {
    d: Deployment,
    /// The record the copy is in.
    other: String,
    /// The version the document became.
    copy: String,
}

impl Moved {
    async fn new() -> Self {
        let d = Deployment::new().await;
        let delay = r#"{"enabled": true, "categories": [], "max_delay": "72h"}"#;
        d.svc
            .put_policy_register(Register::AccessDelay, 0, delay)
            .await
            .expect("the delay is on");
        let (_, _, body) = posts(&d, "ehr", &common::subject_status("patient-8907")).await;
        let created: Value = serde_json::from_str(&body).expect("EHR json");
        let other = created["ehr_id"]["value"]
            .as_str()
            .expect("an id")
            .to_owned();
        let document = common::ips_canonical_composition().to_string();
        let (_, headers, _) = posts(&d, &format!("ehr/{other}/composition"), &document).await;
        let etag = headers[header::ETAG].to_str().expect("text");
        let copy = etag.trim_start_matches("W/").trim_matches('"').to_owned();
        Self { d, other, copy }
    }

    /// Keeps that the document was moved to the other record.
    async fn moves(&self) {
        sqlx::query(
            "INSERT INTO clinical.undone_merge_decision (merge_id, ehr_id, vo_id, decision, \
                    reason, decided_by, done_at, to_ehr_id, moved_from, moved_to) \
             VALUES (gen_random_uuid(), $1::uuid, $2::uuid, 'move', 'theirs', 'an operator', \
                    now(), $3::uuid, $2 || '::a.example::1', $4)",
        )
        .bind(&self.d.ehr)
        .bind(&self.d.vo)
        .bind(&self.other)
        .bind(&self.copy)
        .execute(&self.d.pool)
        .await
        .expect("the move is kept");
    }

    /// What the administrator is told by each of the three acts on the document, each of
    /// which names nothing of the other record but what `expected` does.
    async fn assert_told(&self, expected: Option<&str>) {
        let (ehr_id, vo_id) = (&self.d.ehr, &self.d.vo);
        for (path, body) in [
            (
                "restriction",
                json!({"ehr_id": ehr_id, "vo_id": vo_id, "ground": "gdpr-18-1-a"}),
            ),
            ("retention/hold", json!({"vo_id": vo_id, "held": true})),
            (
                "access-delay",
                json!({"ehr_id": ehr_id, "vo_id": vo_id, "note": "to explain first"}),
            ),
        ] {
            let uri = format!("{EXT}/admin/{path}");
            let request = Request::post(&uri)
                .header(header::AUTHORIZATION, basic("root"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(axum::body::Body::from(body.to_string()))
                .expect("a request");
            let (status, headers, body) = common::send(&self.d.app, request).await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{uri}: {body}");
            let told = headers.get("ferroehr-notices");
            let told = told.map(|value| value.to_str().expect("text"));
            assert_eq!(told, expected, "{uri}");
            assert!(!format!("{headers:?}").contains(&self.other), "{uri}");
        }
    }

    /// Whether the administrator reads the record the copy is in.
    async fn is_open(&self) -> bool {
        let request = Request::get(format!("{BASE}/ehr/{}", self.other))
            .header(header::AUTHORIZATION, basic("root"))
            .header(header::ACCEPT, "application/json")
            .body(axum::body::Body::empty())
            .expect("a request");
        common::send(&self.d.app, request).await.0 == StatusCode::OK
    }

    fn other(&self) -> EhrId {
        EhrId(self.other.parse().expect("an id"))
    }
}

/// Posts `body` to `path` as the clinician; the answer, which is a `201`.
async fn posts(d: &Deployment, path: &str, body: &str) -> (StatusCode, http::HeaderMap, String) {
    let request = Request::post(format!("{BASE}/{path}"))
        .header(header::AUTHORIZATION, basic("clinician"))
        .header(header::CONTENT_TYPE, "application/json")
        .header("Prefer", "return=representation")
        .body(axum::body::Body::from(body.to_owned()))
        .expect("a request");
    let answer = common::send(&d.app, request).await;
    assert_eq!(answer.0, StatusCode::CREATED, "{path}: {}", answer.2);
    answer
}

#[tokio::test]
async fn who_may_read_the_other_record_is_told_the_version_the_document_became() {
    let moved = Moved::new().await;
    moved.assert_told(None).await;

    moved.moves().await;

    assert!(moved.is_open().await, "the administrator reads it");
    let named = format!("document-moved={}", moved.copy);
    moved.assert_told(Some(&named)).await;
}

#[tokio::test]
async fn who_is_refused_the_other_record_is_told_of_the_move_alone() {
    let moved = Moved::new().await;
    moved.moves().await;
    let refusing = common::directive_settings(&[common::access_directive("restriction", &[])]);
    common::commit_access_settings(&moved.d.svc, moved.other(), refusing).await;
    assert!(!moved.is_open().await, "the patient keeps them out");

    moved.assert_told(Some("document-moved")).await;
}

#[tokio::test]
async fn a_restriction_of_the_other_record_leaves_the_move_alone_too() {
    let moved = Moved::new().await;
    moved.moves().await;
    moved
        .d
        .svc
        .restrict_processing(moved.other(), None, "gdpr-18-1-a", None)
        .await
        .expect("restricted");

    moved.assert_told(Some("document-moved")).await;
}

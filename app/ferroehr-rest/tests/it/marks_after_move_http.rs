// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the `204` of a restriction or a hold says of a document that was moved to another
//! record before (#8907): that it was moved, and the copy only to a caller who may read
//! it there. No openEHR spec governs it: our own design.

use ferroehr::ids::{EhrId, VoId};
use ferroehr::policy_register::Register;
use http::{Request, StatusCode, header};
use serde_json::{Value, json};

use crate::access_justified_http::{Deployment, basic};
use crate::common::{self, BASE, EXT};
use crate::smart_http::{config, issuer, token};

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
        self.assert_told_stating(&[], expected).await;
    }

    /// [`Self::assert_told`] of an administrator who states `headers` with each act.
    async fn assert_told_stating(&self, headers: &[(&str, &str)], expected: Option<&str>) {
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
            let mut request = Request::post(&uri)
                .header(header::AUTHORIZATION, basic("root"))
                .header(header::CONTENT_TYPE, "application/json");
            for (name, value) in headers {
                request = request.header(*name, *value);
            }
            let request = request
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
        self.reads("", &[]).await == StatusCode::OK
    }

    /// What a read of `path` in the record the copy is in answers an administrator who states
    /// `headers`.
    async fn reads(&self, path: &str, headers: &[(&str, &str)]) -> StatusCode {
        let mut request = Request::get(format!("{BASE}/ehr/{}{path}", self.other))
            .header(header::AUTHORIZATION, basic("root"))
            .header(header::ACCEPT, "application/json");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let request = request.body(axum::body::Body::empty()).expect("a request");
        common::send(&self.d.app, request).await.0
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

/// The record is open to them and the document is not: the patient hides it, or it has a
/// restriction of its own. They are told what one who is refused the record is.
#[tokio::test]
async fn who_is_refused_the_copy_alone_is_told_of_the_move_alone() {
    for hidden in [true, false] {
        let moved = Moved::new().await;
        moved.moves().await;
        let copy = moved.copy.split("::").next().expect("an id");
        let path = format!("/composition/{copy}");
        assert_eq!(moved.reads(&path, &[]).await, StatusCode::OK, "{hidden}");
        if hidden {
            let directive = common::access_directive("restriction", &[copy]);
            let refusing = common::directive_settings(&[directive]);
            common::commit_access_settings(&moved.d.svc, moved.other(), refusing).await;
        } else {
            let object = VoId(copy.parse().expect("an id"));
            moved
                .d
                .svc
                .restrict_processing(moved.other(), Some(object), "gdpr-18-1-a", None)
                .await
                .expect("restricted");
        }
        assert!(moved.is_open().await, "{hidden}: the record itself is open");
        assert_ne!(moved.reads(&path, &[]).await, StatusCode::OK, "{hidden}");

        moved.assert_told(Some("document-moved")).await;
    }
}

/// The emergency is that of the record they name. A read of the other one would be recorded
/// there with its reason, and this answer is not.
#[tokio::test]
async fn an_emergency_stated_with_the_mark_does_not_name_the_copy() {
    let moved = Moved::new().await;
    moved.moves().await;
    common::commit_justified_policy(
        &moved.d.svc,
        &[common::justification(&["ETREAT"], true, &["professional"])],
        &json!({}),
    )
    .await;
    let refusing = common::directive_settings(&[common::access_directive("restriction", &[])]);
    common::commit_access_settings(&moved.d.svc, moved.other(), refusing).await;
    let stated = [
        (common::PURPOSE_HEADER, "ETREAT"),
        (common::REASON_HEADER, "Unresponsive%20on%20arrival"),
    ];
    assert!(!moved.is_open().await, "the patient keeps them out");
    assert_eq!(
        moved.reads("", &stated).await,
        StatusCode::OK,
        "an emergency opens it"
    );

    moved
        .assert_told_stating(&stated, Some("document-moved"))
        .await;
}

/// A new record through the token `credential`: its id and the version of its `EHR_STATUS`.
async fn creates(app: &axum::Router, credential: &str) -> (String, String) {
    let request = common::req("POST", format!("{BASE}/ehr"))
        .auth(credential)
        .accept("application/json")
        .header("Prefer", "return=representation");
    let (status, _, body) = common::send(app, request.build()).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = |body: &str, at: &str| -> String {
        let read: Value = serde_json::from_str(body).expect("json");
        read[at]["value"].as_str().expect("an id").to_owned()
    };
    let ehr = id(&body, "ehr_id");
    let request = common::req("GET", format!("{BASE}/ehr/{ehr}/ehr_status"))
        .auth(credential)
        .accept("application/json");
    let (status, _, body) = common::send(app, request.build()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    (ehr, id(&body, "uid"))
}

/// SMART on openEHR, `master08-scopes.adoc` §Resource Scopes: a token that administers and
/// reads no clinical data is not told where the document is.
#[tokio::test]
async fn a_token_that_reads_no_record_is_told_of_the_move_alone() {
    let issuer = issuer().await;
    let mut config = config(&issuer.uri(), false);
    config.api.admin = true;
    let (db, app) = common::app(config).await;
    let with = |scope: &str| token(&issuer.uri(), scope, &json!({}));
    let all = with(common::FULL_SCOPES);
    let (ehr, status) = creates(&app, &all).await;
    let (other, copy) = creates(&app, &all).await;
    let vo = status.split("::").next().expect("an id").to_owned();
    sqlx::query(
        "INSERT INTO clinical.undone_merge_decision (merge_id, ehr_id, vo_id, decision, \
                reason, decided_by, done_at, to_ehr_id, moved_from, moved_to) \
         VALUES (gen_random_uuid(), $1::uuid, $2::uuid, 'move', 'theirs', 'an operator', \
                now(), $3::uuid, $4, $5)",
    )
    .bind(&ehr)
    .bind(&vo)
    .bind(&other)
    .bind(&status)
    .bind(&copy)
    .execute(&db.pool())
    .await
    .expect("the move is kept");

    let named = format!("document-moved={copy}");
    for (scope, expected) in [
        ("user/composition-*.r __ferroehr.platform", named.as_str()),
        ("__ferroehr.platform", "document-moved"),
    ] {
        let hold = json!({"vo_id": vo, "held": true});
        let request = common::req("POST", format!("{EXT}/admin/retention/hold"))
            .auth(&with(scope))
            .json(hold.to_string());
        let (code, headers, body) = common::send(&app, request.build()).await;
        assert_eq!(code, StatusCode::NO_CONTENT, "{scope}: {body}");
        assert_eq!(headers["ferroehr-notices"], expected, "{scope}");
    }
}

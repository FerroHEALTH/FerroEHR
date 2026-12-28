// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An attestation is added to one version (RM common master06 §Attestation), so a
//! rule of the access policy judges it by what that version states and by the
//! latest one, as it judges a read of the version. No openEHR spec governs the
//! rule: our own design.

use axum::Router;
use http::{StatusCode, header};
use serde_json::{Value, json};

use crate::access_evaluator_http::{app, credential, send};
use crate::commit_set_rules_http::{FIRST, SECOND, attested, audit, event, next, opts};
use crate::common::{self, BASE, etag_uid, req};
use crate::controller_rules_http::{performs, put_policy, role, rule};
use crate::smart_contribution_http::name_caller;

/// `user`'s attestation of the version `uid` of `ehr`: the status and what the
/// answer says, without the uid and the name of the request.
async fn attest(
    app: &Router,
    ehr: &str,
    (user, issuer): (&str, &str),
    uid: &str,
) -> (StatusCode, Value) {
    let mut set = json!({ "_type": "CONTRIBUTION", "versions": [attested(uid)],
        "audit": audit("249", "creation") });
    let caller = json!({ "_type": "PARTY_IDENTIFIED",
        "identifiers": [{ "_type": "DV_IDENTIFIER", "issuer": issuer, "id": user }] });
    name_caller(&mut set, &caller);
    let uri = format!("{BASE}/ehr/{ehr}/contribution");
    let body = ("application/json", set.to_string());
    let (status, said) = send(app, "POST", &uri, user, None, Some(body)).await;
    let (object, _) = uid.split_once("::").expect("a version uid");
    let tree = uid.rsplit("::").next().expect("a version tree id");
    let told = said
        .replace(&format!("{object}::{tree}"), "VERSION")
        .replace(uid, "VERSION");
    if told.is_empty() {
        return (status, Value::Null);
    }
    let mut told: Value = serde_json::from_str(&told).expect("a JSON answer");
    told.as_object_mut().expect("an object").remove("instance");
    (status, told)
}

/// A caller whom a rule refuses the first version and admits to the latest attests
/// the latest alone, and the first answers as a version that is not there.
#[tokio::test]
async fn an_attestation_is_judged_by_the_version_it_is_added_to() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    for (_, opt) in opts("433") {
        svc.template_adl14_upload(&opt)
            .await
            .expect("the template uploads");
    }
    let posted = |method: &str, path: String, body: &Value| {
        req(method, format!("{BASE}/{path}"))
            .auth(credential("psychiatrist"))
            .json(body.to_string())
    };
    let made = async |request: common::Req| {
        let (status, headers, said) = common::send(&app, request.build()).await;
        assert!(status.is_success(), "{status}: {said}");
        etag_uid(&headers)
    };
    let ehr = made(req("POST", format!("{BASE}/ehr")).auth(credential("psychiatrist"))).await;
    let path = format!("ehr/{ehr}/composition");
    let first = made(posted("POST", path.clone(), &event(FIRST))).await;
    let object = first.split("::").next().expect("an object id");
    let changed = posted("PUT", format!("{path}/{object}"), &event(SECOND))
        .header(header::IF_MATCH, format!("\"{first}\""));
    let second = made(changed).await;

    performs(&svc, &pool, "nurse", "NURSE").await;
    let refusing = rule(
        "deny",
        &json!({ "applies_to": [role("NURSE")],
            "data": [{ "_type": "ACCESS_DATA_SCOPE", "templates": [FIRST] }] }),
    );
    put_policy(&app, &json!({ "rules": [refusing] })).await;

    let attestations = async || -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM clinical.vo_attestation")
            .fetch_one(&pool)
            .await
            .expect("the stored attestations")
    };
    let nurse = ("nurse", svc.basic_issuer());
    let hidden = attest(&app, &ehr, nurse, &first).await;
    let unknown = attest(&app, &ehr, nurse, &next(&second)).await;
    assert_eq!(unknown.0, StatusCode::BAD_REQUEST, "{}", unknown.1);
    assert_eq!(hidden, unknown, "hidden and unknown read alike");
    assert_eq!(attestations().await, 0, "nothing is stored");

    let (status, said) = attest(&app, &ehr, nurse, &second).await;
    assert_eq!(status, StatusCode::CREATED, "the latest: {said}");
    let other = ("psychiatrist", svc.basic_issuer());
    let (status, said) = attest(&app, &ehr, other, &first).await;
    assert_eq!(status, StatusCode::CREATED, "another caller: {said}");
    assert_eq!(attestations().await, 2, "each is stored");
}

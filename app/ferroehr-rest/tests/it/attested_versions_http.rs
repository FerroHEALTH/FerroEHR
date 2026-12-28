// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An attestation is added to one version (RM common master06 §Attestation), and
//! a change or a deletion follows one, so a rule of the access policy judges each
//! by what that version states and by the latest one, as it judges a read of the
//! version. No openEHR spec governs the rule: our own design.

use axum::Router;
use http::{StatusCode, header};
use serde_json::{Value, json};

use crate::access_evaluator_http::{app, credential, send};
use crate::commit_set_rules_http::{
    FIRST, SECOND, attested, audit, deletion, event, modification, next, opts,
};
use crate::common::{self, BASE, etag_uid, req};
use crate::controller_rules_http::{performs, put_policy, role, rule};
use crate::smart_contribution_http::name_caller;
use crate::smart_extract_http::{extract, item, received, unheld};

/// `user`'s attestation of the version `uid` of `ehr`, as [`commit`] answers it.
async fn attest(app: &Router, ehr: &str, caller: (&str, &str), uid: &str) -> (StatusCode, Value) {
    commit(app, ehr, caller, (uid, attested(uid))).await
}

/// `user`'s commit into `ehr` of `member`, which names the version `uid`: the
/// status and what the answer says, without that uid and the name of the request.
async fn commit(
    app: &Router,
    ehr: &str,
    (user, issuer): (&str, &str),
    (uid, member): (&str, Value),
) -> (StatusCode, Value) {
    let mut set = json!({ "_type": "CONTRIBUTION", "versions": [member],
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
        .replace(uid, "VERSION")
        .replace(&format!("version {tree},"), "VERSION,");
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

/// A caller whom a rule refuses one line of an object and admits to the latest
/// version changes and deletes the latest alone, and the version of the other line
/// answers as one that is not there.
#[tokio::test]
async fn a_change_and_a_deletion_are_judged_by_the_version_they_follow() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    for (_, opt) in opts("433") {
        svc.template_adl14_upload(&opt)
            .await
            .expect("the template uploads");
    }
    let doctor = ("psychiatrist", svc.basic_issuer());
    let request = req("POST", format!("{BASE}/ehr")).auth(credential(doctor.0));
    let (status, headers, said) = common::send(&app, request.build()).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let ehr = etag_uid(&headers);
    let id = ehr.parse().expect("an EHR id");
    let import = async |uid: &str, template: &str| {
        let versions = [received(uid, 9, Some(&event(template)))];
        let body = extract(&[item("X_VERSIONED_COMPOSITION", &versions)]);
        let body = openehr_its::json::from_canonical_value(&body).expect("an EXTRACT");
        Box::pin(svc.import_ehr_extract(id, body, &ferroehr::service::ehr::scope::Unscoped))
            .await
            .unwrap_or_else(|error| panic!("the import of {uid}: {error:?}"));
    };
    let copy = unheld();
    import(&copy, SECOND).await;
    let change = |uid: &str| modification(uid, &event(SECOND));
    let (status, said) = commit(&app, &ehr, doctor, (&copy, change(&copy))).await;
    assert_eq!(status, StatusCode::CREATED, "a line of our own: {said}");
    let object = copy.split("::").next().expect("an object id");
    let there = format!("{object}::z.example::1.1.1");
    import(&there, FIRST).await;
    let line = async || -> String {
        sqlx::query_scalar(
            "SELECT vo_id::text || '::' || creating_system_id || '::1.1.' || branch_version \
             FROM clinical.version WHERE vo_id = $1::uuid AND branch_number = 1 \
             AND creating_system_id <> 'z.example' ORDER BY branch_version DESC LIMIT 1",
        )
        .bind(object)
        .fetch_one(&pool)
        .await
        .expect("the last version of our own line")
    };
    let here = line().await;
    let (status, said) = commit(&app, &ehr, doctor, (&here, change(&here))).await;
    assert_eq!(status, StatusCode::CREATED, "the latest version: {said}");

    performs(&svc, &pool, "nurse", "NURSE").await;
    let refusing = rule(
        "deny",
        &json!({ "applies_to": [role("NURSE")],
            "data": [{ "_type": "ACCESS_DATA_SCOPE", "templates": [FIRST] }] }),
    );
    put_policy(&app, &json!({ "rules": [refusing] })).await;
    let versions = async || -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM clinical.version WHERE vo_id = $1::uuid")
            .bind(object)
            .fetch_one(&pool)
            .await
            .expect("the stored versions")
    };
    let before = versions().await;
    let nurse = ("nurse", svc.basic_issuer());
    let absent = format!("{object}::z.example::1.7.1");
    let ways: [fn(&str) -> Value; 2] = [|uid| modification(uid, &event(SECOND)), deletion];
    for member in ways {
        let hidden = commit(&app, &ehr, nurse, (&there, member(&there))).await;
        let unknown = commit(&app, &ehr, nurse, (&absent, member(&absent))).await;
        assert!(unknown.0.is_client_error(), "{}", unknown.1);
        assert_eq!(hidden, unknown, "hidden and unknown read alike");
        assert_eq!(versions().await, before, "nothing is stored");
    }

    let here = line().await;
    let (status, said) = commit(&app, &ehr, nurse, (&here, change(&here))).await;
    assert_eq!(status, StatusCode::CREATED, "the latest: {said}");
    let (status, said) = commit(&app, &ehr, doctor, (&there, deletion(&there))).await;
    assert_eq!(status, StatusCode::CREATED, "another caller: {said}");
    assert_eq!(versions().await, before + 2, "each is stored");
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An EHR Extract import into an EHR that exists meets the settings of that EHR
//! and the rules of the policy as a commit of the same content does (RM ehr
//! `ehr_access.adoc`: "All access decisions to data in the EHR must be made in
//! accordance with the policies and rules in this object"). RM EHR Extract says
//! nothing of the receiver's rules: our own design.

use axum::Router;
use http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::access_evaluator_http::{app, directive, ehr_with_composition, naming, refusal, send};
use crate::common::{self, BASE, EXT};
use crate::controller_rules_http::{IPS, performs, put_policy, role, rule, term};
use crate::smart_extract_http::{extract, item, received, unheld};

/// The IPS composition as a source committed it under the template `template`,
/// which this server need not hold.
fn composition(template: &str) -> Value {
    let mut composition = common::ips_canonical_composition();
    composition
        .as_object_mut()
        .expect("an object")
        .remove("uid");
    composition["archetype_details"]["template_id"]["value"] = json!(template);
    composition
}

/// The item of one new COMPOSITION in the versions `templates`, each of the
/// template it names, the last one the latest.
pub(crate) fn new_object(templates: &[&str]) -> Value {
    let first = unheld();
    let versions: Vec<Value> = (1..)
        .zip(templates)
        .map(|(number, template)| {
            let uid = first.replace("::1", &format!("::{number}"));
            received(&uid, number, Some(&composition(template)))
        })
        .collect();
    item("X_VERSIONED_COMPOSITION", &versions)
}

/// Posts the EXTRACT of `items` to the import route `path` as `user`.
pub(crate) async fn import(
    app: &Router,
    path: &str,
    user: &str,
    items: &[Value],
) -> (StatusCode, String) {
    let uri = format!("{EXT}/message/import{path}");
    let body = ("application/json", extract(items).to_string());
    send(app, "POST", &uri, user, None, Some(body)).await
}

/// `user`'s commit of the IPS composition to `ehr`.
async fn commit(app: &Router, ehr: &str, user: &str) -> (StatusCode, String) {
    let uri = format!("{BASE}/ehr/{ehr}/composition");
    let body = ("application/json", composition(IPS).to_string());
    send(app, "POST", &uri, user, None, Some(body)).await
}

/// The clinical versions the store holds.
async fn versions(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM clinical.version")
        .fetch_one(pool)
        .await
        .expect("the stored versions")
}

/// An EHR that refuses the caller as a whole refuses the caller's import, also
/// where one of its directives reads the data and so leaves the decision to what is
/// written; the caller the settings permit imports the same.
#[tokio::test]
async fn an_import_into_an_ehr_that_refuses_the_caller_stores_nothing() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let (ehr, _) = ehr_with_composition(&app).await;
    let nurse = common::basic_person(&pool, "nurse").await;
    let psychiatrist = common::basic_person(&pool, "psychiatrist").await;
    let mut settings = common::access_settings("restricted", &[]);
    settings["directives"] = json!([
        directive(
            "consent",
            "deny",
            &json!({ "applies_to": naming(nurse),
                "data": [{ "_type": "ACCESS_DATA_SCOPE", "templates": [IPS] }] }),
        ),
        directive(
            "consent",
            "permit",
            &json!({ "applies_to": naming(psychiatrist) }),
        ),
    ]);
    common::commit_access_settings(&svc, ehr.parse().expect("an EHR id"), settings).await;
    let into = format!("/{ehr}");
    let before = versions(&pool).await;

    let (status, committed) = commit(&app, &ehr, "nurse").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a commit: {committed}");
    let (status, imported) = import(&app, &into, "nurse", &[new_object(&[IPS])]).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "an import: {imported}");
    assert_eq!(
        refusal(&imported),
        refusal(&committed),
        "an import is refused in the words a commit is"
    );
    let (status, body) = import(&app, &into, "nurse", &[new_object(&["Another.v1"])]).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "another template: {body}");
    let deleted = item("X_VERSIONED_COMPOSITION", &[received(&unheld(), 1, None)]);
    let (status, body) = import(&app, &into, "nurse", std::slice::from_ref(&deleted)).await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "a deleted version alone: {body}"
    );
    assert_eq!(versions(&pool).await, before, "nothing is stored");

    let (status, body) = import(&app, &into, "psychiatrist", &[new_object(&["Another.v1"])]).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "the permitted: {body}");
    let (status, body) = import(&app, &into, "psychiatrist", &[deleted]).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "the permitted: {body}");
}

/// A rule of the policy that lets a caller write the listed templates alone holds
/// for each version an import lands, and one version of another template refuses the
/// whole. A clone makes its own EHR and stays as it was (#5513).
#[tokio::test]
async fn an_import_lands_no_version_a_rule_refuses_its_caller() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let (ehr, _) = ehr_with_composition(&app).await;
    performs(&svc, &pool, "nurse", "NURSE").await;
    let listed = rule(
        "permit",
        &json!({ "data": [{ "_type": "ACCESS_DATA_SCOPE", "templates": [IPS] }] }),
    );
    let only = rule(
        "deny",
        &json!({ "applies_to": [role("NURSE")], "operations": [term("write")],
            "exceptions": [listed] }),
    );
    put_policy(&app, &json!({ "rules": [only] })).await;
    let into = format!("/{ehr}");
    let before = versions(&pool).await;
    let other = new_object(&["Another.v1"]);
    for (what, items) in [
        ("another template", vec![other.clone()]),
        (
            "one beside a listed one",
            vec![new_object(&[IPS]), other.clone()],
        ),
        ("an earlier version", vec![new_object(&["Another.v1", IPS])]),
    ] {
        let (status, body) = import(&app, &into, "nurse", &items).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{what}: {body}");
        assert_eq!(
            refusal(&body).0,
            json!("refused-policy-denied"),
            "{what}: {body}"
        );
        assert_eq!(versions(&pool).await, before, "{what}: nothing is stored");
    }
    let (status, body) = import(&app, &into, "nurse", &[new_object(&[IPS])]).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "the listed one: {body}");
    let (status, body) = import(&app, &into, "psychiatrist", std::slice::from_ref(&other)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "another caller: {body}");

    let ehr_status = json!({
        "_type": "EHR_STATUS", "archetype_node_id": "openEHR-EHR-EHR_STATUS.generic.v1",
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                "value": "openEHR-EHR-EHR_STATUS.generic.v1" } },
        "name": { "_type": "DV_TEXT", "value": "EHR Status" },
        "subject": { "_type": "PARTY_SELF" }, "is_queryable": true, "is_modifiable": true
    });
    let clone = [
        item(
            "X_VERSIONED_EHR_STATUS",
            &[received(&unheld(), 1, Some(&ehr_status))],
        ),
        new_object(&["Another.v1"]),
    ];
    let fresh = format!("?ehr_id={}", uuid::Uuid::now_v7());
    let (status, body) = import(&app, &fresh, "nurse", &clone).await;
    assert_eq!(status, StatusCode::CREATED, "a clone: {body}");
}

/// A new version of an object the person has restricted for the caller (EHDS
/// Art. 8) answers an import as an object that is not there, as it answers a commit,
/// and leaves the object as it is.
#[tokio::test]
async fn an_import_onto_an_object_the_caller_may_not_see_is_refused() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let (ehr, vo) = ehr_with_composition(&app).await;
    let nurse = common::basic_person(&pool, "nurse").await;
    let mut restriction = common::access_directive("restriction", &[&vo]);
    restriction["applies_to"] = naming(nurse);
    common::commit_access_settings(
        &svc,
        ehr.parse().expect("an EHR id"),
        common::directive_settings(&[restriction]),
    )
    .await;
    let into = format!("/{ehr}");
    let uid = format!("{vo}::source.example::2");
    let changed = [item(
        "X_VERSIONED_COMPOSITION",
        &[received(&uid, 9, Some(&composition(IPS)))],
    )];
    let before = versions(&pool).await;
    let (status, body) = import(&app, &into, "nurse", &changed).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(!body.contains("refused-"), "it tells of no rule: {body}");
    assert_eq!(versions(&pool).await, before, "nothing is stored");
    let (status, body) = import(&app, &into, "psychiatrist", &changed).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "another caller: {body}");
}

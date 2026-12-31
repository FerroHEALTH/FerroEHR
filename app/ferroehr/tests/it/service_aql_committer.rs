// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `VERSION` paths below `commit_audit/committer`, executed against a real
//! PostgreSQL 19 (shared testkit harness, #7879).
//!
//! `AUDIT_DETAILS.committer` is a `PARTY_PROXY` (RM common master04 §Audit
//! Details): `external_ref` is declared by `PARTY_PROXY` and `name` by its
//! `PARTY_IDENTIFIED` subtype, so a `PARTY_SELF` committer answers neither.

use serde_json::{Value, json};

use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;

use crate::fixtures::{change_type, composition, create_ehr, first_version_uid};

/// Commits one composition as `committer`; returns its version uid.
pub(crate) async fn commit_as(svc: &FerroEhrService, ehr: EhrId, committer: Value) -> String {
    commit(svc, ehr, committer, composition("committer paths")).await
}

/// Commits the composition `data` as `committer`; returns its version uid.
pub(crate) async fn commit(
    svc: &FerroEhrService,
    ehr: EhrId,
    committer: Value,
    data: Value,
) -> String {
    let audit = json!({ "change_type": change_type("249", "creation"), "committer": committer });
    let contribution = json!({
        "_type": "CONTRIBUTION",
        "versions": [{
            "_type": "ORIGINAL_VERSION",
            "commit_audit": audit,
            "lifecycle_state": change_type("532", "complete"),
            "data": data
        }],
        "audit": audit
    });
    let created = svc
        .create_ehr_contribution(ehr, contribution)
        .await
        .expect("the contribution commits");
    first_version_uid(&created.body)
}

/// A `PARTY_IDENTIFIED` named `name` that refers to the person `id`.
pub(crate) fn person(name: &str, id: &str) -> Value {
    json!({
        "_type": "PARTY_IDENTIFIED",
        "name": name,
        "external_ref": {
            "_type": "PARTY_REF", "namespace": "hr", "type": "PERSON",
            "id": { "_type": "GENERIC_ID", "value": id, "scheme": "local" }
        }
    })
}

/// The rows `aql` answers over every EHR under `params`.
pub(crate) async fn rows(svc: &FerroEhrService, aql: &str, params: Value) -> Vec<Value> {
    let request = AqlQueryRequest {
        parameters: serde_json::from_value(params).expect("query parameters"),
        ..AqlQueryRequest::default()
    };
    svc.execute_aql(aql, None, &request)
        .await
        .unwrap_or_else(|e| panic!("query {aql:?}: {e:?}"))
        .result_set
        .to_value()
        .expect("a result set")["rows"]
        .as_array()
        .expect("rows array")
        .clone()
}

/// One composition by a named person, one by a person of the same store with
/// another id, one by a name without a reference and one by the subject.
async fn four_commits(svc: &FerroEhrService) -> [String; 4] {
    let (first, second) = (create_ehr(svc).await, create_ehr(svc).await);
    [
        commit_as(svc, first, person("A", "a-1")).await,
        commit_as(svc, second, person("B", "b-1")).await,
        commit_as(
            svc,
            first,
            json!({ "_type": "PARTY_IDENTIFIED", "name": "C" }),
        )
        .await,
        commit_as(svc, second, json!({ "_type": "PARTY_SELF" })).await,
    ]
}

/// Each path in `SELECT` reads the committer's own value, and is `null` where
/// the committer holds none: a `PARTY_SELF` has no name, and a party without
/// an `external_ref` no reference.
#[tokio::test]
async fn each_committer_path_answers_its_value_or_null() {
    let (_db, svc) = crate::fixtures::service().await;
    let [a, b, c, own] = four_commits(&svc).await;
    let answered = rows(
        &svc,
        "SELECT v/uid/value, v/commit_audit/committer/name, \
                v/commit_audit/committer/external_ref/id/value, \
                v/commit_audit/committer/external_ref/namespace, \
                v/commit_audit/committer/external_ref/type \
         FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
         ORDER BY v/commit_audit/time_committed/value",
        json!({}),
    )
    .await;
    assert_eq!(
        answered,
        [
            json!([a, "A", "a-1", "hr", "PERSON"]),
            json!([b, "B", "b-1", "hr", "PERSON"]),
            json!([c, "C", null, null, null]),
            json!([own, null, null, null, null]),
        ]
    );
}

/// Each path in `WHERE` keeps the versions whose committer holds the value,
/// `matches` a list of ids over every EHR, and a committer without the value
/// is in no answer but that of `NOT EXISTS`.
#[tokio::test]
async fn each_committer_path_filters_the_versions() {
    let (_db, svc) = crate::fixtures::service().await;
    let [a, b, c, own] = four_commits(&svc).await;
    for (filter, params, expected) in [
        ("name = 'A'", json!({}), vec![&a]),
        ("name = 'C'", json!({}), vec![&c]),
        (
            "external_ref/id/value = $id",
            json!({ "id": "b-1" }),
            vec![&b],
        ),
        (
            "external_ref/id/value matches {$one, $two, $three}",
            json!({ "one": "b-1", "two": "a-1", "three": "unknown" }),
            vec![&b, &a],
        ),
        ("external_ref/namespace = 'hr'", json!({}), vec![&b, &a]),
        ("external_ref/type = 'PERSON'", json!({}), vec![&b, &a]),
        ("external_ref/type = 'ORGANISATION'", json!({}), vec![]),
    ] {
        let answered = rows(
            &svc,
            &format!(
                "SELECT v/uid/value FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
                 WHERE v/commit_audit/committer/{filter} \
                 ORDER BY v/commit_audit/time_committed/value DESC"
            ),
            params,
        )
        .await;
        let expected: Vec<Value> = expected.into_iter().map(|uid| json!([uid])).collect();
        assert_eq!(answered, expected, "{filter}");
    }
    let unnamed = rows(
        &svc,
        "SELECT v/uid/value FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
         WHERE NOT EXISTS v/commit_audit/committer/name",
        json!({}),
    )
    .await;
    assert_eq!(unnamed, [json!([own])]);
}

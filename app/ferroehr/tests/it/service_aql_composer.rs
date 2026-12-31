// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The paths below `COMPOSITION.composer`, executed against a real
//! PostgreSQL 19 (shared testkit harness, #8834).
//!
//! `composer` is a `PARTY_PROXY` (RM 1.2.0 `ehr`, COMPOSITION): `name` and
//! `identifiers` are of `PARTY_IDENTIFIED`, `relationship` is of
//! `PARTY_RELATED`, so a `PARTY_SELF` has none of the three.

use serde_json::{Value, json};

use crate::fixtures::{composition, create_ehr};
use crate::service_aql_committer::{commit, person, rows};

/// A composition `composer` wrote.
fn written_by(composer: &Value) -> Value {
    let mut data = composition("composer paths");
    data["composer"] = composer.clone();
    data
}

/// A `PARTY_RELATED` named `name` of the openEHR relationship `code`.
fn related(code: &str, text: &str, name: Option<&str>) -> Value {
    let mut party = json!({
        "_type": "PARTY_RELATED",
        "relationship": {
            "_type": "DV_CODED_TEXT",
            "value": text,
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                "code_string": code
            }
        }
    });
    if let Some(name) = name {
        party["name"] = json!(name);
    }
    party
}

/// The whole composer answers its class, and the condition of the viewer's
/// composer filter keeps the patient's documents alone.
#[tokio::test]
async fn what_the_patient_composed_is_told_from_what_others_did() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    let mother = related("10", "mother", Some("Robin Sample"));
    let mut unnamed = related("10", "mother", None);
    unnamed["identifiers"] = json!([{ "_type": "DV_IDENTIFIER", "id": "R-1" }]);
    let own = json!({ "_type": "PARTY_SELF" });
    let mut oneself = related("0", "self", None);
    oneself["external_ref"] = person("", "p-2")["external_ref"].clone();
    let mut uids = Vec::new();
    for composer in [
        person("Sam Example", "p-1"),
        mother.clone(),
        unnamed,
        own.clone(),
        oneself,
    ] {
        uids.push(
            commit(
                &svc,
                ehr,
                person("Sam Example", "p-1"),
                written_by(&composer),
            )
            .await,
        );
    }
    let composers = rows(
        &svc,
        "SELECT c/composer FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
         ORDER BY v/commit_audit/time_committed/value",
        json!({}),
    )
    .await;
    assert_eq!(composers.len(), 5, "{composers:?}");
    assert_eq!(composers[0][0]["_type"], "PARTY_IDENTIFIED");
    assert_eq!(composers[1][0], mother);
    assert_eq!(composers[3][0], own);
    let patients = rows(
        &svc,
        "SELECT c/uid/value FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
         WHERE ((NOT EXISTS c/composer/name \
         AND NOT EXISTS c/composer/identifiers AND NOT EXISTS c/composer/relationship) \
         OR (c/composer/relationship/defining_code/terminology_id/value = 'openehr' \
         AND c/composer/relationship/defining_code/code_string = '0')) \
         ORDER BY v/commit_audit/time_committed/value",
        json!({}),
    )
    .await;
    assert_eq!(patients, [json!([uids[3]]), json!([uids[4]])]);
}

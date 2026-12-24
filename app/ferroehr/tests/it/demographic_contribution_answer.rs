// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A demographic CONTRIBUTION commit answers the CONTRIBUTION its read
//! serves, byte for byte (#7749): built from what the commit wrote where it
//! can be, read back where it cannot. ITS-REST
//! `operations/demographic_contribution_create.yaml` answers the CONTRIBUTION
//! under `return=representation`; how it is built is our own design.

use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::version_update::WriteRequest;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::fixtures::{change_type, commit_audit, committer, lifecycle};
use crate::service_demographic::{person, role};
use crate::typed_body::typed;

/// Commits `body` and asserts the answer serializes to the bytes the
/// demographic CONTRIBUTION read serves; the answer.
async fn answered(svc: &FerroEhrService, body: Value) -> Value {
    let answer = svc
        .demographic_contribution_create(body)
        .await
        .expect("the CONTRIBUTION commits")
        .body;
    let uid: Uuid = answer["uid"]["value"]
        .as_str()
        .expect("the CONTRIBUTION uid")
        .parse()
        .expect("a uuid");
    let read = svc
        .demographic_contribution_get(uid)
        .await
        .expect("the CONTRIBUTION reads")
        .body;
    assert_eq!(
        serde_json::to_string(&answer).expect("serializes"),
        serde_json::to_string(&read).expect("serializes"),
        "the answer is what the read serves",
    );
    answer
}

/// A creation member of `data`.
fn created(data: &Value) -> Value {
    json!({
        "data": data,
        "lifecycle_state": lifecycle("532"),
        "commit_audit": commit_audit("249", "creation", "author"),
    })
}

/// The version uid of the `index`th member of `answer`.
fn member(answer: &Value, index: usize) -> String {
    answer["versions"][index]["id"]["value"]
        .as_str()
        .expect("the member's version uid")
        .to_owned()
}

/// Creations of one and of several parties, with a coded description on the
/// CONTRIBUTION's audit and a text one on a member's, a modification with a
/// creation and a logical delete answer what their read serves.
#[tokio::test]
async fn a_party_set_answers_what_its_read_serves() {
    let (_db, svc) = crate::fixtures::service().await;
    let mut described = created(&person("One"));
    described["commit_audit"]["description"] =
        json!({ "_type": "DV_TEXT", "value": "Imported from the registry" });
    let one = answered(
        &svc,
        json!({
            "versions": [described],
            "audit": {
                "change_type": change_type("249", "creation"),
                "committer": committer("author"),
                "description": {
                    "_type": "DV_CODED_TEXT", "value": "batch",
                    "defining_code": {
                        "_type": "CODE_PHRASE",
                        "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
                        "code_string": "at0001"
                    }
                }
            }
        }),
    )
    .await;
    assert_eq!(one["versions"][0]["namespace"], "demographic");
    let performer = svc
        .party_create(
            PartyKind::Person,
            WriteRequest::new(typed(&person("Performer"))),
        )
        .await
        .expect("the performer commits")
        .body["uid"]["value"]
        .as_str()
        .and_then(|uid| uid.split("::").next())
        .expect("the performer's object id")
        .to_owned();
    let several = answered(
        &svc,
        json!({
            "versions": [
                created(&person("A")),
                created(&role("Nurse", &performer)),
                created(&person("B")),
            ],
            "audit": commit_audit("249", "creation", "author")
        }),
    )
    .await;
    assert_eq!(
        several["versions"].as_array().map(Vec::len),
        Some(3),
        "three versions"
    );
    let modified = answered(
        &svc,
        json!({
            "versions": [{
                "data": person("One, amended"),
                "lifecycle_state": lifecycle("532"),
                "preceding_version_uid": { "value": member(&one, 0) },
                "commit_audit": commit_audit("251", "modification", "author"),
            }, created(&person("C"))],
            "audit": commit_audit("251", "modification", "author")
        }),
    )
    .await;
    let amended = modified["versions"]
        .as_array()
        .and_then(|versions| {
            versions.iter().find(|v| {
                v["id"]["value"]
                    .as_str()
                    .is_some_and(|uid| uid.starts_with(&member(&one, 0)[..36]))
            })
        })
        .and_then(|v| v["id"]["value"].as_str())
        .expect("the amended version")
        .to_owned();
    answered(
        &svc,
        json!({
            "versions": [{
                "preceding_version_uid": { "value": amended },
                "lifecycle_state": lifecycle("523"),
                "commit_audit": commit_audit("523", "deleted", "author"),
            }],
            "audit": commit_audit("523", "deleted", "author")
        }),
    )
    .await;
}

/// A standalone attestation of a party version, which the read lists from
/// the store, answers what its read serves.
#[tokio::test]
async fn an_attestation_answers_what_its_read_serves() {
    let (_db, svc) = crate::fixtures::service().await;
    let attested = answered(
        &svc,
        json!({
            "versions": [created(&person("Attested"))],
            "audit": commit_audit("249", "creation", "author")
        }),
    )
    .await;
    answered(
        &svc,
        json!({
            "versions": [{
                "preceding_version_uid": { "value": member(&attested, 0) },
                "lifecycle_state": lifecycle("532"),
                "commit_audit": commit_audit("666", "attestation", "reviewer"),
                "attestations": [{
                    "_type": "UPDATE_ATTESTATION",
                    "change_type": change_type("666", "attestation"),
                    "committer": committer("reviewer"),
                    "reason": { "_type": "DV_TEXT", "value": "authorised" },
                    "is_pending": false,
                    "proof": "proof-bytes"
                }]
            }],
            "audit": commit_audit("666", "attestation", "reviewer")
        }),
    )
    .await;
}

/// The revision history of a party lists, after the commit audit of a
/// version, the attestations it was given (RM common master04 §Revision
/// History: "there may also be further attestations").
#[tokio::test]
async fn the_revision_history_of_a_party_lists_its_attestations() {
    let (_db, svc) = crate::fixtures::service().await;
    let attested = answered(
        &svc,
        json!({
            "versions": [created(&person("Attested"))],
            "audit": commit_audit("249", "creation", "author")
        }),
    )
    .await;
    let uid = member(&attested, 0);
    answered(
        &svc,
        json!({
            "versions": [{
                "preceding_version_uid": { "value": uid },
                "lifecycle_state": lifecycle("532"),
                "commit_audit": commit_audit("666", "attestation", "reviewer"),
                "attestations": [{
                    "_type": "UPDATE_ATTESTATION",
                    "change_type": change_type("666", "attestation"),
                    "committer": committer("reviewer"),
                    "reason": { "_type": "DV_TEXT", "value": "authorised" },
                    "is_pending": false,
                    "proof": "proof-bytes"
                }]
            }],
            "audit": commit_audit("666", "attestation", "reviewer")
        }),
    )
    .await;
    let history = svc
        .versioned_party_revision_history(crate::fixtures::object(&uid))
        .await
        .expect("the revision history");
    assert_eq!(
        history.body["items"].as_array().map(Vec::len),
        Some(1),
        "an attestation makes no version: {}",
        history.body
    );
    let audits = history.body["items"][0]["audits"]
        .as_array()
        .expect("the audits");
    assert_eq!(audits.len(), 2, "{audits:?}");
    assert_eq!(audits[1]["_type"], "ATTESTATION");
    assert_eq!(audits[1]["reason"]["value"], "authorised");
}

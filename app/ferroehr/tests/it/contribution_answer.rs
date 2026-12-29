// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A CONTRIBUTION commit's `return=representation` answer is the
//! CONTRIBUTION its read serves, byte for byte (#7742): built from what the
//! commit wrote where it can be, read back where it cannot. ITS-REST `ehr.md`
//! (POST CONTRIBUTION) requires the CONTRIBUTION in the body; how it is built
//! is our own design.

use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::ehr::object::EhrObject;
use ferroehr::service::ehr::scope::Unscoped;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::fixtures::{change_type, commit_audit, composition, lifecycle, uv};
use crate::service_ehr_access::{access_contribution, as_caller, kept, setup, subject};

/// Commits `body` into `ehr_id` under `return=representation` and asserts
/// the answer serializes to the bytes the CONTRIBUTION read serves; the
/// answer.
async fn answered(svc: &FerroEhrService, ehr_id: EhrId, body: Value) -> Value {
    let answer = svc
        .ehr_contribution_commit(ehr_id, body, true, &Unscoped)
        .await
        .expect("the CONTRIBUTION commits")
        .body;
    assert_read(svc, ehr_id, &answer).await;
    answer
}

/// Asserts `answer` serializes to the bytes the read of its CONTRIBUTION
/// serves.
async fn assert_read(svc: &FerroEhrService, ehr_id: EhrId, answer: &Value) {
    let uid: Uuid = answer["uid"]["value"]
        .as_str()
        .expect("the CONTRIBUTION uid")
        .parse()
        .expect("a uuid");
    let read = svc
        .ehr_contribution(ehr_id, uid, false)
        .await
        .expect("the CONTRIBUTION reads")
        .body;
    assert_eq!(
        serde_json::to_string(answer).expect("serializes"),
        serde_json::to_string(&read).expect("serializes"),
        "the answer is what the read serves",
    );
}

/// A creation member of the COMPOSITION `name`.
fn created(name: &str) -> Value {
    json!({
        "data": composition(name),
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

/// Creations of one and of several COMPOSITIONs, with a coded description on
/// the CONTRIBUTION's audit and a text one on a member's, a modification and
/// a logical delete answer what their read serves.
#[tokio::test]
async fn a_composition_set_answers_what_its_read_serves() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr_id = crate::fixtures::create_ehr(&svc).await;
    let mut described = created("one");
    described["commit_audit"]["description"] =
        json!({ "_type": "DV_TEXT", "value": "Imported from the ward system" });
    let one = answered(
        &svc,
        ehr_id,
        json!({
            "versions": [described],
            "audit": {
                "change_type": change_type("249", "creation"),
                "committer": crate::fixtures::committer("author"),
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
    let several = answered(
        &svc,
        ehr_id,
        json!({
            "versions": [created("a"), created("b"), created("c")],
            "audit": commit_audit("249", "creation", "author")
        }),
    )
    .await;
    assert_eq!(
        several["versions"].as_array().map(Vec::len),
        Some(3),
        "three versions"
    );
    let preceding = member(&one, 0);
    let modified = answered(
        &svc,
        ehr_id,
        json!({
            "versions": [{
                "data": composition("one, amended"),
                "lifecycle_state": lifecycle("532"),
                "preceding_version_uid": { "value": preceding },
                "commit_audit": commit_audit("251", "modification", "author"),
            }, created("d")],
            "audit": commit_audit("251", "modification", "author")
        }),
    )
    .await;
    answered(
        &svc,
        ehr_id,
        json!({
            "versions": [{
                "preceding_version_uid": { "value": member(&modified, 0) },
                "lifecycle_state": lifecycle("523"),
                "commit_audit": commit_audit("523", "deleted", "author"),
            }],
            "audit": commit_audit("523", "deleted", "author")
        }),
    )
    .await;
}

/// An `EHR_STATUS` modification, a FOLDER creation and a standalone
/// attestation answer what their read serves.
#[tokio::test]
async fn the_other_kinds_answer_what_their_read_serves() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr_id = crate::fixtures::create_ehr(&svc).await;
    let status = svc
        .ehr_object(ehr_id, EhrObject::Status, None)
        .await
        .expect("the status reads")
        .body["uid"]["value"]
        .as_str()
        .expect("the status version uid")
        .to_owned();
    let folder = json!({
        "_type": "FOLDER",
        "archetype_node_id": "openEHR-EHR-FOLDER.generic.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-FOLDER.generic.v1" },
            "rm_version": "1.1.0"
        },
        "name": { "_type": "DV_TEXT", "value": "root" }
    });
    answered(
        &svc,
        ehr_id,
        json!({
            "versions": [{
                "data": {
                    "_type": "EHR_STATUS",
                    "archetype_node_id": "openEHR-EHR-EHR_STATUS.generic.v1",
                    "archetype_details": {
                        "_type": "ARCHETYPED",
                        "archetype_id": { "_type": "ARCHETYPE_ID",
                                          "value": "openEHR-EHR-EHR_STATUS.generic.v1" },
                        "rm_version": "1.2.0"
                    },
                    "name": { "_type": "DV_TEXT", "value": "EHR Status" },
                    "subject": { "_type": "PARTY_SELF" },
                    "is_queryable": false,
                    "is_modifiable": true
                },
                "lifecycle_state": lifecycle("532"),
                "preceding_version_uid": { "value": status },
                "commit_audit": commit_audit("251", "modification", "author"),
            }, {
                "data": folder,
                "lifecycle_state": lifecycle("532"),
                "commit_audit": commit_audit("249", "creation", "author"),
            }],
            "audit": commit_audit("251", "modification", "author")
        }),
    )
    .await;
    let attested = svc
        .create_composition(ehr_id, uv(&composition("attested"), "249", None))
        .await
        .expect("the composition commits")
        .version_uid();
    answered(
        &svc,
        ehr_id,
        json!({
            "versions": [{
                "preceding_version_uid": { "value": attested },
                "lifecycle_state": change_type("532", "complete"),
                "commit_audit": commit_audit("666", "attestation", "reviewer"),
                "attestations": [{
                    "_type": "UPDATE_ATTESTATION",
                    "change_type": change_type("666", "attestation"),
                    "committer": crate::fixtures::committer("reviewer"),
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

/// A CONTRIBUTION that commits an `EHR_ACCESS` version answers, to the
/// subject who wrote it, what its read serves the subject.
#[tokio::test]
async fn an_ehr_access_version_answers_what_its_read_serves() {
    let (_db, svc, ehr_id, guardian) = setup().await;
    let caller = subject();
    let body = access_contribution(&svc, ehr_id, &caller, 1, &kept(guardian)).await;
    as_caller(&caller, async {
        let answer = svc
            .ehr_contribution_commit(ehr_id, body, true, &Unscoped)
            .await
            .expect("the subject commits the settings")
            .body;
        assert_eq!(
            answer["versions"][0]["type"], "EHR_ACCESS",
            "an EHR_ACCESS member"
        );
        assert_read(&svc, ehr_id, &answer).await;
    })
    .await;
}
